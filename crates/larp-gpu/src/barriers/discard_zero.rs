//! Zeros for textures of the alias pool the title discards.
//!
//! The title discards textures straight into a layout its shaders read, or
//! read and write, and then reads texels it has not written: the console's
//! discard leaves a compressed target saying cleared, and the reads give zero.
//! The host's discard leaves the memory as it is, here other members' last
//! writes (coloured blocks in the focus view, fringes on water). So such a
//! texture of the pool's heap is given zeros, by a clear or a copy.
//!
//! That holds for a texture the title made a render target, or gave a clear
//! value ([`crate::resource::HostTexture::discard_clears`]). One that only its
//! shaders write has no such metadata: the console's discard leaves its bytes,
//! and the title goes on with them. Zeros there took away what it still needed:
//! on cards that share the pool's memory walls were missing and colours wrong
//! (Beer 0.15.0). Such a texture is left as it is.
//!
//! `LARP_DISCARD_ZERO=pooled` gives every texture of the pool zeros, as Visix
//! did before; `0` none.
//! (After larp-more-better, AMER and Beer 0.15.0, GPL-3.0.)

use super::*;

/// How an entry's texture is given zeros.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Zeros {
    Clear,
    Copy,
}

/// Which textures of the pool are given zeros (`LARP_DISCARD_ZERO`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Rule {
    /// None.
    Off,
    /// Those the console's discard empties.
    Cleared,
    /// All of them.
    Pooled,
}

fn rule_of(said: Option<&str>) -> Rule {
    match said.map(str::trim) {
        Some("0") => Rule::Off,
        Some(v) if v.eq_ignore_ascii_case("pooled") => Rule::Pooled,
        _ => Rule::Cleared,
    }
}

fn rule() -> Rule {
    static RULE: std::sync::OnceLock<Rule> = std::sync::OnceLock::new();
    *RULE.get_or_init(|| {
        let rule = rule_of(std::env::var("LARP_DISCARD_ZERO").ok().as_deref());
        tracing::info!(?rule, "alias pool: which textures the title discards are given zeros (LARP_DISCARD_ZERO)");
        rule
    })
}

/// Whether `rule` gives zeros to a texture; `clears`: the console's discard empties it.
fn gives(rule: Rule, clears: bool) -> bool {
    match rule {
        Rule::Off => false,
        Rule::Cleared => clears,
        Rule::Pooled => true,
    }
}

/// Says the first kinds of texture left as they are, once each: what to look at should a picture go wrong.
#[cold]
fn note_left(desc: &windows::Win32::Graphics::Direct3D12::D3D12_RESOURCE_DESC, layout: u32) {
    use std::sync::Mutex;
    static SEEN: Mutex<Vec<(u64, u32, u16, i32)>> = Mutex::new(Vec::new());
    let kind = (desc.Width, desc.Height, desc.DepthOrArraySize, desc.Format.0);
    let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    if seen.len() < 32 && !seen.contains(&kind) {
        seen.push(kind);
        tracing::info!(
            width = kind.0, height = kind.1, slices = kind.2, format = kind.3, layout,
            "alias pool: a texture only shaders write keeps its bytes at the title's discard"
        );
    }
}

/// What an entry of `layout` and `flags` on a texture of resource flags
/// `made`, `format` and `samples` needs; `direct`: in a graphics list.
fn needs(
    layout: [u32; 2],
    flags: u32,
    made: windows::Win32::Graphics::Direct3D12::D3D12_RESOURCE_FLAGS,
    format: u32,
    samples: u32,
    direct: bool,
) -> Option<Zeros> {
    use windows::Win32::Graphics::Direct3D12::{
        D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL, D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET,
        D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
    };
    if layout[0] != LAYOUT_UNDEFINED
        || layout[1] == LAYOUT_UNDEFINED
        || flags & BARRIER_FLAG_DISCARD == 0
        // (20: the graphics queue's unordered access layout.)
        || (written_layout(layout[1]) && !matches!(layout[1], LAYOUT_UNORDERED_ACCESS | 20))
        || samples > 1
        || made.contains(D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL)
    {
        return None;
    }
    if direct
        && made.contains(D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET)
        && clear_format(format).is_some()
        && !(made.contains(D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS) && crate::abab::way("clear") == Some(false))
    {
        Some(Zeros::Clear)
    } else {
        made.contains(D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS).then_some(Zeros::Copy)
    }
}

/// Whether a texture of unordered access only, which the title's shaders write, keeps what it holds when
/// the title takes it out of the undefined layout, with discard, into a layout that is only read
/// (`LARP_DISCARD_READ_KEEP`; on unless `0`). After Bandaid 0.0.4 (GPL-3.0).
///
/// The title lets go of a texture its compute passes have just written and takes it back for the pass that
/// reads it, with discard. A discard can only empty a texture with clear metadata (a render target or
/// depth); one of unordered access only keeps its memory. Zeros there took the written data away: the
/// picture smeared at some render sizes. A render target, and a take to be written, are zeroed as before.
fn read_keep() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        let on = std::env::var("LARP_DISCARD_READ_KEEP").map_or(true, |v| v.trim() != "0");
        tracing::info!(on, "barriers: a shader-written texture keeps its content when taken back to be read with discard (LARP_DISCARD_READ_KEEP)");
        on
    })
}

/// The rule of [`read_keep`] by the entry's layouts and flags and the texture's resource flags.
fn keeps(layout: [u32; 2], flags: u32, made: u32, written: bool) -> bool {
    use windows::Win32::Graphics::Direct3D12::{
        D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL, D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET,
        D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
    };
    let has = |f: windows::Win32::Graphics::Direct3D12::D3D12_RESOURCE_FLAGS| made & f.0 as u32 != 0;
    layout[0] == LAYOUT_UNDEFINED
        && flags & BARRIER_FLAG_DISCARD != 0
        && written
        && read_only_layout(layout[1])
        && has(D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS)
        && !has(D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET)
        && !has(D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL)
}

/// The layouts a shader or a copy only reads a texture in (the queues' own of them included).
fn read_only_layout(layout: u32) -> bool {
    matches!(layout, 1 | 6 | 7 | 19 | 21 | 22 | 25 | 27 | 28)
}

pub(super) fn kept_for_read(layout: [u32; 2], flags: u32, copy: &crate::resource::HostTexture) -> bool {
    layout[0] == LAYOUT_UNDEFINED && keeps(layout, flags, copy.made_flags(), copy.shader_written()) && read_keep()
}

/// Whether two subresource ranges of one texture may meet.
fn meet(a: [u32; 6], b: [u32; 6]) -> bool {
    if a[0] == ALL_SUBRESOURCES || b[0] == ALL_SUBRESOURCES {
        return true;
    }
    match (a[1] == 0, b[1] == 0) {
        (true, true) => a[0] == b[0],
        (false, false) => {
            a[0] < b[0] + b[1] && b[0] < a[0] + a[1] && a[2] < b[2] + b[3].max(1) && b[2] < a[2] + a[3].max(1)
        }
        _ => true,
    }
}

/// The entries of `textures` given zeros. One another entry of the call names
/// again is left as the title states it. `clears`: whether the console's
/// discard empties a texture ([`crate::resource::HostTexture::discard_clears`]).
pub(super) fn picked(
    list: &HostList,
    textures: &[Texture],
    clears: impl Fn(*mut core::ffi::c_void) -> bool,
) -> Vec<(usize, Zeros)> {
    if !textures.iter().any(|t| t.layout[0] == LAYOUT_UNDEFINED && t.flags & BARRIER_FLAG_DISCARD != 0) {
        return Vec::new();
    }
    let rule = rule();
    if rule == Rule::Off {
        return Vec::new();
    }
    // SAFETY: a plain query on a live list.
    let direct = unsafe { list.list.GetType() } == windows::Win32::Graphics::Direct3D12::D3D12_COMMAND_LIST_TYPE_DIRECT;
    textures
        .iter()
        .enumerate()
        .filter_map(|(i, t)| {
            if t.layout[0] != LAYOUT_UNDEFINED || t.flags & BARRIER_FLAG_DISCARD == 0 {
                return None;
            }
            // SAFETY: the texture is borrowed from the call's copies, live here.
            let texture = unsafe { ID3D12Resource::from_raw_borrowed(&t.resource) }?;
            // SAFETY: a plain query on a live resource.
            let desc = unsafe { texture.GetDesc() };
            let zeros = needs(t.layout, t.flags, desc.Flags, desc.Format.0 as u32, desc.SampleDesc.Count, direct)?;
            if !crate::poolheap::pooled(texture) {
                return None;
            }
            if !gives(rule, clears(t.resource)) {
                note_left(&desc, t.layout[1]);
                return None;
            }
            let again = textures.iter().enumerate().any(|(j, o)| j != i && o.resource == t.resource && meet(o.sub, t.sub));
            (!again).then_some((i, zeros))
        })
        .collect()
}

/// Records the call's barriers with the picked entries taken by way of the
/// layout their zeros are written in.
pub(super) fn record_with_zeros(list: &HostList, globals: &[Global], textures: &[Texture], picks: &[(usize, Zeros)]) {
    let zeros = picks.iter().any(|p| p.1 == Zeros::Copy).then(zero_bytes).flatten();
    let mut first = textures.to_vec();
    let mut then = Vec::with_capacity(picks.len());
    let picks: Vec<_> = picks.iter().copied().filter(|p| p.1 == Zeros::Clear || zeros.is_some()).collect();
    for &(i, how) in &picks {
        let t = textures[i];
        let (layout, access, sync) = match how {
            Zeros::Clear => (LAYOUT_RENDER_TARGET, ACCESS_RENDER_TARGET, SYNC_RENDER_TARGET),
            Zeros::Copy => (LAYOUT_COPY_DEST, ACCESS_COPY_DEST, SYNC_COPY),
        };
        first[i].layout[1] = layout;
        first[i].access[1] = access;
        first[i].sync[1] = sync;
        then.push(Texture {
            sync: [sync, t.sync[1]],
            access: [access, t.access[1]],
            layout: [layout, t.layout[1]],
            resource: t.resource,
            sub: t.sub,
            flags: 0,
        });
    }
    record(&list.list7, globals, &first);
    for &(i, how) in &picks {
        let t = &textures[i];
        // SAFETY: as in [`picked`].
        let Some(texture) = (unsafe { ID3D12Resource::from_raw_borrowed(&t.resource) }) else { continue };
        match how {
            Zeros::Clear => clear_range(&list.list7, texture, t.sub),
            Zeros::Copy => {
                if let Some(zeros) = zeros {
                    copy_zeros(&list.list7, texture, t.sub, zeros);
                }
            }
        }
    }
    if !then.is_empty() {
        record(&list.list7, &[], &then);
    }
    static SAID: std::sync::Once = std::sync::Once::new();
    SAID.call_once(|| {
        tracing::info!("alias pool: a texture the title discards and then reads is given zeros, as the console's discard leaves it (said once)")
    });
}

/// The mips and array slices of `sub`.
fn ranges(
    desc: &windows::Win32::Graphics::Direct3D12::D3D12_RESOURCE_DESC,
    sub: [u32; 6],
) -> (u32, std::ops::Range<u32>, std::ops::Range<u32>) {
    let mips = u32::from(desc.MipLevels).max(1);
    let slices = if desc.Dimension == windows::Win32::Graphics::Direct3D12::D3D12_RESOURCE_DIMENSION_TEXTURE3D {
        1
    } else {
        u32::from(desc.DepthOrArraySize).max(1)
    };
    let (mip_range, slice_range) = if sub[0] == ALL_SUBRESOURCES {
        (0..mips, 0..slices)
    } else if sub[1] == 0 {
        let (mip, slice) = (sub[0] % mips, (sub[0] / mips) % slices);
        (mip..mip + 1, slice..slice + 1)
    } else {
        (sub[0]..(sub[0] + sub[1]).min(mips), sub[2]..(sub[2] + sub[3].max(1)).min(slices))
    };
    (mips, mip_range, slice_range)
}

const ZERO_BYTES: u64 = 4 << 20;

/// A buffer of zeros on the card, made once and kept.
fn zero_bytes() -> Option<&'static ID3D12Resource> {
    static ZEROS: std::sync::OnceLock<Option<ID3D12Resource>> = std::sync::OnceLock::new();
    ZEROS.get_or_init(|| crate::host::host()?.uav_buffer(crate::hostmem::Pool::Bind, ZERO_BYTES)).as_ref()
}

/// The boxes `[y, z, height, depth]` in which a subresource of `height`
/// rows of `pitch` bytes and `depth` slices is filled from a buffer of
/// [`ZERO_BYTES`] bytes: whole slices, as many as it holds, or rows of one
/// slice. (A 3840x2160 texture of 8 bytes a texel is 63 MB: a buffer as
/// large would take memory from the card the pool is shared to save.)
fn zero_boxes(height: u32, depth: u32, pitch: u32) -> impl Iterator<Item = [u32; 4]> {
    let slice = u64::from(height) * u64::from(pitch);
    let (rows, slices) = if slice <= ZERO_BYTES {
        (height, ZERO_BYTES / slice.max(1))
    } else {
        ((ZERO_BYTES / u64::from(pitch)) as u32, 1)
    };
    (0..depth)
        .step_by(slices as usize)
        .flat_map(move |z| (0..height).step_by(rows as usize).map(move |y| [y, z, rows.min(height - y), depth.min(z + slices as u32) - z]))
}

/// Copies zeros over range `sub` of `texture`, in COPY_DEST, in parts the
/// buffer holds.
fn copy_zeros(
    list: &ID3D12GraphicsCommandList7,
    texture: &ID3D12Resource,
    sub: [u32; 6],
    zeros: &ID3D12Resource,
) {
    use windows::Win32::Graphics::Direct3D12::*;
    let Some(host) = crate::host::host() else { return };
    // SAFETY: a plain query on a live resource.
    let desc = &unsafe { texture.GetDesc() };
    let (mips, mip_range, slice_range) = ranges(desc, sub);
    for index in slice_range.flat_map(|slice| mip_range.clone().map(move |mip| mip + slice * mips)) {
        let mut whole = D3D12_PLACED_SUBRESOURCE_FOOTPRINT::default();
        // SAFETY: a plain query of the device for one subresource.
        unsafe { host.device.GetCopyableFootprints(desc, index, 1, 0, Some(&mut whole), None, None, None) };
        if whole.Footprint.RowPitch == 0 || u64::from(whole.Footprint.RowPitch) > ZERO_BYTES {
            continue;
        }
        let to = D3D12_TEXTURE_COPY_LOCATION {
            // SAFETY: a borrowed pointer the location never releases.
            pResource: unsafe { std::mem::transmute_copy(texture) },
            Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: index },
        };
        for [y, z, height, depth] in zero_boxes(whole.Footprint.Height, whole.Footprint.Depth, whole.Footprint.RowPitch) {
            let from = D3D12_TEXTURE_COPY_LOCATION {
                // SAFETY: as above.
                pResource: unsafe { std::mem::transmute_copy(zeros) },
                Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                    PlacedFootprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
                        Offset: 0,
                        Footprint: D3D12_SUBRESOURCE_FOOTPRINT { Height: height, Depth: depth, ..whole.Footprint },
                    },
                },
            };
            // SAFETY: an open list, a live texture the list holds
            // (`HostList::stated`) and a buffer that is never let go.
            unsafe { list.CopyTextureRegion(&to, 0, y, z, &from, None) };
        }
    }
}

/// Concrete `DXGI_FORMAT` raw value suitable for a zero `ClearRenderTargetView`
/// of a colour render target of `format`, or `None` for typeless formats that
/// cannot take a colour RTV (96-bit RGB, depth-stencil, or BC block-compressed).
/// All-zero float/UNORM/UINT bit patterns are identical (`0x0000_0000`), so
/// clearing a typeless render target through a compatible concrete format zeroes
/// every bit for every subsequent shader view.
fn clear_format(format: u32) -> Option<u32> {
    match format {
        1 => Some(2),   // R32G32B32A32_TYPELESS -> R32G32B32A32_FLOAT
        9 => Some(10),  // R16G16B16A16_TYPELESS -> R16G16B16A16_FLOAT
        15 => Some(16), // R32G32_TYPELESS -> R32G32_FLOAT
        23 => Some(24), // R10G10B10A2_TYPELESS -> R10G10B10A2_UNORM
        27 => Some(28), // R8G8B8A8_TYPELESS -> R8G8B8A8_UNORM
        33 => Some(34), // R16G16_TYPELESS -> R16G16_FLOAT
        39 => Some(41), // R32_TYPELESS -> R32_FLOAT
        48 => Some(49), // R8G8_TYPELESS -> R8G8_UNORM
        53 => Some(54), // R16_TYPELESS -> R16_FLOAT
        60 => Some(61), // R8_TYPELESS -> R8_UNORM
        90 => Some(87), // B8G8R8A8_TYPELESS -> B8G8R8A8_UNORM
        92 => Some(88), // B8G8R8X8_TYPELESS -> B8G8R8X8_UNORM
        5 | 19 | 44 | 70 | 73 | 76 | 79 | 82 | 94 | 97 => None,
        _ => Some(format),
    }
}

/// Clears subresource range `sub` (a [`Texture::sub`]) of render target
/// `texture`, in RENDER_TARGET, to zero.
fn clear_range(list: &ID3D12GraphicsCommandList7, texture: &ID3D12Resource, sub: [u32; 6]) {
    use windows::Win32::Graphics::Direct3D12::*;
    thread_local! {
        static VIEW: std::cell::OnceCell<Option<ID3D12DescriptorHeap>> = const { std::cell::OnceCell::new() };
    }
    // SAFETY: a plain query on a live resource.
    let desc = unsafe { texture.GetDesc() };
    let Some(format) = clear_format(desc.Format.0 as u32) else { return };
    let format = windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT(format as i32);
    let (_, mip_range, slice_range) = ranges(&desc, sub);
    VIEW.with(|view| {
        let Some(heap) = view.get_or_init(|| {
            let host = crate::host::host()?;
            // SAFETY: a plain creation on our device.
            unsafe {
                host.device.CreateDescriptorHeap::<ID3D12DescriptorHeap>(&D3D12_DESCRIPTOR_HEAP_DESC {
                    Type: D3D12_DESCRIPTOR_HEAP_TYPE_RTV,
                    NumDescriptors: 1,
                    ..Default::default()
                })
            }
            .ok()
        }) else {
            return;
        };
        let Some(host) = crate::host::host() else { return };
        // SAFETY: a plain query of a live heap.
        let handle = unsafe { heap.GetCPUDescriptorHandleForHeapStart() };
        for mip in mip_range {
            for slice in slice_range.clone() {
                let mut view = D3D12_RENDER_TARGET_VIEW_DESC { Format: format, ..Default::default() };
                match desc.Dimension {
                    D3D12_RESOURCE_DIMENSION_TEXTURE3D => {
                        view.ViewDimension = D3D12_RTV_DIMENSION_TEXTURE3D;
                        view.Anonymous.Texture3D = D3D12_TEX3D_RTV { MipSlice: mip, FirstWSlice: 0, WSize: u32::MAX };
                    }
                    D3D12_RESOURCE_DIMENSION_TEXTURE2D if desc.DepthOrArraySize > 1 => {
                        view.ViewDimension = D3D12_RTV_DIMENSION_TEXTURE2DARRAY;
                        view.Anonymous.Texture2DArray =
                            D3D12_TEX2D_ARRAY_RTV { MipSlice: mip, FirstArraySlice: slice, ArraySize: 1, PlaneSlice: 0 };
                    }
                    D3D12_RESOURCE_DIMENSION_TEXTURE2D => {
                        view.ViewDimension = D3D12_RTV_DIMENSION_TEXTURE2D;
                        view.Anonymous.Texture2D = D3D12_TEX2D_RTV { MipSlice: mip, PlaneSlice: 0 };
                    }
                    _ => return,
                }
                // SAFETY: our heap's one slot, a live resource and a view
                // of a subresource it has; the clear reads the view now.
                unsafe {
                    host.device.CreateRenderTargetView(texture, Some(&view), handle);
                    list.ClearRenderTargetView(handle, &[0.0; 4], None);
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Graphics::Direct3D12::{
        D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL, D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET,
        D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
    };

    #[test]
    fn a_discard_leaves_what_only_shaders_write() {
        for said in [None, Some(""), Some("1"), Some("auto")] {
            assert_eq!(rule_of(said), Rule::Cleared);
        }
        assert_eq!(rule_of(Some(" 0 ")), Rule::Off);
        assert_eq!(rule_of(Some("Pooled")), Rule::Pooled);
        assert!(gives(Rule::Cleared, true) && !gives(Rule::Cleared, false));
        assert!(gives(Rule::Pooled, true) && gives(Rule::Pooled, false));
        assert!(!gives(Rule::Off, true) && !gives(Rule::Off, false));
    }

    #[test]
    fn a_texture_discarded_for_shaders_is_given_zeros() {
        let rt = D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET;
        let uav = D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS;
        let to = |l: u32| [LAYOUT_UNDEFINED, l];
        assert_eq!(needs(to(LAYOUT_SHADER_RESOURCE), 1, rt, 28, 1, true), Some(Zeros::Clear));
        assert_eq!(needs(to(LAYOUT_UNORDERED_ACCESS), 1, rt | uav, 28, 1, true), Some(Zeros::Clear));
        assert_eq!(needs(to(LAYOUT_UNORDERED_ACCESS), 1, uav, 28, 1, false), Some(Zeros::Copy));
        // A compute list has no clear of a render target.
        assert_eq!(needs(to(LAYOUT_SHADER_RESOURCE), 1, rt, 28, 1, false), None);
        // One the shaders write too is copied over there.
        assert_eq!(needs(to(LAYOUT_UNORDERED_ACCESS), 1, rt | uav, 28, 1, false), Some(Zeros::Copy));
        // Drawn over, kept, of several samples, or a depth texture.
        assert_eq!(needs(to(LAYOUT_RENDER_TARGET), 1, rt, 28, 1, true), None);
        assert_eq!(needs(to(LAYOUT_SHADER_RESOURCE), 0, rt, 28, 1, true), None);
        assert_eq!(needs(to(LAYOUT_SHADER_RESOURCE), 1, rt, 28, 4, true), None);
        assert_eq!(needs(to(LAYOUT_SHADER_RESOURCE), 1, D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL, 41, 1, true), None);
        assert_eq!(needs([LAYOUT_SHADER_RESOURCE, LAYOUT_UNORDERED_ACCESS], 1, uav, 28, 1, true), None);
    }

    #[test]
    fn a_texture_the_shaders_wrote_is_kept_when_taken_back_to_be_read() {
        let uav = D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS.0 as u32;
        let rt = D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET.0 as u32;
        let to = |l: u32| [LAYOUT_UNDEFINED, l];
        assert!(keeps(to(LAYOUT_SHADER_RESOURCE), 1, uav, true));
        assert!(!keeps(to(LAYOUT_SHADER_RESOURCE), 1, uav, false));
        assert!(!keeps(to(LAYOUT_SHADER_RESOURCE), 0, uav, true));
        assert!(!keeps(to(LAYOUT_UNORDERED_ACCESS), 1, uav, true));
        assert!(!keeps(to(LAYOUT_SHADER_RESOURCE), 1, uav | rt, true));
        assert!(!keeps([LAYOUT_SHADER_RESOURCE; 2], 1, uav, true));
    }

    #[test]
    fn ranges_of_one_texture_meet_where_they_share_a_subresource() {
        let one = |i: u32| [i, 0, 0, 0, 0, 0];
        assert!(meet(WHOLE, one(3)));
        assert!(meet(one(3), one(3)));
        assert!(!meet(one(3), one(4)));
        assert!(!meet([0, 1, 0, 1, 0, 1], [1, 1, 0, 1, 0, 1]));
        assert!(meet([0, 2, 0, 1, 0, 1], [1, 1, 0, 1, 0, 1]));
    }

    /// Textures holding other bytes read back as zeros after the copy and the
    /// clear, on the card.
    #[test]
    #[ignore = "requires D3D12 hardware"]
    fn d3d12_discarded_textures_read_back_as_zeros() {
        use windows::Win32::Graphics::Direct3D12::*;
        use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_R16G16B16A16_FLOAT, DXGI_SAMPLE_DESC};
        let host = crate::host::host().expect("D3D12 device");
        let device: ID3D12Device10 = host.device.cast().expect("ID3D12Device10");
        let (width, height) = (1920u32, 1080u32);
        let buffer = |kind, bytes| -> ID3D12Resource {
            let mut made = None;
            let desc = D3D12_RESOURCE_DESC {
                Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
                Width: bytes,
                Height: 1,
                DepthOrArraySize: 1,
                MipLevels: 1,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
                ..Default::default()
            };
            let state = if kind == D3D12_HEAP_TYPE_UPLOAD { D3D12_RESOURCE_STATE_GENERIC_READ } else { D3D12_RESOURCE_STATE_COPY_DEST };
            unsafe {
                host.device
                    .CreateCommittedResource(
                        &D3D12_HEAP_PROPERTIES { Type: kind, ..Default::default() },
                        D3D12_HEAP_FLAG_NONE,
                        &desc,
                        state,
                        None,
                        &mut made,
                    )
                    .expect("buffer")
            };
            made.expect("buffer")
        };
        for how in [Zeros::Copy, Zeros::Clear] {
            let flags = match how {
                Zeros::Copy => D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
                Zeros::Clear => D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET,
            };
            let desc = D3D12_RESOURCE_DESC1 {
                Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
                Width: u64::from(width),
                Height: height,
                DepthOrArraySize: 1,
                MipLevels: 1,
                Format: DXGI_FORMAT_R16G16B16A16_FLOAT,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Flags: flags,
                ..Default::default()
            };
            let mut texture: Option<ID3D12Resource> = None;
            unsafe {
                device
                    .CreateCommittedResource3(
                        &D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() },
                        D3D12_HEAP_FLAG_NONE,
                        &desc,
                        D3D12_BARRIER_LAYOUT_COMMON,
                        None,
                        None::<&ID3D12ProtectedResourceSession>,
                        None,
                        &mut texture,
                    )
                    .expect("texture")
            };
            let texture = texture.expect("texture");
            let plain = unsafe { texture.GetDesc() };
            let (mut footprint, mut total) = (D3D12_PLACED_SUBRESOURCE_FOOTPRINT::default(), 0u64);
            unsafe { host.device.GetCopyableFootprints(&plain, 0, 1, 0, Some(&mut footprint), None, None, Some(&mut total)) };
            let (up, back) = (buffer(D3D12_HEAP_TYPE_UPLOAD, total), buffer(D3D12_HEAP_TYPE_READBACK, total));
            let zeros = zero_bytes().expect("zeros");
            unsafe {
                let mut at = std::ptr::null_mut();
                up.Map(0, None, Some(&mut at)).expect("Map");
                at.cast::<u8>().write_bytes(0x3c, total as usize);
                up.Unmap(0, None);
                let allocator: ID3D12CommandAllocator =
                    host.device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT).expect("allocator");
                let list: ID3D12GraphicsCommandList7 = host
                    .device
                    .CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &allocator, None::<&ID3D12PipelineState>)
                    .expect("list");
                let go = |layout: [u32; 2]| {
                    record(&list, &[], &[Texture {
                        sync: [SYNC_ALL; 2],
                        access: [ACCESS_COMMON; 2],
                        layout,
                        resource: texture.as_raw(),
                        sub: WHOLE,
                        flags: 0,
                    }])
                };
                let image = || D3D12_TEXTURE_COPY_LOCATION {
                    pResource: std::mem::transmute_copy(&texture),
                    Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                    Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: 0 },
                };
                let bytes = |b: &ID3D12Resource| D3D12_TEXTURE_COPY_LOCATION {
                    pResource: std::mem::transmute_copy(b),
                    Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                    Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { PlacedFootprint: footprint },
                };
                go([LAYOUT_COMMON, LAYOUT_COPY_DEST]);
                list.CopyTextureRegion(&image(), 0, 0, 0, &bytes(&up), None);
                let last = match how {
                    Zeros::Copy => {
                        go([LAYOUT_COPY_DEST, LAYOUT_COPY_DEST]);
                        copy_zeros(&list, &texture, WHOLE, zeros);
                        LAYOUT_COPY_DEST
                    }
                    Zeros::Clear => {
                        go([LAYOUT_COPY_DEST, LAYOUT_RENDER_TARGET]);
                        clear_range(&list, &texture, WHOLE);
                        LAYOUT_RENDER_TARGET
                    }
                };
                go([last, LAYOUT_COPY_SOURCE]);
                list.CopyTextureRegion(&bytes(&back), 0, 0, 0, &image(), None);
                list.Close().expect("Close");
                let done: ID3D12Fence = host.device.CreateFence(0, D3D12_FENCE_FLAG_NONE).expect("fence");
                host.tiles_send(false, |queue| {
                    queue.ExecuteCommandLists(&[Some(list.cast().expect("list"))]);
                    queue.Signal(&done, 1).expect("Signal");
                });
                done.SetEventOnCompletion(1, windows::Win32::Foundation::HANDLE::default()).expect("wait");
                host.device.GetDeviceRemovedReason().expect("device removed");
                back.Map(0, None, Some(&mut at)).expect("Map");
                let pitch = footprint.Footprint.RowPitch as usize;
                for y in 0..height as usize {
                    let row = std::slice::from_raw_parts(at.cast::<u8>().add(y * pitch), width as usize * 8);
                    assert!(row.iter().all(|&b| b == 0), "{how:?}: row {y}");
                }
                back.Unmap(0, None);
            }
        }
    }

    /// A texture made a render target only to be cleared (`crate::poolheap::clearable`) and taken back
    /// to be read without discard ([`read_keep`]) holds what the clear and the shaders' writes after it
    /// left, on the card: in a heap, cleared as a target, written in its upper half through unordered
    /// access, let go into the undefined layout and taken out of it again.
    #[test]
    #[ignore = "requires D3D12 hardware"]
    fn d3d12_a_texture_let_go_and_taken_back_without_discard_keeps_its_content() {
        use windows::Win32::Foundation::RECT;
        use windows::Win32::Graphics::Direct3D12::*;
        use windows::Win32::Graphics::Dxgi::Common::*;
        const NO_ACCESS: u32 = 0x8000_0000;
        let host = crate::host::host().expect("D3D12 device");
        let device: ID3D12Device10 = host.device.cast().expect("ID3D12Device10");
        let (width, height) = (1920u32, 1080u32);
        for (format, bytes) in [
            (DXGI_FORMAT_R16G16B16A16_FLOAT, 8usize),
            (DXGI_FORMAT_R8G8B8A8_UNORM, 4),
            (DXGI_FORMAT_R16_FLOAT, 2),
            (DXGI_FORMAT_R8_UNORM, 1),
            (DXGI_FORMAT_R32G32_UINT, 8),
        ] {
            let desc = D3D12_RESOURCE_DESC1 {
                Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
                Width: u64::from(width),
                Height: height,
                DepthOrArraySize: 1,
                MipLevels: 1,
                Format: format,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Flags: D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS | D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET,
                ..Default::default()
            };
            unsafe {
                let mut heap: Option<ID3D12Heap> = None;
                device
                    .CreateHeap(
                        &D3D12_HEAP_DESC {
                            SizeInBytes: 32 << 20,
                            Properties: D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() },
                            ..Default::default()
                        },
                        &mut heap,
                    )
                    .expect("heap");
                let mut texture: Option<ID3D12Resource> = None;
                device
                    .CreatePlacedResource2(heap.as_ref().expect("heap"), 0, &desc, D3D12_BARRIER_LAYOUT_UNDEFINED, None, None, &mut texture)
                    .expect("texture");
                let texture = texture.expect("texture");
                let plain = texture.GetDesc();
                let (mut footprint, mut total) = (D3D12_PLACED_SUBRESOURCE_FOOTPRINT::default(), 0u64);
                host.device.GetCopyableFootprints(&plain, 0, 1, 0, Some(&mut footprint), None, None, Some(&mut total));
                let mut back: Option<ID3D12Resource> = None;
                host.device
                    .CreateCommittedResource(
                        &D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_READBACK, ..Default::default() },
                        D3D12_HEAP_FLAG_NONE,
                        &D3D12_RESOURCE_DESC {
                            Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
                            Width: total,
                            Height: 1,
                            DepthOrArraySize: 1,
                            MipLevels: 1,
                            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                            Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
                            ..Default::default()
                        },
                        D3D12_RESOURCE_STATE_COPY_DEST,
                        None,
                        &mut back,
                    )
                    .expect("buffer");
                let back = back.expect("buffer");
                let views = |flags| -> ID3D12DescriptorHeap {
                    host.device
                        .CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                            Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
                            NumDescriptors: 1,
                            Flags: flags,
                            NodeMask: 0,
                        })
                        .expect("views")
                };
                let (shown, plain_views) = (views(D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE), views(D3D12_DESCRIPTOR_HEAP_FLAG_NONE));
                for at in [shown.GetCPUDescriptorHandleForHeapStart(), plain_views.GetCPUDescriptorHandleForHeapStart()] {
                    host.device.CreateUnorderedAccessView(&texture, None::<&ID3D12Resource>, None, at);
                }
                let allocator: ID3D12CommandAllocator =
                    host.device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT).expect("allocator");
                let list: ID3D12GraphicsCommandList7 = host
                    .device
                    .CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &allocator, None::<&ID3D12PipelineState>)
                    .expect("list");
                let go = |sync: [u32; 2], access: [u32; 2], layout: [u32; 2], flags| {
                    record(&list, &[], &[Texture { sync, access, layout, resource: texture.as_raw(), sub: WHOLE, flags }])
                };
                go([0, SYNC_RENDER_TARGET], [NO_ACCESS, ACCESS_RENDER_TARGET], [LAYOUT_UNDEFINED, LAYOUT_RENDER_TARGET], BARRIER_FLAG_DISCARD);
                clear_range(&list, &texture, WHOLE);
                go(
                    [SYNC_RENDER_TARGET, SYNC_ALL],
                    [ACCESS_RENDER_TARGET, ACCESS_UNORDERED_ACCESS],
                    [LAYOUT_RENDER_TARGET, LAYOUT_UNORDERED_ACCESS],
                    0,
                );
                list.SetDescriptorHeaps(&[Some(shown.clone())]);
                // (Ragged edges: parts of a compressed block.)
                let half = RECT { left: 3, top: 5, right: width as i32 - 7, bottom: height as i32 / 2 + 3 };
                list.ClearUnorderedAccessViewUint(
                    shown.GetGPUDescriptorHandleForHeapStart(),
                    plain_views.GetCPUDescriptorHandleForHeapStart(),
                    &texture,
                    &[0x41; 4],
                    &[half],
                );
                go([SYNC_ALL, 0], [ACCESS_UNORDERED_ACCESS, NO_ACCESS], [LAYOUT_UNORDERED_ACCESS, LAYOUT_UNDEFINED], 0);
                go([0, SYNC_ALL], [NO_ACCESS, ACCESS_COMMON], [LAYOUT_UNDEFINED, LAYOUT_SHADER_RESOURCE], 0);
                go([SYNC_ALL, SYNC_ALL], [ACCESS_COMMON; 2], [LAYOUT_SHADER_RESOURCE, LAYOUT_COPY_SOURCE], 0);
                list.CopyTextureRegion(
                    &D3D12_TEXTURE_COPY_LOCATION {
                        pResource: std::mem::transmute_copy(&back),
                        Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                        Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { PlacedFootprint: footprint },
                    },
                    0,
                    0,
                    0,
                    &D3D12_TEXTURE_COPY_LOCATION {
                        pResource: std::mem::transmute_copy(&texture),
                        Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                        Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: 0 },
                    },
                    None,
                );
                list.Close().expect("Close");
                let done: ID3D12Fence = host.device.CreateFence(0, D3D12_FENCE_FLAG_NONE).expect("fence");
                host.tiles_send(false, |queue| {
                    queue.ExecuteCommandLists(&[Some(list.cast().expect("list"))]);
                    queue.Signal(&done, 1).expect("Signal");
                });
                done.SetEventOnCompletion(1, windows::Win32::Foundation::HANDLE::default()).expect("wait");
                host.device.GetDeviceRemovedReason().expect("device removed");
                let mut at = std::ptr::null_mut();
                back.Map(0, None, Some(&mut at)).expect("Map");
                let pitch = footprint.Footprint.RowPitch as usize;
                let mut written = 0usize;
                for y in 0..height as usize {
                    let row = std::slice::from_raw_parts(at.cast::<u8>().add(y * pitch), width as usize * bytes);
                    for (x, texel) in row.chunks(bytes).enumerate() {
                        let inside = (half.left..half.right).contains(&(x as i32)) && (half.top..half.bottom).contains(&(y as i32));
                        assert_eq!(texel.iter().any(|&b| b != 0), inside, "{format:?}: ({x}, {y})");
                        written += usize::from(inside);
                    }
                }
                assert!(written > 0);
                back.Unmap(0, None);
            }
        }
    }
}
