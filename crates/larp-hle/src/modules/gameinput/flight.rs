//! The trainer's noclip and free camera (`crate::trainer`) steer by the first pad's left stick
//! and triggers and by W A S D, Space, Ctrl and Shift: while they fly the title is given none of
//! these, so the character stays where it is. Darner's (`gameinput/bindings.rs`).

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use super::{KeyState, PADS, PadState};

static AXES: [AtomicU32; 4] = [const { AtomicU32::new(0) }; 4];
static HELD: AtomicBool = AtomicBool::new(false);
/// W A S D, Space, Ctrl and Shift, either side.
const KEYS: [u8; 11] = [0x57, 0x41, 0x53, 0x44, 0x20, 0x11, 0xa2, 0xa3, 0x10, 0xa0, 0xa1];

/// Keeps the steering from the title (`true`) or gives it back.
pub fn hold_flight(on: bool) {
    HELD.store(on, Ordering::Relaxed);
}

/// The first pad's left stick and triggers: `[x, y, right, left]`.
pub fn flight_axes() -> [f32; 4] {
    AXES.each_ref().map(|a| f32::from_bits(a.load(Ordering::Relaxed)))
}

/// One poll: the axes noted, and the steering taken out of what the title gets while held.
pub(super) fn apply(pads: &mut [Option<PadState>; PADS], keys: &mut Vec<KeyState>) {
    let axes = pads.iter().flatten().next().map_or([0.0; 4], |p| [p.left_x, p.left_y, p.right_trigger, p.left_trigger]);
    for (a, v) in AXES.iter().zip(axes) {
        a.store(v.to_bits(), Ordering::Relaxed);
    }
    if !HELD.load(Ordering::Relaxed) {
        return;
    }
    for p in pads.iter_mut().flatten() {
        (p.left_x, p.left_y, p.left_trigger, p.right_trigger) = (0.0, 0.0, 0.0, 0.0);
    }
    keys.retain(|k| !KEYS.contains(&k.virtual_key));
}

#[cfg(test)]
#[test]
fn the_steering_is_kept_from_the_title_only_while_it_flies() {
    let key = |vk| KeyState { scan_code: 0, code_point: 0, virtual_key: vk, dead_key: false };
    let mut pads: [Option<PadState>; PADS] = [None; PADS];
    pads[0] = Some(PadState { left_x: 0.5, left_y: -1.0, right_trigger: 0.25, ..Default::default() });
    let mut keys = vec![key(0x57), key(0x45)];
    apply(&mut pads, &mut keys);
    assert_eq!((keys.len(), pads[0].unwrap().left_x, flight_axes()), (2, 0.5, [0.5, -1.0, 0.25, 0.0]));
    hold_flight(true);
    apply(&mut pads, &mut keys);
    hold_flight(false);
    assert_eq!((keys.len(), keys[0].virtual_key, pads[0].unwrap().left_y), (1, 0x45, 0.0));
}
