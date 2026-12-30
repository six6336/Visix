//! Fine hair strands and distance-dependent hair blur under DLSS.
//!
//! Ported from CoinTosser's Hustler / MishuMocha's LarpSandwich_Native (`render/hair.rs`,
//! GPL-3.0-or-later). The engine clamps hair strands to at least 2 drawn pixels and runs a 5x5
//! post-upscale blur to hide its own upscaler's stipple. Under DLSS (including Ray
//! Reconstruction), allowing 1-pixel strands (`0.5`) and skipping the near-camera blur keeps
//! close-up hair crisp while smoothly re-enabling a 0.5-pixel blur on distant hair cards.
//!
//! Set `DARNER_HAIR=game` (or `0`/`off`, or `LARP_HAIR=...`) to restore the game's stock hair.
use std::sync::OnceLock;

fn as_the_game(value: Option<&str>) -> bool {
    value.is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "game" | "0" | "off"))
}

/// Whether fine 1-pixel hair strands and near-blur removal are active.
pub(super) fn fine() -> bool {
    static GAME: OnceLock<bool> = OnceLock::new();
    let disabled = *GAME.get_or_init(|| {
        as_the_game(std::env::var("DARNER_HAIR").or_else(|_| std::env::var("LARP_HAIR")).ok().as_deref())
    });
    !disabled && super::upscaler::is_dlss()
}

/// Hair strand width multiplier handed to `VS_HairStrandGeometry` and
/// `PS_SingleDrawBlurLowMaskUpscale2x` via [`super::plan::Source::Strands`].
#[inline]
pub(super) fn strands() -> f32 {
    if fine() { 0.5 } else { 1.0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn env_override_restores_stock_hair() {
        assert!(["game", " Game ", "0", "off", "OFF"].into_iter().all(|v| as_the_game(Some(v))));
        assert!(![None, Some(""), Some("1"), Some("fine")].into_iter().any(as_the_game));
    }
}
