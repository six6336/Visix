//! Texture filtering (`texture_filtering`, the settings file and F10): the
//! anisotropic level of the texture samplers the title makes while it runs
//! (`CreateSampler` and the console's sampler words). `game` (the default)
//! leaves every sampler as the title made it.
//!
//! At 2x to 16x every sampler that filters a mipmapped surface texture is
//! made anisotropic at that level (or the title's own, when higher): linear
//! minification with a linear mip filter, a real LOD range, and at least one
//! repeating address mode (wrap or mirror), which is how the title samples
//! roads, walls and other surfaces. Left as made: comparison (shadow)
//! samplers, minimum and maximum reduction samplers, point samplers, a point
//! mip filter, a flat LOD range, and samplers that clamp on both axes (the
//! screen-space passes, where more filtering only costs).
//!
//! The 27 static samplers of the title's root signatures are not changed: the
//! driver numbers them in a table that saved pipelines are bound to
//! (`pipeline::samplers`), and they serve screen-space passes.
//!
//! Samplers are made as the title loads, so a change takes effect at the
//! next start (the menu says so).
//!
//! From Beer 0.13.2 (`crates/beer-gpu/src/aniso.rs`, GPL-3.0-or-later).

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};

use windows::Win32::Graphics::Direct3D12::*;

/// The level asked for: 0 the title's own, else 2 to 16.
static LEVEL: AtomicU32 = AtomicU32::new(0);
/// The first sampler changed has been logged.
static SAID: AtomicBool = AtomicBool::new(false);
/// Samplers changed, for the menu's line.
static CHANGED: AtomicU32 = AtomicU32::new(0);

/// The level for a menu value: `None` or 0 the title's own, else clamped to 2..=16.
fn level_of(value: Option<u32>) -> u32 {
    match value {
        None | Some(0 | 1) => 0,
        Some(v) => v.clamp(2, 16),
    }
}

/// Sets the level (`texture_filtering`): `None` or 0 the title's own.
pub fn ask(value: Option<u32>) {
    let level = level_of(value);
    if LEVEL.swap(level, Relaxed) != level {
        tracing::info!(level, "texture filtering: anisotropic level asked (0: the game's own); samplers made from now take it");
    }
}

/// A line for the menu.
pub fn status() -> String {
    match (LEVEL.load(Relaxed), CHANGED.load(Relaxed)) {
        (0, _) => String::new(),
        (level, 0) => format!("{level}x: taken by the textures loaded after the next start."),
        (level, n) => format!("{level}x on {n} of the game's texture samplers."),
    }
}

const WRAP: i32 = 1;
const MIRROR: i32 = 2;
const MIRROR_ONCE: i32 = 5;
/// `D3D12_FILTER_ANISOTROPIC` (its reduction bits added as found).
const ANISOTROPIC: i32 = 0x55;

/// `desc` at the level asked for, when it is a surface texture sampler; as
/// it came otherwise (and always while the level is the title's own).
pub(crate) fn filter(desc: D3D12_SAMPLER_DESC) -> D3D12_SAMPLER_DESC {
    let level = LEVEL.load(Relaxed);
    if level == 0 {
        return desc;
    }
    let out = upgraded(desc, level);
    if out.Filter != desc.Filter || out.MaxAnisotropy != desc.MaxAnisotropy {
        CHANGED.fetch_add(1, Relaxed);
        if !SAID.swap(true, Relaxed) {
            tracing::info!(
                level,
                from = format_args!("{:#x}", desc.Filter.0),
                from_level = desc.MaxAnisotropy,
                "texture filtering: the game's texture samplers made anisotropic"
            );
        }
    }
    out
}

fn upgraded(mut desc: D3D12_SAMPLER_DESC, level: u32) -> D3D12_SAMPLER_DESC {
    let f = desc.Filter.0;
    let reduction = (f >> 7) & 3;
    let base = f & 0x7f;
    let aniso = base & 0x40 != 0;
    let linear_min = base & 0x10 != 0;
    let linear_mip = base & 0x01 != 0;
    let repeats = |m: D3D12_TEXTURE_ADDRESS_MODE| matches!(m.0, WRAP | MIRROR | MIRROR_ONCE);
    // A comparison sampler has reduction 1; its function alone says nothing.
    let surface = reduction == 0
        && (aniso || (linear_min && linear_mip))
        && desc.MinLOD < desc.MaxLOD
        && (repeats(desc.AddressU) || repeats(desc.AddressV));
    if !surface {
        return desc;
    }
    desc.Filter = D3D12_FILTER(ANISOTROPIC);
    desc.MaxAnisotropy = if aniso { desc.MaxAnisotropy.max(level) } else { level }.clamp(1, 16);
    desc
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sampler(filter: i32, address: [i32; 2], compare: i32, lods: (f32, f32), aniso: u32) -> D3D12_SAMPLER_DESC {
        D3D12_SAMPLER_DESC {
            Filter: D3D12_FILTER(filter),
            AddressU: D3D12_TEXTURE_ADDRESS_MODE(address[0]),
            AddressV: D3D12_TEXTURE_ADDRESS_MODE(address[1]),
            AddressW: D3D12_TEXTURE_ADDRESS_MODE(1),
            MipLODBias: 0.0,
            MaxAnisotropy: aniso,
            ComparisonFunc: D3D12_COMPARISON_FUNC(compare),
            BorderColor: [0.0; 4],
            MinLOD: lods.0,
            MaxLOD: lods.1,
        }
    }

    #[test]
    fn surface_samplers_become_anisotropic_and_the_rest_stay() {
        let full = (0.0, 16.0);
        // Trilinear wrap: a surface texture.
        let t = upgraded(sampler(0x15, [1, 1], 1, full, 1), 16);
        assert_eq!((t.Filter.0, t.MaxAnisotropy), (0x55, 16));
        // Already anisotropic at 4: raised; at 16 asked 8: kept at 16.
        assert_eq!(upgraded(sampler(0x55, [1, 3], 1, full, 4), 8).MaxAnisotropy, 8);
        assert_eq!(upgraded(sampler(0x55, [2, 2], 1, full, 16), 8).MaxAnisotropy, 16);
        // Clamped on both axes (screen space): kept.
        assert_eq!(upgraded(sampler(0x15, [3, 3], 1, full, 1), 16).Filter.0, 0x15);
        // Comparison (shadows), max reduction, point mip, point, flat LOD: kept.
        // A plain sampler with a comparison function set (ignored) is still a surface's.
        assert_eq!(upgraded(sampler(0x15, [1, 1], 4, full, 1), 16).Filter.0, 0x55);
        assert_eq!(upgraded(sampler(0x95, [1, 1], 2, full, 1), 16).Filter.0, 0x95);
        assert_eq!(upgraded(sampler(0x195, [1, 1], 1, full, 1), 16).Filter.0, 0x195);
        assert_eq!(upgraded(sampler(0x14, [1, 1], 1, full, 1), 16).Filter.0, 0x14);
        assert_eq!(upgraded(sampler(0x00, [1, 1], 1, full, 1), 16).Filter.0, 0x00);
        assert_eq!(upgraded(sampler(0x15, [1, 1], 1, (0.0, 0.0), 1), 16).Filter.0, 0x15);
    }

    #[test]
    fn menu_values_map_to_levels() {
        assert_eq!(level_of(None), 0);
        assert_eq!(level_of(Some(0)), 0);
        assert_eq!(level_of(Some(1)), 0);
        assert_eq!(level_of(Some(8)), 8);
        assert_eq!(level_of(Some(64)), 16);
    }
}
