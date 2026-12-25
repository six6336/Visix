//! How many of the irradiance cache's light probes the title traces again a frame.
//!
//! Most of what a ray hits is lit from the irradiance cache: light probes in a grid around the camera,
//! 32 cells along each axis at five sizes, with 32,768 probes for all of them. A cell keeps its probe
//! for 64 frames after a ray last marked it, and the probes' own rays do much of that marking. A probe
//! is due to be traced again after 64 frames, up to four times as often near the camera. So the cells
//! keep their probes as long as each probe is traced when it is due.
//!
//! `CS_IrradianceCache_Schedule` takes the 256 most overdue ones a frame, which does for less than half of the
//! pool. The test spots have 16,000 to 28,000 in use and 280 to 500 of them due a frame. At 256 a round
//! took 120 frames, and cells went without a probe for some of them, until a ray marked them again. What
//! such a probe lit took its light from another one meanwhile: a wall seen in a reflection went dark for
//! a moment every 3.5 seconds.
//!
//! With [`LEAST`] a frame the whole pool is traced in time. Only probes that are due are taken, and one
//! costs little: 512 a frame took the card 0.02 ms longer than 256 on a GeForce RTX 5070 Ti. No limit
//! at all would take the probes made at once, after a cut, in one frame every 64.
//!
//! After ZakME's bc2a7e1 (GPL-3.0-or-later), whose measurements these are.

use larp_shader::RootType;
use larp_shader::emit::UserData;

/// `CS_IrradianceCache_Schedule`. It runs twice a frame: for the probes' rays, and for the light on what they hit.
const SCHEDULE: &str = "29cb081b31c4db70";

/// The least probes a frame. The pool in 64 frames is 512; with those near the camera due more often a
/// full one needs up to about 600.
const LEAST: u32 = 640;

pub(crate) fn is_program(hash: &str) -> bool {
    hash == SCHEDULE
}

/// Puts the budget in place of the title's own in the program's root `values`: the second dword of its
/// root constants, as `user_data` places it.
pub(crate) fn set(user_data: &[UserData], values: &mut [u32]) {
    let dword = user_data.iter().find(|u| u.root == RootType::Constants && u.dword == 1);
    if let Some(value) = dword.and_then(|u| values.get_mut(u.index as usize)) {
        *value = raised(*value, least());
    }
}

/// `LARP_PROBE_BUDGET=<n>`: another least than [`LEAST`], `0` the title's own.
fn least() -> u32 {
    static N: std::sync::LazyLock<u32> = std::sync::LazyLock::new(|| parse(std::env::var("LARP_PROBE_BUDGET").ok().as_deref()));
    *N
}

/// (No more than 2048: a slip of the hand must not have every probe traced each frame.)
fn parse(value: Option<&str>) -> u32 {
    value.and_then(|v| v.trim().parse::<u32>().ok()).map_or(LEAST, |n| n.min(2048))
}

/// Never less than the title's own, and none where it wants none.
fn raised(title: u32, least: u32) -> u32 {
    if title == 0 { 0 } else { title.max(least) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_budget_does_for_the_whole_pool_and_is_never_lowered() {
        const { assert!(LEAST >= 32_768 / 64) };
        assert_eq!(raised(256, LEAST), LEAST);
        assert_eq!(raised(2048, LEAST), 2048);
        assert_eq!(raised(256, 0), 256);
        assert_eq!(raised(0, LEAST), 0);
    }

    #[test]
    fn the_second_root_constant_is_the_budget() {
        let at = |index, dword, root| UserData { index, slot: 2, root, dword };
        let user_data = [at(0, 0, RootType::Table), at(6, 0, RootType::Constants), at(7, 1, RootType::Constants)];
        let mut values = [9, 0, 0, 0, 0, 0, 5, 256];
        set(&user_data, &mut values);
        assert_eq!(values, [9, 0, 0, 0, 0, 0, 5, least().max(256)]);
        assert_eq!((parse(None), parse(Some("0")), parse(Some(" 512 ")), parse(Some("99999"))), (LEAST, 0, 512, 2048));
    }
}
