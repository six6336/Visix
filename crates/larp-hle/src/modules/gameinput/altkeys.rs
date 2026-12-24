//! Alt held together with another key, for mouse & keyboard. In the Visix layout Alt is D-pad
//! Down, and held it opens the game's quick navigation, whose choices are other keys. Windows
//! has some of those combinations itself:
//!
//! - Alt+Esc (the choice on Menu) sends the window behind the others. Only a keyboard hook can
//!   take it: one is in place while Alt is held in our window, takes that press alone, and
//!   [`hold`] says Esc is held, since Windows then does not know it.
//! - Hotkeys other programs registered (Alt+Space, Alt+R, ...) go to them, not to us. Raw Input's
//!   `RIDEV_NOHOTKEYS`, the way Windows has for games, turns them off, for as long as Alt is held.
//! - Alt+Tab stays Windows' and Alt+Enter is the layer's (full screen): the game does not get Tab
//!   and Enter pressed so ([`without_windows_keys`]). Alt+F4 and Ctrl+Alt+Del are not touched.
//! - The right Alt of many layouts (AltGr) comes with a left Ctrl nobody pressed, which would
//!   crouch: it is left out too.
//!
//! Nothing is in place without Alt or without the focus, and Windows drops a hook that does not
//! answer, so a hung game cannot hold the keyboard. `LARP_ALT_KEYS=0` leaves it all to Windows.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock, PoisonError};

use super::KeyState;

const VK_TAB: u8 = 0x09;
const VK_RETURN: u8 = 0x0D;
const VK_ESCAPE: u32 = 0x1B;
const VK_LCONTROL: u8 = 0xA2;
const VK_RMENU: u8 = 0xA5;

/// Esc without a repeat for this long counts as let go. A held key repeats sooner (Windows'
/// longest delay before the first one is a second); this ends one whose release went unseen.
const ESC_SILENT_US: u64 = 1_500_000;

/// When the hook last took a press or repeat of Esc (0: it is not held).
static ESC_AT: AtomicU64 = AtomicU64::new(0);
/// The hook and the hotkey switch are wanted.
static WANTED: AtomicBool = AtomicBool::new(false);
/// The key thread's id, once it takes messages.
static THREAD: AtomicU32 = AtomicU32::new(0);

fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let set = std::env::var("LARP_ALT_KEYS").unwrap_or_default();
        !matches!(set.trim().to_ascii_lowercase().as_str(), "0" | "off" | "false" | "no")
    })
}

/// One poll of the keyboard: whether our window has the focus, and Alt is held in it. Whether
/// Esc, pressed with Alt, is held.
pub(super) fn hold(focused: bool, alt: bool) -> bool {
    if !enabled() {
        return false;
    }
    if !focused {
        ESC_AT.store(0, Ordering::Relaxed);
    }
    let esc = esc_held(ESC_AT.load(Ordering::Relaxed), super::now());
    // Also until Esc is let go: its repeats would press it anew once Alt is up.
    let want = focused && (alt || esc);
    if WANTED.swap(want, Ordering::SeqCst) != want {
        #[cfg(windows)]
        host::tell(want);
    }
    esc
}

fn esc_held(at: u64, now: u64) -> bool {
    at != 0 && now.saturating_sub(at) < ESC_SILENT_US
}

/// What the hook does with a key event.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Hooked {
    /// Esc pressed or repeated with Alt, or repeated after it: kept from Windows.
    Take,
    /// Esc let go. Windows gets that too: at worst it never saw the press.
    LetGo,
    Pass,
}

fn hooked(key: u32, down: bool, alt: bool, held: bool) -> Hooked {
    match (key, down) {
        (VK_ESCAPE, true) if alt || held => Hooked::Take,
        (VK_ESCAPE, false) => Hooked::LetGo,
        _ => Hooked::Pass,
    }
}

#[cfg(windows)]
mod host {
    use std::sync::atomic::Ordering;

    use windows_sys::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::System::Threading::{
        GetCurrentThread, GetCurrentThreadId, SetThreadPriority, THREAD_PRIORITY_HIGHEST,
    };
    use windows_sys::Win32::UI::Input::{RAWINPUTDEVICE, RIDEV_NOHOTKEYS, RIDEV_REMOVE, RegisterRawInputDevices};
    use windows_sys::Win32::UI::WindowsAndMessaging as wm;

    use super::{ESC_AT, Hooked, THREAD, WANTED, esc_held, hooked};

    /// Has the key thread look at [`WANTED`] again; the first time it is wanted, starts it.
    pub(super) fn tell(want: bool) {
        static STARTED: std::sync::Once = std::sync::Once::new();
        let thread = THREAD.load(Ordering::SeqCst);
        if thread != 0 {
            // SAFETY: a message without pointers to a thread of ours, which never ends.
            unsafe { wm::PostThreadMessageW(thread, wm::WM_APP, 0, 0) };
        } else if want {
            STARTED.call_once(|| {
                let started = std::thread::Builder::new().name("larp-altkeys".into()).spawn(run);
                if let Err(e) = started {
                    tracing::warn!("keyboard: Alt+Esc and other programs' Alt hotkeys stay as they are: {e}");
                }
            });
        }
    }

    /// The key thread: Windows calls a low-level hook on the thread that placed it, while that
    /// thread waits for messages.
    fn run() {
        larp_tracy::thread_name("larp: Alt keys");
        let mut message = wm::MSG::default();
        // SAFETY: plain calls; the first gives this thread its message queue.
        unsafe {
            // Every key waits for the hook's answer.
            SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST);
            wm::PeekMessageW(&mut message, std::ptr::null_mut(), 0, 0, wm::PM_NOREMOVE);
            THREAD.store(GetCurrentThreadId(), Ordering::SeqCst);
        }
        let mut hook: wm::HHOOK = std::ptr::null_mut();
        let mut placed = false;
        loop {
            let want = WANTED.load(Ordering::SeqCst);
            if want != placed {
                placed = want;
                // SAFETY: the hook's function lives as long as the process; a hook is removed
                // once, by the thread that placed it.
                unsafe {
                    if want {
                        hook = wm::SetWindowsHookExW(
                            wm::WH_KEYBOARD_LL,
                            Some(on_key),
                            GetModuleHandleW(std::ptr::null()),
                            0,
                        );
                    } else if !hook.is_null() {
                        wm::UnhookWindowsHookEx(hook);
                        hook = std::ptr::null_mut();
                    }
                }
                let hotkeys = other_hotkeys(!want);
                static SAID: std::sync::Once = std::sync::Once::new();
                SAID.call_once(|| {
                    tracing::info!(
                        alt_esc = !hook.is_null(),
                        hotkeys_off = hotkeys,
                        "keyboard: Alt with another key goes to the game while Alt is held (LARP_ALT_KEYS=0 leaves it to Windows)"
                    );
                });
            }
            // SAFETY: room for the message; a failure (negative) ends the wait.
            if unsafe { wm::GetMessageW(&mut message, std::ptr::null_mut(), 0, 0) } <= 0 {
                return;
            }
        }
    }

    /// Lets other programs' hotkeys work, or not, while our window has the focus. The keyboard
    /// has no other use of Raw Input here. Whether Windows took it.
    fn other_hotkeys(on: bool) -> bool {
        let keyboard = RAWINPUTDEVICE {
            usUsagePage: 0x01,
            usUsage: 0x06,
            dwFlags: if on { RIDEV_REMOVE } else { RIDEV_NOHOTKEYS },
            hwndTarget: std::ptr::null_mut(),
        };
        // SAFETY: one device, of the size given.
        unsafe { RegisterRawInputDevices(&keyboard, 1, size_of::<RAWINPUTDEVICE>() as u32) != 0 }
    }

    unsafe extern "system" fn on_key(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        if code == wm::HC_ACTION as i32 {
            // SAFETY: with this code Windows passes the event's record.
            let event = unsafe { &*(lparam as *const wm::KBDLLHOOKSTRUCT) };
            let down = matches!(wparam as u32, wm::WM_KEYDOWN | wm::WM_SYSKEYDOWN);
            let now = super::super::now();
            let held = esc_held(ESC_AT.load(Ordering::Relaxed), now);
            match hooked(event.vkCode, down, event.flags & wm::LLKHF_ALTDOWN != 0, held) {
                Hooked::Take => {
                    ESC_AT.store(now.max(1), Ordering::Relaxed);
                    return 1;
                }
                Hooked::LetGo => ESC_AT.store(0, Ordering::Relaxed),
                Hooked::Pass => {}
            }
        }
        // SAFETY: what Windows gave us, passed on.
        unsafe { wm::CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam) }
    }
}

/// `keys` without Tab and Enter while they are held from a press with Alt: that was Windows' or
/// the layer's (another window, full screen), and must not open the weapon wheel or jump too.
/// Without the left Ctrl that AltGr brings, too.
pub(super) fn without_windows_keys(mut keys: Vec<KeyState>) -> Vec<KeyState> {
    static LAST: Mutex<WithAlt> = Mutex::new(WithAlt { held: [false; 2], kept: [false; 3], ctrl_first: false });
    let kept = LAST.lock().unwrap_or_else(PoisonError::into_inner).poll(&keys);
    keys.retain(|k| !WithAlt::KEYS.iter().zip(kept).any(|(&key, kept)| kept && k.virtual_key == key));
    keys
}

#[derive(Default)]
struct WithAlt {
    /// Tab and Enter, at the last poll.
    held: [bool; 2],
    kept: [bool; 3],
    /// Left Ctrl was down before the right Alt: a finger's, not AltGr's.
    ctrl_first: bool,
}

impl WithAlt {
    const KEYS: [u8; 3] = [VK_TAB, VK_RETURN, VK_LCONTROL];

    /// Which of [`Self::KEYS`] are kept from the game at this poll.
    fn poll(&mut self, keys: &[KeyState]) -> [bool; 3] {
        let down = |vk: u8| keys.iter().any(|k| k.virtual_key == vk);
        let alt = [0x12, 0xA4, VK_RMENU].into_iter().any(down);
        for (i, held) in self.held.iter_mut().enumerate() {
            let now = down(Self::KEYS[i]);
            let was = std::mem::replace(held, now);
            self.kept[i] = now && (self.kept[i] || (!was && alt));
        }
        let (ctrl, right_alt) = (down(VK_LCONTROL), down(VK_RMENU));
        self.ctrl_first = ctrl && (self.ctrl_first || !right_alt);
        self.kept[2] = ctrl && !self.ctrl_first;
        self.kept
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys(vks: &[u8]) -> Vec<KeyState> {
        vks.iter().map(|&virtual_key| KeyState { virtual_key, ..Default::default() }).collect()
    }

    #[test]
    fn tab_and_enter_pressed_with_alt_are_kept_until_let_go() {
        let mut state = WithAlt::default();
        let mut poll = |vks: &[u8]| state.poll(&keys(vks));
        assert_eq!(poll(&[VK_TAB]), [false; 3], "the weapon wheel");
        assert_eq!(poll(&[VK_TAB, 0xA4]), [false; 3], "still that press");
        assert_eq!(poll(&[0xA4]), [false; 3]);
        assert_eq!(poll(&[0xA4, VK_TAB]), [true, false, false], "another window");
        assert_eq!(poll(&[VK_TAB]), [true, false, false], "Alt let go first");
        assert_eq!(poll(&[]), [false; 3]);
        assert_eq!(poll(&[VK_RMENU, VK_RETURN]), [false, true, false], "full screen");
        // The focus went: no keys. The next press is the game's.
        assert_eq!(poll(&[]), [false; 3]);
        assert_eq!(poll(&[VK_RETURN]), [false; 3]);
    }

    #[test]
    fn altgr_does_not_press_ctrl() {
        let mut state = WithAlt::default();
        let mut ctrl_kept = |vks: &[u8]| state.poll(&keys(vks))[2];
        assert!(ctrl_kept(&[VK_LCONTROL, VK_RMENU]), "AltGr alone");
        assert!(ctrl_kept(&[VK_LCONTROL, VK_RMENU, b'Q']));
        assert!(!ctrl_kept(&[]));
        assert!(!ctrl_kept(&[VK_LCONTROL]), "Ctrl alone");
        assert!(!ctrl_kept(&[VK_LCONTROL, VK_RMENU]), "held before the right Alt");
        assert!(!ctrl_kept(&[VK_LCONTROL, 0xA4]), "the left Alt brings none");
        assert!(!ctrl_kept(&[0xA4]) && !ctrl_kept(&[0xA4, VK_LCONTROL]));
    }

    #[test]
    fn the_hook_takes_esc_with_alt_and_nothing_else() {
        assert_eq!(hooked(VK_ESCAPE, true, true, false), Hooked::Take);
        assert_eq!(hooked(VK_ESCAPE, true, false, true), Hooked::Take, "its repeats, Alt let go");
        assert_eq!(hooked(VK_ESCAPE, true, false, false), Hooked::Pass, "Esc alone");
        assert_eq!(hooked(VK_ESCAPE, false, true, true), Hooked::LetGo);
        // Tab, F4, Del, Space, Alt itself, a Windows key: Windows' as ever.
        for key in [0x09, 0x73, 0x2E, 0x20, 0xA4, 0x5B] {
            for down in [true, false] {
                assert_eq!(hooked(key, down, true, true), Hooked::Pass, "{key:#x}");
            }
        }
    }

    #[test]
    fn esc_does_not_stay_held_when_its_release_is_missed() {
        assert!(!esc_held(0, 5));
        assert!(esc_held(1_000, 2_000));
        assert!(esc_held(1_000, 1_000 + ESC_SILENT_US - 1));
        assert!(!esc_held(1_000, 1_000 + ESC_SILENT_US));
    }
}
