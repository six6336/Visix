//! The title's alias pool on the host: its resources' host copies share
//! memory where the title has them share physical pages.
//!
//! The title's render targets, the other textures its passes write and its
//! pass-lifetime buffers lie in one reservation, the alias pool, whose
//! address pages show few physical pages: resources whose passes do not
//! overlap are given the same pages.
//! A drive as a Series S had 1,739 MiB of addresses over 360 MiB of pages.
//! A host copy of memory of its own for each resource holds what the
//! addresses come to, not what the pages do: 1,072 MiB for the 530
//! resources used in one run, 1,645 for all 644.
//!
//! Here the pool's resources are placed in one heap, and two of them
//! overlap in it only if the title has them share a physical page. That
//! restriction is what makes the title's own records enough: the title
//! takes a resource into use by a barrier from the undefined layout, with
//! the discard flag or a clear behind it for a texture, and at that barrier
//! puts every resource that shares a page with it back to undefined
//! (`crate::barriers` passes them unchanged), which is what D3D12 asks of
//! resources that share memory. Two resources the title does not have
//! share get no such barriers between them, however far apart their passes
//! are, so they never overlap here. The title's pages cannot be followed
//! page by page: it gives a resource pages that are not next to each
//! other, and a placed resource is one range of its heap. So the layer
//! packs them itself under the restriction, which came to 387 MiB for
//! those 530 resources and 476 for the 644.
//!
//! **The members** are the title's objects at addresses in the pool
//! ([`member`], at `crate::resource` `create_at_address`; [`gone`] at their
//! end). The title places the pool and creates every object of it before
//! any is used, at start-up and again at a frame reset, where it frees the
//! reservation and takes a new one.
//!
//! **The layout** of a reservation is made at the first host copy asked
//! for in it ([`texture`], [`buffer`]): each member's size and alignment
//! from the device, the physical pages under it from `larp_hle`
//! (`crate::regions::pool_pages`), the members packed largest first at the
//! lowest offset where everything they would overlap shares a page with
//! them, and a heap of what that comes to. A host whose heaps hold one kind
//! of resource gets a heap for targets, one for other textures and one for
//! buffers. A member made after the layout, or whose description is not
//! the one laid out, gets memory of its own as before (counted).
//!
//! A placed resource holds its heap (private data), so a layout whose
//! reservation the title freed is dropped here and its heap goes with the
//! last resource in it.
//!
//! Sharing is for a card that has no room for a host copy each
//! (`crate::cardmem::share_pool`); with room, nothing here is used.
//!
//! Lock order: [`STATE`] is taken under a texture's own lock
//! (`crate::resource` `hosted`); a buffer's copy asks for its place with no
//! lock of `crate::shadow`'s held. Under it only the reservations' lock
//! (`crate::regions`) is taken, and `larp_hle`'s table of pages is
//! asked without waiting for it. A place is fixed per member and nothing
//! is reserved by asking: a copy made and let go unused (another thread's
//! was stored first) leaves nothing behind.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::atomic::{
    AtomicBool, AtomicU64,
    Ordering::{Acquire, Relaxed, Release},
};
use std::sync::{Arc, Mutex};

use windows::Win32::Graphics::Direct3D12::{
    D3D12_FEATURE_D3D12_OPTIONS, D3D12_FEATURE_DATA_D3D12_OPTIONS, D3D12_HEAP_DESC, D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS,
    D3D12_HEAP_FLAG_ALLOW_ONLY_NON_RT_DS_TEXTURES, D3D12_HEAP_FLAG_ALLOW_ONLY_RT_DS_TEXTURES, D3D12_HEAP_FLAG_NONE,
    D3D12_HEAP_FLAGS, D3D12_HEAP_PROPERTIES, D3D12_HEAP_TYPE_DEFAULT, D3D12_RESOURCE_DESC, D3D12_RESOURCE_DIMENSION_BUFFER,
    D3D12_RESOURCE_DIMENSION_TEXTURE2D, D3D12_RESOURCE_DIMENSION_TEXTURE3D, D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL,
    D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS, D3D12_RESOURCE_HEAP_TIER_2,
    D3D12_TEXTURE_LAYOUT_64KB_UNDEFINED_SWIZZLE, D3D12_TILE_MAPPING_FLAG_NONE, D3D12_TILE_RANGE_FLAG_NONE,
    D3D12_TILE_RANGE_FLAG_SKIP, D3D12_TILE_RANGE_FLAGS, D3D12_TILE_REGION_SIZE,
    D3D12_TILED_RESOURCE_COORDINATE, D3D12_TILED_RESOURCES_TIER_2, D3D12_TILED_RESOURCES_TIER_3, ID3D12Heap, ID3D12Resource,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT_R11G11B10_FLOAT, DXGI_FORMAT_R16G16B16A16_FLOAT, DXGI_FORMAT_R32G32B32A32_FLOAT,
};

const PAGE: usize = 64 << 10;

/// A title object at an address of the pool.
struct Member {
    /// The object (several may be made at one address; the last is the
    /// member).
    object: usize,
    /// Its own number ([`SERIAL`]).
    serial: u64,
    /// The end of its title memory.
    end: usize,
    /// Its host copy's description (a buffer's: its bytes on 64 KiB), and
    /// the formats a texture's host copy is made castable to
    /// (`crate::formatviews::casts_for`).
    desc: D3D12_RESOURCE_DESC,
    casts: Box<[u32]>,
}

/// Where a member's host copy lies.
struct Place {
    heap: usize,
    offset: u64,
    size: u64,
    desc: D3D12_RESOURCE_DESC,
    /// In a heap of tiles: the heap tile of each of its tiles.
    tiles: Option<TileMap>,
    /// The member it was laid out for ([`Member::serial`]).
    serial: u64,
}

/// The heap tiles of a reserved copy; `exact`: one that has another count is
/// made on its own, as a cross-format HDR partner lies on the same ones.
#[derive(Clone)]
pub(crate) struct TileMap {
    tiles: Arc<[u32]>,
    exact: bool,
    /// The heaps those tiles lie in, each from its first tile on (filled in for a copy about to be
    /// made, [`Layout::heaps_of`]).
    parts: Vec<Part>,
}

/// A heap that holds the layout's tiles `[first, first + count)`.
#[derive(Clone)]
struct Part {
    heap: ID3D12Heap,
    first: u32,
    count: u64,
}

impl Part {
    fn holds(&self, tile: u32) -> bool {
        u64::from(tile.wrapping_sub(self.first)) < self.count
    }
}

impl TileMap {
    fn takes(&self, count: u32) -> bool {
        let laid = self.tiles.len();
        count != 0 && if self.exact { count as usize == laid } else { count as usize <= laid }
    }
}

/// Where a host copy goes: at an offset of a heap, or reserved with its tiles
/// mapped to the heap's ([`map`]).
pub(crate) enum Where {
    Placed(ID3D12Heap, u64),
    Tiled(TileMap),
}


/// A reservation's layout.
struct Layout {
    range: (usize, usize),
    /// Which placement of the pool it is of
    /// (`crate::regions::pool_placements`).
    placement: u64,
    heaps: Vec<ID3D12Heap>,
    /// With [`part_tiles`]: `heaps` is empty and the layout's tiles lie in these, made as copies
    /// need them.
    parts: Option<Parts>,
    places: HashMap<usize, Place>,
    touched: Touched,
}

struct Parts {
    /// The first tile of each part, then the end of the last.
    starts: Vec<u32>,
    /// The parts' heaps' alignment.
    alignment: u64,
    made: Vec<Option<ID3D12Heap>>,
}

impl Parts {
    /// The part `tile` lies in.
    fn of(&self, tile: u32) -> usize {
        self.starts.partition_point(|&s| s <= tile).saturating_sub(1)
    }

    /// Part `n` with its heap; made if it was not yet. None: the host has no heap.
    fn part(&mut self, n: usize) -> Option<Part> {
        let (&first, &end) = (self.starts.get(n)?, self.starts.get(n + 1)?);
        let slot = self.made.get_mut(n)?;
        if slot.is_none() {
            let bytes = (u64::from(end - first) * PAGE as u64).next_multiple_of(self.alignment);
            *slot = Some(part_heap(bytes, self.alignment, n)?);
            LAST[2].fetch_add(bytes, Relaxed);
        }
        Some(Part { heap: slot.clone()?, first, count: (end - first).into() })
    }
}

/// Where a layout of `total` tiles is cut in parts of at least `each`: the first tile of each part,
/// then `total`. `wholes`: the first tile and the count of those that must lie in one heap whole,
/// all among the first `whole_ones` tiles; none lies on both sides of a cut. A cut among them is on
/// `step` tiles.
fn cuts(wholes: &mut [(u32, u32)], whole_ones: u32, total: u32, each: u32, step: u32) -> Vec<u32> {
    wholes.sort_unstable();
    let mut starts = vec![0];
    let mut last = 0;
    let mut reach = 0;
    for &mut (first, count) in wholes {
        if first >= reach && first - last >= each && first % step == 0 {
            starts.push(first);
            last = first;
        }
        reach = reach.max(first + count);
    }
    let mut at = whole_ones;
    while at < total {
        if at > last {
            starts.push(at);
            last = at;
        }
        at += each;
    }
    if total > last {
        starts.push(total);
    }
    starts
}

/// The title makes every object of the pool at start-up, for all its ways of drawing, and a layout
/// has a place for each; many are never drawn to with the settings in use. A heap tile only such
/// have is no tile the card must hold: the tiles go in heaps of this many or a little more (4 MB;
/// one larger resource that must lie in one heap has one as large), each made with the first copy
/// that lies in it. `LARP_POOL_PARTS_MB=<n>`: of another size; `0`: one heap, as before.
fn part_tiles() -> u32 {
    static N: std::sync::LazyLock<u32> = std::sync::LazyLock::new(|| {
        let mb = std::env::var("LARP_POOL_PARTS_MB").ok().and_then(|v| v.trim().parse::<u32>().ok()).unwrap_or(4);
        mb.min(256) * ((1 << 20) / PAGE as u32)
    });
    *N
}

impl Layout {
    /// The heaps `tiles` lie in; a part none was made for yet is made. None: the host has no heap.
    fn heaps_of(&mut self, heap: usize, tiles: &[u32]) -> Option<Vec<Part>> {
        let Some(parts) = &mut self.parts else {
            return Some(vec![Part { heap: self.heaps[heap].clone(), first: 0, count: 1 << 32 }]);
        };
        let them: BTreeSet<usize> = tiles.iter().map(|&t| parts.of(t)).collect();
        them.into_iter().map(|n| parts.part(n)).collect()
    }

    /// The heap a resource placed whole at `offset` of the layout lies in, and where in it.
    fn heap_at(&mut self, heap: usize, offset: u64) -> Option<(ID3D12Heap, u64)> {
        let Some(parts) = &mut self.parts else { return Some((self.heaps.get(heap)?.clone(), offset)) };
        let part = parts.part(parts.of((offset / PAGE as u64) as u32))?;
        Some((part.heap, offset - u64::from(part.first) * PAGE as u64))
    }

    /// Every heap it has.
    fn all_heaps(self) -> Vec<ID3D12Heap> {
        self.heaps.into_iter().chain(self.parts.into_iter().flat_map(|p| p.made.into_iter().flatten())).collect()
    }
}

/// A heap of `bytes` for the pool's part `n`.
fn part_heap(bytes: u64, alignment: u64, n: usize) -> Option<ID3D12Heap> {
    let host = crate::host::host()?;
    let desc = D3D12_HEAP_DESC {
        SizeInBytes: bytes,
        Properties: D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() },
        Alignment: alignment,
        Flags: D3D12_HEAP_FLAG_NONE,
    };
    let mut heap: Option<ID3D12Heap> = None;
    // SAFETY: plain creation.
    if let Err(error) = unsafe { host.device.CreateHeap(&desc, &mut heap) } {
        static SAID: std::sync::Once = std::sync::Once::new();
        SAID.call_once(|| tracing::warn!(%error, "alias pool: no heap for a part of it: its host copies get memory of their own (said once)"));
        return None;
    }
    let heap = heap?;
    crate::hostmem::heap(crate::hostmem::Pool::AliasPool, &heap);
    crate::residency::set_heap(&host.device, &heap, crate::residency::Priority::Critical);
    crate::host::name(&heap, || format!("the alias pool, part {n}"));
    Some(heap)
}

/// What of a layout's heaps the host copies made so far lie on.
#[derive(Default)]
struct Touched {
    /// Per heap, its tiles.
    tiles: Vec<Vec<bool>>,
    count: u64,
    members: HashSet<usize>,
    said: Option<std::time::Instant>,
}

impl Touched {
    /// The member at `address` gets its host copy at `place`.
    fn note(&mut self, address: usize, place: &Place, of: (usize, u64)) {
        if self.members.insert(address) {
            let size = match &place.tiles {
                None => place.size.div_ceil(PAGE as u64),
                Some(_) => 0,
            };
            let from = place.offset / PAGE as u64;
            let whole = (from..from + size).map(|t| t as usize);
            let mapped = place.tiles.iter().flat_map(|m| m.tiles.iter().map(|&t| t as usize));
            if self.tiles.len() <= place.heap {
                self.tiles.resize(place.heap + 1, Vec::new());
            }
            let tiles = &mut self.tiles[place.heap];
            for t in whole.chain(mapped) {
                if tiles.len() <= t {
                    tiles.resize(t + 1, false);
                }
                self.count += u64::from(!std::mem::replace(&mut tiles[t], true));
            }
        }
        if self.said.is_none_or(|at| at.elapsed().as_secs() >= 30) {
            self.said = Some(std::time::Instant::now());
            tracing::info!(
                "alias pool: {} of {} members have had a host copy so far, on {} of its {} MB",
                self.members.len(),
                of.0,
                (self.count * PAGE as u64) >> 20,
                of.1 >> 20,
            );
        }
    }
}

#[derive(Default)]
struct State {
    /// By address.
    members: BTreeMap<usize, Member>,
    /// The number of every object alive in the pool, by object and address:
    /// also of one another object took the place of in `members`.
    alive: HashMap<(usize, usize), u64>,
    layouts: Vec<Layout>,
    /// Layouts of earlier placements, and when each was replaced ([`Left`]):
    /// their heaps are evicted once no title object laid out in them is left
    /// ([`leave`]).
    leaving: Vec<(Left, Layout)>,
    /// Reservations (with their placement) no heap could be made for: not
    /// tried again.
    refused: Vec<(usize, usize, u64)>,
}
// SAFETY: D3D12 objects are free-threaded.
unsafe impl Send for State {}

static STATE: Mutex<Option<State>> = Mutex::new(None);

fn state() -> std::sync::MutexGuard<'static, Option<State>> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

// Since the start.
const LAID_OUT: usize = 0;
const PLACED_TEXTURES: usize = 1;
const PLACED_BUFFERS: usize = 2;
/// A host copy asked for at a pool address that the layout does not have
/// (made after it), and one whose description is not the one laid out.
const LATE: usize = 3;
const UNLIKE: usize = 4;
/// The pages could not be asked without waiting; a heap was refused; a
/// placement was refused (the caller then makes the copy on its own).
const BUSY: usize = 5;
const NO_HEAP: usize = 6;
const REFUSED: usize = 7;
/// A reserved copy with more tiles than laid out, made on its own.
const MORE_TILES: usize = 8;
/// Layouts given back to the card's memory ([`Evicted`]).
const EVICTED: usize = 9;
const COUNTS: usize = 10;
static COUNT: [AtomicU64; COUNTS] = [const { AtomicU64::new(0) }; COUNTS];
/// Of the layout made last: members, the bytes of a host copy each, the
/// heaps' bytes.
static LAST: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];

/// The title made `object`, of host description `desc`, at `[address,
/// end)` (a buffer's: its bytes on 64 KiB): a member, if the address is in
/// the pool.
/// `casts`: the formats a texture's host copy is made castable to.
pub(crate) fn member(object: usize, address: usize, end: usize, desc: D3D12_RESOURCE_DESC, casts: Box<[u32]>) {
    if crate::regions::pool_range_of(address).is_none() {
        return;
    }
    let serial = SERIAL.fetch_add(1, Relaxed);
    let mut g = state();
    let s = g.get_or_insert_with(State::default);
    s.alive.insert((object, address), serial);
    s.members.insert(address, Member { object, serial, end, desc, casts });
}

/// Whether a texture of the pool that only the title's shaders write is made a
/// render target too (`LARP_POOL_CLEARABLE`; on unless `0`).
///
/// Its contents stay at a discard now (`crate::barriers` `discard_zero`), but
/// one with a clear value, or all with `LARP_DISCARD_ZERO=pooled`, are given
/// zeros there. A texture of unordered access alone can
/// only be given zeros by a copy of every byte; the card clears a render target
/// by its compression data. The title sees no difference: it names no target
/// view of it. Of one plane, one sample, one or two dimensions, in a format
/// the card draws to. (After larp-more-better 0.8.1, GPL-3.0.)
pub(crate) fn clearable(desc: &D3D12_RESOURCE_DESC) -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let on = *ON.get_or_init(|| {
        let on = std::env::var("LARP_POOL_CLEARABLE").map_or(true, |v| v.trim() != "0");
        tracing::info!(on, "alias pool: a texture only shaders write is made a render target too, to be cleared and not copied over (LARP_POOL_CLEARABLE)");
        on
    });
    on && clearable_kind(desc) && draws_to(desc.Format)
}

fn clearable_kind(desc: &D3D12_RESOURCE_DESC) -> bool {
    use windows::Win32::Graphics::Direct3D12::{
        D3D12_RESOURCE_DIMENSION_TEXTURE1D, D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL, D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
    };
    matches!(desc.Dimension, D3D12_RESOURCE_DIMENSION_TEXTURE1D | D3D12_RESOURCE_DIMENSION_TEXTURE2D)
        && desc.Layout != D3D12_TEXTURE_LAYOUT_ROW_MAJOR
        && desc.SampleDesc.Count == 1
        && desc.Flags.0 & (D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET.0 | D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL.0) == 0
        && desc.Flags.0 & D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS.0 != 0
        // Whole formats of one plane (no typeless ones: a clear value names a whole format).
        && matches!(desc.Format.0, 2..=4 | 10..=14 | 16..=18 | 24..=26 | 28 | 30..=32 | 34..=38 | 41..=43
            | 49..=52 | 54 | 56..=59 | 61..=64)
}

/// Whether the card draws to `format` (asked once a format).
fn draws_to(format: windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT) -> bool {
    use windows::Win32::Graphics::Direct3D12::{
        D3D12_FEATURE_DATA_FORMAT_SUPPORT, D3D12_FEATURE_FORMAT_SUPPORT, D3D12_FORMAT_SUPPORT1_RENDER_TARGET,
    };
    static ASKED: Mutex<BTreeMap<i32, bool>> = Mutex::new(BTreeMap::new());
    let mut asked = ASKED.lock().unwrap_or_else(|e| e.into_inner());
    *asked.entry(format.0).or_insert_with(|| {
        let Some(host) = crate::host::host() else { return false };
        let mut support = D3D12_FEATURE_DATA_FORMAT_SUPPORT { Format: format, ..Default::default() };
        // SAFETY: a plain question to a live device, its answer's size given.
        unsafe {
            host.device.CheckFeatureSupport(
                D3D12_FEATURE_FORMAT_SUPPORT,
                (&raw mut support).cast(),
                size_of_val(&support) as u32,
            )
        }
        .is_ok()
            && support.Support1.0 & D3D12_FORMAT_SUPPORT1_RENDER_TARGET.0 != 0
    })
}

/// Names each member apart from every other one, also from one the title made
/// later with the same object at the same address ([`Member::serial`]).
static SERIAL: AtomicU64 = AtomicU64::new(0);

/// `object` at `address` ended.
pub(crate) fn gone(object: usize, address: usize) {
    let mut g = state();
    let Some(s) = g.as_mut() else { return };
    s.alive.remove(&(object, address));
    if s.members.get(&address).is_some_and(|m| m.object == object) {
        s.members.remove(&address);
    }
}

/// Where the host copy of the texture at `address`, of host description
/// `desc`, is placed: the heap and the offset. `None`: it is made with
/// memory of its own.
pub(crate) fn texture(address: usize, desc: &D3D12_RESOURCE_DESC) -> Option<Where> {
    let found = place(address, desc);
    if found.is_some() {
        COUNT[PLACED_TEXTURES].fetch_add(1, Relaxed);
    }
    found
}

/// As [`texture`], for the host copy of the buffer at `address` of `size`
/// bytes (on 64 KiB).
pub(crate) fn buffer(address: usize, size: u64) -> Option<(ID3D12Heap, u64)> {
    let found = match place(address, &buffer_desc(size))? {
        Where::Placed(heap, offset) => Some((heap, offset)),
        Where::Tiled(..) => None,
    };
    if found.is_some() {
        COUNT[PLACED_BUFFERS].fetch_add(1, Relaxed);
    }
    found
}

/// A placement the host refused: the caller made the copy on its own.
pub(crate) fn refused() {
    COUNT[REFUSED].fetch_add(1, Relaxed);
}

/// The private data under which a placed resource holds its heap ([`hold`]).
const KEY: windows::core::GUID = windows::core::GUID::from_u128(0x8e0b2f64_6c1d_4e57_9a33_51d0c7a4e2b9);

/// Whether host resource `resource` was placed in a pool's heap ([`hold`]):
/// its memory is other members' too, so what it held before the title took
/// it into use again is not what it was left with.
pub(crate) fn pooled(resource: &ID3D12Resource) -> bool {
    let mut size = 0u32;
    // SAFETY: a plain query on a live object; no data is asked for, only its size.
    unsafe { resource.GetPrivateData(&KEY, &mut size, None) }.is_ok() && size != 0
}

/// `resource`, placed in `heap`, holds it until the host destroys it.
/// `false` where it cannot be made to (said once): the caller lets the
/// resource go and makes the copy on its own.
pub(crate) fn hold(resource: &ID3D12Resource, heap: &ID3D12Heap) -> bool {
    // SAFETY: a plain call on a live object; the host takes a reference of
    // its own to the heap and releases it when it destroys the resource.
    match unsafe { resource.SetPrivateDataInterface(&KEY, heap) } {
        Ok(()) => true,
        Err(e) => {
            static SAID: std::sync::Once = std::sync::Once::new();
            SAID.call_once(|| tracing::warn!(error = %e, "alias pool: a resource placed in its heap could not be made to hold the heap: made on its own (said once)"));
            false
        }
    }
}

/// [`hold`] for a copy whose tiles lie in several heaps: the first as there, each more under a key
/// of its own.
fn hold_all(resource: &ID3D12Resource, parts: &[Part]) -> bool {
    let Some((first, more)) = parts.split_first() else { return false };
    hold(resource, &first.heap)
        && more.iter().enumerate().all(|(n, part)| {
            let key = windows::core::GUID { data1: KEY.data1.wrapping_add(n as u32 + 1), ..KEY };
            // SAFETY: as in [`hold`].
            unsafe { resource.SetPrivateDataInterface(&key, &part.heap) }.is_ok()
        })
}

/// The description of a host buffer of `size` bytes, as
/// `Host::uav_buffer_from` makes it.
pub(crate) fn buffer_desc(size: u64) -> D3D12_RESOURCE_DESC {
    use windows::Win32::Graphics::Direct3D12::{D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS, D3D12_TEXTURE_LAYOUT_ROW_MAJOR};
    use windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC;
    D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
        Width: size.max(1),
        Height: 1,
        DepthOrArraySize: 1,
        MipLevels: 1,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        Flags: D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
        ..Default::default()
    }
}

fn same(a: &D3D12_RESOURCE_DESC, b: &D3D12_RESOURCE_DESC) -> bool {
    (a.Dimension, a.Width, a.Height, a.DepthOrArraySize, a.MipLevels, a.Format, a.SampleDesc.Count, a.SampleDesc.Quality, a.Flags)
        == (b.Dimension, b.Width, b.Height, b.DepthOrArraySize, b.MipLevels, b.Format, b.SampleDesc.Count, b.SampleDesc.Quality, b.Flags)
}

fn place(address: usize, desc: &D3D12_RESOURCE_DESC) -> Option<Where> {
    let range = crate::regions::pool_range_of(address)?;
    if !crate::cardmem::share_pool() {
        return None;
    }
    let placement = crate::regions::pool_placements();
    let mut g = state();
    let s = g.as_mut()?;
    if !s.layouts.iter().any(|l| l.range == range && l.placement == placement) {
        // The layouts of placements before this one go, and of reservations
        // the title freed: their heaps stay with what is still placed in
        // them.
        let live = crate::regions::pool_ranges();
        let (kept, gone): (Vec<Layout>, Vec<Layout>) =
            std::mem::take(&mut s.layouts).into_iter().partition(|l| l.placement == placement && live.contains(&l.range));
        s.layouts = kept;
        if evicts() && !gone.is_empty() {
            let now = Left { frame: crate::frame::current(), at: std::time::Instant::now() };
            s.leaving.extend(gone.into_iter().map(|l| (now, l)));
            LEAVING.store(true, Release);
        }
        s.refused.retain(|r| r.2 == placement && live.contains(&(r.0, r.1)));
        if s.refused.contains(&(range.0, range.1, placement)) {
            return None;
        }
        match lay_out(&s.members, range, placement) {
            Ok(layout) => s.layouts.push(layout),
            Err(Why::Busy) => {
                COUNT[BUSY].fetch_add(1, Relaxed);
                return None;
            }
            Err(Why::NoHeap) => {
                COUNT[NO_HEAP].fetch_add(1, Relaxed);
                s.refused.push((range.0, range.1, placement));
                return None;
            }
        }
    }
    let layout = s.layouts.iter_mut().find(|l| l.range == range && l.placement == placement)?;
    let Some(place) = layout.places.get(&address) else {
        COUNT[LATE].fetch_add(1, Relaxed);
        return None;
    };
    if !same(&place.desc, desc) {
        COUNT[UNLIKE].fetch_add(1, Relaxed);
        return None;
    }
    let (heap, offset, tiles) = (place.heap, place.offset, place.tiles.clone());
    let found = match tiles {
        Some(tiles) => {
            let Some(parts) = layout.heaps_of(heap, &tiles.tiles) else {
                COUNT[NO_HEAP].fetch_add(1, Relaxed);
                return None;
            };
            Where::Tiled(TileMap { parts, ..tiles })
        }
        None => {
            let Some((heap, offset)) = layout.heap_at(heap, offset) else {
                COUNT[NO_HEAP].fetch_add(1, Relaxed);
                return None;
            };
            Where::Placed(heap, offset)
        }
    };
    let Layout { touched, places, .. } = layout;
    if let Some(place) = places.get(&address) {
        touched.note(address, place, (places.len(), LAST[2].load(Relaxed)));
    }
    Some(found)
}

/// `LARP_POOL_EVICT=0` leaves the heaps of an earlier pool to the last host
/// copy in them, as before.
fn evicts() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("LARP_POOL_EVICT").map_or(true, |v| v.trim() != "0"))
}

/// Whether a layout waits to be evicted ([`State::leaving`]).
static LEAVING: AtomicBool = AtomicBool::new(false);

/// Frames a replaced layout is left alone: work recorded before the title's
/// frame reset and sent after it has started by then.
const LEAVE_AFTER: u64 = 60;

/// As [`LEAVE_AFTER`] once [`LEAVE_TIME`] has passed too: at a few frames a
/// second 60 frames are 20 s, with both pools on the card, which is what made
/// the frames that slow. Still many more frames than are ever in flight.
const LEAVE_AFTER_SLOW: u64 = 12;
const LEAVE_TIME: std::time::Duration = std::time::Duration::from_secs(1);

/// When a layout was replaced.
#[derive(Clone, Copy)]
struct Left {
    frame: u64,
    at: std::time::Instant,
}

impl Left {
    /// Whether it has been left alone long enough at `now`.
    fn long_ago(self, now: Left) -> bool {
        let frames = now.frame.saturating_sub(self.frame);
        frames >= LEAVE_AFTER || frames >= LEAVE_AFTER_SLOW && now.at.saturating_duration_since(self.at) >= LEAVE_TIME
    }
}

/// Whether a layout replaced at `since`, whose members had `serials`,
/// can be evicted: long enough ago, and none of the title's objects laid out
/// in it is alive. (The pool's placement number alone does not say so: it
/// moves with every reservation of the pool's kind, one inside the pool the
/// title still has included.)
fn done_with(since: Left, now: Left, mut serials: impl Iterator<Item = u64>, alive: impl Fn(u64) -> bool) -> bool {
    since.long_ago(now) && !serials.any(alive)
}

/// Evicts the heaps of the layouts no title object is left in, once the
/// submissions in flight have run. At each submission ([`send`]).
fn leave() {
    if !LEAVING.load(Acquire) {
        return;
    }
    let now = Left { frame: crate::frame::current(), at: std::time::Instant::now() };
    let gone: Vec<Layout> = {
        let mut g = state();
        let Some(s) = g.as_mut() else { return };
        if s.leaving.iter().all(|(since, _)| !since.long_ago(now)) {
            return;
        }
        let alive: std::collections::HashSet<u64> = s.alive.values().copied().collect();
        let (gone, left): (Vec<_>, Vec<_>) = std::mem::take(&mut s.leaving)
            .into_iter()
            .partition(|(since, l)| done_with(*since, now, l.places.values().map(|p| p.serial), |n| alive.contains(&n)));
        // Looked at again later, not at every submission.
        s.leaving = left.into_iter().map(|(since, l)| (if since.long_ago(now) { now } else { since }, l)).collect();
        LEAVING.store(!s.leaving.is_empty(), Release);
        gone.into_iter().map(|(_, l)| l).collect()
    };
    for layout in gone {
        crate::host::retire(Evicted(layout.all_heaps()));
    }
}

/// The heaps of an earlier pool, given back to the card's memory when dropped:
/// evicted, not left to the last host copy in them. A list the title recorded
/// once and never resets nor releases holds a few of those copies, which kept
/// whole heaps (about 500 MB at 1080p) on the card after each change of the
/// upscaler or its mode. The heap itself still goes with its last copy.
/// After VCRR v0.3.0 (5717eb6, GPL-3.0-or-later).
struct Evicted(Vec<ID3D12Heap>);
// SAFETY: D3D12 objects are free-threaded.
unsafe impl Send for Evicted {}

impl Drop for Evicted {
    fn drop(&mut self) {
        use windows::Win32::Graphics::Direct3D12::ID3D12Pageable;
        use windows::core::Interface;
        let Some(host) = crate::host::host() else { return };
        let pageables: Vec<Option<ID3D12Pageable>> = self.0.iter().map(|h| h.cast().ok()).collect();
        // SAFETY: the heaps are alive (held here), and nothing sent from now on uses them.
        match unsafe { host.device.Evict(&pageables) } {
            Ok(()) => {
                // SAFETY: plain descriptions of live heaps.
                let bytes: u64 = self.0.iter().map(|h| unsafe { h.GetDesc() }.SizeInBytes).sum();
                COUNT[EVICTED].fetch_add(1, Relaxed);
                tracing::info!(mb = bytes >> 20, "alias pool: the heaps of a pool the title gave back were evicted (LARP_POOL_EVICT)");
            }
            Err(e) => tracing::warn!(error = %e, "alias pool: the heaps of a pool the title gave back could not be evicted"),
        }
    }
}

/// `LARP_TILED_POOL=0` keeps the pool's textures placed whole.
fn tiled_asked() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("LARP_TILED_POOL").map_or(true, |v| v.trim() != "0"))
}

fn tiled_size(host: &crate::host::Host, desc: &D3D12_RESOURCE_DESC) -> Option<u64> {
    let desc = reserved_desc(desc);
    let info = unsafe { host.device.GetResourceAllocationInfo(0, &[desc]) };
    (info.SizeInBytes != u64::MAX && info.Alignment != 0).then_some(info.SizeInBytes)
}

pub(crate) fn reserved_desc(desc: &D3D12_RESOURCE_DESC) -> D3D12_RESOURCE_DESC {
    let mut desc = *desc;
    if desc.Dimension != D3D12_RESOURCE_DIMENSION_BUFFER {
        desc.Layout = D3D12_TEXTURE_LAYOUT_64KB_UNDEFINED_SWIZZLE;
    }
    desc.Alignment = 0;
    desc
}

struct Mapping {
    resource: ID3D12Resource,
    parts: Vec<Part>,
    tiles: Arc<[u32]>,
    count: u32,
}
unsafe impl Send for Mapping {}

static MAPPINGS: Mutex<Vec<Mapping>> = Mutex::new(Vec::new());
static MAPPINGS_DUE: AtomicBool = AtomicBool::new(false);

#[derive(Default)]
struct TileRanges {
    flags: Vec<D3D12_TILE_RANGE_FLAGS>,
    starts: Vec<u32>,
    counts: Vec<u32>,
}

impl TileRanges {
    /// The ranges of the heap of tiles `[first, first + count)` that `tiles` lie in; those that lie
    /// in another heap are left as they are.
    fn fill(&mut self, tiles: &[u32], first: u32, count: u64) {
        self.flags.clear();
        self.starts.clear();
        self.counts.clear();
        let here = |t: u32| u64::from(t.wrapping_sub(first)) < count;
        for run in tiles.chunk_by(|&a, &b| if here(a) { here(b) && a.checked_add(1) == Some(b) } else { !here(b) }) {
            self.flags.push(if here(run[0]) { D3D12_TILE_RANGE_FLAG_NONE } else { D3D12_TILE_RANGE_FLAG_SKIP });
            self.starts.push(if here(run[0]) { run[0] - first } else { 0 });
            self.counts.push(run.len() as u32);
        }
    }
}

#[cfg(test)]
fn ranges(tiles: &[u32]) -> TileRanges {
    let mut out = TileRanges::default();
    out.fill(tiles, 0, 1 << 32);
    out
}

pub(crate) fn map(resource: &ID3D12Resource, tiles: &TileMap) -> bool {
    let Some(host) = crate::host::host() else { return false };
    let mut count = 0u32;
    unsafe { host.device.GetResourceTiling(resource, Some(&mut count), None, None, None, 0, std::ptr::null_mut()) };
    if !tiles.takes(count) || !hold_all(resource, &tiles.parts) {
        COUNT[MORE_TILES].fetch_add(1, Relaxed);
        return false;
    }
    let mapping = Mapping { resource: resource.clone(), parts: tiles.parts.clone(), tiles: tiles.tiles.clone(), count };
    MAPPINGS.lock().unwrap_or_else(|e| e.into_inner()).push(mapping);
    MAPPINGS_DUE.store(true, Release);
    true
}

pub(crate) fn send(host: &crate::host::Host) {
    leave();
    if !MAPPINGS_DUE.swap(false, Acquire) {
        return;
    }
    let mappings = std::mem::take(&mut *MAPPINGS.lock().unwrap_or_else(|e| e.into_inner()));
    if mappings.is_empty() {
        return;
    }
    host.tiles_send(false, |queue| {
        let mut batch = TileRanges::default();
        for (m, part) in mappings.iter().flat_map(|m| m.parts.iter().map(move |part| (m, part))) {
            let tiles = &m.tiles[..m.count as usize];
            // (A copy may take fewer tiles than were laid out for it.)
            if !tiles.iter().any(|&t| part.holds(t)) {
                continue;
            }
            batch.fill(tiles, part.first, part.count);
            let first = [D3D12_TILED_RESOURCE_COORDINATE::default()];
            let size = [D3D12_TILE_REGION_SIZE { NumTiles: m.count, UseBox: false.into(), ..Default::default() }];
            unsafe {
                queue.UpdateTileMappings(
                    &m.resource,
                    1,
                    Some(first.as_ptr()),
                    Some(size.as_ptr()),
                    &part.heap,
                    batch.starts.len() as u32,
                    Some(batch.flags.as_ptr()),
                    Some(batch.starts.as_ptr()),
                    Some(batch.counts.as_ptr()),
                    D3D12_TILE_MAPPING_FLAG_NONE,
                );
            }
        }
    });
    host.geometry_tiles_sent();
    crate::host::retire(mappings);
}

fn tiled_gate(one_heap: bool, share_pool: bool, tier: i32, amd: bool, wine: bool) -> bool {
    one_heap && share_pool && tier >= D3D12_TILED_RESOURCES_TIER_2.0 && !amd && !wine
}

fn whole_in_tiles(desc: &D3D12_RESOURCE_DESC, tier: i32) -> bool {
    desc.Dimension == D3D12_RESOURCE_DIMENSION_BUFFER
        || (desc.Flags & D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL).0 != 0
        || (desc.Dimension == D3D12_RESOURCE_DIMENSION_TEXTURE3D && tier < D3D12_TILED_RESOURCES_TIER_3.0)
}

fn isolate(
    descs: &[D3D12_RESOURCE_DESC],
    sizes: &[u64],
    pages_of: &[Vec<[usize; 2]>],
    covered: &[Vec<bool>],
    shares: &mut [Vec<bool>],
) -> usize {
    let cover = |i: usize| Cover { pages: &pages_of[i], covered: &covered[i], host: sizes[i] };
    keep_apart(descs, sizes, shares, |i, j| !fully_overlapping(&cover(i), &cover(j)))
}

fn keep_apart(
    descs: &[D3D12_RESOURCE_DESC],
    sizes: &[u64],
    shares: &mut [Vec<bool>],
    partial: impl Fn(usize, usize) -> bool,
) -> usize {
    let n = descs.len();
    let mut apart = vec![false; n];
    for i in 0..n {
        for j in (i + 1)..n {
            if shares[i][j] && cross_format_hdr(&descs[i], &descs[j]) && partial(i, j) {
                apart[if sizes[i] <= sizes[j] { i } else { j }] = true;
            }
        }
    }
    for i in (0..n).filter(|&i| apart[i]) {
        for j in 0..n {
            shares[i][j] = false;
            shares[j][i] = false;
        }
    }
    apart.iter().filter(|&&a| a).count()
}

fn cross_format_hdr(a: &D3D12_RESOURCE_DESC, b: &D3D12_RESOURCE_DESC) -> bool {
    let rw = D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET | D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS;
    let hdr_rw = |d: &D3D12_RESOURCE_DESC| {
        d.Dimension == D3D12_RESOURCE_DIMENSION_TEXTURE2D
            && (d.Flags & rw).0 != 0
            && matches!(d.Format, DXGI_FORMAT_R11G11B10_FLOAT | DXGI_FORMAT_R16G16B16A16_FLOAT | DXGI_FORMAT_R32G32B32A32_FLOAT)
    };
    a.Format != b.Format && hdr_rw(a) && hdr_rw(b)
}

struct Cover<'a> {
    pages: &'a [[usize; 2]],
    covered: &'a [bool],
    host: u64,
}

fn fully_overlapping(a: &Cover, b: &Cover) -> bool {
    let whole = |c: &Cover| {
        c.covered.len() == c.pages.len() && c.covered.iter().all(|&on| on) && c.host == c.pages.len() as u64 * PAGE as u64
    };
    a.pages == b.pages && whole(a) && whole(b)
}

fn partly_shared(a: &[u32], b: &[u32]) -> bool {
    a != b && a.iter().any(|t| b.contains(t))
}

fn partly_placed((heap_a, at_a, size_a): (usize, u64, u64), (heap_b, at_b, size_b): (usize, u64, u64)) -> bool {
    heap_a == heap_b && (at_a, size_a) != (at_b, size_b) && at_a < at_b + size_b && at_b < at_a + size_a
}

type Span = ([usize; 2], usize, usize);

fn covered_pages(pages: &[[usize; 2]], spans: &[Span]) -> Vec<bool> {
    pages.iter().map(|&page| spans.iter().any(|&(p, lo, hi)| p == page && lo == 0 && hi == PAGE)).collect()
}

fn common_bytes(spans: &[&[Span]]) -> Vec<Vec<u64>> {
    let n = spans.len();
    let mut on_page: HashMap<[usize; 2], Vec<(usize, usize, usize)>> = HashMap::new();
    for (i, its) in spans.iter().enumerate() {
        for &(page, lo, hi) in its.iter() {
            on_page.entry(page).or_default().push((i, lo, hi));
        }
    }
    let mut common = vec![vec![0u64; n]; n];
    for there in on_page.values() {
        for &(i, a0, a1) in there {
            for &(j, b0, b1) in there {
                if i != j && a1.min(b1) > a0.max(b0) {
                    common[i][j] += (a1.min(b1) - a0.max(b0)) as u64;
                }
            }
        }
    }
    common
}

struct Tiles<'a> {
    whole: &'a [bool],
    pages_of: &'a [Vec<[usize; 2]>],
    covered: &'a [Vec<bool>],
    shares: &'a [Vec<bool>],
    budget: &'a [Vec<u32>],
}

struct TileHeap {
    on: Vec<Vec<usize>>,
    keyed: HashMap<[usize; 2], Vec<usize>>,
    used: Vec<Vec<u32>>,
}

impl TileHeap {
    fn joins(&self, t: usize, i: usize, rules: &Tiles, more: &HashMap<usize, u32>) -> bool {
        self.on[t].iter().all(|&j| {
            j != i && rules.shares[i][j] && self.used[i][j] + more.get(&j).copied().unwrap_or(0) < rules.budget[i][j]
        })
    }

    fn join(&mut self, t: usize, i: usize) {
        for k in 0..self.on[t].len() {
            let j = self.on[t][k];
            self.used[i][j] += 1;
            self.used[j][i] += 1;
        }
        self.on[t].push(i);
    }

    fn fresh(&mut self, i: usize, page: Option<[usize; 2]>) -> usize {
        self.on.push(vec![i]);
        let t = self.on.len() - 1;
        if let Some(page) = page {
            self.keyed.entry(page).or_default().push(t);
        }
        t
    }
}

/// The offsets of those placed whole, the tiles of the others, how many tiles there are, and how
/// many of them (the first) those placed whole take.
fn tile_layout(sizes: &[(u64, u64)], rules: &Tiles) -> (Vec<u64>, Vec<Option<Vec<u32>>>, u64, u64) {
    let tile = PAGE as u64;
    let n = sizes.len();
    let tiles_of = |i: usize| sizes[i].0.div_ceil(tile) as usize;
    let shared_page = |i: usize, k: usize| rules.pages_of[i].get(k).copied().filter(|_| rules.covered[i].get(k) == Some(&true));
    let mut heap = TileHeap { on: Vec::new(), keyed: HashMap::new(), used: vec![vec![0; n]; n] };
    let mut offsets = vec![0u64; n];
    let mut wholes: Vec<usize> = (0..n).filter(|&i| rules.whole[i]).collect();
    wholes.sort_by_key(|&i| (std::cmp::Reverse(sizes[i].0), i));
    for i in wholes {
        let (count, step) = (tiles_of(i), (sizes[i].1 / tile).max(1) as usize);
        let takes = |heap: &TileHeap, at: usize| {
            let mut more: HashMap<usize, u32> = HashMap::new();
            (0..count).all(|k| {
                let t = at + k;
                if heap.on.get(t).is_none_or(Vec::is_empty) {
                    return true;
                }
                let joins = shared_page(i, k).is_some_and(|p| heap.keyed.get(&p).is_some_and(|ts| ts.contains(&t)))
                    && heap.joins(t, i, rules, &more);
                if joins {
                    for &j in &heap.on[t] {
                        *more.entry(j).or_default() += 1;
                    }
                }
                joins
            })
        };
        let mut at = 0;
        while !takes(&heap, at) {
            at += step;
        }
        if heap.on.len() < at + count {
            heap.on.resize(at + count, Vec::new());
        }
        for k in 0..count {
            let t = at + k;
            if heap.on[t].is_empty() {
                heap.on[t].push(i);
                if let Some(page) = shared_page(i, k) {
                    heap.keyed.entry(page).or_default().push(t);
                }
            } else {
                heap.join(t, i);
            }
        }
        offsets[i] = at as u64 * tile;
    }
    let whole_ones = heap.on.len() as u64;
    let mut maps: Vec<Option<Vec<u32>>> = vec![None; n];
    let none = HashMap::new();
    for i in (0..n).filter(|&i| !rules.whole[i]) {
        let mut map = Vec::with_capacity(tiles_of(i));
        for k in 0..tiles_of(i) {
            let page = shared_page(i, k);
            let found = page.and_then(|p| heap.keyed.get(&p)?.iter().copied().find(|&t| heap.joins(t, i, rules, &none)));
            let t = match found {
                Some(t) => {
                    heap.join(t, i);
                    t
                }
                None => heap.fresh(i, page),
            };
            map.push(t as u32);
        }
        maps[i] = Some(map);
    }
    (offsets, maps, heap.on.len() as u64, whole_ones)
}


enum Why {
    Busy,
    NoHeap,
}

/// Which heap a resource of `desc` goes in on a host whose heaps hold one
/// kind: targets, other textures, buffers.
fn kind(desc: &D3D12_RESOURCE_DESC) -> usize {
    if desc.Dimension == D3D12_RESOURCE_DIMENSION_BUFFER {
        2
    } else if (desc.Flags & (D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET | D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL)).0 != 0 {
        0
    } else {
        1
    }
}

/// The layout of reservation `range`, the pool's `placement`th, for
/// `members` (module comment).
fn lay_out(members: &BTreeMap<usize, Member>, range: (usize, usize), placement: u64) -> Result<Layout, Why> {
    let host = crate::host::host().ok_or(Why::NoHeap)?;
    let pages = crate::regions::pool_pages(range.0, range.1).ok_or(Why::Busy)?;
    // (The pages come in address order.)
    let under = |from: usize, to: usize| {
        let first = pages.partition_point(|p| p.0 < from & !(PAGE - 1));
        pages[first..].iter().take_while(move |p| p.0 < to).map(|p| p.1)
    };
    struct One {
        address: usize,
        serial: u64,
        desc: D3D12_RESOURCE_DESC,
        size: u64,
        alignment: u64,
        heap: usize,
        /// Console byte span and per-page sub-ranges (`larpcity/larp#1816`).
        bytes: u64,
        spans: Vec<Span>,
    }
    let mut options = D3D12_FEATURE_DATA_D3D12_OPTIONS::default();
    // SAFETY: a plain query into a structure of the size given.
    let one_heap = unsafe {
        host.device.CheckFeatureSupport(
            D3D12_FEATURE_D3D12_OPTIONS,
            (&raw mut options).cast(),
            size_of::<D3D12_FEATURE_DATA_D3D12_OPTIONS>() as u32,
        )
    }
    .is_ok()
        && options.ResourceHeapTier.0 >= D3D12_RESOURCE_HEAP_TIER_2.0;
    let tier = options.TiledResourcesTier.0;
    let tiled = tiled_gate(one_heap, crate::cardmem::share_pool(), tier, host.is_amd(), crate::host::on_wine()) && tiled_asked();
    let mut ones: Vec<One> = Vec::new();
    let mut by_page: HashMap<[usize; 2], Vec<usize>> = HashMap::new();
    let mut pages_of: Vec<Vec<[usize; 2]>> = Vec::new();
    for (&address, m) in members.range(range.0..range.1) {
        // One the title gave no pages has no memory of the pool's.
        let mut its: Vec<[usize; 2]> = Vec::new();
        for page in under(address, m.end) {
            if !its.contains(&page) {
                its.push(page);
            }
        }
        if its.is_empty() {
            continue;
        }
        let (size, alignment) = if m.desc.Dimension == D3D12_RESOURCE_DIMENSION_BUFFER {
            (m.desc.Width.next_multiple_of(PAGE as u64), PAGE as u64)
        } else {
            // SAFETY: a plain query on a live device.
            let info = unsafe { host.device.GetResourceAllocationInfo(0, &[m.desc]) };
            if info.SizeInBytes == u64::MAX || info.Alignment == 0 {
                continue;
            }
            // What it takes made castable, where the host says: no less
            // than that.
            let castable = castable_info(host, &m.desc, &m.casts);
            let in_tiles = if tiled && !whole_in_tiles(&m.desc, tier) { tiled_size(host, &m.desc) } else { None };
            (
                info.SizeInBytes.max(castable.map_or(0, |c| c.0)).max(in_tiles.unwrap_or(0)),
                info.Alignment.max(castable.map_or(0, |c| c.1)).max(PAGE as u64),
            )
        };
        for &page in &its {
            by_page.entry(page).or_default().push(ones.len());
        }
        pages_of.push(its);
        let first = pages.partition_point(|p| p.0 < address & !(PAGE - 1));
        let spans = pages[first..]
            .iter()
            .take_while(|p| p.0 < m.end)
            .map(|p| (p.1, address.max(p.0) - p.0, m.end.min(p.0 + PAGE) - p.0))
            .collect();
        ones.push(One {
            address,
            serial: m.serial,
            desc: m.desc,
            size,
            alignment,
            heap: if one_heap { 0 } else { kind(&m.desc) },
            bytes: (m.end - address) as u64,
            spans,
        });
    }
    let own: u64 = ones.iter().map(|o| o.size).sum();
    let mut shares: Vec<Vec<bool>> = vec![vec![false; ones.len()]; ones.len()];
    for there in by_page.values() {
        for &i in there {
            for &j in there {
                shares[i][j] = i != j;
            }
        }
    }
    let descs: Vec<D3D12_RESOURCE_DESC> = ones.iter().map(|o| o.desc).collect();
    let sizes: Vec<u64> = ones.iter().map(|o| o.size).collect();
    let covered: Vec<Vec<bool>> = ones.iter().zip(&pages_of).map(|(o, pages)| covered_pages(pages, &o.spans)).collect();
    let mut isolated = if tiled { isolate(&descs, &sizes, &pages_of, &covered, &mut shares) } else { 0 };
    // Issue #215 / larpcity #1816 (hasmangreg, ivorycrayon): two alias-pool members
    // that share a console physical page usually overlap on only part of their bytes,
    // and the title reads retained bytes from the non-overlapping part even across an
    // UNDEFINED barrier. Allowing arbitrary host overlap overwrote those bytes and
    // produced bright red/blue/purple outlines along water edges and silhouettes over
    // water. Limit host overlap to each pair's common console bytes scaled to host size.
    let max_overlap: Option<Vec<Vec<u64>>> = alias_overlap_limit().then(|| {
        let spans: Vec<&[Span]> = ones.iter().map(|o| o.spans.as_slice()).collect();
        let common = common_bytes(&spans);
        let mut allowed = vec![vec![0u64; ones.len()]; ones.len()];
        for i in 0..ones.len() {
            for j in 0..ones.len() {
                if shares[i][j] {
                    allowed[i][j] = allowed_overlap(common[i][j], ones[i].bytes, ones[i].size, ones[j].bytes, ones[j].size);
                }
            }
        }
        allowed
    });
    let heaps_n = if one_heap { 1 } else { 3 };
    let (offsets, placed, baseline_held, maps, whole_ones) = loop {
        let laid = if tiled {
            let whole: Vec<bool> = ones.iter().map(|o| whole_in_tiles(&o.desc, tier)).collect();
            let sized: Vec<(u64, u64)> = ones.iter().map(|o| (o.size, o.alignment)).collect();
            let budget: Vec<Vec<u32>> = match &max_overlap {
                Some(allowed) => allowed
                    .iter()
                    .map(|row| row.iter().map(|&b| u32::try_from(b / PAGE as u64).unwrap_or(u32::MAX)).collect())
                    .collect(),
                None => vec![vec![u32::MAX; ones.len()]; ones.len()],
            };
            let rules = Tiles { whole: &whole, pages_of: &pages_of, covered: &covered, shares: &shares, budget: &budget };
            let (offsets, maps, top, whole_ones) = tile_layout(&sized, &rules);
            let mut placed: Vec<(u64, u64, usize)> =
                (0..ones.len()).filter(|&i| whole[i]).map(|i| (offsets[i], offsets[i] + ones[i].size, i)).collect();
            placed.push((0, top * PAGE as u64, usize::MAX));
            (offsets, vec![placed], own, maps, whole_ones)
        } else {
            let items: Vec<(u64, u64, usize, usize)> = ones.iter().map(|o| (o.size, o.alignment, o.heap, o.address)).collect();
            let (offsets, placed, held) = pack_alias_heaps(&items, &shares, max_overlap.as_deref(), heaps_n);
            (offsets, placed, held, vec![None; ones.len()], 0)
        };
        if !tiled {
            break laid;
        }
        let (offsets, maps) = (&laid.0, &laid.3);
        let more = keep_apart(&descs, &sizes, &mut shares, |i, j| match (&maps[i], &maps[j]) {
            (Some(a), Some(b)) => partly_shared(a, b),
            (None, None) => partly_placed((ones[i].heap, offsets[i], sizes[i]), (ones[j].heap, offsets[j], sizes[j])),
            _ => false,
        });
        if more == 0 {
            break laid;
        }
        isolated += more;
    };
    if isolated != 0 {
        tracing::info!(isolated, tiled, "alias pool: kept partially overlapping cross-format HDR textures apart");
    }
    let tile_maps: Vec<Option<TileMap>> = maps
        .into_iter()
        .enumerate()
        .map(|(i, map)| {
            let exact = (0..ones.len()).any(|j| shares[i][j] && cross_format_hdr(&descs[i], &descs[j]));
            map.map(|tiles| TileMap { tiles: tiles.into(), exact, parts: Vec::new() })
        })
        .collect();
    let flags: [D3D12_HEAP_FLAGS; 3] = if one_heap {
        [D3D12_HEAP_FLAG_NONE; 3]
    } else {
        [D3D12_HEAP_FLAG_ALLOW_ONLY_RT_DS_TEXTURES, D3D12_HEAP_FLAG_ALLOW_ONLY_NON_RT_DS_TEXTURES, D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS]
    };
    let mut heaps: Vec<ID3D12Heap> = Vec::new();
    let mut held = 0u64;
    // In tiles there is one heap, which can lie in parts.
    let all_tiles = placed.first().and_then(|there| there.last()).map_or(0, |p| p.1 / PAGE as u64);
    let parts = (tiled && part_tiles() != 0 && all_tiles != 0).then(|| {
        let whole = |p: &&(u64, u64, usize)| p.2 != usize::MAX;
        let alignment = placed[0].iter().filter(whole).map(|p| ones[p.2].alignment).max().unwrap_or(0).max(PAGE as u64);
        let mut wholes: Vec<(u32, u32)> = placed[0]
            .iter()
            .filter(whole)
            .map(|p| ((p.0 / PAGE as u64) as u32, (p.1 - p.0).div_ceil(PAGE as u64) as u32))
            .collect();
        let starts = cuts(&mut wholes, whole_ones as u32, all_tiles as u32, part_tiles(), (alignment / PAGE as u64) as u32);
        Parts { alignment, made: vec![None; starts.len() - 1], starts }
    });
    for (n, there) in placed.iter().enumerate().filter(|_| parts.is_none()) {
        let top = there.iter().map(|p| p.1).max().unwrap_or(0).max(PAGE as u64).next_multiple_of(PAGE as u64);
        let alignment = there.iter().map(|p| ones.get(p.2).map_or(PAGE as u64, |o| o.alignment)).max().unwrap_or(PAGE as u64);
        let desc = D3D12_HEAP_DESC {
            SizeInBytes: top.next_multiple_of(alignment),
            Properties: D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() },
            Alignment: alignment,
            Flags: flags[n],
        };
        let mut heap: Option<ID3D12Heap> = None;
        // SAFETY: plain creation.
        let made = unsafe { host.device.CreateHeap(&desc, &mut heap) };
        let Some(heap) = made.as_ref().ok().and(heap) else {
            tracing::warn!(
                error = ?made.err(),
                bytes = desc.SizeInBytes,
                "alias pool: no heap for its host copies: each gets memory of its own"
            );
            return Err(Why::NoHeap);
        };
        crate::hostmem::heap(crate::hostmem::Pool::AliasPool, &heap);
        crate::residency::set_heap(&host.device, &heap, crate::residency::Priority::Critical);
        crate::host::name(&heap, || format!("the alias pool {:#x}+{:#x}, heap {n}", range.0, range.1 - range.0));
        held += desc.SizeInBytes;
        heaps.push(heap);
    }
    COUNT[LAID_OUT].fetch_add(1, Relaxed);
    LAST[0].store(ones.len() as u64, Relaxed);
    LAST[1].store(own, Relaxed);
    LAST[2].store(held, Relaxed);
    let laid = if parts.is_some() { all_tiles * PAGE as u64 } else { held };
    let saved_mb = baseline_held.saturating_sub(laid) >> 20;
    tracing::info!(
        "alias pool: {:#x}+{:#x}: {} members, {} MB with memory of their own each, shared in {} MB of {} heap(s) of {} \
         (baseline {} MB, saved {} MB)",
        range.0,
        range.1 - range.0,
        ones.len(),
        own >> 20,
        laid >> 20,
        parts.as_ref().map_or(heaps.len(), |p| p.made.len()),
        match &parts {
            Some(_) => "tiles, each made with the first copy in it",
            None if tiled => "tiles",
            None => "placed resources",
        },
        baseline_held >> 20,
        saved_mb,
    );
    let places = ones
        .iter()
        .zip(tile_maps)
        .enumerate()
        .map(|(i, (o, tiles))| (o.address, Place { heap: o.heap, offset: offsets[i], size: o.size, desc: o.desc, tiles, serial: o.serial }))
        .collect();
    Ok(Layout { range, placement, heaps, parts, places, touched: Touched::default() })
}

/// Evaluates one deterministic placement `(order, max_overlap_fit)` for
/// `items = [(size, alignment, heap, tie_key)]` under the strict overlap rule
/// (`i` and `j` may overlap iff `shares[i][j]` and the overlap does not exceed
/// `max_overlap[i][j]` when bounded), returning `(offsets, placed, total_heap_bytes)`.
fn pack_one_order(
    items: &[(u64, u64, usize, usize)],
    shares: &[Vec<bool>],
    max_overlap: Option<&[Vec<u64>]>,
    heaps_n: usize,
    order: &[usize],
    max_overlap_fit: bool,
) -> (Vec<u64>, Vec<Vec<(u64, u64, usize)>>, u64) {
    let mut placed: Vec<Vec<(u64, u64, usize)>> = vec![Vec::new(); heaps_n];
    let mut ends: Vec<Vec<u64>> = vec![vec![0]; heaps_n];
    let mut heap_top: Vec<u64> = vec![0; heaps_n];
    let mut offsets = vec![0u64; items.len()];
    for &i in order {
        let (size, alignment, heap, _) = items[i];
        let there = &mut placed[heap];
        let cur_top = heap_top[heap];
        let at = if !max_overlap_fit {
            ends[heap]
                .iter()
                .map(|&end| end.next_multiple_of(alignment))
                .find(|&at| {
                    there.iter().all(|&(from, to, j)| {
                        if to <= at || from >= at + size {
                            return true;
                        }
                        if !shares[i][j] {
                            return false;
                        }
                        match max_overlap {
                            Some(lim) => to.min(at + size) - from.max(at) <= lim[i][j],
                            None => true,
                        }
                    })
                })
                .unwrap_or(0)
        } else {
            let mut best: Option<(u64, u64, u64)> = None;
            let mut last_at = u64::MAX;
            for &end in &ends[heap] {
                let at = end.next_multiple_of(alignment);
                if at == last_at {
                    continue;
                }
                last_at = at;
                let end_at = at + size;
                let mut valid = true;
                let mut overlap = 0u64;
                for &(from, to, j) in there.iter() {
                    if to <= at || from >= end_at {
                        continue;
                    }
                    if !shares[i][j] {
                        valid = false;
                        break;
                    }
                    let ov = to.min(end_at) - from.max(at);
                    if let Some(lim) = max_overlap
                        && ov > lim[i][j]
                    {
                        valid = false;
                        break;
                    }
                    overlap += ov;
                }
                if !valid {
                    continue;
                }
                let new_top = cur_top.max(end_at);
                let better = match best {
                    None => true,
                    Some((b_top, b_ov, b_at)) => {
                        new_top < b_top
                            || (new_top == b_top && (overlap > b_ov || (overlap == b_ov && at < b_at)))
                    }
                };
                if better {
                    best = Some((new_top, overlap, at));
                }
            }
            best.map_or(0, |(_, _, at)| at)
        };
        offsets[i] = at;
        let end = at + size;
        there.push((at, end, i));
        heap_top[heap] = heap_top[heap].max(end);
        let ends = &mut ends[heap];
        if let Err(spot) = ends.binary_search(&end) {
            ends.insert(spot, end);
        }
    }
    let total_bytes: u64 = placed
        .iter()
        .map(|there| {
            let top = there
                .iter()
                .map(|p| p.1)
                .max()
                .unwrap_or(0)
                .max(PAGE as u64)
                .next_multiple_of(PAGE as u64);
            let align = there
                .iter()
                .map(|p| items[p.2].1)
                .max()
                .unwrap_or(PAGE as u64);
            top.next_multiple_of(align)
        })
        .sum();
    (offsets, placed, total_bytes)
}

/// Packs alias-pool members across several fast deterministic orderings and
/// overlap-fit heuristics, returning the smallest valid layout alongside the
/// original greedy baseline's total byte size.
fn pack_alias_heaps(
    items: &[(u64, u64, usize, usize)],
    shares: &[Vec<bool>],
    max_overlap: Option<&[Vec<u64>]>,
    heaps_n: usize,
) -> (Vec<u64>, Vec<Vec<(u64, u64, usize)>>, u64) {
    let n = items.len();
    let mut size_order: Vec<usize> = (0..n).collect();
    size_order.sort_by_key(|&i| (std::cmp::Reverse(items[i].0), items[i].3));

    let baseline = pack_one_order(items, shares, max_overlap, heaps_n, &size_order, false);
    let baseline_bytes = baseline.2;
    if n <= 2 {
        return (baseline.0, baseline.1, baseline_bytes);
    }

    let mut conflict_weight = vec![0u64; n];
    let mut conflict_degree = vec![0u64; n];
    let mut sharing_degree = vec![0usize; n];
    for i in 0..n {
        let mut cw = 0u64;
        let mut cd = 0u64;
        let mut sd = 0usize;
        for j in 0..n {
            if i == j || items[i].2 != items[j].2 {
                continue;
            }
            let can_overlap = shares[i][j] && max_overlap.is_none_or(|lim| lim[i][j] > 0);
            if can_overlap {
                sd += 1;
            } else {
                cw = cw.saturating_add(items[j].0);
                cd += 1;
            }
        }
        conflict_weight[i] = cw;
        conflict_degree[i] = cd;
        sharing_degree[i] = sd;
    }

    let mut cw_order: Vec<usize> = (0..n).collect();
    cw_order.sort_by_key(|&i| (std::cmp::Reverse(conflict_weight[i]), std::cmp::Reverse(items[i].0), items[i].3));

    let mut pinned_order: Vec<usize> = (0..n).collect();
    pinned_order.sort_by_key(|&i| (sharing_degree[i], std::cmp::Reverse(items[i].0), items[i].3));

    let mut prod_order: Vec<usize> = (0..n).collect();
    prod_order.sort_by_key(|&i| (std::cmp::Reverse(items[i].0.saturating_mul(conflict_degree[i] + 1)), items[i].3));

    let mut best = baseline;
    for (order, max_ov) in [
        (&size_order, true),
        (&cw_order, false),
        (&cw_order, true),
        (&pinned_order, false),
        (&pinned_order, true),
        (&prod_order, true),
    ] {
        let cand = pack_one_order(items, shares, max_overlap, heaps_n, order, max_ov);
        if cand.2 < best.2 {
            best = cand;
        }
    }
    (best.0, best.1, baseline_bytes)
}

/// Whether alias-pool host overlaps are bounded to each pair's common console bytes
/// (`LARP_ALIAS_OVERLAP_LIMIT`: unset or anything but `0` is on; larpcity #1816).
fn alias_overlap_limit() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        let on = std::env::var_os("LARP_ALIAS_OVERLAP_LIMIT")
            .is_none_or(|v| v.to_str().map(str::trim) != Some("0"));
        tracing::info!(on, "alias pool: common-byte overlap limit (LARP_ALIAS_OVERLAP_LIMIT)");
        on
    })
}

/// Maximum host byte overlap allowed between two alias-pool members that share `common`
/// console bytes, scaled to the smaller of each member's host size fraction.
fn allowed_overlap(common: u64, bytes_a: u64, size_a: u64, bytes_b: u64, size_b: u64) -> u64 {
    let scaled = |bytes: u64, size: u64| {
        (common.min(bytes) as u128 * size as u128 / bytes.max(1) as u128) as u64
    };
    scaled(bytes_a, size_a).min(scaled(bytes_b, size_b))
}

/// The size and alignment of a texture of `desc` made castable to `casts`,
/// where there are any and the host has the call that says.
fn castable_info(host: &crate::host::Host, desc: &D3D12_RESOURCE_DESC, casts: &[u32]) -> Option<(u64, u64)> {
    use windows::Win32::Graphics::Direct3D12::{D3D12_MIP_REGION, D3D12_RESOURCE_DESC1, ID3D12Device12};
    use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT;
    use windows::core::Interface;
    if casts.is_empty() {
        return None;
    }
    let device: ID3D12Device12 = host.device.cast().ok()?;
    let desc1 = D3D12_RESOURCE_DESC1 {
        Dimension: desc.Dimension,
        Alignment: desc.Alignment,
        Width: desc.Width,
        Height: desc.Height,
        DepthOrArraySize: desc.DepthOrArraySize,
        MipLevels: desc.MipLevels,
        Format: desc.Format,
        SampleDesc: desc.SampleDesc,
        Layout: desc.Layout,
        Flags: desc.Flags,
        SamplerFeedbackMipRegion: D3D12_MIP_REGION::default(),
    };
    let formats: Vec<DXGI_FORMAT> = casts.iter().map(|&f| DXGI_FORMAT(f as i32)).collect();
    let (count, list) = (formats.len() as u32, formats.as_ptr());
    // SAFETY: one description, its one list of `count` formats.
    let info = unsafe { device.GetResourceAllocationInfo3(0, 1, &desc1, Some(&count), Some(&list), None) };
    (info.SizeInBytes != u64::MAX && info.Alignment != 0).then_some((info.SizeInBytes, info.Alignment))
}

/// The diagnostics report's line.
#[cfg(feature = "diagnostics")]
pub(crate) fn report() {
    let c: [u64; COUNTS] = std::array::from_fn(|i| COUNT[i].load(Relaxed));
    let members = state().as_ref().map_or(0, |s| s.members.len());
    tracing::debug!(
        "memory of the alias pool, shared on the host (on: {}): {members} title objects in it now; layouts made {}, the last \
         of {} members, {} MB with memory of its own each, {} MB in its heaps; host copies placed in a heap since the start: \
         {} textures, {} buffers; made with memory of their own: {} not in the layout (made after it), {} of another \
         description than laid out, {} whose placement the host refused, {} with more tiles than laid out (each expected 0); layouts put off because the \
         pages' table was busy {}, heaps refused {}; layouts evicted {}",
        u8::from(crate::cardmem::share_pool()),
        c[LAID_OUT],
        LAST[0].load(Relaxed),
        LAST[1].load(Relaxed) >> 20,
        LAST[2].load(Relaxed) >> 20,
        c[PLACED_TEXTURES],
        c[PLACED_BUFFERS],
        c[LATE],
        c[UNLIKE],
        c[REFUSED],
        c[MORE_TILES],
        c[BUSY],
        c[NO_HEAP],
        c[EVICTED],
    );
}

#[cfg(test)]
mod tests {
    use super::{LEAVE_AFTER, LEAVE_AFTER_SLOW, LEAVE_TIME, Left, PAGE, allowed_overlap, done_with, pack_alias_heaps};

    #[test]
    fn a_layout_is_evicted_only_when_no_object_laid_out_in_it_is_left() {
        let alive = |n: u64| n == 7;
        let at = std::time::Instant::now();
        let since = Left { frame: 100, at };
        let quick = |frames: u64| Left { frame: 100 + frames, at };
        let slow = |frames: u64| Left { frame: 100 + frames, at: at + LEAVE_TIME };
        assert!(done_with(since, quick(LEAVE_AFTER), [1, 2, 3].into_iter(), alive));
        assert!(!done_with(since, quick(LEAVE_AFTER - 1), [1, 2, 3].into_iter(), alive));
        assert!(!done_with(since, quick(10_000), [1, 7, 3].into_iter(), alive));
        // at a few frames a second the time says it, after fewer frames
        assert!(done_with(since, slow(LEAVE_AFTER_SLOW), [1, 2, 3].into_iter(), alive));
        assert!(!done_with(since, slow(LEAVE_AFTER_SLOW - 1), [1, 2, 3].into_iter(), alive));
        assert!(!done_with(since, slow(LEAVE_AFTER_SLOW), [1, 7, 3].into_iter(), alive));
    }

    #[test]
    fn allowed_overlap_scales_common_console_bytes_to_host_size() {
        assert_eq!(allowed_overlap(1 << 20, 4 << 20, 4 << 20, 2 << 20, 3 << 20), 1 << 20);
        assert_eq!(allowed_overlap(0, 4 << 20, 4 << 20, 2 << 20, 2 << 20), 0);
        assert_eq!(allowed_overlap(2 << 20, 4 << 20, 4 << 20, 2 << 20, 2 << 20), 2 << 20);
    }

    #[test]
    fn multi_order_packer_respects_sharing_alignment_and_beats_or_matches_greedy() {
        let m = PAGE as u64;
        let items = vec![
            (4 * m, m, 0, 0x1000),
            (3 * m, m, 0, 0x2000),
            (3 * m, m, 0, 0x3000),
            (3 * m, m, 0, 0x4000),
            (3 * m, m, 0, 0x5000),
        ];
        let mut shares = vec![vec![false; 5]; 5];
        for (a, b) in [(0, 1), (0, 2), (1, 3), (2, 4), (3, 4)] {
            shares[a][b] = true;
            shares[b][a] = true;
        }
        let (offsets, placed, baseline) = pack_alias_heaps(&items, &shares, None, 1);
        let packed_top = placed[0].iter().map(|p| p.1).max().unwrap_or(0);
        assert!(packed_top <= baseline, "packed {packed_top} exceeded baseline {baseline}");
        for &(a_from, a_to, i) in &placed[0] {
            assert_eq!(offsets[i], a_from);
            assert_eq!(a_from % items[i].1, 0);
            for &(b_from, b_to, j) in &placed[0] {
                if i != j && a_from < b_to && b_from < a_to {
                    assert!(shares[i][j], "non-sharing items {i} and {j} overlapped");
                }
            }
        }
    }
}

#[cfg(test)]
mod tiled_tests {
    use super::*;
    use windows::Win32::Graphics::Direct3D12::{D3D12_RESOURCE_FLAG_NONE, D3D12_TILED_RESOURCES_TIER_1};
    use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_R8_UNORM, DXGI_FORMAT_R16G16B16A16_FLOAT};

    const T: u64 = PAGE as u64;

    fn xorshift(seed: u64) -> impl FnMut(u64) -> u64 {
        let mut seed = seed;
        move |n: u64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed % n
        }
    }

    fn tiles_of_layout(sizes: &[(u64, u64)], whole: &[bool], offsets: &[u64], maps: &[Option<Vec<u32>>], top: u64) -> Vec<Vec<usize>> {
        let mut on: Vec<Vec<usize>> = vec![Vec::new(); top as usize];
        for i in 0..sizes.len() {
            if whole[i] {
                for t in offsets[i] / T..(offsets[i] + sizes[i].0).div_ceil(T) {
                    on[t as usize].push(i);
                }
            } else {
                for &t in maps[i].as_ref().expect("a tiled member's map") {
                    on[t as usize].push(i);
                }
            }
        }
        on
    }

    fn assert_tiles_shared_only_by_sharers(on: &[Vec<usize>], shares: &[Vec<bool>]) {
        for there in on {
            for &i in there {
                for &j in there {
                    assert!(i == j || shares[i][j], "members {i} and {j} share nothing yet lie on one tile");
                }
            }
        }
    }

    fn shares_of(pages_of: &[Vec<[usize; 2]>]) -> Vec<Vec<bool>> {
        let n = pages_of.len();
        (0..n).map(|i| (0..n).map(|j| i != j && pages_of[i].iter().any(|p| pages_of[j].contains(p))).collect()).collect()
    }

    fn covered_all(pages_of: &[Vec<[usize; 2]>]) -> Vec<Vec<bool>> {
        pages_of.iter().map(|pages| vec![true; pages.len()]).collect()
    }

    fn unbounded(n: usize) -> Vec<Vec<u32>> {
        vec![vec![u32::MAX; n]; n]
    }

    fn layout(
        sizes: &[(u64, u64)],
        whole: &[bool],
        pages_of: &[Vec<[usize; 2]>],
        shares: &[Vec<bool>],
    ) -> (Vec<u64>, Vec<Option<Vec<u32>>>, u64) {
        let (covered, budget) = (covered_all(pages_of), unbounded(sizes.len()));
        let (offsets, maps, top, whole_ones) =
            tile_layout(sizes, &Tiles { whole, pages_of, covered: &covered, shares, budget: &budget });
        // Those placed whole lie in the first tiles, which one heap holds.
        for i in (0..sizes.len()).filter(|&i| whole[i]) {
            assert!(offsets[i] + sizes[i].0 <= whole_ones * PAGE as u64);
        }
        (offsets, maps, top)
    }

    fn assert_shared_tiles_hold_a_page_all_cover(
        on: &[Vec<usize>],
        pages_of: &[Vec<[usize; 2]>],
        covered: &[Vec<bool>],
    ) {
        let covers = |m: usize, p: &[usize; 2]| pages_of[m].iter().zip(&covered[m]).any(|(q, &full)| full && q == p);
        for there in on.iter().filter(|there| there.len() > 1) {
            assert!(
                pages_of[there[0]].iter().any(|p| there.iter().all(|&m| covers(m, p))),
                "a shared tile holds members with no fully covered common page: {there:?}"
            );
        }
    }

    fn pair_tiles(on: &[Vec<usize>], i: usize, j: usize) -> u32 {
        on.iter().filter(|there| there.contains(&i) && there.contains(&j)).count() as u32
    }

    #[test]
    fn tiled_gate_needs_a_shared_pool_one_heap_tier_two_and_neither_amd_nor_wine() {
        let tier2 = D3D12_TILED_RESOURCES_TIER_2.0;
        let tier3 = D3D12_TILED_RESOURCES_TIER_3.0;
        let tier1 = D3D12_TILED_RESOURCES_TIER_1.0;
        assert!(tiled_gate(true, true, tier2, false, false));
        assert!(tiled_gate(true, true, tier3, false, false));
        for (one_heap, share, tier, amd, wine) in [
            (false, true, tier2, false, false),
            (true, false, tier2, false, false),
            (true, false, tier3, false, false),
            (true, true, tier1, false, false),
            (true, true, tier2, true, false),
            (true, true, tier2, false, true),
            (false, false, tier1, true, true),
        ] {
            assert!(!tiled_gate(one_heap, share, tier, amd, wine), "{one_heap} {share} {tier} {amd} {wine}");
        }
    }

    #[test]
    fn a_resources_tiles_go_to_the_heap_in_runs() {
        let short = ranges(&[4, 5, 6, 0, 1, 9]);
        assert_eq!(short.starts, [4, 0, 9]);
        assert_eq!(short.counts, [3, 2, 1]);
        for tiles in [&[][..], &[7, 7], &[9, 3, 4, 3, 0, 6, 8, 9, 10], &[u32::MAX, 0]] {
            let runs = ranges(tiles);
            assert_eq!(runs.starts.len(), runs.counts.len());
            let mapped: Vec<u32> =
                runs.starts.iter().zip(&runs.counts).flat_map(|(&start, &count)| (0..count).map(move |k| start + k)).collect();
            assert_eq!(mapped, tiles);
        }
    }

    #[test]
    fn tile_batch_reuses_storage_without_carrying_mapped_ranges_into_unmaps() {
        let mut batch = TileRanges::default();
        const ALL: (u32, u64) = (0, 1 << 32);
        batch.fill(&[0, 1, 2, 7, 8, 20, 30, 31, 40, 41, 42, 43], ALL.0, ALL.1);
        assert_eq!(batch.starts, [0, 7, 20, 30, 40]);
        assert_eq!(batch.counts, [3, 2, 1, 2, 4]);
        let (starts, counts) = (batch.starts.as_ptr(), batch.counts.as_ptr());
        batch.fill(&[17, 18], ALL.0, ALL.1);
        assert_eq!((batch.starts.as_ptr(), batch.counts.as_ptr()), (starts, counts));
        assert_eq!(batch.starts, [17]);
        assert_eq!(batch.counts, [2]);
        batch.fill(&[], ALL.0, ALL.1);
        assert!(batch.starts.is_empty() && batch.counts.is_empty());
    }

    /// A resource placed whole lies in one part, wherever the others lie, and every tile is some
    /// part's.
    #[test]
    fn a_resource_placed_whole_lies_in_one_part() {
        // Two that overlap, one after them, a gap, and one over the end of the last.
        assert_eq!(cuts(&mut [(6, 4), (0, 8), (10, 2), (14, 2)], 16, 20, 2, 1), [0, 10, 14, 16, 18, 20]);
        // On steps of four: no cut at 10 nor 14.
        assert_eq!(cuts(&mut [(0, 8), (10, 2), (12, 2)], 14, 14, 2, 4), [0, 12, 14]);
        assert_eq!(cuts(&mut [], 0, 5, 2, 1), [0, 2, 4, 5]);
        let mut seed = 7u64;
        let mut rnd = |n: u64| {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            (seed >> 33) % n
        };
        for _ in 0..500 {
            let step = [1, 4][rnd(2) as usize];
            let mut wholes: Vec<(u32, u32)> =
                (0..rnd(12)).map(|_| (rnd(60) as u32 * step, 1 + rnd(20) as u32)).collect();
            let whole_ones = wholes.iter().map(|w| w.0 + w.1).max().unwrap_or(0);
            let total = whole_ones + rnd(50) as u32;
            if total == 0 {
                continue;
            }
            let each = 1 + rnd(16) as u32;
            let starts = cuts(&mut wholes, whole_ones, total, each, step);
            assert!(starts.is_sorted_by(|a, b| a < b) && starts[0] == 0 && starts[starts.len() - 1] == total);
            let parts = Parts { made: vec![None; starts.len() - 1], alignment: PAGE as u64, starts };
            for &(first, count) in &wholes {
                assert_eq!(parts.of(first), parts.of(first + count - 1));
                assert_eq!((first - parts.starts[parts.of(first)]) % step, 0);
            }
            for t in 0..total {
                let n = parts.of(t);
                assert!(parts.starts[n] <= t && t < parts.starts[n + 1]);
            }
        }
    }

    /// Every tile of a copy whose tiles lie in several heaps is mapped once, in the heap that holds
    /// it, and left alone in the calls for the others.
    #[test]
    fn a_copys_tiles_are_mapped_heap_by_heap() {
        let tiles = [3, 4, 5, 6, 0, 13, 12, 5];
        // The first four tiles are the resources' placed whole; parts of four after them.
        let starts = cuts(&mut [(0, 4)], 4, 14, 4, 1);
        assert_eq!(starts, [0, 4, 8, 12, 14]);
        let parts = Parts { made: vec![None; 4], alignment: PAGE as u64, starts };
        assert_eq!(tiles.iter().map(|&t| parts.of(t)).collect::<BTreeSet<_>>().into_iter().collect::<Vec<_>>(), [0, 1, 3]);
        let mut mapped = vec![Vec::new(); tiles.len()];
        let mut batch = TileRanges::default();
        for (first, count) in [(0, 4), (4, 4), (12, 4)] {
            batch.fill(&tiles, first, count);
            let mut at = 0;
            for ((&flag, &start), &run) in batch.flags.iter().zip(&batch.starts).zip(&batch.counts) {
                for k in 0..run {
                    if flag == D3D12_TILE_RANGE_FLAG_NONE {
                        assert!(u64::from(start + k) < count);
                        mapped[at].push(first + start + k);
                    }
                    at += 1;
                }
            }
            assert_eq!(at, tiles.len());
        }
        assert_eq!(mapped, tiles.map(|t| vec![t]));
    }

    #[test]
    fn only_textures_shaders_alone_write_are_made_clearable() {
        use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_BC1_UNORM, DXGI_FORMAT_R8G8B8A8_TYPELESS, DXGI_SAMPLE_DESC};
        let uav = D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS;
        let of = |format, flags| D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
            Format: format,
            Flags: flags,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            ..Default::default()
        };
        assert!(clearable_kind(&of(DXGI_FORMAT_R16G16B16A16_FLOAT, uav)));
        assert!(clearable_kind(&of(DXGI_FORMAT_R8_UNORM, uav)));
        // A target already, a depth texture, one shaders only read, a format of no whole kind, a volume, samples.
        assert!(!clearable_kind(&of(DXGI_FORMAT_R8_UNORM, uav | D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET)));
        assert!(!clearable_kind(&of(DXGI_FORMAT_R8_UNORM, uav | D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL)));
        assert!(!clearable_kind(&of(DXGI_FORMAT_R8_UNORM, Default::default())));
        assert!(!clearable_kind(&of(DXGI_FORMAT_R8G8B8A8_TYPELESS, uav)));
        assert!(!clearable_kind(&of(DXGI_FORMAT_BC1_UNORM, uav)));
        let volume = D3D12_RESOURCE_DESC { Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE3D, ..of(DXGI_FORMAT_R8_UNORM, uav) };
        assert!(!clearable_kind(&volume));
        let sampled = D3D12_RESOURCE_DESC { SampleDesc: DXGI_SAMPLE_DESC { Count: 4, Quality: 0 }, ..of(DXGI_FORMAT_R8_UNORM, uav) };
        assert!(!clearable_kind(&sampled));
    }

    #[test]
    fn a_reserved_texture_is_made_in_tiles_and_a_buffer_as_it_is() {
        let texture = D3D12_RESOURCE_DESC { Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D, Alignment: 65536, ..Default::default() };
        assert_eq!(reserved_desc(&texture).Layout, D3D12_TEXTURE_LAYOUT_64KB_UNDEFINED_SWIZZLE);
        assert_eq!(reserved_desc(&texture).Alignment, 0);
        let buffer = buffer_desc(1 << 16);
        assert_eq!(reserved_desc(&buffer).Layout, buffer.Layout);
    }

    #[test]
    fn buffers_depth_and_low_tier_volumes_are_placed_whole_in_the_tile_heap() {
        let tier2 = D3D12_TILED_RESOURCES_TIER_2.0;
        let tier3 = D3D12_TILED_RESOURCES_TIER_3.0;
        let color = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
            Flags: D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET,
            ..Default::default()
        };
        let depth = D3D12_RESOURCE_DESC { Flags: D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL, ..color };
        let volume = D3D12_RESOURCE_DESC { Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE3D, ..color };
        assert!(!whole_in_tiles(&color, tier2));
        assert!(whole_in_tiles(&buffer_desc(1 << 20), tier3));
        assert!(whole_in_tiles(&depth, tier3));
        assert!(whole_in_tiles(&volume, tier2));
        assert!(!whole_in_tiles(&volume, tier3));
    }

    #[test]
    fn a_heap_tile_holds_only_members_that_share_a_page() {
        let page = |n: usize| [1, n];
        let sizes = [(2 * T, T), (3 * T, T), (T, T)];
        let whole = [true, false, false];
        let pages_of = vec![vec![page(1), page(2)], vec![page(1)], vec![page(3)]];
        let mut shares = vec![vec![false; 3]; 3];
        shares[0][1] = true;
        shares[1][0] = true;
        let (offsets, maps, top) = layout(&sizes, &whole, &pages_of, &shares);
        assert_eq!(offsets[0], 0);
        assert!(maps[0].is_none());
        assert_eq!(maps[1].as_deref(), Some(&[0, 2, 3][..]));
        assert_eq!(maps[2].as_deref(), Some(&[4][..]));
        assert_eq!(top, 5);
        assert_tiles_shared_only_by_sharers(&tiles_of_layout(&sizes, &whole, &offsets, &maps, top), &shares);
    }

    #[test]
    fn random_pools_never_put_members_that_share_nothing_on_one_tile() {
        let mut rnd = xorshift(0x2545_f491_4f6c_dd1d);
        for _ in 0..200 {
            let n = 2 + rnd(30) as usize;
            let pool = 4 + rnd(60) as usize;
            let mut sizes = Vec::new();
            let mut whole = Vec::new();
            let mut pages_of: Vec<Vec<[usize; 2]>> = Vec::new();
            for _ in 0..n {
                let mut its: Vec<[usize; 2]> = Vec::new();
                for _ in 0..1 + rnd(8) {
                    let page = [0, rnd(pool as u64) as usize];
                    if !its.contains(&page) {
                        its.push(page);
                    }
                }
                let tiles = (its.len() as u64 + rnd(4)).saturating_sub(1).max(1);
                sizes.push((tiles * T, T << rnd(2)));
                whole.push(rnd(4) == 0);
                pages_of.push(its);
            }
            let shares = shares_of(&pages_of);
            let covered: Vec<Vec<bool>> = pages_of.iter().map(|pages| pages.iter().map(|_| rnd(3) != 0).collect()).collect();
            let budget: Vec<Vec<u32>> = (0..n).map(|_| (0..n).map(|_| rnd(4) as u32).collect()).collect();
            let budget: Vec<Vec<u32>> = (0..n).map(|i| (0..n).map(|j| budget[i.min(j)][i.max(j)]).collect()).collect();
            let rules = Tiles { whole: &whole, pages_of: &pages_of, covered: &covered, shares: &shares, budget: &budget };
            let (offsets, maps, top, _) = tile_layout(&sizes, &rules);
            for i in 0..n {
                if whole[i] {
                    assert!(maps[i].is_none());
                    assert_eq!(offsets[i] % sizes[i].1, 0);
                } else {
                    let map = maps[i].as_ref().expect("a tiled member's map");
                    assert_eq!(map.len() as u64, sizes[i].0 / T);
                    let mut seen = map.clone();
                    seen.sort_unstable();
                    seen.dedup();
                    assert_eq!(seen.len(), map.len());
                }
            }
            let on = tiles_of_layout(&sizes, &whole, &offsets, &maps, top);
            assert_tiles_shared_only_by_sharers(&on, &shares);
            assert_shared_tiles_hold_a_page_all_cover(&on, &pages_of, &covered);
            for i in 0..n {
                for j in (i + 1)..n {
                    assert!(pair_tiles(&on, i, j) <= budget[i][j], "members {i} and {j} share more tiles than their bytes allow");
                }
            }
        }
    }

    #[test]
    fn overflow_tiles_never_alias_and_a_whole_member_joins_only_its_own_page() {
        let page = |n: usize| [1, n];
        let sizes = [(2 * T, T), (3 * T, T), (T, T), (2 * T, T)];
        let whole = [true, false, false, true];
        let pages_of = vec![vec![page(1), page(2)], vec![page(1)], vec![page(3)], vec![page(2), page(1)]];
        let shares = shares_of(&pages_of);
        let (offsets, maps, top) = layout(&sizes, &whole, &pages_of, &shares);
        assert_eq!(offsets[0], 0);
        assert_eq!(offsets[3], T, "a whole member lands only where its own pages are");
        let m1 = maps[1].as_ref().expect("member 1's map");
        assert_eq!(m1[0], 0);
        assert!(m1[1..].iter().all(|&t| t >= 3), "overflow tiles are fresh: {m1:?}");
        let on = tiles_of_layout(&sizes, &whole, &offsets, &maps, top);
        assert_eq!(on[1], [0, 3]);
        assert_eq!(on[2], [3]);
        assert_shared_tiles_hold_a_page_all_cover(&on, &pages_of, &covered_all(&pages_of));
        assert_eq!(top, 6);
    }

    #[test]
    fn members_on_disjoint_bytes_of_one_page_never_share_its_tile() {
        let p = [4, 9];
        let half = PAGE / 2;
        let spans: [Vec<Span>; 2] = [vec![(p, 0, half)], vec![(p, half, PAGE)]];
        let pages_of = vec![vec![p], vec![p]];
        let shares = shares_of(&pages_of);
        assert!(shares[0][1], "both lie on one page");
        let covered: Vec<Vec<bool>> = pages_of.iter().zip(&spans).map(|(pages, its)| covered_pages(pages, its)).collect();
        assert_eq!(covered, [[false], [false]]);
        let common = common_bytes(&[&spans[0], &spans[1]]);
        assert_eq!(common[0][1], 0);
        let allowed = allowed_overlap(common[0][1], half as u64, T, half as u64, T);
        let budget = vec![vec![0, (allowed / T) as u32], vec![(allowed / T) as u32, 0]];
        let sizes = [(T, T), (T, T)];
        for (covered, budget) in [(covered.clone(), budget.clone()), (covered_all(&pages_of), budget), (covered, unbounded(2))] {
            let rules = Tiles { whole: &[false, false], pages_of: &pages_of, covered: &covered, shares: &shares, budget: &budget };
            let (_, maps, top, _) = tile_layout(&sizes, &rules);
            assert_ne!(maps[0], maps[1], "disjoint bytes of one page got one host tile");
            assert_eq!(top, 2);
        }
        let full: [Vec<Span>; 2] = [vec![(p, 0, PAGE)], vec![(p, 0, PAGE)]];
        let covered: Vec<Vec<bool>> = pages_of.iter().zip(&full).map(|(pages, its)| covered_pages(pages, its)).collect();
        let common = common_bytes(&[&full[0], &full[1]]);
        let both = (allowed_overlap(common[0][1], T, T, T, T) / T) as u32;
        let budget = vec![vec![0, both], vec![both, 0]];
        let rules = Tiles { whole: &[false, false], pages_of: &pages_of, covered: &covered, shares: &shares, budget: &budget };
        let (_, maps, top, _) = tile_layout(&sizes, &rules);
        assert_eq!((maps[0].as_deref(), maps[1].as_deref(), top), (Some(&[0][..]), Some(&[0][..]), 1));
    }

    #[test]
    fn detached_tiled_partner_gets_disjoint_tiles_when_shares_cleared() {
        let sizes = [(4 * T, T), (2 * T, T)];
        let whole = [false, false];
        let pages_of = vec![vec![[0, 0], [0, 1], [0, 2], [0, 3]], Vec::new()];
        let shares = vec![vec![false; 2]; 2];
        let (_, maps, top) = layout(&sizes, &whole, &pages_of, &shares);
        let a = maps[0].as_ref().expect("a's map");
        let b = maps[1].as_ref().expect("b's map");
        assert_eq!((a.len(), b.len()), (4, 2));
        assert!(b.iter().all(|t| !a.contains(t)), "incompatible pair must not share tiles: {a:?} vs {b:?}");
        assert_eq!(top, 6);
    }

    fn texture(format: windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT, flags: windows::Win32::Graphics::Direct3D12::D3D12_RESOURCE_FLAGS) -> D3D12_RESOURCE_DESC {
        D3D12_RESOURCE_DESC { Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D, Format: format, Flags: flags, ..Default::default() }
    }

    #[test]
    fn only_cross_format_writable_hdr_2d_pairs_are_kept_from_partial_overlap() {
        let storage = texture(DXGI_FORMAT_R32G32B32A32_FLOAT, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS);
        let target = texture(DXGI_FORMAT_R11G11B10_FLOAT, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS | D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET);
        let hdr16 = texture(DXGI_FORMAT_R16G16B16A16_FLOAT, D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET);
        assert!(cross_format_hdr(&storage, &target) && cross_format_hdr(&target, &storage));
        assert!(cross_format_hdr(&hdr16, &target));
        assert!(!cross_format_hdr(&hdr16, &hdr16));
        let volume = D3D12_RESOURCE_DESC { Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE3D, ..target };
        let r8 = D3D12_RESOURCE_DESC { Format: DXGI_FORMAT_R8_UNORM, ..target };
        let sampled = D3D12_RESOURCE_DESC { Flags: D3D12_RESOURCE_FLAG_NONE, ..target };
        for other in [r8, sampled, volume] {
            assert!(!cross_format_hdr(&hdr16, &other) && !cross_format_hdr(&other, &hdr16));
        }
    }

    #[test]
    fn a_full_overlap_is_the_same_whole_pages_in_the_same_order_over_as_many_host_tiles() {
        let cover = |pages: &'static [[usize; 2]], covered: &'static [bool], host: u64| Cover { pages, covered, host };
        let both = cover(&[[0, 0], [0, 1]], &[true, true], 2 * T);
        assert!(fully_overlapping(&both, &cover(&[[0, 0], [0, 1]], &[true, true], 2 * T)));
        assert!(!fully_overlapping(&both, &cover(&[[0, 1], [0, 0]], &[true, true], 2 * T)), "another page order");
        assert!(!fully_overlapping(&both, &cover(&[[0, 0], [0, 1]], &[true, false], 2 * T)), "a half page");
        assert!(!fully_overlapping(&cover(&[[0, 0], [0, 1]], &[true, false], 2 * T), &both));
        assert!(!fully_overlapping(&both, &cover(&[[0, 0], [0, 1]], &[true, true], 3 * T)), "a host tile past the pages");
        assert!(!fully_overlapping(&cover(&[[0, 0], [0, 1]], &[true, true], 3 * T), &cover(&[[0, 0], [0, 1]], &[true, true], 3 * T)));
        assert!(!fully_overlapping(&both, &cover(&[[0, 0]], &[true], T)));
    }

    #[test]
    fn a_half_page_each_way_keeps_cross_format_hdr_members_from_every_tile() {
        let descs = vec![rw_texture(DXGI_FORMAT_R16G16B16A16_FLOAT), rw_texture(DXGI_FORMAT_R11G11B10_FLOAT)];
        let half = PAGE / 2;
        let (p0, p1) = ([5, 0], [5, 1]);
        let spans: [Vec<Span>; 2] = [vec![(p0, 0, PAGE), (p1, 0, half)], vec![(p1, half, PAGE), (p0, 0, PAGE)]];
        let pages_of = vec![vec![p0, p1], vec![p1, p0]];
        let covered: Vec<Vec<bool>> = pages_of.iter().zip(&spans).map(|(pages, its)| covered_pages(pages, its)).collect();
        assert_eq!(covered, vec![vec![true, false], vec![false, true]]);
        let sizes = vec![2 * T, 2 * T];
        let mut shares = shares_of(&pages_of);
        assert!(shares[0][1]);
        assert_eq!(isolate(&descs, &sizes, &pages_of, &covered, &mut shares), 1);
        assert!(!shares[0][1] && !shares[1][0]);
        let sized: Vec<(u64, u64)> = sizes.iter().map(|&s| (s, T)).collect();
        let rules = Tiles { whole: &[false, false], pages_of: &pages_of, covered: &covered, shares: &shares, budget: &unbounded(2) };
        let (_, maps, top, _) = tile_layout(&sized, &rules);
        let (a, b) = (maps[0].clone().expect("map"), maps[1].clone().expect("map"));
        assert_eq!(a.iter().filter(|t| b.contains(t)).count(), 0, "shared tiles: {a:?} {b:?}");
        assert_eq!(top, 4);
    }

    #[test]
    fn a_layout_that_splits_an_exact_hdr_pair_keeps_it_apart() {
        let descs = vec![
            texture(DXGI_FORMAT_R8_UNORM, D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET),
            rw_texture(DXGI_FORMAT_R16G16B16A16_FLOAT),
            rw_texture(DXGI_FORMAT_R11G11B10_FLOAT),
        ];
        let (r8, a, b) = (0, 1, 2);
        let pages_of = vec![vec![[6, 0]], vec![[6, 0], [6, 1]], vec![[6, 0], [6, 1]]];
        let sizes = vec![T, 2 * T, 2 * T];
        let covered = covered_all(&pages_of);
        let mut shares = shares_of(&pages_of);
        assert_eq!(isolate(&descs, &sizes, &pages_of, &covered, &mut shares), 0, "the same whole pages over as many tiles");
        shares[r8][a] = false;
        shares[a][r8] = false;
        let sized: Vec<(u64, u64)> = sizes.iter().map(|&s| (s, T)).collect();
        let budget = unbounded(3);
        let rules = Tiles { whole: &[false; 3], pages_of: &pages_of, covered: &covered, shares: &shares, budget: &budget };
        let (_, maps, ..) = tile_layout(&sized, &rules);
        let map = |i: usize| maps[i].clone().expect("map");
        assert!(partly_shared(&map(a), &map(b)), "B takes R8's tile for the first page: {:?} {:?}", map(a), map(b));
        let partial = |i: usize, j: usize| partly_shared(&map(i), &map(j));
        assert_eq!(keep_apart(&descs, &sizes, &mut shares, partial), 1);
        assert!(!shares[a][b] && !shares[b][a]);
        let rules = Tiles { whole: &[false; 3], pages_of: &pages_of, covered: &covered, shares: &shares, budget: &budget };
        let (_, maps, ..) = tile_layout(&sized, &rules);
        let (ma, mb) = (maps[a].clone().expect("map"), maps[b].clone().expect("map"));
        assert!(ma.iter().all(|t| !mb.contains(t)), "{ma:?} {mb:?}");
        assert_eq!(keep_apart(&descs, &sizes, &mut shares, |i, j| partly_shared(maps[i].as_ref().unwrap(), maps[j].as_ref().unwrap())), 0);
        assert!(partly_placed((0, 0, 2 * T), (0, T, 2 * T)));
        assert!(!partly_placed((0, 0, 2 * T), (0, 0, 2 * T)), "the same bytes alias whole");
        assert!(!partly_placed((0, 0, 2 * T), (0, 2 * T, 2 * T)));
        assert!(!partly_placed((0, 0, 2 * T), (1, T, 2 * T)), "another heap");
    }

    #[test]
    fn an_exact_tile_map_takes_only_its_own_count() {
        let tiles: Arc<[u32]> = vec![4, 5, 6].into();
        let loose = TileMap { tiles: tiles.clone(), exact: false, parts: Vec::new() };
        let exact = TileMap { tiles, exact: true, parts: Vec::new() };
        assert!(!loose.takes(0) && loose.takes(2) && loose.takes(3) && !loose.takes(4));
        assert!(!exact.takes(0) && !exact.takes(2) && exact.takes(3) && !exact.takes(4));
    }

    struct Pool {
        descs: Vec<D3D12_RESOURCE_DESC>,
        sizes: Vec<u64>,
        pages_of: Vec<Vec<[usize; 2]>>,
    }

    const HDR16: usize = 0;
    const HDR11: usize = 1;
    const SAME16: usize = 2;
    const MASK: usize = 3;

    fn hdr_pool() -> Pool {
        let rw = D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET | D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS;
        let pages = |from: usize, to: usize| (from..to).map(|p| [0, p]).collect::<Vec<_>>();
        Pool {
            descs: vec![
                texture(DXGI_FORMAT_R16G16B16A16_FLOAT, rw),
                texture(DXGI_FORMAT_R11G11B10_FLOAT, rw),
                texture(DXGI_FORMAT_R16G16B16A16_FLOAT, rw),
                texture(DXGI_FORMAT_R8_UNORM, D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET),
            ],
            sizes: vec![4 * T, 2 * T, 4 * T, 2 * T],
            pages_of: vec![pages(0, 4), pages(2, 4), pages(0, 4), pages(0, 2)],
        }
    }

    fn overlap(a: (u64, u64), b: (u64, u64)) -> bool {
        a.0 < b.1 && b.0 < a.1
    }

    #[test]
    fn hdr_cross_format_rw_pairs_never_partly_overlap_in_the_placed_packer() {
        let Pool { descs, sizes, pages_of } = hdr_pool();
        let mut shares = shares_of(&pages_of);
        assert!(shares[HDR16][HDR11] && shares[SAME16][HDR11]);
        assert_eq!(isolate(&descs, &sizes, &pages_of, &covered_all(&pages_of), &mut shares), 1);
        assert!(!shares[HDR16][HDR11] && !shares[HDR11][HDR16] && !shares[SAME16][HDR11]);
        assert!(shares[HDR16][SAME16] && shares[HDR16][MASK]);
        assert_eq!(pages_of[HDR11].len(), 2);
        let items: Vec<(u64, u64, usize, usize)> = sizes.iter().enumerate().map(|(i, &s)| (s, T, 0, i)).collect();
        for limit in [None, Some(vec![vec![u64::MAX; 4]; 4])] {
            let (offsets, _, _) = pack_alias_heaps(&items, &shares, limit.as_deref(), 1);
            let span = |i: usize| (offsets[i], offsets[i] + sizes[i]);
            assert!(!overlap(span(HDR16), span(HDR11)));
            assert!(!overlap(span(SAME16), span(HDR11)));
            assert!(overlap(span(HDR16), span(SAME16)), "an exact-match pair still aliases");
            assert!(overlap(span(HDR16), span(MASK)), "a non-HDR pair still aliases");
        }
    }

    #[test]
    fn hdr_cross_format_rw_pairs_never_partly_overlap_in_the_tiled_packer() {
        let Pool { descs, sizes, pages_of } = hdr_pool();
        let mut shares = shares_of(&pages_of);
        assert_eq!(isolate(&descs, &sizes, &pages_of, &covered_all(&pages_of), &mut shares), 1);
        assert_eq!(pages_of[HDR11].len(), 2);
        let sized: Vec<(u64, u64)> = sizes.iter().map(|&s| (s, T)).collect();
        let whole = [false; 4];
        let (offsets, maps, top) = layout(&sized, &whole, &pages_of, &shares);
        let map = |i: usize| maps[i].clone().expect("a tiled member's map");
        assert!(map(HDR11).iter().all(|t| !map(HDR16).contains(t) && !map(SAME16).contains(t)));
        assert_eq!(map(HDR16), map(SAME16), "an exact-match pair still aliases");
        assert!(map(MASK).iter().all(|t| map(HDR16).contains(t)), "a non-HDR pair still aliases");
        assert_eq!(top, 6);
        assert_tiles_shared_only_by_sharers(&tiles_of_layout(&sized, &whole, &offsets, &maps, top), &shares);
    }

    fn rw_texture(format: windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT) -> D3D12_RESOURCE_DESC {
        texture(format, D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET | D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS)
    }

    #[test]
    fn two_hdr_members_kept_from_a_third_never_share_tiles_with_each_other() {
        let (a, b, c) = (0, 1, 2);
        let descs = vec![
            rw_texture(DXGI_FORMAT_R32G32B32A32_FLOAT),
            rw_texture(DXGI_FORMAT_R16G16B16A16_FLOAT),
            rw_texture(DXGI_FORMAT_R11G11B10_FLOAT),
        ];
        let page = |n: usize| [2, n];
        let pages_of = vec![vec![page(0), page(1), page(2), page(3)], vec![page(1), page(2)], vec![page(1), page(2)]];
        let sizes = vec![4 * T, 2 * T, 2 * T];
        let mut shares = shares_of(&pages_of);
        assert!(shares[b][c]);
        assert_eq!(isolate(&descs, &sizes, &pages_of, &covered_all(&pages_of), &mut shares), 2);
        assert_eq!(pages_of[b].len(), 2, "the console pages stay as the title gave them");
        assert!(!shares[a][b] && !shares[a][c] && !shares[b][c]);
        let sized: Vec<(u64, u64)> = sizes.iter().map(|&s| (s, T)).collect();
        let whole = [false; 3];
        let (offsets, maps, top) = layout(&sized, &whole, &pages_of, &shares);
        let map = |i: usize| maps[i].clone().expect("a tiled member's map");
        assert!(map(b).iter().all(|t| !map(c).contains(t)), "B and C share tiles: {:?} {:?}", map(b), map(c));
        assert!(map(b).iter().chain(&map(c)).all(|t| !map(a).contains(t)));
        assert_eq!(top, 8);
        assert_tiles_shared_only_by_sharers(&tiles_of_layout(&sized, &whole, &offsets, &maps, top), &shares);
    }

    #[test]
    fn equal_console_pages_over_unequal_host_tiles_keep_hdr_members_apart() {
        let descs = vec![rw_texture(DXGI_FORMAT_R16G16B16A16_FLOAT), rw_texture(DXGI_FORMAT_R11G11B10_FLOAT)];
        let pages_of = vec![vec![[3, 0], [3, 1]], vec![[3, 0], [3, 1]]];
        let mut shares = shares_of(&pages_of);
        assert_eq!(isolate(&descs, &[2 * T, 2 * T], &pages_of, &covered_all(&pages_of), &mut shares), 0, "equal pages and tiles alias");
        assert!(shares[0][1]);
        let sizes = vec![2 * T, 3 * T];
        assert_eq!(isolate(&descs, &sizes, &pages_of, &covered_all(&pages_of), &mut shares), 1);
        assert!(!shares[0][1] && !shares[1][0]);
        let sized: Vec<(u64, u64)> = sizes.iter().map(|&s| (s, T)).collect();
        let (_, maps, top) = layout(&sized, &[false, false], &pages_of, &shares);
        let (m0, m1) = (maps[0].clone().expect("map"), maps[1].clone().expect("map"));
        assert!(m0.iter().all(|t| !m1.contains(t)), "{m0:?} {m1:?}");
        assert_eq!(top, 5);
    }

    fn series_s_manifest() -> (Vec<(u64, u64)>, Vec<bool>, Vec<Vec<[usize; 2]>>) {
        const REGIONS: usize = 28;
        const REGION_PAGES: usize = 205;
        let mut rnd = xorshift(0x5e71_e5_0644);
        let mut sizes = Vec::new();
        let mut whole = Vec::new();
        let mut pages_of = Vec::new();
        for k in 0..644usize {
            let len = 8 + rnd(48) as usize;
            let start = (k % REGIONS) * REGION_PAGES + rnd((REGION_PAGES - len) as u64) as usize;
            let mut its: Vec<[usize; 2]> = (start..start + len).map(|p| [7, p]).collect();
            let cut = rnd(len as u64) as usize;
            its.rotate_left(cut);
            let extra = u64::from(k % 8 == 0);
            sizes.push(((len as u64 + extra) * T, T));
            whole.push(k % 16 == 0);
            pages_of.push(its);
        }
        (sizes, whole, pages_of)
    }

    #[test]
    fn a_644_member_series_s_manifest_packs_under_400_mb_in_tiles() {
        let (sizes, whole, pages_of) = series_s_manifest();
        let own: u64 = sizes.iter().map(|s| s.0).sum();
        assert!(own >= 1_057 << 20, "the manifest holds {} MB with memory of its own each", own >> 20);
        let shares = shares_of(&pages_of);
        let (offsets, maps, top) = layout(&sizes, &whole, &pages_of, &shares);
        let held = top * T;
        assert!(held < 400 << 20, "644 members took {} MB of tiles", held >> 20);
        assert_tiles_shared_only_by_sharers(&tiles_of_layout(&sizes, &whole, &offsets, &maps, top), &shares);
        for (i, map) in maps.iter().enumerate() {
            if let Some(map) = map {
                assert_eq!(map.len() as u64, sizes[i].0 / T);
            }
        }
    }
}

#[cfg(test)]
mod tiled_hardware_tests {
    use super::*;
    use std::mem::ManuallyDrop;
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::Graphics::Direct3D12::*;
    use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_SAMPLE_DESC};
    use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
    use windows::core::Interface;

    const CHILD: &str = "LARP_TEST_POOLHEAP_TILED_CHILD";
    const SIDE: u32 = 256;

    fn run_in_child(test: &str, debug: bool) -> bool {
        if std::env::var(CHILD).as_deref() == Ok(test) {
            return false;
        }
        let name = format!("poolheap::tiled_hardware_tests::{test}");
        let status = std::process::Command::new(std::env::current_exe().expect("test executable"))
            .args(["--exact", &name, "--ignored", "--test-threads=1", "--nocapture"])
            .env(CHILD, test)
            .env("LARP_D3D12_DEBUG", if debug { "1" } else { "0" })
            .status()
            .expect("tiled alias pool test child");
        assert!(status.success(), "tiled alias pool test child: {test}: {status}");
        true
    }

    fn graphics_queue(host: &crate::host::Host) -> ID3D12CommandQueue {
        let mut queue = None;
        host.tiles_send(false, |q| queue = Some(q.clone()));
        queue.expect("the host's graphics queue")
    }

    fn finish(host: &crate::host::Host, queue: &ID3D12CommandQueue) {
        unsafe {
            let done: ID3D12Fence = host.device.CreateFence(0, D3D12_FENCE_FLAG_NONE).expect("CreateFence");
            queue.Signal(&done, 1).expect("Signal");
            let event = CreateEventW(None, false, false, None).expect("CreateEventW");
            done.SetEventOnCompletion(1, event).expect("SetEventOnCompletion");
            let waited = WaitForSingleObject(event, 10_000);
            let _ = CloseHandle(event);
            assert_eq!(waited, windows::Win32::Foundation::WAIT_OBJECT_0, "the queue never finished");
        }
    }

    fn transition(resource: &ID3D12Resource, before: D3D12_RESOURCE_STATES, after: D3D12_RESOURCE_STATES) -> D3D12_RESOURCE_BARRIER {
        D3D12_RESOURCE_BARRIER {
            Type: D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
            Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
            Anonymous: D3D12_RESOURCE_BARRIER_0 {
                Transition: ManuallyDrop::new(D3D12_RESOURCE_TRANSITION_BARRIER {
                    pResource: unsafe { std::mem::transmute_copy(resource) },
                    Subresource: D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES,
                    StateBefore: before,
                    StateAfter: after,
                }),
            },
        }
    }

    fn aliasing(before: &ID3D12Resource, after: &ID3D12Resource) -> D3D12_RESOURCE_BARRIER {
        D3D12_RESOURCE_BARRIER {
            Type: D3D12_RESOURCE_BARRIER_TYPE_ALIASING,
            Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
            Anonymous: D3D12_RESOURCE_BARRIER_0 {
                Aliasing: ManuallyDrop::new(D3D12_RESOURCE_ALIASING_BARRIER {
                    pResourceBefore: unsafe { std::mem::transmute_copy(before) },
                    pResourceAfter: unsafe { std::mem::transmute_copy(after) },
                }),
            },
        }
    }

    #[test]
    #[ignore = "requires D3D12 hardware with tiled resources tier 2"]
    fn d3d12_tiled_alias_pool_maps_discards_and_reads_zero_on_hardware() {
        check_tiled_alias_pool("d3d12_tiled_alias_pool_maps_discards_and_reads_zero_on_hardware", false);
    }

    fn check_tiled_alias_pool(test: &str, debug: bool) {
        if run_in_child(test, debug) {
            return;
        }
        larp_core::logging::init();
        let host = crate::host::host().expect("D3D12 device");
        let mut options = D3D12_FEATURE_DATA_D3D12_OPTIONS::default();
        unsafe {
            host.device.CheckFeatureSupport(
                D3D12_FEATURE_D3D12_OPTIONS,
                (&raw mut options).cast(),
                size_of::<D3D12_FEATURE_DATA_D3D12_OPTIONS>() as u32,
            )
        }
        .expect("D3D12 options");
        assert!(
            options.TiledResourcesTier.0 >= D3D12_TILED_RESOURCES_TIER_2.0,
            "the tiled lane needs tiled resources tier 2, the adapter has {}",
            options.TiledResourcesTier.0
        );
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
            Width: u64::from(SIDE),
            Height: SIDE,
            DepthOrArraySize: 1,
            MipLevels: 1,
            Format: DXGI_FORMAT_R8G8B8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Flags: D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET,
            ..Default::default()
        };
        let heap = || -> ID3D12Heap { unsafe {
            let mut heap = None;
            host.device
                .CreateHeap(
                    &D3D12_HEAP_DESC {
                        SizeInBytes: 4 * PAGE as u64,
                        Properties: D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() },
                        Alignment: PAGE as u64,
                        Flags: D3D12_HEAP_FLAG_ALLOW_ONLY_RT_DS_TEXTURES,
                    },
                    &mut heap,
                )
                .expect("CreateHeap");
            heap.expect("heap")
        } };
        let device: ID3D12Device10 = host.device.cast().expect("ID3D12Device10 for reserved textures");
        let reserved = || -> ID3D12Resource {
            let mut made = None;
            unsafe {
                device.CreateReservedResource2(
                    &reserved_desc(&desc),
                    D3D12_BARRIER_LAYOUT_COMMON,
                    None,
                    None::<&ID3D12ProtectedResourceSession>,
                    None,
                    &mut made,
                ).expect("CreateReservedResource2");
            }
            made.expect("reserved texture")
        };
        let (first, second) = (reserved(), reserved());
        // The layout's first four tiles in one heap and the others in the next.
        let parts = vec![Part { heap: heap(), first: 0, count: 4 }, Part { heap: heap(), first: 4, count: 4 }];
        let tiles = TileMap { tiles: vec![6, 7, 2, 3].into(), exact: false, parts };
        assert!(map(&first, &tiles));
        assert!(map(&second, &tiles));
        send(host);
        assert!(MAPPINGS.lock().unwrap_or_else(|e| e.into_inner()).is_empty());
        let queue = graphics_queue(host);
        let rtvs: ID3D12DescriptorHeap = unsafe {
            host.device.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                Type: D3D12_DESCRIPTOR_HEAP_TYPE_RTV,
                NumDescriptors: 2,
                ..Default::default()
            })
        }
        .expect("CreateDescriptorHeap");
        let stride = unsafe { host.device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_RTV) } as usize;
        let start = unsafe { rtvs.GetCPUDescriptorHandleForHeapStart() };
        let rtv = |k: usize| D3D12_CPU_DESCRIPTOR_HANDLE { ptr: start.ptr + k * stride };
        unsafe {
            host.device.CreateRenderTargetView(&first, None, rtv(0));
            host.device.CreateRenderTargetView(&second, None, rtv(1));
        }
        let mut footprint = D3D12_PLACED_SUBRESOURCE_FOOTPRINT::default();
        let mut total = 0u64;
        unsafe { host.device.GetCopyableFootprints(&desc, 0, 1, 0, Some(&mut footprint), None, None, Some(&mut total)) };
        let readback = || -> ID3D12Resource { unsafe {
            let mut made = None;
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
                        Layout: windows::Win32::Graphics::Direct3D12::D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
                        ..Default::default()
                    },
                    D3D12_RESOURCE_STATE_COPY_DEST,
                    None,
                    &mut made,
                )
                .expect("readback buffer");
            made.expect("readback")
        } };
        let (painted, zeroed) = (readback(), readback());
        unsafe {
            let allocator: ID3D12CommandAllocator =
                host.device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT).expect("CreateCommandAllocator");
            let list: ID3D12GraphicsCommandList = host
                .device
                .CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &allocator, None::<&ID3D12PipelineState>)
                .expect("CreateCommandList");
            let to = |buffer: &ID3D12Resource| D3D12_TEXTURE_COPY_LOCATION {
                pResource: std::mem::transmute_copy(buffer),
                Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { PlacedFootprint: footprint },
            };
            let from = |texture: &ID3D12Resource| D3D12_TEXTURE_COPY_LOCATION {
                pResource: std::mem::transmute_copy(texture),
                Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: 0 },
            };
            list.ResourceBarrier(&[transition(&first, D3D12_RESOURCE_STATE_COMMON, D3D12_RESOURCE_STATE_RENDER_TARGET)]);
            list.ClearRenderTargetView(rtv(0), &[1.0, 0.5, 0.25, 1.0], None);
            list.ResourceBarrier(&[transition(&first, D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATE_COPY_SOURCE)]);
            list.CopyTextureRegion(&to(&painted), 0, 0, 0, &from(&first), None);
            list.ResourceBarrier(&[aliasing(&first, &second)]);
            list.ResourceBarrier(&[transition(&second, D3D12_RESOURCE_STATE_COMMON, D3D12_RESOURCE_STATE_RENDER_TARGET)]);
            list.DiscardResource(&second, None);
            list.ClearRenderTargetView(rtv(1), &[0.0; 4], None);
            list.ResourceBarrier(&[transition(&second, D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATE_COPY_SOURCE)]);
            list.CopyTextureRegion(&to(&zeroed), 0, 0, 0, &from(&second), None);
            list.Close().expect("Close");
            queue.ExecuteCommandLists(&[Some(list.cast().expect("command list"))]);
        }
        finish(host, &queue);
        unsafe { host.device.GetDeviceRemovedReason() }.expect("device removed");
        let read = |readback: &ID3D12Resource| unsafe {
            let mut at = std::ptr::null_mut();
            readback.Map(0, None, Some(&mut at)).expect("Map");
            let rows = footprint.Footprint.RowPitch as usize;
            let row_bytes = SIDE as usize * 4;
            let base = at.cast::<u8>();
            let bytes: Vec<u8> = (0..SIDE as usize)
                .flat_map(|y| std::slice::from_raw_parts(base.add(y * rows), row_bytes).to_vec())
                .collect();
            readback.Unmap(0, None);
            bytes
        };
        let first_bytes = read(&painted);
        let texel = [first_bytes[0], first_bytes[1], first_bytes[2], first_bytes[3]];
        assert_eq!((texel[0], texel[3]), (255, 255), "the painted alias reads back its clear through the mapped tiles: {texel:?}");
        assert!((127..=128).contains(&texel[1]) && (63..=64).contains(&texel[2]), "{texel:?}");
        assert!(first_bytes.chunks_exact(4).all(|t| t == texel), "every texel of the mapped alias holds the clear");
        assert!(read(&zeroed).iter().all(|&b| b == 0), "the discarded and zero-filled alias read back non-zero");
        assert_eq!(host.log_messages(), None, "the D3D12 debug layer reported an error");
    }

    /// Whether the device places buffers closer than 64 KB (tight alignment, Agility SDK 1.618,
    /// feature 54), what it says a buffer needs and what committed ones take
    /// (`crate::hostmem::buffer_bytes`).
    #[test]
    #[ignore = "requires D3D12 hardware; prints a table"]
    fn d3d12_how_tight_buffers_lie() {
        use windows::Win32::Graphics::Direct3D12::*;
        let host = crate::host::host().expect("D3D12 device");
        for feature in 50..64 {
            let mut said = [0u32; 1];
            let asked = unsafe { host.device.CheckFeatureSupport(D3D12_FEATURE(feature), said.as_mut_ptr().cast(), 4) };
            println!("feature {feature}: {:?} {said:?}", asked.map_err(|e| e.code()));
        }
        let used = || {
            std::thread::sleep(std::time::Duration::from_millis(30));
            host.video_memory().expect("video memory")[1] as i64
        };
        for size in [
            256u64, 4_096, 4_352, 8_192, 20_000, 20_480, 20_736, 65_536, 65_792, 69_632, 70_000, 131_072, 140_000, 1_048_832,
        ] {
            for flags in [0x4] {
                let desc = D3D12_RESOURCE_DESC {
                    Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
                    Width: size,
                    Height: 1,
                    DepthOrArraySize: 1,
                    MipLevels: 1,
                    SampleDesc: windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                    Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
                    Flags: D3D12_RESOURCE_FLAGS(flags),
                    ..Default::default()
                };
                let info = unsafe { host.device.GetResourceAllocationInfo(0, &[desc]) };
                let before = used();
                let made: Vec<Option<ID3D12Resource>> = (0..256)
                    .map(|_| {
                        let mut b = None;
                        let r = unsafe {
                            host.device.CreateCommittedResource(
                                &D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() },
                                D3D12_HEAP_FLAG_NONE,
                                &desc,
                                D3D12_RESOURCE_STATE_COMMON,
                                None,
                                &mut b,
                            )
                        };
                        r.ok().and(b)
                    })
                    .collect();
                let took = (used() - before) / 256;
                println!(
                    "buffer of {size} flags {flags:#x}: says {} on {}; committed {} of 256 made, {took} bytes each",
                    info.SizeInBytes,
                    info.Alignment,
                    made.iter().flatten().count(),
                );
            }
        }
        println!("{:?}", host.log_messages());
    }

    /// What a texture of the card's memory takes there, committed and placed, against what the
    /// device says it needs (LarpCity #3285 measured three times that for committed targets).
    #[test]
    #[ignore = "requires D3D12 hardware; prints a table"]
    fn d3d12_what_committed_and_placed_textures_take() {
        use windows::Win32::Graphics::Direct3D12::*;
        use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT, DXGI_SAMPLE_DESC};
        const MANY: usize = 8;
        let host = crate::host::host().expect("D3D12 device");
        let device = host.device10().expect("ID3D12Device10");
        let used = || {
            std::thread::sleep(std::time::Duration::from_millis(30));
            host.video_memory().expect("video memory")[1] as i64
        };
        let (rt, uav, depth) =
            (D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS, D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL);
        let kinds: [(&str, i32, D3D12_RESOURCE_FLAGS, &[i32]); 16] = [
            ("rgba8 rt", 28, rt, &[]),
            ("rgba8 rt cast", 28, rt, &[28, 29]),
            ("rgba8 rt+uav", 28, rt | uav, &[]),
            ("rgba8 rt+uav cast", 28, rt | uav, &[28, 29, 42]),
            ("rgba8 uav", 28, uav, &[]),
            ("rgb10a2 rt", 24, rt, &[]),
            ("r11g11b10 rt", 26, rt, &[]),
            ("r11g11b10 rt+uav", 26, rt | uav, &[]),
            ("rgba16f rt", 10, rt, &[]),
            ("rgba16f rt+uav", 10, rt | uav, &[]),
            ("rgba16f uav", 10, uav, &[]),
            ("r32f rt", 41, rt, &[]),
            ("r16f rt+uav", 54, rt | uav, &[]),
            ("r8 rt", 61, rt, &[]),
            ("d32 depth", 40, depth, &[]),
            ("d32s8 depth", 20, depth, &[]),
        ];
        for (width, height) in [(1920u64, 1080u32), (640, 360), (2048, 2048)] {
            for (name, format, flags, casts) in kinds {
                let desc = D3D12_RESOURCE_DESC1 {
                    Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
                    Width: width,
                    Height: height,
                    DepthOrArraySize: 1,
                    MipLevels: 1,
                    Format: DXGI_FORMAT(format),
                    SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                    Flags: flags,
                    ..Default::default()
                };
                // SAFETY: the fields before the feedback region are the plain description's.
                let plain = unsafe { std::ptr::from_ref(&desc).cast::<D3D12_RESOURCE_DESC>().read() };
                let info = unsafe { host.device.GetResourceAllocationInfo(0, &[plain]) };
                let casts: Vec<DXGI_FORMAT> = casts.iter().map(|&f| DXGI_FORMAT(f)).collect();
                let casts = (!casts.is_empty()).then_some(casts.as_slice());
                let committed = |zeroed: bool| {
                    let before = used();
                    let made: Vec<ID3D12Resource> = (0..MANY)
                        .map(|_| {
                            let mut t = None;
                            unsafe {
                                device
                                    .CreateCommittedResource3(
                                        &D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() },
                                        if zeroed { D3D12_HEAP_FLAG_NONE } else { D3D12_HEAP_FLAG_CREATE_NOT_ZEROED },
                                        &desc,
                                        D3D12_BARRIER_LAYOUT_COMMON,
                                        None,
                                        None::<&ID3D12ProtectedResourceSession>,
                                        casts,
                                        &mut t,
                                    )
                                    .expect("committed")
                            };
                            t.expect("committed")
                        })
                        .collect();
                    let took = used() - before;
                    drop(made);
                    used();
                    took / MANY as i64
                };
                let (zeroed, not_zeroed) = (committed(true), committed(false));
                let before = used();
                let heap: ID3D12Heap = {
                    let mut heap = None;
                    let d = D3D12_HEAP_DESC {
                        SizeInBytes: info.SizeInBytes.next_multiple_of(info.Alignment) * MANY as u64,
                        Properties: D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() },
                        Alignment: info.Alignment,
                        Flags: D3D12_HEAP_FLAG_ALLOW_ONLY_RT_DS_TEXTURES,
                    };
                    let d = if flags.0 & (rt | depth).0 == 0 { D3D12_HEAP_DESC { Flags: D3D12_HEAP_FLAG_ALLOW_ONLY_NON_RT_DS_TEXTURES, ..d } } else { d };
                    unsafe { host.device.CreateHeap(&d, &mut heap) }.expect("heap");
                    heap.expect("heap")
                };
                let placed: Vec<ID3D12Resource> = (0..MANY as u64)
                    .map(|i| {
                        let mut t = None;
                        let at = i * info.SizeInBytes.next_multiple_of(info.Alignment);
                        unsafe { device.CreatePlacedResource2(&heap, at, &desc, D3D12_BARRIER_LAYOUT_COMMON, None, casts, &mut t) }.expect("placed");
                        t.expect("placed")
                    })
                    .collect();
                let took = (used() - before) / MANY as i64;
                drop((placed, heap));
                used();
                println!(
                    "{width}x{height} {name:<18} says {:>6} KB (align {:>4} KB): committed {:>6} KB, not zeroed {:>6} KB, placed {:>6} KB",
                    info.SizeInBytes >> 10,
                    info.Alignment >> 10,
                    zeroed >> 10,
                    not_zeroed >> 10,
                    took >> 10
                );
            }
        }
    }
}
