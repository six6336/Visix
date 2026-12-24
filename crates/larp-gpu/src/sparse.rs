//! Buffers whose card memory follows their use: ray tracing's structure memory and positions'
//! pool (`crate::rt`) and the buffers of streamed geometry's pieces (`crate::pieces`), named by
//! addresses that must not change but used in a part of their size.
//!
//! A [`Sparse`] is a D3D12 reserved buffer (`CreateReservedResource`): its address range is its
//! whole size, and card memory is mapped into it chunk by chunk, a chunk a whole number of
//! 64 KiB tiles (`ID3D12CommandQueue::UpdateTileMappings`, whose ranges count "in tiles (not
//! bytes)"; a reserved resource may "have tiles from multiple heaps"). The memory of a chunk is
//! a piece of a heap of `crate::heaps` (kind `Card`, [`crate::heaps::Tiles`]), counted in the
//! memory account (`crate::hostmem`, the pool of the buffer's [`Class`]) while the chunk holds
//! it and back in the heaps when it does not. A buffer's layout is row-major, reserved or not, so its bytes
//! are where a whole buffer's are.
//!
//! Reserved resources need tiled resources tier 1 (`D3D12_FEATURE_D3D12_OPTIONS`); below it
//! they "cannot be used, not even for buffers". There, or where the creation fails,
//! [`Sparse::new`] makes nothing and the caller makes the buffer whole.
//!
//! "Mappings start off all NULL when a resource is initially created", and on tier 1 "GPU
//! reads or writes to NULL mappings are undefined": nothing may touch a chunk that is not
//! mapped. So what uses bytes of a buffer holds a [`Span`] of them ([`Sparse::span`]): each
//! chunk it touches counts one more user, and a chunk with no memory takes its piece then, at
//! the call, so that a want of heap memory is known where the work can still be refused. The
//! span's drop counts the users down. A chunk is unmapped (no memory), taken (its piece, the
//! mapping not yet on a queue) or mapped. A taken chunk whose users go to none gives its piece
//! back at once: nothing on a queue maps it. A mapped chunk with no user for [`IDLE_US`] is
//! unmapped: a structure freed and another built in its place a frame later costs no queue
//! operation.
//!
//! Acceleration structures (the ray-tracing specification, "Acceleration structure memory
//! restrictions"): "if a tile is ever mapped into an ASB and a non-ASB simultaneously ... this
//! is an error", so a piece is in one buffer at a time: it goes back to the heaps only after
//! its mapping to NULL has run ([`send`]), and a buffer that ends maps its chunks to NULL
//! before its pieces go. "Mapping a tile into or out of an acceleration structure invalidates
//! that tile's contents": a chunk is mapped before the first build into it, and unmapped only
//! with no user, so with no structure that lies in it.
//!
//! The queue operations ([`send`], from `Host::submit` beside the layer's other sends, ahead of
//! the submission's lists and under the submission lock): every taken chunk is mapped, on the
//! graphics queue, the send marked so that every compute submission from here on goes behind
//! it; every chunk to be unmapped is mapped to NULL there, behind every compute flight in the
//! air, and its piece goes back once the submission has finished (`crate::host::retire`). All
//! of a buffer's mappings go to the one queue, so they run in the order they were decided. A
//! span taken while a list is recorded has its chunks mapped at the start of the next
//! submission, whichever it is, ahead of that submission's lists; the list is submitted then or
//! later, behind the mapping in the graphics queue's order or by the compute queue's wait for
//! the sends.
//!
//! The pieces' buffers ([`Class::Geometry`]) are written from the copy queue (a piece's bytes
//! going up, `Host::pieces_send`), which nothing above orders against the graphics queue. So
//! every send that maps a chunk of theirs is followed by a signal of a fence of its own on the
//! graphics queue (`Host::geometry_tiles_sent`), and the copy queue waits for it before the
//! copies of that submission or any later one (`Host::copies_behind_tiles`): a copy into a
//! piece runs with the piece's chunks mapped. An unmapping needs no such wait: a chunk is
//! unmapped only when no piece holds it, and one a piece takes after that is mapped anew, behind
//! the unmapping on the same queue. A copy queued for a piece released since
//! may run with its chunk unmapped, and is dropped there: such a buffer is reserved only from
//! tier 2, where "writes to NULL mappings are discarded" and reads of them give zeros (a read
//! rounded up past a piece's end may reach a chunk with no memory).
//!
//! Lock order: [`SPARSE`] is taken under any of `crate::rt`'s locks (a span dropped with a
//! structure's record, a range of the positions' pool, what a top level holds or what a heap
//! slot shows, under the lock of what held it) and under `crate::pieces`' state (a piece's
//! span taken and dropped), never before one; under it only the heaps'
//! lock is taken (a chunk's piece taken or given back), and under that the list of what was
//! made (`crate::made`, a new heap). The submission lock is held around
//! [`send`] and never taken under [`SPARSE`]; nothing is retired under it.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC;
use windows::core::Interface;

/// D3D12's tile.
const TILE: u64 = D3D12_TILED_RESOURCE_TILE_SIZE_IN_BYTES as u64;

/// How long a mapped chunk stands with no user before it is unmapped, in microseconds.
const IDLE_US: u64 = 2_000_000;
/// The same while the card's use is at or past the layer's target (after VCRR 0.4.0, which does
/// so past the budget): what stands idle goes back to textures sooner.
const PRESSURE_IDLE_US: u64 = 500_000;

/// [`IDLE_US`], or [`PRESSURE_IDLE_US`] with no `room` on the card under the target.
/// `LARP_IDLE_UNMAP_FAST=0` keeps the first.
fn idle_us(room: Option<u64>) -> u64 {
    static ON: std::sync::LazyLock<bool> =
        std::sync::LazyLock::new(|| std::env::var("LARP_IDLE_UNMAP_FAST").map_or(true, |v| v.trim() != "0"));
    if room == Some(0) && *ON { PRESSURE_IDLE_US } else { IDLE_US }
}

/// How long a twin's memory stands with no user before some go, and which go then: all idle for
/// the second time. (Unmapping waits for the compute queue's work in the air, so they go together
/// and seldom.)
const TWIN_IDLE_US: [u64; 2] = [5_000_000, 3_000_000];

/// Whether twins idle since `front` (the oldest) are to go now, and if so those idle since when.
fn twins_go(front: Option<u64>, now: u64) -> Option<u64> {
    (front? + TWIN_IDLE_US[0] <= now).then(|| now - TWIN_IDLE_US[1])
}

/// Whether depth textures' colour twins have card memory only while they are used: on a card under
/// 10 GB, not AMD's. `LARP_TWIN_TILES=0`: whole from the start, as before.
fn twins_follow_use(host: &crate::host::Host) -> bool {
    static ON: std::sync::LazyLock<bool> =
        std::sync::LazyLock::new(|| std::env::var("LARP_TWIN_TILES").map_or(true, |v| v.trim() != "0"));
    *ON && crate::heaps::small_card(host.adapter_memory()) && !host.is_amd() && !crate::host::on_wine()
}

/// Depth textures' twins, for `crate::hostmem`'s line: how many are mapped where they are used,
/// their bytes and those with memory now, mappings and unmappings since the start.
pub(crate) fn twins_line() -> String {
    let at = |a: &[AtomicU64; CLASSES]| a[Class::Twins as usize].load(Ordering::Relaxed);
    if at(&BUFFERS) == 0 {
        return String::new();
    }
    format!(
        "; depth textures' twins: {} of {} MB, {} MB of it with memory now, mapped {} times and unmapped {} since the start, \
         {} left the shaders' layout before they were seen to enter it, {} of them with what they held lost",
        at(&BUFFERS),
        at(&RESERVED) >> 20,
        at(&HELD) >> 20,
        TWINS_MOVED[0].load(Ordering::Relaxed),
        TWINS_MOVED[1].load(Ordering::Relaxed),
        TWINS_MOVED[2].load(Ordering::Relaxed),
        TWINS_MOVED[3].load(Ordering::Relaxed),
    )
}

/// Twins mapped and unmapped since the start, and barriers out of the unordered access layout for
/// a twin none of whose subresources was known to be in it (lists are recorded in any order), and
/// those of them that found the twin with no memory and none into it near.
static TWINS_MOVED: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];

/// What a twin held was gone when the title took the depth texture out of the layout.
pub(crate) fn twin_lost() {
    if TWINS_MOVED[3].fetch_add(1, Ordering::Relaxed) == 0 {
        tracing::warn!(
            "a depth texture's twin had no memory when the title was done writing it: it keeps its memory from now on \
             (LARP_TWIN_TILES=0 keeps all from the start; said once, counted)"
        );
    }
}

/// A barrier took a twin out of the unordered access layout it was not known to be in.
pub(crate) fn twin_left_unseen() {
    TWINS_MOVED[2].fetch_add(1, Ordering::Relaxed);
}

/// The bytes of chunks streamed geometry's buffers hold, for `crate::hostmem`'s line.
pub(crate) fn geometry_held() -> u64 {
    HELD[Class::Geometry as usize].load(Ordering::Relaxed)
}

/// Chunks of streamed geometry's buffers mapped and unmapped since the start, for
/// `crate::hostmem`'s line.
pub(crate) fn geometry_moved() -> [u64; 2] {
    TOTAL.each_ref().map(|n| n.load(Ordering::Relaxed))
}

static TOTAL: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

/// What a buffer is for, for the counts.
#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(usize)]
pub(crate) enum Class {
    /// The positions' pool.
    Positions = 0,
    /// The title's structure memory.
    Structures = 1,
    /// The buffers of streamed geometry's pieces.
    Geometry = 2,
    /// The colour twins of depth textures (`crate::resource::Twin`): textures, each of one chunk
    /// ([`Sparse::texture`]).
    Twins = 3,
}

/// How many [`Class`]es there are.
const CLASSES: usize = 4;

impl Class {
    /// The pool of the memory account its chunks' memory is counted in.
    fn pool(self) -> crate::hostmem::Pool {
        match self {
            Class::Positions | Class::Structures => crate::hostmem::Pool::RayTracing,
            Class::Geometry => crate::hostmem::Pool::Geometry,
            Class::Twins => crate::hostmem::Pool::Textures,
        }
    }

    /// The least tiled resources tier a buffer of it is reserved at: where nothing touches a
    /// chunk that is not mapped, the first; where a read or a late write may (module comment,
    /// the pieces' buffers), the second.
    fn tier(self) -> i32 {
        match self {
            Class::Positions | Class::Structures => D3D12_TILED_RESOURCES_TIER_1.0,
            Class::Geometry | Class::Twins => D3D12_TILED_RESOURCES_TIER_2.0,
        }
    }
}

/// A reserved buffer, mapped where it is used. Its memory is let go when the last holder drops
/// it: the owner and every [`Span`] of it.
pub(crate) struct Sparse {
    id: u64,
    resource: ID3D12Resource,
    width: u64,
    /// A chunk's bytes: whole tiles.
    chunk: u64,
    class: Class,
}

// SAFETY: D3D12 objects are free-threaded.
unsafe impl Send for Sparse {}
// SAFETY: as above.
unsafe impl Sync for Sparse {}

/// Chunks `first` to `last` of a [`Sparse`] in use: mapped from the next submission on, and not
/// unmapped while the span is held.
pub(crate) struct Span {
    sparse: Arc<Sparse>,
    first: u32,
    last: u32,
}

/// A chunk with memory: its users, its piece, whether its mapping was sent, and since when it
/// has had no user (the time its last user went, in [`crate::host::now_us`]'s microseconds).
struct Chunk {
    users: u32,
    tiles: crate::heaps::Tiles,
    mapped: bool,
    idle_at: Option<u64>,
}

/// A buffer alive, by its id: its chunks with memory, by index. `dead`: its owner and spans are
/// gone; its mapped chunks are mapped to NULL at the next [`send`], then it goes.
struct Entry {
    resource: ID3D12Resource,
    chunk: u64,
    width: u64,
    class: Class,
    chunks: BTreeMap<u32, Chunk>,
    dead: bool,
}

/// The buffers alive and the work for the next [`send`]: chunks taken (to be mapped), chunks
/// whose last user went (by that time, oldest first; one used again since is passed over), and
/// buffers ended with chunks mapped.
struct Registry {
    buffers: BTreeMap<u64, Entry>,
    next: u64,
    to_map: BTreeSet<(u64, u32)>,
    idle: VecDeque<(u64, u64, u32)>,
    /// The same of [`Class::Twins`], which stand idle for longer ([`TWIN_IDLE_US`]).
    idle_twins: VecDeque<(u64, u64, u32)>,
    dead: Vec<u64>,
}

// SAFETY: D3D12 objects are free-threaded.
unsafe impl Send for Registry {}

static SPARSE: Mutex<Registry> = Mutex::new(Registry {
    buffers: BTreeMap::new(),
    next: 0,
    to_map: BTreeSet::new(),
    idle: VecDeque::new(),
    idle_twins: VecDeque::new(),
    dead: Vec::new(),
});

fn registry() -> std::sync::MutexGuard<'static, Registry> {
    SPARSE.lock().unwrap_or_else(|e| e.into_inner())
}

/// Whether [`send`] has work: set under [`SPARSE`]'s lock, read without it.
static PENDING: AtomicBool = AtomicBool::new(false);

/// The device's tiled resources tier, asked once (-1: not yet).
static TIER: AtomicI32 = AtomicI32::new(-1);

/// Per [`Class`]: reserved buffers alive, their bytes, bytes of chunks with memory, chunks
/// mapped; buffers made whole in place of reserved ones and spans refused for want of heap
/// memory, since the start; chunks mapped and unmapped since the last report.
static BUFFERS: [AtomicU64; CLASSES] = [const { AtomicU64::new(0) }; CLASSES];
static RESERVED: [AtomicU64; CLASSES] = [const { AtomicU64::new(0) }; CLASSES];
static HELD: [AtomicU64; CLASSES] = [const { AtomicU64::new(0) }; CLASSES];
static MAPPED: [AtomicU64; CLASSES] = [const { AtomicU64::new(0) }; CLASSES];
static WHOLE: [AtomicU64; CLASSES] = [const { AtomicU64::new(0) }; CLASSES];
static REFUSED: [AtomicU64; CLASSES] = [const { AtomicU64::new(0) }; CLASSES];
static MAPS: [AtomicU64; CLASSES] = [const { AtomicU64::new(0) }; CLASSES];
static UNMAPS: [AtomicU64; CLASSES] = [const { AtomicU64::new(0) }; CLASSES];

/// The device's tiled resources tier (0 where it is not known).
fn tier(device: &ID3D12Device) -> i32 {
    let known = TIER.load(Ordering::Relaxed);
    if known >= 0 {
        return known;
    }
    let mut options = D3D12_FEATURE_DATA_D3D12_OPTIONS::default();
    // SAFETY: a plain query into a struct of its size.
    let asked = unsafe {
        device.CheckFeatureSupport(D3D12_FEATURE_D3D12_OPTIONS, (&raw mut options).cast(), size_of_val(&options) as u32)
    };
    let mut tier = if asked.is_ok() { options.TiledResourcesTier.0 } else { 0 };
    // `LARP_RT_WHOLE`: the buffers are made whole whatever the device has, for a frame
    // capture: a replay builds the structures again in buffers it maps itself, and one of a
    // capture with reserved buffers stopped the card in a structure build (NVIDIA Nsight
    // Graphics 2026.4 under Proton; whether the mappings are why is not shown).
    // `LARP_WINE_NO_SPARSE` (on by default under Wine; `=0` turns it off): no reserved
    // buffers. A session on an RTX 5070 Ti (driver 620.73, Proton + vkd3d) ended with the
    // whole PC down, the kernel saying `intermapRegisterDmaMapping: Failed to insert new
    // mapping node` and `gpu_vaspace.c:1846/4155` asserts: the GPU virtual address space
    // map/unmap paths that vkd3d's sparse binding (UpdateTileMappings -> vkQueueBindSparse)
    // drives at every chunk map/unmap. Whole buffers take no such path.
    let no_sparse = match std::env::var("LARP_WINE_NO_SPARSE") {
        Ok(v) => v != "0",
        Err(_) => crate::host::on_wine(),
    };
    if tier >= D3D12_TILED_RESOURCES_TIER_1.0 && no_sparse {
        tracing::warn!(
            tier,
            "LARP_WINE_NO_SPARSE: no reserved buffers (NVIDIA GPU VA mapping crash under Wine); ray tracing's \
             structure memory, positions' pool and streamed geometry's buffers are made whole (LARP_WINE_NO_SPARSE=0 to undo)"
        );
        tier = 0;
        TIER.store(tier, Ordering::Relaxed);
        return tier;
    }
    if tier >= D3D12_TILED_RESOURCES_TIER_1.0 && std::env::var_os("LARP_RT_WHOLE").is_some() {
        tracing::info!(
            tier,
            "LARP_RT_WHOLE: ray tracing's structure memory and positions' pool are made whole although the host \
             device has tiled resources"
        );
        tier = 0;
        TIER.store(tier, Ordering::Relaxed);
        return tier;
    }
    TIER.store(tier, Ordering::Relaxed);
    if tier < D3D12_TILED_RESOURCES_TIER_1.0 {
        tracing::warn!(
            tier,
            "no tiled resources on the host device: ray tracing's structure memory and positions' pool and the buffers of \
             streamed geometry are made whole"
        );
    } else {
        tracing::info!(
            tier,
            "tiled resources on the host device: ray tracing's structure memory and positions' pool are reserved buffers, \
             mapped where they are used; the buffers of streamed geometry too from tier 2"
        );
    }
    tier
}

/// A buffer of `class` was made whole where a reserved one was asked for (counted).
pub(crate) fn whole(class: Class) {
    WHOLE[class as usize].fetch_add(1, Ordering::Relaxed);
}

/// Round a non-empty byte width up to whole chunks without overflowing.
fn round_up_to_chunk(size: u64, chunk: u64) -> Option<u64> {
    if chunk == 0 {
        return None;
    }
    let size = size.max(1);
    let remainder = size % chunk;
    if remainder == 0 {
        Some(size)
    } else {
        size.checked_add(chunk - remainder)
    }
}

/// The inclusive chunk range touched by a byte span, clamped to the buffer.
fn span_chunks(width: u64, chunk: u64, at: u64, len: u64) -> Option<(u32, u32)> {
    if chunk == 0 || at >= width {
        return None;
    }
    // A zero-length use still holds the byte at `at`. Saturation makes an
    // oversized range cover the remaining buffer instead of wrapping back
    // to an earlier chunk.
    let end = at.saturating_add(len.max(1)).min(width);
    Some(((at / chunk) as u32, ((end - 1) / chunk) as u32))
}

/// Dedicated VRAM threshold for committing streamed geometry buffers whole:
/// 14 GiB (covers 16 GB GPUs whose driver/OS reserves a few dozen MiB while
/// keeping 8-12 GB GPUs on sparse tile-mapped buffers).
const GEOMETRY_WHOLE_VRAM: u64 = 14 << 30;

#[inline]
fn geometry_whole_fits(dedicated_vram: u64) -> bool {
    dedicated_vram >= GEOMETRY_WHOLE_VRAM
}

impl Sparse {
    /// A reserved buffer of `size` bytes (on `chunk`, whole tiles) starting in `state`, with
    /// unordered access, nothing mapped. `None` below the tiled resources tier its class needs
    /// ([`Class::tier`]), for streamed geometry on GPUs with at least 14 GiB dedicated VRAM, or
    /// where it cannot be made (said once): the caller makes the buffer whole.
    pub(crate) fn new(size: u64, chunk: u64, state: D3D12_RESOURCE_STATES, class: Class) -> Option<Arc<Sparse>> {
        let host = crate::host::host()?;
        if class == Class::Geometry {
            let vram = host.adapter_memory();
            if geometry_whole_fits(vram) {
                static SAID: std::sync::Once = std::sync::Once::new();
                SAID.call_once(|| {
                    tracing::info!(
                        vram_mb = vram >> 20,
                        "streamed geometry: buffers committed whole in VRAM, not tile-mapped \
                         (dedicated VRAM >= 14 GiB)"
                    );
                });
                return None;
            }
        }
        if tier(&host.device) < class.tier() || chunk == 0 || !chunk.is_multiple_of(TILE) {
            return None;
        }
        let width = round_up_to_chunk(size, chunk)?;
        if width / chunk > u64::from(u32::MAX) {
            return None;
        }
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
            Width: width,
            Height: 1,
            DepthOrArraySize: 1,
            MipLevels: 1,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
            Flags: D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
            ..Default::default()
        };
        let mut made: Option<ID3D12Resource> = None;
        // SAFETY: plain creation of a buffer.
        let r = unsafe { host.device.CreateReservedResource(&desc, state, None, &mut made) };
        let Some(resource) = r.as_ref().ok().and(made) else {
            static SAID: std::sync::Once = std::sync::Once::new();
            SAID.call_once(|| {
                tracing::warn!(error = ?r.err(), size, "a reserved buffer could not be made: made whole instead (said once)");
            });
            return None;
        };
        let id = {
            let mut r = registry();
            let id = r.next;
            r.next += 1;
            r.buffers.insert(
                id,
                Entry { resource: resource.clone(), chunk, width, class, chunks: BTreeMap::new(), dead: false },
            );
            id
        };
        BUFFERS[class as usize].fetch_add(1, Ordering::Relaxed);
        RESERVED[class as usize].fetch_add(width, Ordering::Relaxed);
        Some(Arc::new(Sparse { id, resource, width, chunk, class }))
    }

    /// A reserved texture of `desc` (one level, unordered access, no target) starting in `state`,
    /// nothing mapped, its tiles one chunk: a colour twin whose memory follows its use. `None`
    /// where [`twins_follow_use`] says no, the device's tier is too low, a level is smaller than a
    /// tile (its tiles are the driver's to lay out), or it is larger than the heaps of its kind:
    /// the caller makes it whole.
    pub(crate) fn texture(desc: &D3D12_RESOURCE_DESC, state: D3D12_RESOURCE_STATES) -> Option<Arc<Sparse>> {
        let class = Class::Twins;
        let host = crate::host::host()?;
        if !twins_follow_use(host) || tier(&host.device) < class.tier() || desc.MipLevels != 1 || desc.SampleDesc.Count > 1 {
            return None;
        }
        // (A tile is 256 x 128 texels of 16 bits, 128 x 128 of 32.)
        if desc.Width < 256 || desc.Height < 128 {
            return None;
        }
        let desc = D3D12_RESOURCE_DESC { Alignment: 0, Layout: D3D12_TEXTURE_LAYOUT_64KB_UNDEFINED_SWIZZLE, ..*desc };
        let mut made: Option<ID3D12Resource> = None;
        // SAFETY: plain creation of a texture.
        let r = unsafe { host.device.CreateReservedResource(&desc, state, None, &mut made) };
        let Some(resource) = r.as_ref().ok().and(made) else {
            static SAID: std::sync::Once = std::sync::Once::new();
            SAID.call_once(|| {
                tracing::warn!(error = ?r.err(), ?desc, "a depth texture's twin could not be reserved: made whole instead (said once)");
            });
            return None;
        };
        let mut tiles = 0u32;
        let mut packed = D3D12_PACKED_MIP_INFO::default();
        // SAFETY: a plain query of a live reserved texture; the out pointers are ours.
        unsafe { host.device.GetResourceTiling(&resource, Some(&mut tiles), Some(&mut packed), None, None, 0, std::ptr::null_mut()) };
        let width = u64::from(tiles) * TILE;
        if tiles == 0 || packed.NumPackedMips != 0 || width > crate::heaps::TWIN_HEAP {
            return None;
        }
        let id = {
            let mut r = registry();
            let id = r.next;
            r.next += 1;
            r.buffers.insert(
                id,
                Entry { resource: resource.clone(), chunk: width, width, class, chunks: BTreeMap::new(), dead: false },
            );
            id
        };
        BUFFERS[class as usize].fetch_add(1, Ordering::Relaxed);
        RESERVED[class as usize].fetch_add(width, Ordering::Relaxed);
        Some(Arc::new(Sparse { id, resource, width, chunk: width, class }))
    }

    /// A span of all of it.
    pub(crate) fn whole_span(self: &Arc<Self>) -> Option<Span> {
        self.span(0, self.width)
    }

    /// Whether its first chunk has memory now.
    pub(crate) fn held(&self) -> bool {
        self.first_held(&[(0, 1)]).is_some()
    }

    /// The buffer (its width the size asked for, on its chunk).
    pub(crate) fn resource(&self) -> &ID3D12Resource {
        &self.resource
    }

    /// The first of `ranges` (bytes at, length) whose every chunk has memory now (taken or
    /// mapped): a span of it maps nothing new. One look under the lock for all of them. (Amer.)
    pub(crate) fn first_held(&self, ranges: &[(u64, u64)]) -> Option<usize> {
        let r = registry();
        let entry = r.buffers.get(&self.id)?;
        ranges.iter().position(|&(at, len)| {
            span_chunks(self.width, self.chunk, at, len)
                .is_some_and(|(first, last)| (first..=last).all(|c| entry.chunks.contains_key(&c)))
        })
    }

    /// A span of the `len` bytes at `at` (from its start): every chunk they touch counts a user
    /// more, and one with no memory takes a piece of a heap now. `None` (counted, said once)
    /// where a piece cannot be had: nothing is taken. `None` too for bytes past its end (not
    /// reached: its users' ranges lie in it).
    pub(crate) fn span(self: &Arc<Self>, at: u64, len: u64) -> Option<Span> {
        let (first, last) = span_chunks(self.width, self.chunk, at, len)?;
        let host = crate::host::host()?;
        let mut r = registry();
        let Registry { buffers, to_map, .. } = &mut *r;
        let entry = buffers.get_mut(&self.id)?;
        for c in first..=last {
            if let Some(k) = entry.chunks.get_mut(&c) {
                k.users += 1;
                k.idle_at = None;
                continue;
            }
            let take = |kind| crate::heaps::tiles(&host.device, kind, self.class.pool(), self.chunk);
            // Geometry's chunks and ray tracing's from heaps of their own where asked; from the
            // shared ones where such a heap cannot be made.
            let own = match self.class {
                Class::Geometry if crate::heaps::geometry_heaps() => take(crate::heaps::Kind::Geometry),
                Class::Positions | Class::Structures if crate::heaps::fixed_heaps() => take(crate::heaps::Kind::Fixed),
                Class::Twins => take(crate::heaps::Kind::Twins),
                _ => None,
            };
            // (A texture's tiles lie in no heap of buffers.)
            let shared = || if self.class == Class::Twins { None } else { take(crate::heaps::Kind::Card) };
            match own.or_else(shared) {
                Some(tiles) => {
                    entry.chunks.insert(c, Chunk { users: 1, tiles, mapped: false, idle_at: None });
                    to_map.insert((self.id, c));
                    HELD[self.class as usize].fetch_add(self.chunk, Ordering::Relaxed);
                }
                None => {
                    if c > first {
                        release(&mut r, self.id, first, c - 1);
                    }
                    REFUSED[self.class as usize].fetch_add(1, Ordering::Relaxed);
                    static SAID: std::sync::Once = std::sync::Once::new();
                    SAID.call_once(|| {
                        tracing::warn!(
                            bytes = self.chunk,
                            "no heap memory for a chunk of a reserved buffer: what would use it is refused (said once, \
                             counted)"
                        );
                    });
                    return None;
                }
            }
        }
        if !r.to_map.is_empty() {
            PENDING.store(true, Ordering::Release);
        }
        Some(Span { sparse: self.clone(), first, last })
    }
}

impl Drop for Sparse {
    /// Its chunks that are not mapped give their pieces back now; those mapped are mapped to
    /// NULL at the next [`send`], and the buffer goes then. (No span of it is left: each holds
    /// it.)
    fn drop(&mut self) {
        let ended = {
            let mut r = registry();
            let Some(entry) = r.buffers.get_mut(&self.id) else { return };
            let before = entry.chunks.len() as u64;
            entry.chunks.retain(|_, k| k.mapped);
            let freed = before - entry.chunks.len() as u64;
            HELD[self.class as usize].fetch_sub(freed * self.chunk, Ordering::Relaxed);
            if entry.chunks.is_empty() {
                RESERVED[self.class as usize].fetch_sub(self.width, Ordering::Relaxed);
                BUFFERS[self.class as usize].fetch_sub(1, Ordering::Relaxed);
                r.buffers.remove(&self.id).map(|e| e.resource)
            } else {
                entry.dead = true;
                r.dead.push(self.id);
                PENDING.store(true, Ordering::Release);
                None
            }
        };
        // (a submission running now may have used it)
        if let Some(resource) = ended {
            crate::host::retire(resource);
        }
    }
}

impl Span {
    /// Its chunks: the buffer's id, the first and the last.
    pub(crate) fn chunks(&self) -> (u64, u32, u32) {
        (self.sparse.id, self.first, self.last)
    }
}

impl Drop for Span {
    fn drop(&mut self) {
        release(&mut registry(), self.sparse.id, self.first, self.last);
    }
}

/// Chunks `first` to `last` of buffer `id` count a user less (under [`SPARSE`]'s lock). One
/// left with none gives its piece back if it is not mapped (nothing on a queue maps it), else
/// stands idle from now.
fn release(r: &mut Registry, id: u64, first: u32, last: u32) {
    let Registry { buffers, to_map, idle, idle_twins, .. } = r;
    let Some(entry) = buffers.get_mut(&id) else { return };
    let idle = if entry.class == Class::Twins { idle_twins } else { idle };
    let now = crate::host::now_us();
    for c in first..=last {
        let Some(k) = entry.chunks.get_mut(&c) else { continue };
        k.users = k.users.saturating_sub(1);
        if k.users > 0 {
            continue;
        }
        if k.mapped {
            k.idle_at = Some(now);
            idle.push_back((now, id, c));
            PENDING.store(true, Ordering::Release);
        } else {
            entry.chunks.remove(&c);
            to_map.remove(&(id, c));
            HELD[entry.class as usize].fetch_sub(entry.chunk, Ordering::Relaxed);
        }
    }
}

/// A mapping to send: tiles of `resource` from `tile`, `tiles` of them, to a heap's tiles from
/// the second of `heap`, or to NULL.
struct Op {
    resource: ID3D12Resource,
    tile: u32,
    tiles: u32,
    heap: Option<(ID3D12Heap, u32)>,
}

/// The buffers' queue operations, ahead of the lists of the submission being prepared
/// (`Host::submit`, under the submission lock): every taken chunk mapped; every chunk idle for
/// [`IDLE_US`], and every mapped chunk of a buffer that ended, mapped to NULL, its piece going
/// back once this submission has finished (and an ended buffer with it).
pub(crate) fn send(host: &crate::host::Host) {
    if !PENDING.load(Ordering::Acquire) {
        return;
    }
    let now = crate::host::now_us();
    let (mut maps, mut unmaps) = (Vec::new(), Vec::new());
    // Whether a chunk of the pieces' buffers is among these updates.
    let (mut geometry_mapped, mut geometry_unmapped) = (false, false);
    let mut back: Vec<crate::heaps::Tiles> = Vec::new();
    let mut ended: Vec<ID3D12Resource> = Vec::new();
    let idle_for = idle_us(crate::cardmem::room().1);
    {
        let mut r = registry();
        let Registry { buffers, to_map, idle, idle_twins, dead, .. } = &mut *r;
        for (id, c) in std::mem::take(to_map) {
            let Some(e) = buffers.get_mut(&id) else { continue };
            let Some(k) = e.chunks.get_mut(&c) else { continue };
            if k.mapped {
                continue;
            }
            k.mapped = true;
            geometry_mapped |= e.class == Class::Geometry;
            let tiles = (e.chunk / TILE) as u32;
            maps.push(Op {
                resource: e.resource.clone(),
                tile: c * tiles,
                tiles,
                heap: Some((k.tiles.heap().clone(), (k.tiles.at() / TILE) as u32)),
            });
            MAPPED[e.class as usize].fetch_add(1, Ordering::Relaxed);
            MAPS[e.class as usize].fetch_add(1, Ordering::Relaxed);
            TOTAL[0].fetch_add(u64::from(e.class == Class::Geometry), Ordering::Relaxed);
            TWINS_MOVED[0].fetch_add(u64::from(e.class == Class::Twins), Ordering::Relaxed);
        }
        let twins_since = twins_go(idle_twins.front().map(|i| i.0), now);
        loop {
            // (The twins' last, those there were when the first was old enough.)
            let next = idle.pop_front_if(|i| i.0 + idle_for <= now);
            let next = next.or_else(|| idle_twins.pop_front_if(|i| twins_since.is_some_and(|since| i.0 <= since)));
            let Some((at, id, c)) = next else { break };
            let Some(e) = buffers.get_mut(&id).filter(|e| !e.dead) else { continue };
            if !e.chunks.get(&c).is_some_and(|k| k.mapped && k.users == 0 && k.idle_at == Some(at)) {
                continue;
            }
            let Some(k) = e.chunks.remove(&c) else { continue };
            geometry_unmapped |= e.class == Class::Geometry;
            let tiles = (e.chunk / TILE) as u32;
            unmaps.push(Op { resource: e.resource.clone(), tile: c * tiles, tiles, heap: None });
            back.push(k.tiles);
            TOTAL[1].fetch_add(u64::from(e.class == Class::Geometry), Ordering::Relaxed);
            TWINS_MOVED[1].fetch_add(u64::from(e.class == Class::Twins), Ordering::Relaxed);
            let class = e.class as usize;
            MAPPED[class].fetch_sub(1, Ordering::Relaxed);
            UNMAPS[class].fetch_add(1, Ordering::Relaxed);
            HELD[class].fetch_sub(e.chunk, Ordering::Relaxed);
        }
        for id in std::mem::take(dead) {
            let Some(e) = buffers.remove(&id) else { continue };
            geometry_unmapped |= e.class == Class::Geometry && !e.chunks.is_empty();
            let (tiles, class) = ((e.chunk / TILE) as u32, e.class as usize);
            for (c, k) in e.chunks {
                unmaps.push(Op { resource: e.resource.clone(), tile: c * tiles, tiles, heap: None });
                back.push(k.tiles);
                MAPPED[class].fetch_sub(1, Ordering::Relaxed);
                UNMAPS[class].fetch_add(1, Ordering::Relaxed);
                HELD[class].fetch_sub(e.chunk, Ordering::Relaxed);
            }
            RESERVED[class].fetch_sub(e.width, Ordering::Relaxed);
            BUFFERS[class].fetch_sub(1, Ordering::Relaxed);
            ended.push(e.resource);
        }
        let left = !to_map.is_empty() || !idle.is_empty() || !idle_twins.is_empty() || !dead.is_empty();
        PENDING.store(left, Ordering::Release);
    }
    if geometry_mapped || geometry_unmapped {
        host.geometry_tiles_behind_copies();
    }
    if !unmaps.is_empty() {
        host.tiles_send(true, |queue| update(queue, &mut unmaps));
    }
    if !maps.is_empty() {
        host.tiles_send(false, |queue| update(queue, &mut maps));
    }
    if geometry_mapped || geometry_unmapped {
        host.geometry_tiles_sent();
    }
    // The buffers before their pieces: no buffer left maps a piece given back.
    if !back.is_empty() || !ended.is_empty() {
        crate::host::retire((ended, back));
    }
}

/// `ops` on `queue`: one `UpdateTileMappings` a buffer and heap (to NULL: a buffer).
fn update(queue: &ID3D12CommandQueue, ops: &mut [Op]) {
    let key = |o: &Op| (o.resource.as_raw() as usize, o.heap.as_ref().map_or(0, |h| h.0.as_raw() as usize));
    ops.sort_by_key(key);
    for group in ops.chunk_by(|a, b| key(a) == key(b)) {
        let coords: Vec<D3D12_TILED_RESOURCE_COORDINATE> =
            group.iter().map(|o| D3D12_TILED_RESOURCE_COORDINATE { X: o.tile, Y: 0, Z: 0, Subresource: 0 }).collect();
        let sizes: Vec<D3D12_TILE_REGION_SIZE> =
            group.iter().map(|o| D3D12_TILE_REGION_SIZE { NumTiles: o.tiles, UseBox: false.into(), ..Default::default() }).collect();
        let flags: Vec<D3D12_TILE_RANGE_FLAGS> = group
            .iter()
            .map(|o| if o.heap.is_some() { D3D12_TILE_RANGE_FLAG_NONE } else { D3D12_TILE_RANGE_FLAG_NULL })
            .collect();
        let offsets: Vec<u32> = group.iter().map(|o| o.heap.as_ref().map_or(0, |h| h.1)).collect();
        let counts: Vec<u32> = group.iter().map(|o| o.tiles).collect();
        let n = group.len() as u32;
        // SAFETY: our queue, a live reserved buffer and heap; arrays of `n` each; the regions lie
        // in the buffer and the heap ranges in the heap (pieces of it).
        unsafe {
            queue.UpdateTileMappings(
                &group[0].resource,
                n,
                Some(coords.as_ptr()),
                Some(sizes.as_ptr()),
                group[0].heap.as_ref().map(|h| &h.0),
                n,
                Some(flags.as_ptr()),
                Some(offsets.as_ptr()),
                Some(counts.as_ptr()),
                D3D12_TILE_MAPPING_FLAG_NONE,
            );
        }
    }
}

/// A class's counts for the ray-tracing report.
#[cfg(feature = "diagnostics")]
pub(crate) struct Counts {
    /// The device's tiled resources tier (0: none, or not asked yet).
    pub(crate) tier: i32,
    /// Reserved buffers alive, their bytes, bytes with memory (chunks taken or mapped), chunks
    /// mapped.
    pub(crate) buffers: u64,
    pub(crate) reserved: u64,
    pub(crate) held: u64,
    pub(crate) mapped: u64,
    /// Since the start: buffers made whole in place of reserved ones, spans refused for want
    /// of heap memory.
    pub(crate) whole: u64,
    pub(crate) refused: u64,
    /// Since the last report: chunks mapped, unmapped.
    pub(crate) maps: u64,
    pub(crate) unmaps: u64,
}

/// [`Counts`] of `class` (the report takes those since the last).
#[cfg(feature = "diagnostics")]
pub(crate) fn counts(class: Class) -> Counts {
    let i = class as usize;
    let get = |a: &[AtomicU64; CLASSES]| a[i].load(Ordering::Relaxed);
    Counts {
        tier: TIER.load(Ordering::Relaxed).max(0),
        buffers: get(&BUFFERS),
        reserved: get(&RESERVED),
        held: get(&HELD),
        mapped: get(&MAPPED),
        whole: get(&WHOLE),
        refused: get(&REFUSED),
        maps: MAPS[i].swap(0, Ordering::Relaxed),
        unmaps: UNMAPS[i].swap(0, Ordering::Relaxed),
    }
}

#[cfg(test)]
mod span_tests {
    #[test]
    fn idle_chunks_go_sooner_only_with_no_room_on_the_card() {
        assert_eq!(super::idle_us(None), super::IDLE_US);
        assert_eq!(super::idle_us(Some(1)), super::IDLE_US);
        assert_eq!(super::idle_us(Some(0)), super::PRESSURE_IDLE_US);
    }

    #[test]
    fn twins_go_together_once_the_oldest_has_stood_for_long() {
        let [first, rest] = super::TWIN_IDLE_US;
        assert_eq!(super::twins_go(None, first), None);
        assert_eq!(super::twins_go(Some(10), first + 9), None);
        assert_eq!(super::twins_go(Some(10), first + 10), Some(first + 10 - rest));
    }

    use super::{round_up_to_chunk, span_chunks};

    #[test]
    fn rounds_nonempty_width_without_overflow() {
        assert_eq!(round_up_to_chunk(0, 4), Some(4));
        assert_eq!(round_up_to_chunk(4, 4), Some(4));
        assert_eq!(round_up_to_chunk(5, 4), Some(8));
        assert_eq!(round_up_to_chunk(u64::MAX, 4), None);
        assert_eq!(round_up_to_chunk(1, 0), None);
    }

    #[test]
    fn span_uses_one_byte_for_zero_length_and_clamps_to_width() {
        assert_eq!(span_chunks(16, 4, 3, 0), Some((0, 0)));
        assert_eq!(span_chunks(16, 4, 3, 2), Some((0, 1)));
        assert_eq!(span_chunks(16, 4, 12, 100), Some((3, 3)));
        assert_eq!(span_chunks(16, 4, 16, 1), None);
    }

    #[test]
    fn overflowing_span_end_saturates_at_buffer_end() {
        assert_eq!(span_chunks(16, 4, 15, u64::MAX), Some((3, 3)));
        assert_eq!(span_chunks(16, 4, 8, u64::MAX), Some((2, 3)));
    }
}

/// A twin's memory on the card, end to end: mapped where a span is held, what is written there
/// read back slice by slice beside another twin's, and given back once it has stood idle.
#[cfg(test)]
mod twin_hardware_tests {
    use super::*;
    use std::mem::ManuallyDrop;
    use windows::Win32::Foundation::{CloseHandle, WAIT_OBJECT_0};
    use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R16_TYPELESS;
    use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};

    const TEST: &str = "sparse::twin_hardware_tests::d3d12_twins_hold_what_is_written_while_mapped_and_give_it_back";
    const CHILD: &str = "LARP_TEST_TWINS_CHILD";
    const SIDE: u32 = 512;
    const SLICES: u16 = 3;

    fn transition(resource: &ID3D12Resource, before: D3D12_RESOURCE_STATES, after: D3D12_RESOURCE_STATES) -> D3D12_RESOURCE_BARRIER {
        D3D12_RESOURCE_BARRIER {
            Type: D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
            Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
            Anonymous: D3D12_RESOURCE_BARRIER_0 {
                Transition: ManuallyDrop::new(D3D12_RESOURCE_TRANSITION_BARRIER {
                    // SAFETY: a borrowed pointer the barrier never releases.
                    pResource: unsafe { std::mem::transmute_copy(resource) },
                    Subresource: D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES,
                    StateBefore: before,
                    StateAfter: after,
                }),
            },
        }
    }

    fn buffer(host: &crate::host::Host, kind: D3D12_HEAP_TYPE, size: u64, state: D3D12_RESOURCE_STATES) -> ID3D12Resource {
        let mut made = None;
        // SAFETY: plain creation of a buffer.
        unsafe {
            host.device.CreateCommittedResource(
                &D3D12_HEAP_PROPERTIES { Type: kind, ..Default::default() },
                D3D12_HEAP_FLAG_NONE,
                &D3D12_RESOURCE_DESC {
                    Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
                    Width: size,
                    Height: 1,
                    DepthOrArraySize: 1,
                    MipLevels: 1,
                    SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                    Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
                    ..Default::default()
                },
                state,
                None,
                &mut made,
            )
        }
        .expect("a buffer");
        made.expect("a buffer")
    }

    /// The texel at `x`, `y` of slice `slice` of twin `twin`.
    fn texel(twin: usize, slice: usize, x: usize, y: usize) -> u16 {
        (twin * 40_009 + slice * 7_919 + y * 257 + x * 31) as u16
    }

    #[test]
    #[ignore = "requires D3D12 hardware with tiled resources tier 2 and under 10 GB"]
    fn d3d12_twins_hold_what_is_written_while_mapped_and_give_it_back() {
        if std::env::var(CHILD).is_err() {
            let status = std::process::Command::new(std::env::current_exe().expect("test executable"))
                .args(["--exact", TEST, "--ignored", "--test-threads=1", "--nocapture"])
                .env(CHILD, "1")
                .status()
                .expect("the child");
            assert!(status.success(), "{status}");
            return;
        }
        larp_core::logging::init();
        let host = crate::host::host().expect("D3D12 device");
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
            Width: u64::from(SIDE),
            Height: SIDE,
            DepthOrArraySize: SLICES,
            MipLevels: 1,
            Format: DXGI_FORMAT_R16_TYPELESS,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Flags: D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
            ..Default::default()
        };
        let access = D3D12_RESOURCE_STATE_UNORDERED_ACCESS;
        let twins = [0, 1].map(|_| Sparse::texture(&desc, access).expect("a twin mapped where it is used"));
        assert_eq!(twins[0].width, u64::from(SLICES) * 512 << 10, "a level of 512 x 512 x 16 bits is 8 tiles");
        assert!(twins.iter().all(|t| !t.held()), "nothing is mapped before a use");
        let held = || HELD[Class::Twins as usize].load(Ordering::Relaxed);
        assert_eq!(held(), 0);

        let n = usize::from(SLICES);
        let mut rows = vec![D3D12_PLACED_SUBRESOURCE_FOOTPRINT::default(); n];
        let mut total = 0u64;
        // SAFETY: a query with room for each slice.
        unsafe { host.device.GetCopyableFootprints(&desc, 0, n as u32, 0, Some(rows.as_mut_ptr()), None, None, Some(&mut total)) };
        let mut queue = None;
        host.tiles_send(false, |q| queue = Some(q.clone()));
        let queue: ID3D12CommandQueue = queue.expect("the graphics queue");

        // Twice: the second time with the memory given back in between.
        for round in 0..2usize {
            let spans: Vec<Span> = twins.iter().map(|t| t.whole_span().expect("memory for a twin")).collect();
            assert!(twins.iter().all(|t| t.held()));
            assert_eq!(held(), 2 * twins[0].width);
            send(host);
            let up = [0, 1].map(|_| buffer(host, D3D12_HEAP_TYPE_UPLOAD, total, D3D12_RESOURCE_STATE_GENERIC_READ));
            let down = [0, 1].map(|_| buffer(host, D3D12_HEAP_TYPE_READBACK, total, D3D12_RESOURCE_STATE_COPY_DEST));
            // SAFETY: our buffers, mapped whole and written within their footprints; an open list
            // and live resources, the queue waited for before any goes.
            unsafe {
                for (t, up) in up.iter().enumerate() {
                    let mut at = std::ptr::null_mut();
                    up.Map(0, None, Some(&mut at)).expect("Map");
                    for (s, row) in rows.iter().enumerate() {
                        for y in 0..SIDE as usize {
                            let line = at.cast::<u8>().add(row.Offset as usize + y * row.Footprint.RowPitch as usize).cast::<u16>();
                            for x in 0..SIDE as usize {
                                line.add(x).write(texel(t + 2 * round, s, x, y));
                            }
                        }
                    }
                    up.Unmap(0, None);
                }
                let allocator: ID3D12CommandAllocator =
                    host.device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT).expect("CreateCommandAllocator");
                let list: ID3D12GraphicsCommandList = host
                    .device
                    .CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &allocator, None::<&ID3D12PipelineState>)
                    .expect("CreateCommandList");
                let placed = |buffer: &ID3D12Resource, s: usize| D3D12_TEXTURE_COPY_LOCATION {
                    pResource: std::mem::transmute_copy(buffer),
                    Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                    Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { PlacedFootprint: rows[s] },
                };
                let slice = |texture: &ID3D12Resource, s: usize| D3D12_TEXTURE_COPY_LOCATION {
                    pResource: std::mem::transmute_copy(texture),
                    Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                    Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: s as u32 },
                };
                // Every write before the first read: the twins' memory lies apart.
                for (t, up) in twins.iter().zip(&up) {
                    list.ResourceBarrier(&[transition(t.resource(), access, D3D12_RESOURCE_STATE_COPY_DEST)]);
                    for s in 0..n {
                        list.CopyTextureRegion(&slice(t.resource(), s), 0, 0, 0, &placed(up, s), None);
                    }
                    list.ResourceBarrier(&[transition(t.resource(), D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_COPY_SOURCE)]);
                }
                for (t, down) in twins.iter().zip(&down) {
                    for s in 0..n {
                        list.CopyTextureRegion(&placed(down, s), 0, 0, 0, &slice(t.resource(), s), None);
                    }
                    list.ResourceBarrier(&[transition(t.resource(), D3D12_RESOURCE_STATE_COPY_SOURCE, access)]);
                }
                list.Close().expect("Close");
                queue.ExecuteCommandLists(&[Some(windows::core::Interface::cast(&list).expect("command list"))]);
                let done: ID3D12Fence = host.device.CreateFence(0, D3D12_FENCE_FLAG_NONE).expect("CreateFence");
                queue.Signal(&done, 1).expect("Signal");
                let event = CreateEventW(None, false, false, None).expect("CreateEventW");
                done.SetEventOnCompletion(1, event).expect("SetEventOnCompletion");
                let waited = WaitForSingleObject(event, 10_000);
                let _ = CloseHandle(event);
                assert_eq!(waited, WAIT_OBJECT_0, "the queue never finished");
                host.device.GetDeviceRemovedReason().expect("device removed");
                for (t, down) in down.iter().enumerate() {
                    let mut at = std::ptr::null_mut();
                    down.Map(0, None, Some(&mut at)).expect("Map");
                    for (s, row) in rows.iter().enumerate() {
                        for y in 0..SIDE as usize {
                            let line = at.cast::<u8>().add(row.Offset as usize + y * row.Footprint.RowPitch as usize).cast::<u16>();
                            for x in 0..SIDE as usize {
                                assert_eq!(line.add(x).read(), texel(t + 2 * round, s, x, y), "round {round} twin {t} slice {s} at {x}, {y}");
                            }
                        }
                    }
                    down.Unmap(0, None);
                }
            }
            drop(spans);
            send(host);
            assert!(twins.iter().all(|t| t.held()), "a twin just used keeps its memory");
            std::thread::sleep(std::time::Duration::from_micros(TWIN_IDLE_US[0] + 100_000));
            send(host);
            assert!(twins.iter().all(|t| !t.held()), "one idle for long gives it back");
            assert_eq!(held(), 0);
        }
        // SAFETY: a plain query.
        unsafe { host.device.GetDeviceRemovedReason() }.expect("device removed");
        println!("{}", twins_line());
    }
}
