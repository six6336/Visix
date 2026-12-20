//! Reflection clarity (`reflection_clarity`, `LARP_RT_CLARITY`): the title's stochastic-reflection
//! denoiser set by the values of sov87's larp-rt-ultra 2.0 presets, as cuddlyblanket/larp-frontier
//! and dilih use them (GPL-3.0-or-later), written the way Gimzzy's `rt_raw` does: by a thread, again
//! every few milliseconds, since the title writes some of them back (its timecycle, a reflection
//! reset). Only the reflections: shadows, history and global illumination stay the title's own, and
//! the trace distance stays the build's (no extra rays).
//!
//! - `off`: the title's own values (written back once when leaving another mode).
//! - `crisp`: for plain DLSS, a shorter reflection history and two spatial passes instead of the
//!   title's, so reflections stay sharper in motion and less smeared.
//! - `raw`: for DLSS Ray Reconstruction, the denoiser and its spatial passes off, one sample
//!   straight to Ray Reconstruction (which cleans it); without Ray Reconstruction it acts as crisp.
//! - `auto`: raw while Ray Reconstruction is asked, else crisp.
//!
//! Every address is this build's (game build 1.0.2.1): the static numbers are compared before
//! anything is written, and another build is left alone.

use std::sync::atomic::{AtomicBool, AtomicU8, Ordering::Relaxed};

/// Numbers this build ships, compared before anything is written: SR min alpha pair, min blend
/// alpha, temporal ramp, the first trace distance.
const STOCK: [(usize, f32); 5] =
    [(0x6B4_DF00, 0.025), (0x6B4_DF04, 0.05), (0x6B4_DF40, 0.05), (0x6B4_DF48, 8.0), (0x6B4_E010, 75.0)];

const MIN_ALPHA2: usize = 0x6B4_DF00;
const TEMP_CAP: [usize; 2] = [0x6B4_DF18, 0x6B4_DF1C];
/// The denoiser's switch (a byte).
const ENABLE: usize = 0x6B4_DF28;
const MIN_BLEND_ALPHA: usize = 0x6B4_DF40;
const TEMPORAL_RAMP: usize = 0x6B4_DF48;
const SPATIAL_STEPS: usize = 0x6B4_E030;
/// The highest byte used.
const END: usize = 0x6B4_E034;

/// What one mode writes.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Refl {
    min_alpha2: [f32; 2],
    denoiser: u8,
    temp_cap: u32,
    min_blend_alpha: f32,
    temporal_ramp: f32,
    spatial_steps: u32,
}

/// sov87 2.0 `crisp` (the trace distance left as the build's).
const CRISP: Refl =
    Refl { min_alpha2: [0.05, 0.10], denoiser: 1, temp_cap: 2, min_blend_alpha: 0.15, temporal_ramp: 3.0, spatial_steps: 2 };
/// sov87 2.0 `raw` (`rr_passthrough`).
const RAW: Refl =
    Refl { min_alpha2: [0.10, 0.20], denoiser: 0, temp_cap: 1, min_blend_alpha: 0.30, temporal_ramp: 1.5, spatial_steps: 0 };

/// 0 off, 1 crisp, 2 raw, 3 auto.
static MODE: AtomicU8 = AtomicU8::new(0);
static INSTALLED: AtomicBool = AtomicBool::new(false);
static REFUSED: AtomicBool = AtomicBool::new(false);

/// The menu's choice (0 off, 1 crisp, 2 raw, 3 auto); takes effect within a few milliseconds.
pub fn set(mode: u8) {
    MODE.store(mode.min(3), Relaxed);
}

/// The menu's line for it.
pub fn status() -> String {
    if REFUSED.load(Relaxed) {
        return "Not active: this game build's numbers differ (game build 1.0.2.1 only).".to_owned();
    }
    if !INSTALLED.load(Relaxed) {
        return String::new();
    }
    match effective(MODE.load(Relaxed), larp_gpu::rr::asked()) {
        None => String::new(),
        Some(r) if r == RAW => "Raw: the reflection denoiser off, Ray Reconstruction cleans them.".to_owned(),
        Some(_) => "Crisp: shorter reflection history, two spatial passes.".to_owned(),
    }
}

/// The values `mode` writes, with ray reconstruction asked or not; `None`: the title's own.
fn effective(mode: u8, rr: bool) -> Option<Refl> {
    match mode {
        1 => Some(CRISP),
        2 | 3 if rr => Some(RAW),
        2 | 3 => Some(CRISP),
        _ => None,
    }
}

fn this_build(base: usize, size: usize) -> bool {
    size >= END
        // SAFETY: inside the mapped image (checked against its size).
        && STOCK.iter().all(|&(at, v)| unsafe { ((base + at) as *const f32).read_unaligned() }.to_bits() == v.to_bits())
}

/// # Safety
/// `base + at` is a writable aligned `u32` of the mapped image.
unsafe fn put32(base: usize, at: usize, bits: u32) {
    let p = (base + at) as *mut u32;
    // SAFETY: by the caller; one aligned value, read and written by the title's threads too.
    unsafe {
        if p.read_volatile() != bits {
            p.write_volatile(bits);
        }
    }
}

/// Writes what differs from `r`.
///
/// # Safety
/// `base` is the mapped title image of this build ([`this_build`]), its `.data` writable.
unsafe fn write(base: usize, r: &Refl) {
    // SAFETY: by the caller.
    unsafe {
        let enable = (base + ENABLE) as *mut u8;
        if enable.read_volatile() != r.denoiser {
            enable.write_volatile(r.denoiser);
        }
        put32(base, MIN_ALPHA2, r.min_alpha2[0].to_bits());
        put32(base, MIN_ALPHA2 + 4, r.min_alpha2[1].to_bits());
        for at in TEMP_CAP {
            put32(base, at, r.temp_cap);
        }
        put32(base, MIN_BLEND_ALPHA, r.min_blend_alpha.to_bits());
        put32(base, TEMPORAL_RAMP, r.temporal_ramp.to_bits());
        put32(base, SPATIAL_STEPS, r.spatial_steps);
    }
}

/// The title's own values as they stand (read before the first write, written back for `off`).
///
/// # Safety
/// As [`write`].
unsafe fn read(base: usize) -> Refl {
    // SAFETY: by the caller.
    unsafe {
        let f = |at: usize| f32::from_bits(((base + at) as *const u32).read_volatile());
        let u = |at: usize| ((base + at) as *const u32).read_volatile();
        Refl {
            min_alpha2: [f(MIN_ALPHA2), f(MIN_ALPHA2 + 4)],
            denoiser: ((base + ENABLE) as *const u8).read_volatile(),
            temp_cap: u(TEMP_CAP[0]),
            min_blend_alpha: f(MIN_BLEND_ALPHA),
            temporal_ramp: f(TEMPORAL_RAMP),
            spatial_steps: u(SPATIAL_STEPS),
        }
    }
}

/// Call before the title runs, with its image mapped at `base` (`size` bytes). The thread starts
/// in any case where the build matches, so the menu can turn it on later without a restart.
pub fn install(base: usize, size: usize) {
    if !this_build(base, size) {
        REFUSED.store(true, Relaxed);
        tracing::info!("reflection clarity: not this build's numbers; the title's own reflections");
        return;
    }
    let spawned = std::thread::Builder::new().name("larp-rt-clarity".into()).spawn(move || {
        let mut stock: Option<Refl> = None;
        let mut last: Option<Refl> = None;
        loop {
            match effective(MODE.load(Relaxed), larp_gpu::rr::asked()) {
                Some(r) => {
                    // SAFETY: the image stays mapped for the process's life; checked above.
                    unsafe {
                        if stock.is_none() {
                            stock = Some(read(base));
                        }
                        write(base, &r);
                    }
                    if last != Some(r) {
                        tracing::info!(raw = (r == RAW), "reflection clarity: {}", if r == RAW { "raw" } else { "crisp" });
                    }
                    last = Some(r);
                    std::thread::sleep(std::time::Duration::from_millis(4));
                }
                None => {
                    if last.take().is_some()
                        && let Some(s) = stock
                    {
                        // SAFETY: as above.
                        unsafe { write(base, &s) };
                        tracing::info!("reflection clarity: off, the title's own values back");
                    }
                    std::thread::sleep(std::time::Duration::from_millis(100));
                }
            }
        }
    });
    match spawned {
        Ok(_) => INSTALLED.store(true, Relaxed),
        Err(e) => tracing::warn!("reflection clarity: no thread: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn another_build_is_left_alone() {
        let image = vec![0xccu8; END];
        assert!(!this_build(image.as_ptr() as usize, image.len()));
        assert!(!this_build(image.as_ptr() as usize, 0x1000));
    }

    #[test]
    fn modes_follow_ray_reconstruction() {
        assert_eq!(effective(0, true), None);
        assert_eq!(effective(1, true), Some(CRISP));
        assert_eq!(effective(2, false), Some(CRISP));
        assert_eq!(effective(2, true), Some(RAW));
        assert_eq!(effective(3, false), Some(CRISP));
        assert_eq!(effective(3, true), Some(RAW));
    }

    #[test]
    fn this_builds_numbers_are_written_and_read_back() {
        let mut image = vec![0u8; END + 32];
        // Aligned like the image: offsets are multiples of 4 from a 4-aligned base.
        let pad = image.as_ptr().align_offset(16);
        let base = image.as_mut_ptr() as usize + pad;
        for (at, v) in STOCK {
            // SAFETY: inside the buffer.
            unsafe { ((base + at) as *mut f32).write_unaligned(v) };
        }
        assert!(this_build(base, END));
        // SAFETY: a buffer every offset is inside, aligned as the image.
        unsafe {
            write(base, &RAW);
            assert_eq!(read(base), RAW);
            write(base, &CRISP);
            assert_eq!(read(base), CRISP);
        }
    }
}
