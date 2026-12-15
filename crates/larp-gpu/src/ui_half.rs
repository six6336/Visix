//! Half-size host copies of the title's 4K interface targets, on a card
//! short of memory whose output is no larger than 1080p.
//!
//! Whatever the output, the title draws its interface (start screen,
//! menus, HUD) into two 3840x2160 RGBA8 targets (render target and
//! unordered access) and hands one to the display with each present
//! (`crate::planes`), which stretches it over the window. On a 1080p
//! output every second row and column of it is thrown away there: the
//! host copies hold 33 MB each for what shows as 8.
//!
//! Here, where the card shares the alias pool to save memory
//! (`crate::cardmem::share_pool`, a budget under 10 GB) and the output
//! fits in 1920x1080 (`crate::output_mode::fits`), those two copies are
//! made at 1920x1080 ([`wanted`]), and every draw into one of them has the
//! title's viewports and scissors, which are for 4K, halved for the draw ([`viewport`], [`scissor`]). The planes sample the interface by
//! normalised coordinates, so it reaches the window as before.
//!
//! Not halved: a run without `LARP_UI_HALF=1`, the experimental HUD layout
//! (`crate::hud_layout`), which looks for the 4K target itself, or a
//! native ultrawide output.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;

use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Direct3D12::{D3D12_VIEWPORT, ID3D12Resource};
use windows::core::GUID;

/// The title's interface target, and the size of its half copy.
pub(crate) const FULL: (u64, u32) = (3840, 2160);
pub(crate) const HALF: (u64, u32) = (1920, 1080);
/// RGBA8 UNORM, render target and unordered access.
const FORMAT: u32 = 28;
const TARGET_UNORDERED: u32 = 5;
/// R32G8X24 typeless, depth target only.
const DEPTH_FORMAT: u32 = 19;
const DEPTH: u32 = 2;

/// Whether any copy was halved: draws look no further while none is.
static ANY: AtomicBool = AtomicBool::new(false);
/// The private data that marks a halved copy; it goes with the texture.
const MARK: GUID = GUID::from_u128(0x5d2c_8a71_3e46_4b09_a1f7_c03b_96e4_2d58);

fn toggle(raw: Option<&str>) -> bool {
    matches!(raw.map(|v| v.trim().to_ascii_lowercase()).as_deref(), Some("1" | "true" | "on" | "yes"))
}

/// `LARP_UI_HALF=1`: opt in.
fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = toggle(std::env::var("LARP_UI_HALF").ok().as_deref());
        tracing::info!(on, "interface targets: half-size host copies {} (LARP_UI_HALF)", if on { "allowed" } else { "off" });
        on
    })
}

/// Whether a host copy of `width` x `height` in `format` with `flags`
/// and `mips` levels, of a title texture not at an address of its own
/// (`at` 0), is made half size, on a card that `shares` its alias pool
/// with an output that `fits` 1080p, `layout` the experimental HUD
/// layout or native ultrawide output.
#[allow(clippy::too_many_arguments)]
pub(crate) fn wanted(
    width: u64,
    height: u32,
    format: u32,
    flags: u32,
    mips: u16,
    at: usize,
    shares: bool,
    fits: bool,
    layout: bool,
) -> bool {
    at == 0
        && (width, height) == FULL
        && format == FORMAT
        && flags & 7 == TARGET_UNORDERED
        && mips == 1
        && shares
        && fits
        && !layout
}

/// As [`wanted`], asking the runtime toggle, the card, the output and the HUD layout.
pub(crate) fn wanted_now(
    width: u64,
    height: u32,
    format: u32,
    flags: u32,
    mips: u16,
    at: usize,
) -> bool {
    // The cheap tests first: most textures leave at the size.
    (width, height) == FULL
        && enabled()
        && wanted(
            width,
            height,
            format,
            flags,
            mips,
            at,
            crate::cardmem::share_pool(),
            crate::output_mode::fits(HALF.0 as u32, HALF.1),
            crate::hud_layout::virtual_hud() || larp_core::NATIVE_OUTPUT.get().is_some(),
        )
}

/// Whether a host copy of `width` x `height` in `format` with `flags`
/// and `mips` levels is a 4K depth and stencil target (32-bit depth,
/// 8-bit stencil; depth only) made half size with the interface targets,
/// under the same conditions ([`wanted`]). The caller asks only for one
/// outside the alias pool: the interface draws with the pool's, and the
/// other one was never bound in the runs measured (cutscenes, menus).
#[allow(clippy::too_many_arguments)]
pub(crate) fn depth_wanted(
    width: u64,
    height: u32,
    format: u32,
    flags: u32,
    mips: u16,
    shares: bool,
    fits: bool,
    layout: bool,
) -> bool {
    (width, height) == FULL
        && format == DEPTH_FORMAT
        && flags & 7 == DEPTH
        && mips == 1
        && shares
        && fits
        && !layout
}

/// As [`depth_wanted`], asking the runtime toggle, the card, the output and the HUD layout.
pub(crate) fn depth_wanted_now(
    width: u64,
    height: u32,
    format: u32,
    flags: u32,
    mips: u16,
) -> bool {
    (width, height) == FULL
        && enabled()
        && depth_wanted(
            width,
            height,
            format,
            flags,
            mips,
            crate::cardmem::share_pool(),
            crate::output_mode::fits(HALF.0 as u32, HALF.1),
            crate::hud_layout::virtual_hud() || larp_core::NATIVE_OUTPUT.get().is_some(),
        )
}

/// `texture` was made half size.
pub(crate) fn halved(texture: &ID3D12Resource) {
    let mark = 1u8;
    if let Err(e) = unsafe { texture.SetPrivateData(&MARK, 1, Some((&raw const mark).cast())) } {
        tracing::warn!(error = %e, "interface targets: a half-size host copy takes no mark; its draws are not rescaled");
        return;
    }
    ANY.store(true, Ordering::Release);
    static SAID: std::sync::Once = std::sync::Once::new();
    SAID.call_once(|| {
        tracing::info!(
            "interface targets: host copies made 1920x1080 for a card sharing its alias pool and a 1080p output (4K on the \
             console; set by LARP_UI_HALF=1)"
        )
    });
}

/// Whether `texture`, a bound render target, is a halved copy.
pub(crate) fn is_halved(texture: &ID3D12Resource) -> bool {
    if !ANY.load(Ordering::Acquire) {
        return false;
    }
    let (mut mark, mut size) = (0u8, 1u32);
    let asked = unsafe { texture.GetPrivateData(&MARK, &mut size, Some((&raw mut mark).cast())) };
    asked.is_ok() && size == 1 && mark == 1
}

/// A viewport of the 4K target on the half copy.
pub(crate) fn viewport(v: &D3D12_VIEWPORT) -> D3D12_VIEWPORT {
    D3D12_VIEWPORT {
        TopLeftX: v.TopLeftX * 0.5,
        TopLeftY: v.TopLeftY * 0.5,
        Width: v.Width * 0.5,
        Height: v.Height * 0.5,
        ..*v
    }
}

fn halve(lo: i32, hi: i32) -> (i32, i32) {
    let low = lo.div_euclid(2);
    if hi <= lo {
        return (low, low);
    }
    (low, (i64::from(hi) + 1).div_euclid(2) as i32)
}

/// A scissor of the 4K target on the half copy: every pixel it touched
/// is still touched (rounded out); an empty one stays empty.
pub(crate) fn scissor(r: &RECT) -> RECT {
    let (left, right) = halve(r.left, r.right);
    let (top, bottom) = halve(r.top, r.bottom);
    RECT { left, top, right, bottom }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ui(at: usize, shares: bool, fits: bool, layout: bool) -> bool {
        wanted(3840, 2160, 28, 5, 1, at, shares, fits, layout)
    }

    #[test]
    fn only_the_interface_targets_on_a_small_card_with_a_1080p_output_are_halved() {
        assert!(ui(0, true, true, false));
        // A big card, a larger output, the HUD layout: kept at 4K.
        assert!(!ui(0, false, true, false));
        assert!(!ui(0, true, false, false));
        assert!(!ui(0, true, true, true));
        // An object at an address (the alias pool's, a video plane's).
        assert!(!ui(0x1518000000, true, true, false));
        // Other 4K textures: depth, sRGB targets, no unordered access, mips.
        assert!(!wanted(3840, 2160, 19, 2, 1, 0, true, true, false));
        assert!(!wanted(3840, 2160, 29, 1, 1, 0, true, true, false));
        assert!(!wanted(3840, 2160, 28, 1, 1, 0, true, true, false));
        assert!(!wanted(3840, 2160, 28, 5, 2, 0, true, true, false));
        assert!(!wanted(1920, 1080, 28, 5, 1, 0, true, true, false));
    }

    #[test]
    fn the_interface_depth_target_is_halved_with_the_targets() {
        assert!(depth_wanted(3840, 2160, 19, 2, 1, true, true, false));
        assert!(!depth_wanted(3840, 2160, 19, 2, 1, false, true, false));
        assert!(!depth_wanted(3840, 2160, 19, 2, 1, true, false, false));
        assert!(!depth_wanted(3840, 2160, 19, 2, 1, true, true, true));
        // Unordered access, another format, another size.
        assert!(!depth_wanted(3840, 2160, 19, 6, 1, true, true, false));
        assert!(!depth_wanted(3840, 2160, 53, 2, 1, true, true, false));
        assert!(!depth_wanted(1920, 1080, 19, 2, 1, true, true, false));
    }

    #[test]
    fn the_4k_viewport_and_scissors_land_on_the_half_copy() {
        let full = D3D12_VIEWPORT {
            TopLeftX: 0.0,
            TopLeftY: 0.0,
            Width: 3840.0,
            Height: 2160.0,
            MinDepth: 0.0,
            MaxDepth: 1.0,
        };
        let half = viewport(&full);
        assert_eq!(
            (half.TopLeftX, half.TopLeftY, half.Width, half.Height, half.MaxDepth),
            (0.0, 0.0, 1920.0, 1080.0, 1.0)
        );
        // A HUD element's scissor, rounded out.
        let r = scissor(&RECT {
            left: 101,
            top: 7,
            right: 3001,
            bottom: 2160,
        });
        assert_eq!((r.left, r.top, r.right, r.bottom), (50, 3, 1501, 1080));
    }
}
