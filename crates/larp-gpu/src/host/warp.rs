//! `LARP_FRAME_WARP=verify|1|ngx-verify|ngx` (the switch, the ledger and
//! the figures: `crate::framewarp`; BUILD-FRAME-WARP-12DEC.md): the warp
//! pass at the present, on a list of its own sent just before the present's
//! copy, after the host's frame generation step (`crate::dlssfg::present`)
//! and before the HUD planes, which the copy then draws over the result
//! un-warped.
//!
//! - Ours (`verify`, `1`): one full-screen draw (the shader below, compiled
//!   at first use like `crate::planes`'): each output pixel's ray through
//!   the newest camera, turned into the drawn camera, projected, sampled
//!   bilinear; outside the picture the sampler clamps to the nearest edge
//!   pixel (the honest fill: a smear of the edge row or column).
//! - NVIDIA's (`ngx-verify`, `ngx`): NGX feature 15 evaluated on the same
//!   list (the picture as HUD-less colour, our depth copy, the drawn and the
//!   newest camera, `Latewarp.MatrixBuffer`), output into the same target.
//! - The target is a texture of ours with the picture's size and the swap
//!   chain's format, at rest in copy-source + pixel-shader-read. Verify:
//!   never read by anything (picture unchanged). Live: the present's copy
//!   takes it in place of the title's picture.
//! - Late aim (gate, `LARP_FRAME_WARP_GATE` unset): the aim is written at
//!   recording into a slot of an upload buffer the card reads when it runs
//!   the warp; the graphics queue waits on a gate fence right before the
//!   warp's list; a thread of ours waits (at most 20 ms) until the card has
//!   run the title's frame (the host fence's newest value at this present),
//!   reads the ledger again, rewrites the slot and signals the gate. The job
//!   goes to that thread before the queue's wait is put in, so whatever the
//!   presenting thread then blocks on, the gate opens once the card reaches
//!   work queued before it (or after 20 ms, counted).
//! - Frame generation on: verify runs (nothing shown). Live is refused (old
//!   picture, counted, one WARN): DLSS-G interpolates from the picture we
//!   hand Streamline's proxy with depth and motion vectors of the un-warped
//!   one, and the pictures it generates are presented by Streamline on its
//!   own swap chain, which no code of ours sees (`crate::streamline::
//!   upgrade_factory` hands it the system's factory; nothing wraps the
//!   native swap chain it makes). Warping every shown picture needs that
//!   wrapper first (BUILD-FRAME-WARP-12DEC section 5).
//! - `LARP_FRAME_WARP_WITH_FG=1` (BUILD-FRAME-WARP-FG-13DEC; frontier's
//!   form, GPL-3.0-or-later, from VODKA v0.6.3, GPL-3.0): live with frame
//!   generation on warps the title's own frame at its present (the HUD
//!   planes still drawn over un-warped) and, on the same list, writes the
//!   warped picture over the HUD-less colour DLSS-G was tagged with (kept
//!   until the present, `crate::dlssfg::take_warp_hudless`), so DLSS-G
//!   generates from the picture shown. Generated frames are not warped one
//!   by one. Live (either way) sends no pass for a still or skipped turn or
//!   a present without a separate HUD plane. The warp's card time is timed
//!   every 8th warp (frontier's `GpuTimer`).

use std::ffi::{CString, c_void};
use std::sync::atomic::Ordering;
use std::sync::{Mutex, OnceLock, mpsc};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
use windows::core::Interface;

use super::{FINISHED, Host, HostList, late, retire, settle_now, transition, WHY_SYNC};
use crate::framewarp as fw;

const SOURCE: &str = r#"
Texture2D<float4> picture : register(t0);
SamplerState edge : register(s0);
cbuffer Warp : register(b0) {
    float4 col0;
    float4 col1;
    float4 col2;
    float4 lens;
};
struct Corner {
    float4 at : SV_Position;
    float2 uv : TEXCOORD0;
};
Corner corner(uint i : SV_VertexID) {
    Corner c;
    c.uv = float2(float(i & 1), float(i >> 1)) * 2.0;
    c.at = float4(c.uv.x * 2.0 - 1.0, 1.0 - c.uv.y * 2.0, 0.0, 1.0);
    return c;
}
// The output pixel's ray through the newest camera (x right, y up, z
// forward), turned into the camera the picture was drawn with, projected
// with the same lens; the sampler clamps what falls outside to the edge.
float4 warp(Corner c) : SV_Target {
    float3 d = float3((c.uv.x * 2.0 - 1.0) * lens.x, (1.0 - c.uv.y * 2.0) * lens.y, 1.0);
    float3 s = col0.xyz * d.x + col1.xyz * d.y + col2.xyz * d.z;
    float z = max(s.z, 1e-4);
    float2 src = float2(s.x / (z * lens.x), s.y / (z * lens.y));
    return picture.SampleLevel(edge, float2(src.x * 0.5 + 0.5, 0.5 - src.y * 0.5), 0);
}
"#;

/// Slots of the constants and NVIDIA's matrix buffers, used in turn.
const SLOTS: usize = 16;
const SLOT_BYTES: usize = 256;
/// The rest state of the target.
const REST: D3D12_RESOURCE_STATES = D3D12_RESOURCE_STATES(D3D12_RESOURCE_STATE_COPY_SOURCE.0 | D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE.0);
/// The longest the aimer waits for the card to reach the title's frame.
const GATE_MS: u32 = 20;
/// NGX's feature id of NVIDIA's late warp (`NVSDK_NGX_Feature_Reserved15`).
const NGX_FEATURE_LATEWARP: i32 = 15;
/// The oldest runtime asked for (the owner's copy is 310.7.0).
const NGX_LEAST_VERSION: (u32, u32) = (310, 7);

/// What the warps are made with, for the run.
struct Pass {
    root: ID3D12RootSignature,
    views: ID3D12DescriptorHeap,
    cpu: usize,
    gpu: u64,
    step: u32,
    /// The constants' upload buffer (`SLOTS` x 256 bytes), mapped for the run
    /// (held here so it lives; read through `mapped` and `va`).
    #[allow(dead_code)]
    constants: ID3D12Resource,
    mapped: usize,
    va: u64,
    /// NVIDIA's matrix buffers (128 bytes each, in 256), mapped.
    matrices: Vec<(ID3D12Resource, usize)>,
    gate: ID3D12Fence,
    made: Mutex<Vec<(i32, Option<ID3D12PipelineState>)>>,
}

// SAFETY: D3D12 objects are free-threaded; the mapped addresses are written
// by one thread at a time per slot (the presenting thread, then the aimer).
unsafe impl Send for Pass {}
// SAFETY: as above.
unsafe impl Sync for Pass {}

static PASS: OnceLock<Option<Pass>> = OnceLock::new();

fn pass(device: &ID3D12Device) -> Option<&'static Pass> {
    PASS.get_or_init(|| match Pass::new(device) {
        Ok(pass) => Some(pass),
        Err(e) => {
            tracing::warn!(error = %e, "LARP_FRAME_WARP: the warp pass was not made; no warp this run (counted as failed)");
            None
        }
    })
    .as_ref()
}

fn upload(device: &ID3D12Device, bytes: u64) -> windows::core::Result<(ID3D12Resource, usize)> {
    let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_UPLOAD, ..Default::default() };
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
    let mut made: Option<ID3D12Resource> = None;
    let mut at = std::ptr::null_mut();
    // SAFETY: plain creation of an upload buffer, mapped for the run.
    unsafe {
        device.CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &desc, D3D12_RESOURCE_STATE_GENERIC_READ, None, &mut made)?;
        let made = made.ok_or_else(windows::core::Error::empty)?;
        made.Map(0, None, Some(&mut at))?;
        crate::hostmem::committed(crate::hostmem::Pool::FrameGen, &heap, &made);
        // Zeroed, so a slot never written reads as no warp at all.
        std::ptr::write_bytes(at.cast::<u8>(), 0, bytes as usize);
        Ok((made, at as usize))
    }
}

impl Pass {
    fn new(device: &ID3D12Device) -> windows::core::Result<Pass> {
        let kind = D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV;
        let range = D3D12_DESCRIPTOR_RANGE {
            RangeType: D3D12_DESCRIPTOR_RANGE_TYPE_SRV,
            NumDescriptors: 1,
            BaseShaderRegister: 0,
            RegisterSpace: 0,
            OffsetInDescriptorsFromTableStart: D3D12_DESCRIPTOR_RANGE_OFFSET_APPEND,
        };
        let params = [
            D3D12_ROOT_PARAMETER {
                ParameterType: D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE,
                Anonymous: D3D12_ROOT_PARAMETER_0 {
                    DescriptorTable: D3D12_ROOT_DESCRIPTOR_TABLE { NumDescriptorRanges: 1, pDescriptorRanges: &range },
                },
                ShaderVisibility: D3D12_SHADER_VISIBILITY_PIXEL,
            },
            D3D12_ROOT_PARAMETER {
                ParameterType: D3D12_ROOT_PARAMETER_TYPE_CBV,
                Anonymous: D3D12_ROOT_PARAMETER_0 { Descriptor: D3D12_ROOT_DESCRIPTOR { ShaderRegister: 0, RegisterSpace: 0 } },
                ShaderVisibility: D3D12_SHADER_VISIBILITY_PIXEL,
            },
        ];
        let sampler = D3D12_STATIC_SAMPLER_DESC {
            Filter: D3D12_FILTER_MIN_MAG_MIP_LINEAR,
            AddressU: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
            AddressV: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
            AddressW: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
            ComparisonFunc: D3D12_COMPARISON_FUNC_NEVER,
            MaxLOD: f32::MAX,
            ShaderRegister: 0,
            RegisterSpace: 0,
            ShaderVisibility: D3D12_SHADER_VISIBILITY_PIXEL,
            ..Default::default()
        };
        let desc = D3D12_ROOT_SIGNATURE_DESC {
            NumParameters: params.len() as u32,
            pParameters: params.as_ptr(),
            NumStaticSamplers: 1,
            pStaticSamplers: &sampler,
            Flags: D3D12_ROOT_SIGNATURE_FLAG_NONE,
        };
        // SAFETY: the description points at live parameters, range and
        // sampler; the blob's bytes are used before it is dropped; plain
        // object creation.
        unsafe {
            let mut blob: Option<windows::Win32::Graphics::Direct3D::ID3DBlob> = None;
            D3D12SerializeRootSignature(&desc, D3D_ROOT_SIGNATURE_VERSION_1, &mut blob, None)?;
            let blob = blob.ok_or_else(windows::core::Error::empty)?;
            let bytes = std::slice::from_raw_parts(blob.GetBufferPointer().cast::<u8>(), blob.GetBufferSize());
            let root: ID3D12RootSignature = device.CreateRootSignature(0, bytes)?;
            let views: ID3D12DescriptorHeap = device.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                Type: kind,
                NumDescriptors: SLOTS as u32,
                Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
                NodeMask: 0,
            })?;
            let (constants, mapped) = upload(device, (SLOTS * SLOT_BYTES) as u64)?;
            let va = constants.GetGPUVirtualAddress();
            let mut matrices = Vec::new();
            if fw::ngx_asked() {
                for _ in 0..SLOTS {
                    matrices.push(upload(device, SLOT_BYTES as u64)?);
                }
            }
            let gate: ID3D12Fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE)?;
            Ok(Pass {
                cpu: views.GetCPUDescriptorHandleForHeapStart().ptr,
                gpu: views.GetGPUDescriptorHandleForHeapStart().ptr,
                step: device.GetDescriptorHandleIncrementSize(kind),
                views,
                root,
                constants,
                mapped,
                va,
                matrices,
                gate,
                made: Mutex::default(),
            })
        }
    }

    fn pipeline(&self, device: &ID3D12Device, format: DXGI_FORMAT) -> Option<ID3D12PipelineState> {
        let mut made = self.made.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((_, pipeline)) = made.iter().find(|m| m.0 == format.0) {
            return pipeline.clone();
        }
        let pipeline = match self.make(device, format) {
            Ok(p) => Some(p),
            Err(e) => {
                tracing::warn!(error = %e, format = format.0, "LARP_FRAME_WARP: no warp pipeline for this format (counted as failed)");
                None
            }
        };
        made.push((format.0, pipeline.clone()));
        pipeline
    }

    fn make(&self, device: &ID3D12Device, format: DXGI_FORMAT) -> windows::core::Result<ID3D12PipelineState> {
        use windows::core::s;
        let vs = super::compile(SOURCE, s!("corner"), s!("vs_5_1"))?;
        let ps = super::compile(SOURCE, s!("warp"), s!("ps_5_1"))?;
        let code = |bytes: &[u8]| D3D12_SHADER_BYTECODE { pShaderBytecode: bytes.as_ptr().cast(), BytecodeLength: bytes.len() };
        let mut blending = D3D12_BLEND_DESC::default();
        blending.RenderTarget[0].RenderTargetWriteMask = D3D12_COLOR_WRITE_ENABLE_ALL.0 as u8;
        let mut targets = [DXGI_FORMAT_UNKNOWN; 8];
        targets[0] = format;
        // SAFETY: the description points at live data through the call.
        unsafe {
            let desc = D3D12_GRAPHICS_PIPELINE_STATE_DESC {
                pRootSignature: std::mem::transmute_copy(&self.root),
                VS: code(&vs[..]),
                PS: code(&ps[..]),
                BlendState: blending,
                SampleMask: u32::MAX,
                RasterizerState: D3D12_RASTERIZER_DESC {
                    FillMode: D3D12_FILL_MODE_SOLID,
                    CullMode: D3D12_CULL_MODE_NONE,
                    DepthClipEnable: true.into(),
                    ..Default::default()
                },
                PrimitiveTopologyType: D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE,
                NumRenderTargets: 1,
                RTVFormats: targets,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                ..Default::default()
            };
            device.CreateGraphicsPipelineState(&desc)
        }
    }

    /// Writes `bytes` (at most a slot) into the constants' slot `slot`.
    fn write_constants(&self, slot: usize, k: &fw::Constants) {
        // SAFETY: a slot of our mapped upload buffer; 64 bytes of 256.
        unsafe {
            std::ptr::copy_nonoverlapping(k.as_ptr().cast::<u8>(), (self.mapped + slot * SLOT_BYTES) as *mut u8, size_of::<fw::Constants>());
        }
    }

    fn write_matrices(&self, slot: usize, m: &[f32; 32]) {
        if let Some((_, at)) = self.matrices.get(slot) {
            // SAFETY: our mapped upload buffer of 256 bytes; 128 written.
            unsafe { std::ptr::copy_nonoverlapping(m.as_ptr().cast::<u8>(), *at as *mut u8, 128) };
        }
    }
}

/// The presenting thread's state.
#[derive(Default)]
struct State {
    /// The warp lists, each with the submission it last flew as.
    lists: Vec<(HostList, u64)>,
    /// The target: texture, size, format, with unordered access.
    target: Option<(ID3D12Resource, [u32; 2], i32, bool)>,
    next_slot: usize,
    /// The submission each slot was last used by.
    slot_flown: [u64; SLOTS],
    next_gate: u64,
    ngx: Option<NgxFeature>,
    frame_id: u32,
    /// The warp's card time, every 8th warp (frontier's `GpuTimer`,
    /// framewarp.rs :1284-1386, GPL-3.0-or-later): `None` until made, `Some(None)`
    /// when it could not be.
    timer: Option<Option<Timer>>,
    /// Warps recorded (the timer's every 8th).
    warps: u64,
}

/// Two timestamps around the warp, resolved into a read-back buffer.
struct Timer {
    heap: ID3D12QueryHeap,
    readback: ID3D12Resource,
    /// Ticks a second of the graphics queue's clock.
    frequency: u64,
    /// The submission the last timed warp flew as (0: none waiting).
    flown: u64,
}

impl Timer {
    fn new(host: &Host) -> Option<Timer> {
        let desc = D3D12_QUERY_HEAP_DESC { Type: D3D12_QUERY_HEAP_TYPE_TIMESTAMP, Count: 2, NodeMask: 0 };
        let mut heap: Option<ID3D12QueryHeap> = None;
        let heap_props = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_READBACK, ..Default::default() };
        let buffer = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
            Width: 256,
            Height: 1,
            DepthOrArraySize: 1,
            MipLevels: 1,
            Format: DXGI_FORMAT_UNKNOWN,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
            ..Default::default()
        };
        let mut readback: Option<ID3D12Resource> = None;
        // SAFETY: plain creation of a query heap and a read-back buffer, and
        // a query of the queue's clock rate.
        let frequency = unsafe {
            host.device.CreateQueryHeap(&desc, &mut heap).ok()?;
            host.device
                .CreateCommittedResource(&heap_props, D3D12_HEAP_FLAG_NONE, &buffer, D3D12_RESOURCE_STATE_COPY_DEST, None, &mut readback)
                .ok()?;
            host.queues[crate::queues::GRAPHICS].GetTimestampFrequency().ok()?
        };
        (frequency > 0).then_some(Timer { heap: heap?, readback: readback?, frequency, flown: 0 })
    }

    /// The last timed warp's card time, once its submission has finished.
    fn collect(&mut self) {
        if self.flown == 0 || FINISHED.load(Ordering::Acquire) < self.flown {
            return;
        }
        self.flown = 0;
        let mut at = std::ptr::null_mut();
        // SAFETY: our read-back buffer, its list finished; 16 bytes read.
        unsafe {
            if self.readback.Map(0, None, Some(&mut at)).is_err() || at.is_null() {
                return;
            }
            let stamps = std::ptr::read_unaligned(at.cast::<[u64; 2]>());
            self.readback.Unmap(0, None);
            if stamps[1] > stamps[0] {
                let us = (stamps[1] - stamps[0]) as f64 * 1e6 / self.frequency as f64;
                fw::card_time(us as f32);
            }
        }
    }
}

impl State {
    /// The timer for this warp: every 8th, when none is waiting.
    fn timer_now(&mut self, host: &Host) -> Option<&mut Timer> {
        self.warps += 1;
        let timer = self.timer.get_or_insert_with(|| Timer::new(host)).as_mut()?;
        timer.collect();
        (self.warps % 8 == 0 && timer.flown == 0).then_some(timer)
    }
}

/// The timer's first stamp (before the warp) on `list`.
fn stamp_begin(timer: Option<&Timer>, list: &ID3D12GraphicsCommandList) {
    if let Some(t) = timer {
        // SAFETY: an open list of ours, our query heap.
        unsafe { list.EndQuery(&t.heap, D3D12_QUERY_TYPE_TIMESTAMP, 0) };
    }
}

/// The second stamp and the resolve into the read-back buffer.
fn stamp_end(timer: Option<&Timer>, list: &ID3D12GraphicsCommandList) {
    if let Some(t) = timer {
        // SAFETY: an open list of ours, our query heap and read-back buffer.
        unsafe {
            list.EndQuery(&t.heap, D3D12_QUERY_TYPE_TIMESTAMP, 1);
            list.ResolveQueryData(&t.heap, D3D12_QUERY_TYPE_TIMESTAMP, 0, 2, &t.readback, 0);
        }
    }
}

/// With frame generation (`LARP_FRAME_WARP_WITH_FG=1`): the warped picture
/// `target` (at rest in `REST`, of `size`) written over the HUD-less colour
/// the present tagged for DLSS-G (frontier's host.rs :14262-14283).
fn write_hudless(host: &Host, list: &ID3D12GraphicsCommandList, h: &crate::dlssfg::WarpHudless, target: &ID3D12Resource, size: [u32; 2], format: DXGI_FORMAT) -> bool {
    // SAFETY: an open list of ours; our target in its rest state; the
    // HUD-less colour of ours in its rest state, left there.
    unsafe {
        if h.stretched || h.window != size {
            list.ResourceBarrier(&[transition(&h.texture, h.rest, D3D12_RESOURCE_STATE_RENDER_TARGET)]);
            let drawn = crate::planes::record(host, list, &h.texture, h.window, format, target, format, false);
            list.ResourceBarrier(&[transition(&h.texture, D3D12_RESOURCE_STATE_RENDER_TARGET, h.rest)]);
            drawn
        } else {
            list.ResourceBarrier(&[transition(&h.texture, h.rest, D3D12_RESOURCE_STATE_COPY_DEST)]);
            list.CopyResource(&h.texture, target);
            list.ResourceBarrier(&[transition(&h.texture, D3D12_RESOURCE_STATE_COPY_DEST, h.rest)]);
            true
        }
    }
}

// SAFETY: D3D12 objects are free-threaded; the state is used by the
// presenting thread under its lock (the lists as the presenter's own are).
unsafe impl Send for State {}

static STATE: Mutex<Option<State>> = Mutex::new(None);

impl State {
    fn target(&mut self, host: &Host, size: [u32; 2], format: DXGI_FORMAT, uav: bool) -> Option<ID3D12Resource> {
        if let Some((t, s, f, u)) = self.target.as_ref()
            && *s == size
            && *f == format.0
            && (*u || !uav)
        {
            return Some(t.clone());
        }
        let mut flags = D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET;
        if uav {
            flags |= D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS;
        }
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
            Width: u64::from(size[0]),
            Height: size[1],
            DepthOrArraySize: 1,
            MipLevels: 1,
            Format: format,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Flags: flags,
            ..Default::default()
        };
        let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
        let mut made: Option<ID3D12Resource> = None;
        // SAFETY: plain creation of a texture.
        if let Err(e) = unsafe { host.device.CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &desc, REST, None, &mut made) } {
            tracing::warn!(error = %e, width = size[0], height = size[1], format = format.0, uav, "LARP_FRAME_WARP: the warp's target was not made");
            return None;
        }
        let made = made?;
        crate::hostmem::committed(crate::hostmem::Pool::FrameGen, &heap, &made);
        if let Some((old, ..)) = self.target.replace((made.clone(), size, format.0, uav)) {
            // Until the lists that use it have run.
            retire(old);
        }
        Some(made)
    }
}

// ------------------------------------------------------------- the gate

enum Aim {
    Ours { slot: usize, size: [u32; 2], recorded: fw::Constants },
    Ngx { slot: usize, drawn: fw::Drawn },
}

struct Job {
    title: ID3D12Fence,
    value: u64,
    gate: u64,
    frame: u64,
    aim: Aim,
    recorded_at: Instant,
}

fn aimer() -> Option<&'static Mutex<mpsc::Sender<Job>>> {
    static TX: OnceLock<Option<Mutex<mpsc::Sender<Job>>>> = OnceLock::new();
    TX.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<Job>();
        let spawned = std::thread::Builder::new().name("larp-frame-warp-aim".into()).spawn(move || {
            // SAFETY: an auto-reset event of our own.
            let event = unsafe { CreateEventW(None, false, false, None) }.ok();
            while let Ok(job) = rx.recv() {
                aim(job, event);
            }
        });
        match spawned {
            Ok(_) => Some(Mutex::new(tx)),
            Err(e) => {
                tracing::warn!(error = %e, "LARP_FRAME_WARP: no aiming thread; warps are aimed when recorded only");
                None
            }
        }
    })
    .as_ref()
}

/// The aimer's work for one warp: wait for the card to run the title's
/// frame, aim again, open the gate. The gate is opened on every path.
fn aim(job: Job, event: Option<windows::Win32::Foundation::HANDLE>) {
    // SAFETY: plain fence queries and waits on an event of ours. The event
    // is reused: a late set from a timed-out wait could end a wait early,
    // so the fence is read again on every wake.
    let reached = unsafe {
        let deadline = Instant::now() + Duration::from_millis(u64::from(GATE_MS));
        let mut ok = job.title.GetCompletedValue() >= job.value;
        if !ok
            && let Some(event) = event
            && job.title.SetEventOnCompletion(job.value, event).is_ok()
        {
            while !ok {
                let left = deadline.saturating_duration_since(Instant::now()).as_millis() as u32;
                if left == 0 {
                    break;
                }
                let _ = WaitForSingleObject(event, left);
                ok = job.title.GetCompletedValue() >= job.value;
            }
        }
        ok
    };
    if !reached {
        fw::count(fw::Z_GATE_TIMEOUT);
    }
    let at = Instant::now();
    if let Some(Some(pass)) = PASS.get() {
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| match &job.aim {
            Aim::Ours { slot, size, recorded } => {
                if let Some(k) = fw::late(job.frame, *size, recorded) {
                    pass.write_constants(*slot, &k);
                }
            }
            Aim::Ngx { slot, drawn } => {
                if let Some(m) = fw::late_ngx(job.frame, drawn) {
                    pass.write_matrices(*slot, &m);
                }
            }
        }));
        // SAFETY: our fence; a CPU-side signal.
        if unsafe { pass.gate.Signal(job.gate) }.is_err() {
            fw::count(fw::Z_FAILED);
        }
    }
    fw::gated(job.recorded_at.elapsed().as_micros() as u64, at.elapsed().as_micros() as u64);
}

// ------------------------------------------------------------- NVIDIA's runtime

/// NVIDIA's feature, made for one output size.
struct NgxFeature {
    handle: usize,
    params: usize,
    size: [u32; 2],
}

// SAFETY: NGX's handles, used under `crate::dlss::lock`.
unsafe impl Send for NgxFeature {}

/// Whether NVIDIA's runtime may be asked for: NGX ready, the file in one of
/// the layer's NGX model folders, of version 310.7 or newer. Found once;
/// `Err`: why not (said once; the mode then follows our own warp's rules).
fn ngx_ready() -> Result<(), &'static str> {
    static READY: OnceLock<Result<(), &'static str>> = OnceLock::new();
    *READY.get_or_init(|| {
        let found = ngx_check();
        match &found {
            Ok(line) => tracing::info!("LARP_FRAME_WARP: NVIDIA's late warp runtime: {line}; NGX is asked for feature 15"),
            Err(why) => tracing::warn!(
                "LARP_FRAME_WARP={}: NVIDIA's late warp runtime not used: {why}; our own rotation warp runs instead ({})",
                if fw::mode() == fw::Mode::Ngx { "ngx" } else { "ngx-verify" },
                if fw::mode() == fw::Mode::Ngx { "as LARP_FRAME_WARP=1" } else { "as LARP_FRAME_WARP=verify" }
            ),
        }
        found.map(|_| ()).map_err(|why| &*Box::leak(why.into_boxed_str()))
    })
}

/// The folders NGX searches for feature files in this process: the layer's
/// model folder (`LARP_DLSS_PATH`) and, with Streamline up, its folder.
fn ngx_folders() -> Vec<std::path::PathBuf> {
    let mut folders = Vec::new();
    if let Some(p) = std::env::var_os("LARP_DLSS_PATH").filter(|p| !p.is_empty()) {
        folders.push(std::path::PathBuf::from(p));
    }
    if crate::skodar::ready() || crate::slfg::live() {
        match std::env::var_os("LARP_STREAMLINE_DIR").filter(|p| !p.is_empty()) {
            Some(p) => folders.push(std::path::PathBuf::from(p)),
            None => {
                if let Some(dir) = std::env::current_exe().ok().and_then(|e| e.parent().map(|d| d.join("streamline"))) {
                    folders.push(dir);
                }
            }
        }
    }
    folders
}

/// The file version in a PE file's version resource (`VS_FIXEDFILEINFO`,
/// found by its signature): read as bytes, nothing loaded.
fn file_version(bytes: &[u8]) -> Option<[u32; 4]> {
    let at = bytes.windows(4).position(|w| *w == [0xBD, 0x04, 0xEF, 0xFE])?;
    let word = |o: usize| bytes.get(at + o..at + o + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    let (ms, ls) = (word(8)?, word(12)?);
    Some([ms >> 16, ms & 0xffff, ls >> 16, ls & 0xffff])
}

fn ngx_check() -> Result<String, String> {
    if crate::dlss::ngx().is_none() {
        return Err("NGX is not ready in this run (the layer's DLSS upscaling did not start)".to_owned());
    }
    let folders = ngx_folders();
    let Some(path) = folders.iter().map(|f| f.join("nvngx_latewarp.dll")).find(|p| p.is_file()) else {
        return Err(format!("nvngx_latewarp.dll is in none of the layer's NGX folders ({folders:?})"));
    };
    let bytes = std::fs::read(&path).map_err(|e| format!("{} could not be read ({e})", path.display()))?;
    let Some(v) = file_version(&bytes) else {
        return Err(format!("{} has no version resource", path.display()));
    };
    if (v[0], v[1]) < NGX_LEAST_VERSION {
        return Err(format!("{} is version {}.{}.{}.{}, older than {}.{}", path.display(), v[0], v[1], v[2], v[3], NGX_LEAST_VERSION.0, NGX_LEAST_VERSION.1));
    }
    Ok(format!("{} version {}.{}.{}.{} ({} bytes)", path.display(), v[0], v[1], v[2], v[3], bytes.len()))
}

/// NVIDIA's runtime refused for the rest of the run (feature not made).
static NGX_GAVE_UP: OnceLock<String> = OnceLock::new();

fn cstr(s: &str) -> CString {
    CString::new(s).unwrap_or_default()
}

/// Makes (or makes again, for another size) NVIDIA's feature on `list`.
fn ngx_feature<'a>(state: &'a mut State, list: &ID3D12GraphicsCommandList, size: [u32; 2]) -> Option<&'a NgxFeature> {
    let ngx = crate::dlss::ngx()?;
    if state.ngx.as_ref().is_some_and(|f| f.size != size) {
        // Released only with nothing in flight.
        settle_now(WHY_SYNC);
        if let Some(old) = state.ngx.take() {
            let _one = crate::dlss::lock();
            // SAFETY: NGX's handle and map, the card idle.
            unsafe {
                (ngx.release)(old.handle as *mut c_void);
                (ngx.destroy)(old.params as *mut crate::dlss::Params);
            }
        }
    }
    if state.ngx.is_none() {
        let _one = crate::dlss::lock();
        let mut params = std::ptr::null_mut();
        // SAFETY: the export; it writes the map's pointer.
        let result = unsafe { (ngx.allocate)(&mut params) };
        if !crate::dlss::succeeded(result) || params.is_null() {
            let _ = NGX_GAVE_UP.set(format!("NGX gave no parameter map ({result:#x})"));
            return None;
        }
        let map = crate::dlss::Map { params, layout: ngx.layout };
        map.set_u32(c"CreationNodeMask", 1);
        map.set_u32(c"VisibilityNodeMask", 1);
        map.set_u32(c"Latewarp.Output.Width", size[0]);
        map.set_u32(c"Latewarp.Output.Height", size[1]);
        let mut handle = std::ptr::null_mut();
        // SAFETY: an open list of ours, a map of the core's and its out pointer.
        let result = unsafe { (ngx.create)(list.as_raw(), NGX_FEATURE_LATEWARP, params, &mut handle) };
        if !crate::dlss::succeeded(result) || handle.is_null() {
            // SAFETY: a map from `allocate`.
            unsafe { (ngx.destroy)(params) };
            let _ = NGX_GAVE_UP.set(format!("NGX refused to make feature 15 ({result:#x})"));
            return None;
        }
        tracing::info!(width = size[0], height = size[1], "LARP_FRAME_WARP: NVIDIA's late warp feature (NGX 15) made");
        state.ngx = Some(NgxFeature { handle: handle as usize, params: params as usize, size });
    }
    state.ngx.as_ref()
}

/// Records NVIDIA's warp of `colour` into `output` on `list`; false if
/// NGX refused the evaluate.
#[allow(clippy::too_many_arguments)]
fn ngx_evaluate(
    feature: &NgxFeature,
    list: &ID3D12GraphicsCommandList,
    colour: &ID3D12Resource,
    depth: &ID3D12Resource,
    render: [u32; 2],
    output: &ID3D12Resource,
    size: [u32; 2],
    m: &fw::NgxMatrices,
    buffer: &ID3D12Resource,
    depth_inverted: bool,
    frame_id: u32,
) -> bool {
    let Some(ngx) = crate::dlss::ngx() else { return false };
    let _one = crate::dlss::lock();
    let map = crate::dlss::Map { params: feature.params as *mut crate::dlss::Params, layout: ngx.layout };
    let subrect = |key: &str, w: u32, h: u32| {
        map.set_u32(&cstr(&format!("{key}.Subrect.Base.X")), 0);
        map.set_u32(&cstr(&format!("{key}.Subrect.Base.Y")), 0);
        map.set_u32(&cstr(&format!("{key}.Subrect.Width")), w);
        map.set_u32(&cstr(&format!("{key}.Subrect.Height")), h);
    };
    // The HUD is not in the picture (the planes go over the result): no
    // back buffer, UI layer or no-warp mask; no motion vectors.
    map.set_resource(c"Latewarp.HudlessColor", colour.as_raw());
    map.set_resource(c"Depth", depth.as_raw());
    map.set_resource(c"MotionVectors", std::ptr::null_mut());
    map.set_resource(c"Latewarp.Backbuffer", std::ptr::null_mut());
    map.set_resource(c"Latewarp.UIColorAlpha", std::ptr::null_mut());
    map.set_resource(c"Latewarp.NoWarpMask", std::ptr::null_mut());
    map.set_resource(c"Output", output.as_raw());
    subrect("Latewarp.HudlessColor", size[0], size[1]);
    subrect("Latewarp.Depth", render[0], render[1]);
    subrect("Latewarp.Output", size[0], size[1]);
    subrect("Latewarp.Backbuffer", size[0], size[1]);
    subrect("Latewarp.UIColorAlpha", size[0], size[1]);
    subrect("Latewarp.NoWarpMask", 0, 0);
    // The card reads the buffer when it runs the warp (the gate's late aim);
    // the four matrices are copied by the runtime during this call.
    map.set_pointer(c"Latewarp.MatrixBuffer", buffer.as_raw());
    let mats = [m.target_w2v, m.target_v2c, m.drawn_w2v, m.drawn_v2c];
    map.set_pointer(c"Latewarp.WorldToViewMatrix", mats[0].as_ptr() as *mut c_void);
    map.set_pointer(c"Latewarp.ViewToClipMatrix", mats[1].as_ptr() as *mut c_void);
    map.set_pointer(c"Latewarp.PrevRenderedWorldToViewMatrix", mats[2].as_ptr() as *mut c_void);
    map.set_pointer(c"Latewarp.PrevRenderedViewToClipMatrix", mats[3].as_ptr() as *mut c_void);
    map.set_u32(c"Latewarp.DepthInverted", u32::from(depth_inverted));
    map.set_u32(c"Latewarp.EvalFlags", 0);
    map.set_u32(c"Latewarp.UsePremultiplyUIAlpha", 0);
    map.set_u32(c"Latewarp.IsRenderedFrame", 0);
    map.set_u32(c"Latewarp.FrameID", frame_id);
    // SAFETY: an open list of ours, the feature's handle and its map; every
    // pointer named lives through the call.
    let result = unsafe {
        (ngx.evaluate)(list.as_raw(), feature.handle as *const c_void, feature.params as *const crate::dlss::Params, std::ptr::null())
    };
    crate::dlss::succeeded(result)
}

// ------------------------------------------------------------- the present

/// At the present of `frame` (its Reflex tick), the title's picture `shown`
/// of `size`, the swap chain's `format`, after the frame generation step:
/// the ledger's figures (every mode), and in verify / live the warp on its
/// own list, sent now. `Some(target)`: live, the picture the present's copy
/// takes in place of `shown`; `None`: the copy goes on as always.
pub(super) fn present(
    host: &Host,
    shown: &crate::resource::HostTexture,
    frame: u64,
    size: [u32; 2],
    format: DXGI_FORMAT,
    read_now: bool,
    over: usize,
) -> Option<ID3D12Resource> {
    // Visix: the mouse ledger is keyed by the Reflex number of the tick that built the frame, which is
    // the number Reflex gives this present (`crate::reflex::presenting`); the host's own count is not it.
    let frame = match crate::reflex::presenting() {
        0 => frame,
        n => n,
    };
    let planned = fw::present(frame, size);
    let mode = fw::mode();
    if mode == fw::Mode::Report {
        return None;
    }
    let live = fw::live();
    if read_now {
        fw::count(fw::C_SKIP_READ_NOW);
        return None;
    }
    if !late() {
        fw::count(fw::C_SKIP_NOT_AHEAD);
        return None;
    }
    let fg = crate::dlssfg::generated_each() != 0;
    // `LARP_FRAME_WARP_WITH_FG=1` (BUILD-FRAME-WARP-FG-13DEC, frontier's
    // form): live with frame generation on warps the title's own frame at
    // its present and writes the warped picture over the HUD-less colour
    // DLSS-G was tagged with (kept until the present), so the generated
    // frames are made from the picture shown; they are not warped
    // themselves. Live, with or without frame generation: no warp without
    // a separate HUD plane (the HUD would move) and none for a still turn.
    if live && (!fg || fw::with_fg()) {
        if over == 0 {
            fw::count(fw::C_SKIP_NO_PLANES);
            return None;
        }
        if planned.still {
            fw::count(fw::C_SKIP_STILL);
            return None;
        }
    }
    let hudless = if live && fg && fw::with_fg() {
        match crate::dlssfg::take_warp_hudless() {
            Some(h) => Some(h),
            None => {
                fw::count(fw::C_SKIP_NO_HUDLESS);
                return None;
            }
        }
    } else {
        None
    };
    if live && fg && !fw::with_fg() {
        static SAID: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        if !SAID.swap(true, Ordering::Relaxed) {
            tracing::warn!(
                "LARP_FRAME_WARP=1/ngx refused while frame generation is on (presents shown un-warped, counted as \
                 refused_fg; frame generation is left as it is): the generated pictures are presented by \
                 Streamline on its own swap chain, which no code of the layer sees, and warping the real frame \
                 before DLSS-G would tear its interpolation; warping every shown picture needs a wrapper of the \
                 native swap chain under Streamline, not built (BUILD-FRAME-WARP-12DEC section 5); \
                 LARP_FRAME_WARP_WITH_FG=1 warps the real frame and its HUD-less tag instead \
                 (BUILD-FRAME-WARP-FG-13DEC); said once"
            );
        }
        fw::count(fw::C_REFUSED_FG);
        return None;
    }
    if live && !planned.fov_known {
        fw::count(fw::C_REFUSED_NO_FOV);
        return None;
    }
    let Some(pass) = pass(&host.device) else {
        fw::count(fw::Z_FAILED);
        return None;
    };
    // NVIDIA's runtime where asked for, there, and the frame has its inputs.
    let ngx_on = fw::ngx_asked() && ngx_ready().is_ok() && NGX_GAVE_UP.get().is_none();
    let inputs = if fw::ngx_asked() { crate::dlssfg::take_warp_inputs() } else { None };
    let drawn = inputs.as_ref().and_then(|i| i.camera.map(|camera| fw::Drawn { camera, depth_inverted: i.depth_inverted }));
    let ngx_m =
        if ngx_on { drawn.as_ref().and_then(|d| fw::ngx_matrices(d, planned.heading, planned.pitch, planned.radius)) } else { None };
    let use_ngx = ngx_on && inputs.is_some() && ngx_m.is_some();
    if fw::ngx_asked() && !use_ngx {
        fw::count(fw::C_NGX_FALLBACK);
    }
    if use_ngx {
        return ngx_present(host, pass, shown, frame, size, format, live, planned, inputs, drawn, ngx_m, hudless);
    }
    let Some(pipeline) = pass.pipeline(&host.device, format) else {
        fw::count(fw::Z_FAILED);
        return None;
    };
    let mut state = STATE.lock().unwrap_or_else(|e| e.into_inner());
    let st = state.get_or_insert_with(State::default);
    let Some(target) = st.target(host, size, format, fw::ngx_asked()).or_else(|| st.target(host, size, format, false)) else {
        fw::count(fw::Z_FAILED);
        return None;
    };
    let slot = st.next_slot;
    st.next_slot = (slot + 1) % SLOTS;
    if st.slot_flown[slot] > FINISHED.load(Ordering::Acquire) {
        fw::count(fw::Z_SLOT_BUSY);
    }
    pass.write_constants(slot, &planned.constants);
    fw::recorded(&planned.constants);
    let Some(i) = list_slot(st) else {
        fw::count(fw::Z_FAILED);
        return None;
    };
    let timing = st.timer_now(host).is_some();
    let copy = &st.lists[i].0;
    copy.reset();
    let list = &copy.list;
    crate::cardzones::layer(list, false, if live { "layer: frame warp" } else { "layer: frame warp (verify, never shown)" });
    let timer = if timing { st.timer.as_ref().and_then(Option::as_ref) } else { None };
    stamp_begin(timer, list);
    let (read, unread) = crate::barriers::bracket(shown, crate::barriers::ACCESS_SHADER_RESOURCE);
    crate::barriers::record_textures(list, &read);
    let view = D3D12_SHADER_RESOURCE_VIEW_DESC {
        Format: format,
        ViewDimension: D3D12_SRV_DIMENSION_TEXTURE2D,
        Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
        Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 { Texture2D: D3D12_TEX2D_SRV { MostDetailedMip: 0, MipLevels: 1, ..Default::default() } },
    };
    let cpu = D3D12_CPU_DESCRIPTOR_HANDLE { ptr: pass.cpu + slot * pass.step as usize };
    let gpu = D3D12_GPU_DESCRIPTOR_HANDLE { ptr: pass.gpu + (slot as u64) * u64::from(pass.step) };
    let rtv = host.rtv(0, Some(&target), None);
    // SAFETY: an open list of ours; a slot of our heap; live resources and
    // objects (the pass's for the process, the target retired after use).
    unsafe {
        list.ResourceBarrier(&[transition(&target, REST, D3D12_RESOURCE_STATE_RENDER_TARGET)]);
        host.device.CreateShaderResourceView(&shown.texture, Some(&view), cpu);
        crate::shows::wrote(cpu, Some(&shown.texture), "as the frame warp's view of the picture");
        list.SetDescriptorHeaps(&[Some(pass.views.clone())]);
        list.SetGraphicsRootSignature(&pass.root);
        list.SetPipelineState(&pipeline);
        list.SetGraphicsRootDescriptorTable(0, gpu);
        list.SetGraphicsRootConstantBufferView(1, pass.va + (slot * SLOT_BYTES) as u64);
        list.OMSetRenderTargets(1, Some(&rtv), false, None);
        list.RSSetViewports(&[D3D12_VIEWPORT { TopLeftX: 0.0, TopLeftY: 0.0, Width: size[0] as f32, Height: size[1] as f32, MinDepth: 0.0, MaxDepth: 1.0 }]);
        list.RSSetScissorRects(&[RECT { left: 0, top: 0, right: size[0] as i32, bottom: size[1] as i32 }]);
        list.IASetPrimitiveTopology(windows::Win32::Graphics::Direct3D::D3D_PRIMITIVE_TOPOLOGY(4));
        list.DrawInstanced(3, 1, 0, 0);
        list.ResourceBarrier(&[transition(&target, D3D12_RESOURCE_STATE_RENDER_TARGET, REST)]);
    }
    crate::barriers::record_textures(list, &unread);
    // With frame generation: the HUD-less tag gets the warped picture too.
    let written = hudless.as_ref().is_some_and(|h| write_hudless(host, list, h, &target, size, format));
    stamp_end(timer, list);
    crate::cardzones::layer_close(list);
    copy.close();
    let aim = Aim::Ours { slot, size, recorded: planned.constants };
    let flown = send(host, pass, st, i, frame, aim);
    st.slot_flown[slot] = flown;
    if timing && let Some(Some(t)) = st.timer.as_mut() {
        t.flown = flown;
    }
    if let Some(inputs) = inputs {
        retire(inputs);
    }
    finish(live, fg, target, hudless, written)
}

/// NVIDIA's warp on its own list, sent now (as [`present`]'s draw).
#[allow(clippy::too_many_arguments)]
fn ngx_present(
    host: &Host,
    pass: &'static Pass,
    shown: &crate::resource::HostTexture,
    frame: u64,
    size: [u32; 2],
    format: DXGI_FORMAT,
    live: bool,
    planned: fw::Planned,
    inputs: Option<crate::dlssfg::WarpInputs>,
    drawn: Option<fw::Drawn>,
    m: Option<fw::NgxMatrices>,
    hudless: Option<crate::dlssfg::WarpHudless>,
) -> Option<ID3D12Resource> {
    let (Some(inputs), Some(drawn), Some(m)) = (inputs, drawn, m) else { return None };
    let fg = crate::dlssfg::generated_each() != 0;
    let mut state = STATE.lock().unwrap_or_else(|e| e.into_inner());
    let st = state.get_or_insert_with(State::default);
    let timing = st.timer_now(host).is_some();
    let Some(target) = st.target(host, size, format, true) else {
        let _ = NGX_GAVE_UP.set("the warp's target could not be made with unordered access in this format".to_owned());
        fw::count(fw::Z_FAILED);
        retire(inputs);
        return None;
    };
    let slot = st.next_slot;
    st.next_slot = (slot + 1) % SLOTS;
    if st.slot_flown[slot] > FINISHED.load(Ordering::Acquire) {
        fw::count(fw::Z_SLOT_BUSY);
    }
    pass.write_matrices(slot, &m.buffer);
    fw::recorded(&planned.constants);
    let Some(i) = list_slot(st) else {
        fw::count(fw::Z_FAILED);
        retire(inputs);
        return None;
    };
    st.frame_id = st.frame_id.wrapping_add(1);
    let frame_id = st.frame_id;
    st.lists[i].0.reset();
    let list = st.lists[i].0.list.clone();
    crate::cardzones::layer(&list, false, if live { "layer: frame warp (NVIDIA)" } else { "layer: frame warp (NVIDIA, verify, never shown)" });
    let (read, unread) = crate::barriers::bracket(shown, crate::barriers::ACCESS_SHADER_RESOURCE);
    crate::barriers::record_textures(&list, &read);
    if timing {
        stamp_begin(st.timer.as_ref().and_then(Option::as_ref), &list);
    }
    // SAFETY: an open list of ours; our target in its rest state.
    unsafe { list.ResourceBarrier(&[transition(&target, REST, D3D12_RESOURCE_STATE_UNORDERED_ACCESS)]) };
    let evaluated = match ngx_feature(st, &list, size) {
        Some(feature) => {
            let ok = ngx_evaluate(
                feature,
                &list,
                &shown.texture,
                inputs.depth(),
                inputs.render,
                &target,
                size,
                &m,
                &pass.matrices[slot].0,
                drawn.depth_inverted,
                frame_id,
            );
            if !ok {
                fw::count(fw::Z_NGX_EVAL);
            }
            ok
        }
        None => {
            if let Some(why) = NGX_GAVE_UP.get() {
                tracing::warn!("LARP_FRAME_WARP: NVIDIA's late warp feature not made: {why}; our own rotation warp runs from now on");
            }
            false
        }
    };
    // SAFETY: as above.
    unsafe { list.ResourceBarrier(&[transition(&target, D3D12_RESOURCE_STATE_UNORDERED_ACCESS, REST)]) };
    crate::barriers::record_textures(&list, &unread);
    // With frame generation: the HUD-less tag gets the warped picture too
    // (only when the evaluate went through: else the target holds no warp).
    let written = evaluated && hudless.as_ref().is_some_and(|h| write_hudless(host, &list, h, &target, size, format));
    if timing {
        stamp_end(st.timer.as_ref().and_then(Option::as_ref), &list);
    }
    crate::cardzones::layer_close(&list);
    st.lists[i].0.close();
    let flown = send(host, pass, st, i, frame, Aim::Ngx { slot, drawn });
    st.slot_flown[slot] = flown;
    if timing && let Some(Some(t)) = st.timer.as_mut() {
        t.flown = flown;
    }
    retire(inputs);
    if !evaluated {
        // (The target holds no warp: nothing of it is shown this frame.)
        fw::count(fw::C_NGX_FALLBACK);
        if let Some(h) = hudless {
            retire(h.texture);
        }
        return None;
    }
    fw::count(fw::C_NGX_WARPS);
    finish(live, fg, target, hudless, written)
}

/// A list of the ring whose last flight has finished, or a new one.
fn list_slot(st: &mut State) -> Option<usize> {
    let finished = FINISHED.load(Ordering::Acquire);
    if let Some(i) = st.lists.iter().position(|(_, flown)| *flown <= finished) {
        return Some(i);
    }
    let host = super::host()?;
    let list = host.new_list().ok()?;
    list.close();
    st.lists.push((list, 0));
    Some(st.lists.len() - 1)
}

/// Sends list `i` behind the gate (the aimer told first), and returns the
/// submission it flew as (0: not sent).
fn send(host: &Host, pass: &'static Pass, st: &mut State, i: usize, frame: u64, aim: Aim) -> u64 {
    let gated = fw::gate_on() && aimer().is_some();
    if gated {
        st.next_gate += 1;
        let g = st.next_gate;
        let title = host.fences[crate::queues::GRAPHICS].clone();
        let value = host.signalled[crate::queues::GRAPHICS].load(Ordering::Acquire);
        let job = Job { title, value, gate: g, frame, aim, recorded_at: Instant::now() };
        let told = aimer().is_some_and(|tx| tx.lock().unwrap_or_else(|e| e.into_inner()).send(job).is_ok());
        // SAFETY: our queue and fence. If the aimer was not told, the gate
        // is opened here first, so the wait is met at once.
        unsafe {
            if !told {
                let _ = pass.gate.Signal(g);
            }
            if host.queues[crate::queues::GRAPHICS].Wait(&pass.gate, g).is_err() {
                fw::count(fw::C_UNGATED);
            } else if told {
                fw::count(fw::C_GATED);
            } else {
                fw::count(fw::C_UNGATED);
            }
        }
    } else {
        fw::count(fw::C_UNGATED);
    }
    let flown = host.execute_own(&st.lists[i].0);
    if flown == 0 {
        fw::count(fw::Z_FAILED);
    }
    st.lists[i].1 = flown;
    fw::count(fw::C_WARPS);
    fw::warped();
    flown
}

/// What the present's copy takes: the target in live, nothing in verify.
/// With frame generation (`LARP_FRAME_WARP_WITH_FG=1`) the HUD-less tag
/// must have been written over (`written`), else must-be-zero
/// `hudless_mismatch` and the old picture is shown.
fn finish(
    live: bool,
    fg: bool,
    target: ID3D12Resource,
    hudless: Option<crate::dlssfg::WarpHudless>,
    written: bool,
) -> Option<ID3D12Resource> {
    if let Some(h) = hudless {
        // Until the warp's list has run.
        retire(h.texture);
    }
    if !live {
        return None;
    }
    if fg {
        if !fw::with_fg() {
            fw::count(fw::Z_FG_LIVE);
        } else if !written {
            // DLSS-G would generate from a scene other than the one shown.
            fw::count(fw::Z_HUDLESS_MISMATCH);
            return None;
        } else {
            fw::count(fw::C_HUDLESS_WRITTEN);
            fw::count(fw::C_FG_WARPED);
        }
    }
    fw::count(fw::C_SHOWN);
    Some(target)
}
