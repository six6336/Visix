//! Keys that work the game's own actions (build 1.0.2.1 only, Windows only): the next and the
//! previous weapon on the mouse wheel, throwing at once and the other shoulder. A pad has no
//! button of its own for these, so the keys cannot go by way of one.
//!
//! The input poll says which controls the keys hold ([`hold`]); after each script update
//! (`crate::scripthook`) they are set to 1 for the next frame with the title's own script
//! function for that ([`tick`]). A list the poll has not renewed for [`STALE`] is dropped, so
//! nothing stays held when the poll stops.
//!
//! The way is Darner's (`trainer.rs`, `gameinput/mouse/actions.rs`); which controls the
//! actions are and the wheel's pulses are its native build's (`native_actions.rs`, which
//! instead adds a keyboard to the title's control tables). GPL-3.0-or-later.

use std::collections::VecDeque;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use crate::scripthook::{self, Native};

/// The title's control ids: joaat of their names.
pub(crate) mod control {
    pub(crate) const NEXT_WEAPON: u32 = 0xfd0f_0c2c;
    pub(crate) const PREV_WEAPON: u32 = 0xcc10_75a7;
    pub(crate) const QUICK_THROW_AIM: u32 = 0x2bec_bdec;
    pub(crate) const DETONATE: u32 = 0x7384_6677;
    pub(crate) const SCOPED_DETONATE: u32 = 0xf2b5_002a;
    pub(crate) const SWITCH_SHOULDER: u32 = 0x827e_9ee8;
}

/// `SET_CONTROL_VALUE_NEXT_FRAME(0, control, value)`.
const SET_CONTROL_VALUE_NEXT_FRAME: Native = Native { rva: 0x4bd_5e70, hash: 0x045c_4fa1_175d_a798 };

const STALE: Duration = Duration::from_millis(100);

static READY: AtomicBool = AtomicBool::new(false);
static HELD: Mutex<(Vec<u32>, Option<Instant>)> = Mutex::new((Vec::new(), None));

/// Looks the script function up, once the script update is hooked.
pub fn install() {
    let ready = scripthook::check(&[SET_CONTROL_VALUE_NEXT_FRAME]);
    READY.store(ready, Ordering::Release);
    tracing::info!(ready, "keys for the game's own actions (weapon wheel turn, quick throw, shoulder)");
}

/// Keys can work the game's own actions.
pub(crate) fn ready() -> bool {
    READY.load(Ordering::Acquire)
}

/// From the input poll: the controls keys hold now (empty: none).
pub(crate) fn hold(controls: &[u32]) {
    let mut held = HELD.lock().unwrap_or_else(|e| e.into_inner());
    if controls.is_empty() && held.0.is_empty() {
        return;
    }
    held.0.clear();
    held.0.extend_from_slice(controls);
    held.1 = Some(Instant::now());
}

/// The controls to hold at `now`: none once the poll's list is stale.
fn to_hold(held: &(Vec<u32>, Option<Instant>), now: Instant) -> &[u32] {
    match held.1 {
        Some(at) if now.saturating_duration_since(at) < STALE => &held.0,
        _ => &[],
    }
}

/// Holds each control a key holds for the next frame, on the title's script thread.
pub(crate) fn tick() {
    if !ready() {
        return;
    }
    // Held over the calls: the title runs its scripts on several threads.
    let held = HELD.lock().unwrap_or_else(|e| e.into_inner());
    for &c in to_hold(&held, Instant::now()) {
        // SAFETY: on the script thread, after its update; the function's hash was checked.
        unsafe { scripthook::call(SET_CONTROL_VALUE_NEXT_FRAME, &[0, u64::from(c), u64::from(1.0f32.to_bits())]) };
    }
}

/// One notch of the mouse wheel.
const NOTCH: i32 = 120;
/// How long a notch holds its control, and how long it is let go before the next, so that a
/// slow frame still sees both.
const HOLD_US: u64 = 100_000;
const GAP_US: u64 = 60_000;
const MOST_QUEUED: usize = 8;

/// The turned mouse wheel as presses of a key: one a notch, one after another.
#[derive(Default)]
pub(crate) struct Wheel {
    rest: i32,
    queue: VecDeque<bool>,
    active: Option<(bool, u64)>,
    free_at: u64,
}

impl Wheel {
    pub(crate) const fn new() -> Self {
        Self { rest: 0, queue: VecDeque::new(), active: None, free_at: 0 }
    }

    /// One poll at `now` (microseconds) after the wheel turned by `delta`: whether it holds
    /// "up" (`true`) or "down" now.
    pub(crate) fn step(&mut self, now: u64, delta: i32) -> Option<bool> {
        if delta != 0 {
            let up = delta > 0;
            // The other way: what was left of this one no longer counts.
            if self.rest != 0 && (self.rest > 0) != up {
                self.rest = 0;
            }
            if self.queue.front().is_some_and(|&queued| queued != up) {
                self.queue.clear();
            }
            self.rest = self.rest.saturating_add(delta);
            for _ in 0..(self.rest / NOTCH).unsigned_abs() {
                if self.queue.len() < MOST_QUEUED {
                    self.queue.push_back(up);
                }
            }
            self.rest %= NOTCH;
        }
        if let Some((up, until)) = self.active {
            if now < until {
                return Some(up);
            }
            self.active = None;
            self.free_at = (until + GAP_US).max(now + 1);
        }
        if now >= self.free_at {
            let up = self.queue.pop_front()?;
            self.active = Some((up, now + HOLD_US));
            return Some(up);
        }
        None
    }

    pub(crate) fn clear(&mut self) {
        *self = Self::new();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn held_controls_drop_once_the_poll_stops() {
        let now = Instant::now();
        let held = (vec![control::SWITCH_SHOULDER], Some(now));
        assert_eq!(to_hold(&held, now + Duration::from_millis(20)), &[control::SWITCH_SHOULDER]);
        assert!(to_hold(&held, now + STALE).is_empty());
        assert!(to_hold(&(vec![1], None), now).is_empty());
    }

    #[test]
    fn each_notch_is_a_press_of_its_own() {
        let mut w = Wheel::new();
        assert_eq!(w.step(0, 240), Some(true));
        assert_eq!(w.step(HOLD_US - 1, 0), Some(true));
        assert_eq!(w.step(HOLD_US, 0), None, "let go between two notches");
        assert_eq!(w.step(HOLD_US + GAP_US, 0), Some(true));
        assert_eq!(w.step(2 * HOLD_US + GAP_US, 0), None);
        assert_eq!(w.step(3 * (HOLD_US + GAP_US), 0), None, "no notch is left");
        // Half a notch waits for its other half; turning back drops what is left.
        assert_eq!(w.step(1_000_000, 60), None);
        assert_eq!(w.step(1_000_001, -60), None);
        assert_eq!(w.step(1_000_002, -60), Some(false));
        // However late the next poll, one shows the key let go.
        assert_eq!(w.step(9_000_000, -120), None);
        assert_eq!(w.step(9_060_000, 0), Some(false));
        w.clear();
        assert_eq!(w.step(9_060_001, 0), None);
    }

    #[test]
    fn the_controls_are_the_joaat_of_their_names() {
        let joaat = |name: &str| {
            let mut h = 0u32;
            for b in name.to_ascii_lowercase().bytes() {
                h = h.wrapping_add(u32::from(b));
                h = h.wrapping_add(h << 10);
                h ^= h >> 6;
            }
            h = h.wrapping_add(h << 3);
            h ^= h >> 11;
            h.wrapping_add(h << 15)
        };
        for (name, id) in [
            ("INPUT_NEXT_WEAPON", control::NEXT_WEAPON),
            ("INPUT_PREV_WEAPON", control::PREV_WEAPON),
            ("INPUT_QUICK_THROW_AIM", control::QUICK_THROW_AIM),
            ("INPUT_DETONATE", control::DETONATE),
            ("INPUT_SCOPED_DETONATE", control::SCOPED_DETONATE),
            ("INPUT_SWITCH_SHOULDER", control::SWITCH_SHOULDER),
        ] {
            assert_eq!(joaat(name), id, "{name}");
        }
    }
}
