//! Finer shadow maps for lamps (`LARP_LAMP_SHADOWS`).
//!
//! The title gives every lamp that casts a shadow a map of one of four sizes, by the level of "Local shadow quality"
//! and by a rank: how large the lamp's light is in the picture. A lamp of low rank gets a map of few texels, and its
//! shadow's edge shows them as blocks. The rank follows the drawn picture, so a low DLSS mode coarsens the shadows
//! too. Four parts, each on its own:
//!
//! * `size`: Medium and High take maps of twice the title's size. Low and Ultra keep theirs.
//! * `keep`: a lamp of the first tier is not put into the second.
//! * `near`: the sphere around the camera in which lamps get the fine maps is larger ([`NEAR`]).
//! * `rank`: every lamp ranks as if its light were larger in the picture ([`RANK`]).
//!
//! `LARP_LAMP_SHADOWS` names the parts (`size,keep`), or `all`, or `0` for the title's own. The places are of one
//! build of the title (`larp_game::hooks::LampShadows`) and are compared with it before anything is written: all of
//! the parts asked for go in, or none. Without the variable the `lamp_shadows` option decides: all, or the title's own.
//!
//! From Beer 0.15.5 (Beer-XOF, GPL-3.0-or-later), after a community change to the title's lamp shadows.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use larp_game::hooks::LampShadows;

/// How much larger the sphere of `near` is.
const NEAR: f32 = 2.5;
/// How much higher a lamp ranks with `rank`.
const RANK: f32 = 2.5;
/// The title's own value beside the sphere, and what it is told from.
const RATIO: f32 = 2.25;

/// The parts that are asked for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Parts {
    size: bool,
    keep: bool,
    near: bool,
    rank: bool,
}

impl Parts {
    const ALL: Self = Self { size: true, keep: true, near: true, rank: true };
    /// Without the variable.
    const USUAL: Self = Self::ALL;

    /// What `LARP_LAMP_SHADOWS` asks for, and the words in it that name nothing.
    fn parse(value: Option<&str>) -> (Self, Vec<String>) {
        let Some(value) = value.map(str::trim).filter(|v| !v.is_empty()) else { return (Self::USUAL, Vec::new()) };
        let (mut parts, mut unknown) = (Self::default(), Vec::new());
        for word in value.split(',').map(|w| w.trim().to_ascii_lowercase()).filter(|w| !w.is_empty()) {
            match word.as_str() {
                "0" | "off" | "false" | "no" => {}
                "1" | "on" | "true" | "yes" | "all" => parts = Self::ALL,
                "size" => parts.size = true,
                "keep" => parts.keep = true,
                "near" => parts.near = true,
                "rank" => parts.rank = true,
                _ => unknown.push(word),
            }
        }
        (parts, unknown)
    }
}

static NEAR_SPHERE: AtomicUsize = AtomicUsize::new(0);
static TIER_OF: AtomicUsize = AtomicUsize::new(0);
/// The title's ratio beside the sphere, 0 once it is set.
static RATIO_AT: AtomicUsize = AtomicUsize::new(0);
static RATIO_ODD: AtomicBool = AtomicBool::new(false);

/// A value the title worked out, `by` times as large. What is no positive number stays.
fn larger(value: f32, by: f32) -> f32 {
    if value.is_finite() && value > 0.0 { value * by } else { value }
}

/// In place of the title's function that makes the sphere: x, y, z and the radius.
extern "system" fn near_sphere(sphere: *mut f32, a: f32, b: f32) -> u8 {
    // SAFETY: the trampoline of the function this stands in for, with its signature; it is there before the first call.
    let orig: extern "system" fn(*mut f32, f32, f32) -> u8 = unsafe { std::mem::transmute(NEAR_SPHERE.load(Ordering::Acquire)) };
    let made = orig(sphere, a, b);
    if made != 0 && !sphere.is_null() {
        // The title sets the ratio when it starts, so it is written at the first call and not before.
        let at = RATIO_AT.swap(0, Ordering::AcqRel);
        if at != 0 {
            // SAFETY: an aligned float of the title's data that this function's callers read.
            unsafe {
                if (at as *const f32).read_volatile() == RATIO {
                    (at as *mut f32).write_volatile(RATIO * NEAR);
                } else {
                    RATIO_ODD.store(true, Ordering::Relaxed);
                }
            }
        }
        // SAFETY: the title just filled the four floats.
        unsafe { *sphere.add(3) = larger(*sphere.add(3), NEAR) };
    }
    made
}

/// In place of the title's function that picks a lamp's tier by its rank.
extern "system" fn tier_of(reserved: u32, rank: f32, flags: u32, force: u8) -> u8 {
    // SAFETY: as in `near_sphere`.
    let orig: extern "system" fn(u32, f32, u32, u8) -> u8 = unsafe { std::mem::transmute(TIER_OF.load(Ordering::Acquire)) };
    orig(reserved, larger(rank, RANK), flags, force)
}

/// Whether the title at `base` has every place as this build's table names it.
///
/// # Safety
/// The title's image is mapped at `base` and `l` is of its build.
unsafe fn fits(l: &LampShadows, base: usize) -> bool {
    [(l.sizes.rva, l.sizes.old), (l.keep.rva, l.keep.old), (l.near.rva, l.near.entry), (l.rank.rva, l.rank.entry)]
        .into_iter()
        // SAFETY: the caller's word.
        .all(|(rva, want)| unsafe { std::slice::from_raw_parts((base + rva) as *const u8, want.len()) } == want)
}

/// Puts the parts of `LARP_LAMP_SHADOWS` in place. Call before the title runs.
pub fn install(blake3_hex: &str, base: usize) {
    let (parts, unknown) = match std::env::var("LARP_LAMP_SHADOWS") {
        Ok(value) => Parts::parse(Some(&value)),
        Err(_) if larp_hle::settings::lamp_shadows() => Parts::parse(None),
        Err(_) => (Parts::default(), Vec::new()),
    };
    if !unknown.is_empty() {
        tracing::warn!("lamp shadows: LARP_LAMP_SHADOWS names no part with {unknown:?} (size, keep, near, rank, all, 0)");
    }
    if parts == Parts::default() {
        return;
    }
    let Some(l) = larp_game::hooks::hooks(blake3_hex).and_then(|h| h.lamp_shadows.as_ref()) else {
        tracing::warn!("lamp shadows: no places for this version of the game: its own stay");
        return;
    };
    // SAFETY: the table is for this exact image (its hash), mapped at `base`, and no title code runs yet.
    unsafe {
        if !fits(l, base) {
            tracing::warn!("lamp shadows: another program or mod has changed these places: the game's own stay");
            return;
        }
        let mut placed = Vec::new();
        let mut put = |name: &'static str, result: Result<(), larp_loader::DetourError>| match result {
            Ok(()) => placed.push(name),
            Err(e) => tracing::warn!("lamp shadows: {name} not placed: {e}"),
        };
        if parts.size {
            put("size", larp_loader::patch(base + l.sizes.rva, l.sizes.old, l.sizes.new));
        }
        if parts.keep {
            put("keep", larp_loader::patch(base + l.keep.rva, l.keep.old, l.keep.new));
        }
        if parts.near {
            RATIO_AT.store(base + l.near_ratio, Ordering::Release);
            let hook = near_sphere as *const () as usize;
            put("near", larp_loader::detour(base + l.near.rva, l.near.entry, l.near.rip_relative, hook, &NEAR_SPHERE));
        }
        if parts.rank {
            let hook = tier_of as *const () as usize;
            put("rank", larp_loader::detour(base + l.rank.rva, l.rank.entry, l.rank.rip_relative, hook, &TIER_OF));
        }
        tracing::info!("lamp shadows: {}", placed.join(", "));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_variable_names_the_parts() {
        let parse = |text: &str| Parts::parse(Some(text));
        assert_eq!(Parts::parse(None), (Parts::USUAL, vec![]));
        assert_eq!(parse(" "), (Parts::USUAL, vec![]));
        assert_eq!(parse("0"), (Parts::default(), vec![]));
        assert_eq!(parse("all"), (Parts::ALL, vec![]));
        assert_eq!(parse(" Size, rank "), (Parts { size: true, rank: true, ..Parts::default() }, vec![]));
        assert_eq!(parse("keep,near,big"), (Parts { keep: true, near: true, ..Parts::default() }, vec!["big".to_owned()]));
    }

    #[test]
    fn only_a_positive_number_grows() {
        assert_eq!(larger(2.0, 2.5), 5.0);
        for odd in [0.0, -1.0, f32::INFINITY] {
            assert_eq!(larger(odd, 2.5), odd);
        }
        assert!(larger(f32::NAN, 2.5).is_nan());
    }
}
