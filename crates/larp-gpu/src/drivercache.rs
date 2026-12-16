//! Has the NVIDIA driver map its shader cache while the title is held at its
//! menu (after Vodka 0.7.6's `a40d8cf`).
//!
//! The driver maps its DXCache files, gigabytes of them, at the first
//! pipeline it has to compile. At a start whose pipelines all come from our
//! blobs that is the first new pipeline in the world, and the frame stands
//! for the mapping: 4 to 12 s. A compute pipeline no earlier run can have
//! made (its shader writes the time) is made at the end of the menu's hold
//! instead; nothing dispatches it. `crate::ramtrim` then lets the cold
//! pages go. `LARP_DXCACHE_WARM=0`: not done.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// The hold waits this long for it at most; the driver's call goes on
/// beside the title after that.
const MOST: Duration = Duration::from_secs(15);

static DONE: AtomicBool = AtomicBool::new(false);

fn on() -> bool {
    std::env::var("LARP_DXCACHE_WARM").map_or(true, |v| v.trim() != "0")
}

/// Whether the hold can end: the first call starts the warm-up.
pub(crate) fn warmed() -> bool {
    static STARTED: OnceLock<Option<Instant>> = OnceLock::new();
    let started = STARTED.get_or_init(|| {
        if !on() {
            return None;
        }
        let began = Instant::now();
        std::thread::Builder::new()
            .name("larp-cache-warm".into())
            .spawn(move || {
                let made = compile_new();
                DONE.store(true, Ordering::Release);
                let ms = began.elapsed().as_millis() as u64;
                match made {
                    Ok(()) => tracing::info!(ms, "driver shader cache: mapped at the menu (LARP_DXCACHE_WARM)"),
                    Err(e) => tracing::warn!(ms, error = %e, "driver shader cache: the warm-up pipeline was not made"),
                }
            })
            .ok()
            .map(|_| began)
    });
    ready(started.map(|at| at.elapsed()), DONE.load(Ordering::Acquire))
}

fn ready(running: Option<Duration>, done: bool) -> bool {
    done || running.is_none_or(|t| t >= MOST)
}

fn compile_new() -> windows::core::Result<()> {
    use crate::host;
    use std::mem::ManuallyDrop;
    use windows::Win32::Graphics::Direct3D12::{
        D3D12_COMPUTE_PIPELINE_STATE_DESC, D3D12_ROOT_PARAMETER_TYPE_UAV, D3D12_SHADER_BYTECODE, ID3D12PipelineState,
    };
    use windows::core::s;

    let device = &host::host().ok_or_else(windows::core::Error::empty)?.device;
    let now = std::time::UNIX_EPOCH.elapsed().unwrap_or_default().as_millis() as u32;
    let source =
        format!("RWByteAddressBuffer u : register(u0); [numthreads(1,1,1)] void main() {{ u.Store(0, {now}u); }}");
    let code = host::compile(&source, s!("main"), s!("cs_5_1"))?;
    let params = [host::root_param_descriptor(D3D12_ROOT_PARAMETER_TYPE_UAV, 0)];
    let root = host::root_signature_from_params(device, &params)?;
    let desc = D3D12_COMPUTE_PIPELINE_STATE_DESC {
        pRootSignature: ManuallyDrop::new(Some(root)),
        CS: D3D12_SHADER_BYTECODE { pShaderBytecode: code.as_ptr().cast(), BytecodeLength: code.len() },
        ..Default::default()
    };
    // SAFETY: the signature and the shader's bytes live through the call.
    let made = unsafe { device.CreateComputePipelineState::<ID3D12PipelineState>(&desc) };
    drop(ManuallyDrop::into_inner(desc.pRootSignature));
    made.map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_hold_waits_for_the_warm_up_but_not_for_long() {
        assert!(ready(None, false), "off, or no thread");
        assert!(!ready(Some(Duration::from_secs(1)), false));
        assert!(ready(Some(Duration::from_secs(1)), true));
        assert!(ready(Some(MOST), false));
    }
}
