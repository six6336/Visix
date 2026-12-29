//! `DARNER_RT_FAR_OBJECTS` (on; `0`: the engine's own): cars and people come into the ray-traced reflections from farther away.
//!
//! The engine takes a moving object into the ray-traced scene once its radius fills an angle from the camera, and all of it at once: its reflection
//! was not there, and in the next frame it is. The angle goes by the quality of the ray-tracing structures: 2 degrees at Low, 1.5
//! from Medium to Ultra. For a car that is about 75 and 100 m, where one sees it happen on a wet road. (A large truck fills the angle much farther
//! away.) The engine has a fifth level with 1 degree, which is about 150 m for a car; none of its settings leads there.
//!
//! Here every quality has that fifth level's angle for moving objects, and nothing else of it: the angles for all that stands still, the distances,
//! the counts and the size of the pool stay as the quality says. More objects are in the scene for it, at most as many as the pool has places.
//!
//! The table is one of 15 angles, one for each kind of object, in the scene at [`TABLE`]; two of them are the moving objects' ([`MOVING`]). The
//! function that fills it ([`FILL`]) is reached by one jump, at the start and whenever the player changes the quality. Scenes with numbers of their
//! own (cutscenes, the photo mode) are filled elsewhere and stay as they are.
//!
//! From Ememas07/tequila (`35d7f501`, GPL-3.0).
use std::sync::atomic::{AtomicUsize, Ordering::*};

/// The jump to what fills the table, and that function: `(tier)`.
const JUMP: usize = 0x5C1_364D;
const JUMP_CODE: [u8; 5] = [0xe9, 0x5e, 0x01, 0x00, 0x00];
const FILL: usize = 0x5C1_37B0;
const _: () = assert!(JUMP + 5 + 0x15e == FILL);
/// Where the engine keeps the address of its scene, and the table in it.
const SCENE: usize = 0x852_7DC8;
const TABLE: usize = 0x140;
/// The moving objects' two in the table: those the engine marks as near and the others.
const MOVING: [usize; 2] = [9, 10];
/// The fifth level's, in degrees.
const ANGLE: f32 = 1.0;

/// What must be there as well: the function's start, the one that says where the table is, and the two places that read ours of the scene's copy.
const GUARDS: &[(usize, &[u8])] = &[
    (JUMP, &JUMP_CODE),
    (FILL, &[0x56, 0x57, 0x48, 0x83, 0xec, 0x38, 0xc5, 0xf8, 0x29, 0x74, 0x24, 0x20]),
    (0x07B_5750, &[0x48, 0x8d, 0x81, 0x40, 0x01, 0x00, 0x00, 0xc3]),
    (0x326_208E, &[0xc5, 0x7a, 0x10, 0x86, 0xd4, 0x02, 0x00, 0x00]),
    (0x326_2126, &[0xc5, 0xfa, 0x10, 0x86, 0xd8, 0x02, 0x00, 0x00]),
];

static BASE: AtomicUsize = AtomicUsize::new(0);

/// Default off; `DARNER_RT_FAR_OBJECTS=1` opts in.
fn enabled() -> bool {
    std::env::var("DARNER_RT_FAR_OBJECTS").is_ok_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "on" | "true" | "yes"))
}

/// Whether these bytes are at `base + rva`.
///
/// # Safety
/// `base + rva` is readable for `code.len()` bytes.
unsafe fn matches(base: usize, rva: usize, code: &[u8]) -> bool {
    // SAFETY: the caller's.
    unsafe { std::slice::from_raw_parts((base + rva) as *const u8, code.len()) == code }
}

/// The angle in the place of the engine's: never a larger one, and nothing that is no angle is touched.
fn farther(own: f32) -> f32 {
    if own > ANGLE { ANGLE } else { own }
}

unsafe extern "system" fn fill(tier: u32) {
    let base = BASE.load(Acquire);
    // SAFETY: the function the jump went to, with its argument; then two numbers of the table it has just filled, on its own thread. Without a scene
    // it fills nothing.
    unsafe {
        let original: unsafe extern "system" fn(u32) = std::mem::transmute(base + FILL);
        original(tier);
        let scene = ((base + SCENE) as *const usize).read();
        if scene == 0 {
            return;
        }
        for kind in MOVING {
            let at = (scene + TABLE + kind * 4) as *mut f32;
            at.write(farther(at.read()));
        }
    }
}

/// # Safety
/// The program of this build is mapped at `base` and nothing of it runs yet.
pub(super) unsafe fn install(hash: &str, base: usize) {
    if !enabled() {
        return;
    }
    // SAFETY: forwarded from caller.
    unsafe { install_unchecked(hash, base) };
}

unsafe fn install_unchecked(hash: &str, base: usize) {
    if hash != crate::title::BUILD {
        return;
    }
    // SAFETY: the caller's.
    if let Some((rva, _)) = GUARDS.iter().find(|(rva, code)| !unsafe { matches(base, *rva, code) }) {
        tracing::warn!("ray tracing: moving objects keep the engine's distance, other code at title+{rva:#x}");
        return;
    }
    BASE.store(base, Release);
    // SAFETY: by contract; a tail jump of 5 bytes, and `fill` takes what the function it named takes.
    match unsafe { darner_loader::replace(base + JUMP, &JUMP_CODE, fill as *const () as usize) } {
        Ok(()) => tracing::info!("ray tracing: moving objects are taken in from {ANGLE} degree on, at every quality"),
        Err(why) => tracing::warn!("ray tracing: moving objects keep the engine's distance: {why}"),
    }
}

#[cfg(test)]
mod tests {
    use windows::Win32::System::Memory::{MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_EXECUTE_READWRITE, VirtualAlloc, VirtualFree};

    use super::*;

    #[test]
    fn never_nearer_than_the_engine_has_it() {
        assert_eq!([2.0, 1.5, 1.0, 0.5, 0.0].map(farther), [1.0, 1.0, 1.0, 0.5, 0.0]);
        assert!(farther(f32::NAN).is_nan());
    }

    #[test]
    fn guard_mismatch_changes_nothing_and_matching_site_clamps_only_moving_angles() {
        const PAGE: usize = 4096;
        let first = 0x07B_5750 & !(PAGE - 1);
        let last = SCENE & !(PAGE - 1);
        // SAFETY: isolated virtual address reservation; only the tested pages are committed and freed before return.
        unsafe {
            let pages = VirtualAlloc(None, last + PAGE - first, MEM_RESERVE, PAGE_EXECUTE_READWRITE) as usize;
            assert_ne!(pages, 0);
            let base = pages.wrapping_sub(first);
            for rva in [0x07B_5750usize, 0x326_208E, 0x326_2126, JUMP, FILL, SCENE] {
                let page = rva & !(PAGE - 1);
                assert!(!VirtualAlloc(Some(base.wrapping_add(page) as *const _), PAGE, MEM_COMMIT, PAGE_EXECUTE_READWRITE).is_null());
            }
            for &(rva, code) in GUARDS {
                std::ptr::copy_nonoverlapping(code.as_ptr(), base.wrapping_add(rva) as *mut u8, code.len());
            }
            // Wrong build leaves JUMP untouched.
            install_unchecked("another build", base);
            assert!(matches(base, JUMP, &JUMP_CODE));

            // One mismatched guard byte leaves JUMP untouched.
            let bad = base.wrapping_add(0x326_2126) as *mut u8;
            let saved = *bad;
            *bad ^= 0xFF;
            install_unchecked(crate::title::BUILD, base);
            assert!(matches(base, JUMP, &JUMP_CODE));
            *bad = saved;

            // Epilogue right after FILL's guarded 12-byte prologue: `add rsp, 0x38; pop rdi; pop rsi; ret` (no-op stub matching prologue).
            let epilogue: [u8; 7] = [0x48, 0x83, 0xC4, 0x38, 0x5F, 0x5E, 0xC3];
            std::ptr::copy_nonoverlapping(epilogue.as_ptr(), base.wrapping_add(FILL + GUARDS[1].1.len()) as *mut u8, epilogue.len());

            // All guards match: JUMP is patched to call `fill`.
            assert!(!enabled());
            install_unchecked(crate::title::BUILD, base);
            assert!(!matches(base, JUMP, &JUMP_CODE));

            let patched: unsafe extern "system" fn(u32) = std::mem::transmute(base.wrapping_add(JUMP));
            // Without a scene pointer it returns safely.
            ((base + SCENE) as *mut usize).write(0);
            patched(0);

            // With a scene table filled with 2.0 degrees, only MOVING slots [9, 10] clamp to 1.0.
            let mut scene = [0u32; 0x200 / 4];
            for i in 0..15 {
                scene[TABLE / 4 + i] = 2.0f32.to_bits();
            }
            ((base + SCENE) as *mut usize).write(scene.as_mut_ptr() as usize);
            patched(0);
            ((base + SCENE) as *mut usize).write(0);
            for i in 0..15 {
                let got = f32::from_bits(scene[TABLE / 4 + i]);
                let want = if MOVING.contains(&i) { ANGLE } else { 2.0 };
                assert_eq!(got, want, "slot {i}");
            }

            VirtualFree(pages as *mut _, 0, MEM_RELEASE).expect("freed");
        }
    }
}
