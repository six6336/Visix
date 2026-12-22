//! (From Vilocity a29dc515, GPL-3.0-or-later.) DLSS Super Resolution gets a bias mask made from the title's
//! reactive and transparency masks, so it trusts the current frame where
//! history smears: reflections, thin edges, taillights. Ray Reconstruction
//! has its own (`crate::rr`). `LARP_DLSS_REACTIVE=0` leaves it out.
use super::lease::{self, Pool, Program};
use crate::{host::HostList, object::This};
use std::ffi::c_void;
use std::sync::{
    OnceLock,
    atomic::{AtomicBool, Ordering::Relaxed},
};
use windows::Win32::Graphics::{Direct3D12::*, Dxgi::Common::*};
use windows::core::Interface;

const CODE: &str = include_str!("mask.hlsl");
static LEASES: Pool = Pool::new(Vec::new());
static PROGRAM: OnceLock<Option<Program>> = OnceLock::new();

/// The format a title mask is read through, or why it cannot be for a
/// pass over `render`.
fn readable(d: &D3D12_RESOURCE_DESC, render: [u32; 2]) -> Result<DXGI_FORMAT, &'static str> {
    if d.Dimension != D3D12_RESOURCE_DIMENSION_TEXTURE2D || d.SampleDesc.Count != 1 {
        return Err("shape");
    }
    if d.Width < u64::from(render[0]) || d.Height < render[1] {
        return Err("smaller than the render size");
    }
    match d.Format {
        DXGI_FORMAT_R8_TYPELESS | DXGI_FORMAT_R8_UNORM => Ok(DXGI_FORMAT_R8_UNORM),
        DXGI_FORMAT_R16_FLOAT
        | DXGI_FORMAT_R16_UNORM
        | DXGI_FORMAT_R32_FLOAT
        | DXGI_FORMAT_R8G8B8A8_UNORM
        | DXGI_FORMAT_R16G16B16A16_FLOAT => Ok(d.Format),
        _ => Err("format"),
    }
}

/// The legacy states a mask the title states as `stated` is moved between
/// for the pass, where that state holds no compute read.
fn moved(stated: u32) -> Option<(u32, u32)> {
    let read = crate::ffx::STATE_COMPUTE_READ;
    (stated & read == 0).then(|| (crate::fsr::legacy_state(stated), crate::fsr::legacy_state(read)))
}

/// Records the bias mask for a Super Resolution evaluation of `render` on
/// `list`, from the title's reactive and transparency masks (each named
/// with the state the title states it in): DLSS's input, or null where the
/// switch leaves it out or the title gives none that can be read.
pub(super) fn prepare(list: &HostList, masks: [(This, u32); 2], render: [u32; 2]) -> *mut c_void {
    if !super::reactive_on() {
        return std::ptr::null_mut();
    }
    // One texture named twice is read once.
    let masks = [masks[0], if masks[1].0 == masks[0].0 { (std::ptr::null(), 0) } else { masks[1] }];
    let moves = masks.map(|(m, stated)| (!m.is_null() && crate::resource::host_side(m).is_some()).then(|| moved(stated)).flatten());
    for ((m, _), &step) in masks.iter().zip(&moves) {
        if let Some((from, to)) = step {
            crate::barriers::title_transition(list, *m as usize, u32::MAX, from, to);
        }
    }
    let found = masks.map(|(m, _)| {
        let t = super::input_resource(list, m).ok_or("absent")?;
        // SAFETY: a live host texture.
        let format = readable(&unsafe { t.GetDesc() }, render)?;
        Ok::<_, &str>((t, format))
    });
    // A transition of the title's may be held back for a larger group: the pass
    // below is the host list's own and needs them recorded.
    crate::barriers::flush(list);
    let bias = record(list, &found, render);
    for ((m, _), &step) in masks.iter().zip(&moves) {
        if let Some((from, to)) = step {
            crate::barriers::title_transition(list, *m as usize, u32::MAX, to, from);
        }
    }
    // Said once biased and once not, with why for each mask.
    static SAID: [AtomicBool; 2] = [const { AtomicBool::new(false) }; 2];
    if !SAID[usize::from(bias.is_null())].swap(true, Relaxed) {
        let status = |i: usize| found[i].as_ref().map_or_else(|why| *why, |_| "read");
        tracing::info!(
            reactive = status(0),
            transparency = status(1),
            biased = !bias.is_null(),
            "DLSS: Super Resolution's bias mask from the title's masks (said once; LARP_DLSS_REACTIVE=0 leaves it out)"
        );
    }
    bias
}

/// The pass's root signature (in its code) and pipeline.
fn compute_pipeline(device: &ID3D12Device, code: &str) -> windows::core::Result<Program> {
    let code = crate::host::compile(code, windows::core::s!("main"), windows::core::s!("cs_5_1"))?;
    // SAFETY: the compiled code lives through both calls; the pipeline holds the root signature.
    unsafe {
        let root: ID3D12RootSignature = device.CreateRootSignature(0, &code)?;
        let mut desc = D3D12_COMPUTE_PIPELINE_STATE_DESC {
            pRootSignature: std::mem::ManuallyDrop::new(Some(root.clone())),
            CS: D3D12_SHADER_BYTECODE { pShaderBytecode: code.as_ptr().cast(), BytecodeLength: code.len() },
            ..Default::default()
        };
        let made = device.CreateComputePipelineState(&desc);
        std::mem::ManuallyDrop::drop(&mut desc.pRootSignature);
        Ok((root, made?))
    }
}

fn record(list: &HostList, found: &[Result<(&ID3D12Resource, DXGI_FORMAT), &str>; 2], render: [u32; 2]) -> *mut c_void {
    let given = found.iter().enumerate().filter(|(_, f)| f.is_ok()).fold(0u32, |bits, (i, _)| bits | 1 << i);
    let Some(&(first, first_format)) = found.iter().flatten().next() else { return std::ptr::null_mut() };
    let Some(device) = crate::host::host().map(|h| &h.device) else { return std::ptr::null_mut() };
    let Some(program) = PROGRAM
        .get_or_init(|| compute_pipeline(device, CODE).map_err(|e| tracing::warn!(%e, "DLSS bias mask pass")).ok())
        .as_ref()
    else {
        return std::ptr::null_mut();
    };
    let Some(lease) = lease::take(&LEASES, device, &[(render, DXGI_FORMAT_R8_UNORM)], 3) else { return std::ptr::null_mut() };
    for (i, f) in found.iter().enumerate() {
        // A mask not given is read as the one that is, and left out by `given`.
        let (texture, format) = f.as_ref().map_or((first, first_format), |&(t, f)| (t, f));
        let view = D3D12_SHADER_RESOURCE_VIEW_DESC {
            Format: format,
            ViewDimension: D3D12_SRV_DIMENSION_TEXTURE2D,
            Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
            Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 { Texture2D: D3D12_TEX2D_SRV { MipLevels: 1, ..Default::default() } },
        };
        // SAFETY: a live texture and a slot of the lease's table.
        unsafe { device.CreateShaderResourceView(texture, Some(&view), lease.slot(device, i as u32)) };
    }
    let out = &lease.textures[0];
    // SAFETY: as above.
    unsafe { device.CreateUnorderedAccessView(out, None::<&ID3D12Resource>, None, lease.slot(device, 2)) };
    lease.run(&list.list, program, &[render[0], render[1], given], render);
    let raw = out.as_raw();
    list.hold(Box::new(lease));
    raw
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shader_compiles() {
        crate::host::compile(CODE, windows::core::s!("main"), windows::core::s!("cs_5_1")).unwrap();
    }

    #[test]
    fn a_mask_is_read_where_it_covers_the_render_size_in_a_format_of_one_value() {
        let desc = |format, width, height| D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
            Width: width,
            Height: height,
            Format: format,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            ..Default::default()
        };
        let render = [1280, 720];
        assert_eq!(readable(&desc(DXGI_FORMAT_R8_UNORM, 1280, 720), render), Ok(DXGI_FORMAT_R8_UNORM));
        assert_eq!(readable(&desc(DXGI_FORMAT_R8_TYPELESS, 1707, 960), render), Ok(DXGI_FORMAT_R8_UNORM));
        assert_eq!(readable(&desc(DXGI_FORMAT_R16_FLOAT, 1280, 720), render), Ok(DXGI_FORMAT_R16_FLOAT));
        assert_eq!(readable(&desc(DXGI_FORMAT_R8_UNORM, 1279, 720), render), Err("smaller than the render size"));
        assert_eq!(readable(&desc(DXGI_FORMAT_R32_UINT, 1280, 720), render), Err("format"));
        assert_eq!(readable(&desc(DXGI_FORMAT_R16_TYPELESS, 1280, 720), render), Err("format"));
    }

    #[test]
    fn a_mask_stated_without_a_compute_read_is_moved_to_one_and_back() {
        // Unordered access, as the title's mask pass leaves it.
        assert_eq!(moved(crate::ffx::STATE_UNORDERED_ACCESS), Some((0x8, 0x40)));
        assert_eq!(moved(0), Some((0, 0x40)));
        assert_eq!(moved(crate::ffx::STATE_COMPUTE_READ), None);
        assert_eq!(moved(crate::ffx::STATE_PIXEL_COMPUTE_READ), None);
    }
}
