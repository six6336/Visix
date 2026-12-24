//! Host buffers cut from heaps of ours, for the buffers a frame makes and
//! lets go.
//!
//! A committed buffer is an allocation of the graphics kernel's on
//! Microsoft's runtime (`crate::made`): made and freed every frame by the
//! hundred, they keep the card at paging work. A placed buffer is a piece of
//! a heap that stays: making one maps nothing, and letting it go gives its
//! piece back for the next. vkd3d-proton cuts its buffers so by itself.
//!
//! A piece is whole multiples of 64 KiB, the alignment D3D12 places a
//! buffer on; it is given back when the host destroys the buffer, by a
//! private-data object of the buffer's that the host releases then (as
//! `crate::host`'s `Gone`). The layer lets a buffer go only once the
//! submissions that name it have finished (`crate::host::retire`, a list's
//! reset), so a piece is never taken again while the card may use it.
//!
//! What a piece holds when it is taken again is what the buffer before it
//! held: a committed buffer starts zeroed, a placed one does not. So only
//! buffers whose taker writes every byte it reads later are cut here: upload
//! memory the CPU fills, read-back buffers a copy fills, ray tracing's
//! structures, scratch, decoded inputs, instance arrays and compacted sizes
//! (zeroed by their maker), and a list's indirect arguments. Host copies of
//! title memory, which are read where nothing was written, stay committed
//! (the fed graphics heap's is placed over a heap of its own, new and
//! zeroed: `Host::uav_buffer_in_heap`).
//!
//! A piece may also be taken with no buffer in it ([`Tiles`]): the memory
//! that tiles of a reserved buffer are mapped to, ray tracing's structure
//! memory and positions' pool (`crate::sparse`), whose takers write every
//! byte before it is read too.
//!
//! **Heaps go back.** A piece is taken from the fullest heap that has room
//! for it, so that pieces gather in few heaps and the others empty. A heap
//! with every piece free is released, but for one spare of each kind kept
//! empty for the next buffers: made and let go every frame, they would
//! otherwise make and release a heap at the boundary, also while the card's
//! use is past the layer's target, where it stays on a small card. So
//! memory the reserved buffers give back is the card's again, but for one
//! heap. A heap's number stays its own while it lives (pieces name it); a released
//! one's number is taken by the next heap made. Releasing is safe once every
//! piece is free: a buffer's piece is given back when the host destroys the
//! buffer, and a [`Tiles`] only once no tile is mapped to it and no
//! submission may use it.
//!
//! **The lock.** `POOLS` protects the table of heaps and their free pieces.
//! The driver call that makes a heap is made with no lock held; the heap is
//! installed under the lock afterwards, its number looked for again there
//! ([`take`]). A heap is released after the lock is let go ([`put_back`]).

use std::collections::BTreeMap;
use std::ffi::c_void;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC;
use windows::core::{GUID, HRESULT, IUnknown, Interface};

/// A heap's size, and the largest buffer cut from one (larger ones are
/// committed, as before).
const HEAP: u64 = 128 << 20;
const MOST: u64 = 32 << 20;
/// A card heap's size on a card under [`SMALL_CARD`] with
/// `LARP_SMALL_CARD_HEAPS=1` (after Vodka 0.7.7 `7132b81` and LarpCity PR
/// #5691): a heap goes back only once every piece of it is free, and a
/// smaller one empties sooner, so less of a full card stays in half-used
/// heaps. Still fits [`MOST`].
const SMALL_CARD_HEAP: u64 = 32 << 20;
const SMALL_CARD: u64 = 10 << 30;
/// The size of a heap that holds only streamed geometry's chunks ([`Kind::Geometry`]): four of
/// them (`crate::pieces` `CHUNK`). Among the other pieces a chunk kept a heap of 32 MB.
const GEOMETRY_HEAP: u64 = 4 << 20;
/// The size of a heap that holds only ray tracing's chunks ([`Kind::Fixed`]): the structures' 64
/// KB (`crate::rt` `BLOCK_CHUNK`), the positions' pool's 1 MB and the prebuilt structures' slabs of
/// 4 MB. They are let go in no order and
/// never moved, and one of them kept a heap of 32 MB of the frame's buffers from going back
/// (after Vodka's `CardTilesFixed` and LarpCity #5692, GPL-3.0-or-later).
const FIXED_HEAP: u64 = 4 << 20;
/// The size of a heap that holds only the colour twins of depth textures ([`Kind::Twins`]): the
/// largest twin mapped where it is used (`crate::sparse`, 2048 x 2048 of 16 bits).
pub(crate) const TWIN_HEAP: u64 = 8 << 20;
/// The empty heaps of geometry kept for the next chunks while the card has room under its
/// target, so that driving fast makes and releases few; one without room.
const GEOMETRY_SPARES: usize = 4;

/// Whether streamed geometry's chunks get heaps of their own: `LARP_GEOMETRY_HEAPS=1` on a card
/// under [`SMALL_CARD`]. Off elsewhere.
pub(crate) fn geometry_heaps() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if let Some(&on) = ON.get() {
        return on;
    }
    if !std::env::var("LARP_GEOMETRY_HEAPS").is_ok_and(|v| v.trim() == "1") {
        return *ON.get_or_init(|| false);
    }
    crate::texheap::card_vram().is_some_and(|vram| {
        *ON.get_or_init(|| {
            let on = small_card(vram);
            tracing::info!(on, vram_mb = vram >> 20, "streamed geometry: heaps of its own, {} MB each (LARP_GEOMETRY_HEAPS)", GEOMETRY_HEAP >> 20);
            on
        })
    })
}

/// Whether ray tracing's chunks get heaps of their own: on a card under [`SMALL_CARD`] unless
/// `LARP_RT_HEAPS=0`. Off elsewhere.
pub(crate) fn fixed_heaps() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if let Some(&on) = ON.get() {
        return on;
    }
    if std::env::var("LARP_RT_HEAPS").is_ok_and(|v| v.trim() == "0") {
        return *ON.get_or_init(|| false);
    }
    crate::texheap::card_vram().is_some_and(|vram| {
        *ON.get_or_init(|| {
            let on = small_card(vram);
            tracing::info!(on, vram_mb = vram >> 20, "ray tracing's chunks: heaps of their own, {} MB each (LARP_RT_HEAPS)", FIXED_HEAP >> 20);
            on
        })
    })
}

/// The empty heaps of `kind` kept beside one just emptied.
fn spares(kind: usize, room: Option<u64>) -> usize {
    if kind == Kind::Geometry as usize && room.is_some_and(|r| r > 0) { GEOMETRY_SPARES } else { 1 }
}

/// Whether heaps of `kind` lie on the card.
const fn on_card(kind: usize) -> bool {
    kind == Kind::Card as usize || kind == Kind::Geometry as usize || kind == Kind::Fixed as usize || kind == Kind::Twins as usize
}
/// The kinds that do.
const CARD_KINDS: [usize; 4] = [Kind::Card as usize, Kind::Geometry as usize, Kind::Fixed as usize, Kind::Twins as usize];

/// The size of the next heap of `kind`: [`SMALL_CARD_HEAP`] for the card's
/// memory where asked and the card is small, else [`HEAP`]. Decided once the
/// card's memory is known; a heap made before keeps its own size.
fn heap_size(kind: Kind) -> u64 {
    static SMALL: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if kind == Kind::Geometry {
        static BYTES: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
        return *BYTES.get_or_init(|| {
            let asked = std::env::var("LARP_GEOMETRY_HEAP_MB").ok().and_then(|v| v.trim().parse::<u64>().ok());
            asked.filter(|mb| (1..=32).contains(mb)).map_or(GEOMETRY_HEAP, |mb| mb << 20)
        });
    }
    if kind == Kind::Fixed {
        return FIXED_HEAP;
    }
    if kind == Kind::Twins {
        return TWIN_HEAP;
    }
    if kind != Kind::Card {
        return HEAP;
    }
    let small = match SMALL.get() {
        Some(&small) => small,
        None if !std::env::var("LARP_SMALL_CARD_HEAPS").is_ok_and(|v| v.trim() == "1") => *SMALL.get_or_init(|| false),
        None => {
            let Some(vram) = crate::texheap::card_vram() else { return HEAP };
            *SMALL.get_or_init(|| {
                let small = small_card(vram);
                tracing::info!(
                    small,
                    vram_mb = vram >> 20,
                    "card heaps of placed buffers: {} MB each (LARP_SMALL_CARD_HEAPS)",
                    if small { SMALL_CARD_HEAP >> 20 } else { HEAP >> 20 }
                );
                small
            })
        }
    };
    if small { SMALL_CARD_HEAP } else { HEAP }
}

pub(crate) fn small_card(vram: u64) -> bool {
    vram != 0 && vram < SMALL_CARD
}
/// What a buffer is placed on (`D3D12_DEFAULT_RESOURCE_PLACEMENT_ALIGNMENT`).
const STEP: u64 = 64 << 10;

/// Where a buffer's memory is and how it is reached.
#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(usize)]
pub(crate) enum Kind {
    /// The card's memory; shaders may write it.
    Card = 0,
    /// Upload memory, mapped for writing.
    Upload = 1,
    /// Read-back memory.
    ReadBack = 2,
    /// System memory the CPU maps (write-back) and shaders read and write
    /// (`Host::shared_buffer`'s).
    Shared = 3,
    /// The card's memory, for streamed geometry's chunks alone ([`geometry_heaps`]).
    Geometry = 4,
    /// The card's memory, for ray tracing's chunks alone ([`fixed_heaps`]).
    Fixed = 5,
    /// The card's memory, for textures' tiles, not buffers': the colour twins of depth textures
    /// (`crate::sparse::Class::Twins`).
    Twins = 6,
}

/// How many [`Kind`]s there are.
const KINDS: usize = 7;

impl Kind {
    /// Where its heaps lie, for `crate::hostmem`.
    fn place(self) -> crate::hostmem::Place {
        if on_card(self as usize) { crate::hostmem::Place::Card } else { crate::hostmem::Place::Pc }
    }
}

struct Heap {
    heap: ID3D12Heap,
    /// Free pieces: offset to length, none touching another.
    free: BTreeMap<u64, u64>,
    /// Their bytes.
    free_bytes: u64,
    /// When this heap became empty (for `#3571` 60 s PC-heap hold).
    empty_since: Option<std::time::Instant>,
    /// Its size ([`heap_size`]).
    size: u64,
}

/// How long extra empty PC (`Upload`/`ReadBack`/`Shared`) 128 MiB heaps are
/// retained before release to eliminate `CreateHeap` / OS-zeroing thrash (`#3571`).
/// `LARP_HEAP_HOLD_S=0` restores immediate release.
fn pc_empty_hold() -> std::time::Duration {
    static HOLD: std::sync::OnceLock<std::time::Duration> = std::sync::OnceLock::new();
    *HOLD.get_or_init(|| {
        let secs = std::env::var("LARP_HEAP_HOLD_S")
            .ok()
            .and_then(|v| v.trim().parse::<u64>().ok())
            .unwrap_or(60);
        std::time::Duration::from_secs(secs)
    })
}

impl Heap {
    fn empty(&self) -> bool {
        self.free_bytes == self.size
    }
}

#[derive(Default)]
struct Pool {
    /// By number; `None`: released, the number free for the next heap made.
    heaps: Vec<Option<Heap>>,
    /// Said once: no more heaps of this kind can be made.
    refused: bool,
}
// SAFETY: D3D12 heaps are free-threaded.
unsafe impl Send for Pool {}

static POOLS: Mutex<[Pool; KINDS]> = Mutex::new([
    Pool { heaps: Vec::new(), refused: false },
    Pool { heaps: Vec::new(), refused: false },
    Pool { heaps: Vec::new(), refused: false },
    Pool { heaps: Vec::new(), refused: false },
    Pool { heaps: Vec::new(), refused: false },
    Pool { heaps: Vec::new(), refused: false },
    Pool { heaps: Vec::new(), refused: false },
]);

/// Serializes 128 MiB `CreateHeap` calls per kind so a burst of simultaneous
/// misses (e.g. from `dstorage` workers) creates one heap instead of N heaps
/// at once; never held while `POOLS` is held by `put_back`.
static CREATE: [Mutex<()>; KINDS] = [const { Mutex::new(()) }; KINDS];

/// Buffers placed, buffers given back, pieces lost (a buffer that took no
/// private data), heaps released.
static COUNT: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];

fn pools() -> std::sync::MutexGuard<'static, [Pool; KINDS]> {
    POOLS.lock().unwrap_or_else(|e| e.into_inner())
}

/// The tightest free piece of at least `len` bytes from `first` on, so that a
/// small piece does not split a large hole a larger piece needs (after
/// DelusionFix 2.0's Adaptive VRAM). Only the chosen (fullest) heap is
/// searched.
fn tight_gap(free: &BTreeMap<u64, u64>, len: u64, first: (u64, u64)) -> (u64, u64) {
    let mut best = first;
    for (&offset, &bytes) in free.range(first.0..) {
        if bytes >= len && bytes < best.1 {
            best = (offset, bytes);
            if bytes == len {
                break;
            }
        }
    }
    best
}

/// A piece of `len` bytes of a heap of `kind`: the heap, its number and the
/// offset. Taken from the fullest heap with a free piece that long (module
/// comment, "Heaps go back"), first fit within it; a heap is made when none
/// has room.
///
/// `POOLS` protects the table only: the heap is made with no lock held, so
/// that a creation (a driver call of 128 MiB) never holds up the buffers the
/// host gives back ([`put_back`]) or another take that finds room. The made
/// heap is then installed under the lock, in a free number looked for again
/// (one may have been released meanwhile), with its first piece cut from it.
/// A heap is in `POOLS` only once installed, so nothing cuts from it or
/// releases it before. Two takes short of room at once make a heap each; one
/// that empties goes by the rule for empty heaps, as any other.
#[track_caller]
fn take(device: &ID3D12Device, kind: Kind, len: u64) -> Option<(ID3D12Heap, usize, u64)> {
    let pack = kind == Kind::Card && crate::cardmem::adaptive_vram();
    let try_existing = || -> Option<Option<(ID3D12Heap, usize, u64)>> {
        let mut pools = pools();
        let pool = &mut pools[kind as usize];
        let fullest = pool
            .heaps
            .iter()
            .enumerate()
            .filter_map(|(i, h)| {
                let h = h.as_ref()?;
                let (&at, &n) = h.free.iter().find(|&(_, &n)| n >= len)?;
                Some((h.free_bytes, i, at, n))
            })
            .min_by_key(|&(free, ..)| free);
        if let Some((_, i, at, n)) = fullest
            && let Some(h) = pool.heaps[i].as_mut()
        {
            let (at, n) = if pack && n > len && h.free.len() > 1 { tight_gap(&h.free, len, (at, n)) } else { (at, n) };
            h.free.remove(&at);
            if n > len {
                h.free.insert(at + len, n - len);
            }
            h.free_bytes -= len;
            h.empty_since = None;
            return Some(Some((h.heap.clone(), i, at)));
        }
        if pool.refused {
            return Some(None);
        }
        None
    };
    if let Some(found) = try_existing() {
        return found;
    }
    // Serialize heap creation per kind and re-check `POOLS` so concurrent
    // misses share the single 128 MiB heap just created instead of allocating
    // N * 128 MiB simultaneously.
    let _creating = CREATE[kind as usize].lock().unwrap_or_else(|e| e.into_inner());
    if let Some(found) = try_existing() {
        return found;
    }
    let size = heap_size(kind);
    let desc = D3D12_HEAP_DESC {
        SizeInBytes: size,
        Properties: match kind {
            Kind::Card | Kind::Geometry | Kind::Fixed | Kind::Twins => D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() },
            Kind::Upload => D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_UPLOAD, ..Default::default() },
            Kind::ReadBack => D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_READBACK, ..Default::default() },
            Kind::Shared => D3D12_HEAP_PROPERTIES {
                Type: D3D12_HEAP_TYPE_CUSTOM,
                CPUPageProperty: D3D12_CPU_PAGE_PROPERTY_WRITE_BACK,
                MemoryPoolPreference: D3D12_MEMORY_POOL_L0,
                ..Default::default()
            },
        },
        Alignment: 0,
        Flags: if kind == Kind::Twins { D3D12_HEAP_FLAG_ALLOW_ONLY_NON_RT_DS_TEXTURES } else { D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS },
    };
    let mut heap: Option<ID3D12Heap> = None;
    // SAFETY: plain creation.
    let made = unsafe { device.CreateHeap(&desc, &mut heap) };
    let Some(heap) = made.ok().and(heap) else {
        let mut pools = pools();
        let pool = &mut pools[kind as usize];
        if kind == Kind::Twins {
            // (Nothing else can hold a twin's tiles: the next use asks again.)
            static SAID: std::sync::Once = std::sync::Once::new();
            SAID.call_once(|| tracing::warn!("no heap for a depth texture's twin: what shaders write to it is lost until one can be made (said once)"));
            return None;
        }
        if !pool.refused {
            pool.refused = true;
            tracing::warn!(kind = kind as usize, "no heap for placed buffers: buffers of this kind are committed from now on");
        }
        return None;
    };
    crate::made::at("heap of placed buffers", size);
    crate::hostmem::heap_of_pieces(kind.place(), size);
    crate::residency::set_heap(
        device,
        &heap,
        if on_card(kind as usize) { crate::residency::Priority::Critical } else { crate::residency::Priority::Low },
    );
    crate::host::name(&heap, || "a heap of placed buffers".into());
    let mut free = BTreeMap::new();
    if size > len {
        free.insert(len, size - len);
    }
    let made = Heap { heap: heap.clone(), free, free_bytes: size - len, empty_since: None, size };
    let mut pools = pools();
    let pool = &mut pools[kind as usize];
    let number = match pool.heaps.iter().position(Option::is_none) {
        Some(i) => {
            pool.heaps[i] = Some(made);
            i
        }
        None => {
            pool.heaps.push(Some(made));
            pool.heaps.len() - 1
        }
    };
    Some((heap, number, 0))
}

/// `LARP_HEAP_CENSUS=1`: who holds each piece of the card's shared heaps and since when, for
/// [`census`].
fn census_on() -> bool {
    static ON: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| larp_core::switch::on("LARP_HEAP_CENSUS"));
    *ON
}

type Held = BTreeMap<(usize, u64), (u64, crate::hostmem::Pool, std::time::Instant)>;
static HELD: Mutex<Held> = Mutex::new(BTreeMap::new());

fn note_held(kind: Kind, heap: usize, at: u64, len: u64, pool: crate::hostmem::Pool) {
    if kind == Kind::Card && census_on() {
        HELD.lock().unwrap_or_else(|e| e.into_inner()).insert((heap, at), (len, pool, std::time::Instant::now()));
    }
}

/// The card's shared heaps one by one: free MB, and by pool the pieces, their KB and the age of
/// the oldest. Empty without `LARP_HEAP_CENSUS=1`.
pub(crate) fn census() -> String {
    use std::fmt::Write;
    let mut out = String::new();
    if !census_on() {
        return out;
    }
    let heaps: Vec<(usize, u64, u64)> = pools()[Kind::Card as usize]
        .heaps
        .iter()
        .enumerate()
        .filter_map(|(i, h)| h.as_ref().map(|h| (i, h.size, h.free_bytes)))
        .collect();
    let held = HELD.lock().unwrap_or_else(|e| e.into_inner());
    for (i, size, free) in heaps {
        let _ = write!(out, "\n    heap {i}: {} of {} MB free", free >> 20, size >> 20);
        let mut by: BTreeMap<usize, (u64, u64, f32)> = BTreeMap::new();
        for (len, pool, since) in held.range((i, 0)..(i + 1, 0)).map(|(_, v)| v) {
            let e = by.entry(*pool as usize).or_default();
            *e = (e.0 + 1, e.1 + len, e.2.max(since.elapsed().as_secs_f32()));
        }
        for (pool, (n, bytes, age)) in by {
            let _ = write!(out, "; pool {pool}: {n} of {} KB, the oldest {age:.0} s", bytes >> 10);
        }
    }
    drop(held);
    out + &crate::rt::memory_line() + &crate::resource::listing()
}

/// Gives a placed buffer's piece back ([`put_back`]), counted.
fn give(kind: usize, heap: usize, at: u64, len: u64) {
    put_back(kind, heap, at, len);
    COUNT[1].fetch_add(1, Ordering::Relaxed);
}

/// A piece free again: joined with the free pieces beside it. A heap it
/// leaves empty is released unless it is its kind's spare (module comment,
/// "Heaps go back").
fn put_back(kind: usize, heap: usize, mut at: u64, mut len: u64) {
    if kind == Kind::Card as usize && census_on() {
        HELD.lock().unwrap_or_else(|e| e.into_inner()).remove(&(heap, at));
    }
    let released = {
        let mut pools = pools();
        let pool = &mut pools[kind];
        let Some(Some(h)) = pool.heaps.get_mut(heap) else { return };
        h.free_bytes += len;
        if let Some((&before, &n)) = h.free.range(..at).next_back()
            && before + n == at
        {
            h.free.remove(&before);
            at = before;
            len += n;
        }
        if let Some(&n) = h.free.get(&(at + len)) {
            h.free.remove(&(at + len));
            len += n;
        }
        h.free.insert(at, len);
        let is_empty = h.empty();
        if is_empty {
            h.empty_since = Some(std::time::Instant::now());
        }
        let others_empty = || pool.heaps.iter().enumerate().filter(|(i, h)| *i != heap && h.as_ref().is_some_and(Heap::empty)).count();
        let immediate = on_card(kind) || pc_empty_hold().is_zero();
        if immediate && is_empty && others_empty() >= spares(kind, crate::cardmem::room().1) {
            pool.heaps[heap].take()
        } else {
            None
        }
    };
    // Dropped outside the lock: the host's release of the heap.
    if let Some(h) = released {
        let place = if on_card(kind) { crate::hostmem::Place::Card } else { crate::hostmem::Place::Pc };
        crate::hostmem::heap_of_pieces_gone(place, h.size);
        COUNT[3].fetch_add(1, Ordering::Relaxed);
        drop(h);
    }
}

/// Releases extra empty PC (`Upload`/`ReadBack`/`Shared`) heaps that have
/// remained idle past [`pc_empty_hold`] (`#3571`), keeping one spare per kind.
pub(crate) fn trim_idle() {
    let hold = pc_empty_hold();
    if hold.is_zero() {
        return;
    }
    let now = std::time::Instant::now();
    let mut released: Vec<Heap> = Vec::new();
    {
        let mut pools = pools();
        for kind in [Kind::Upload as usize, Kind::ReadBack as usize, Kind::Shared as usize] {
            let pool = &mut pools[kind];
            let mut empty_count = pool.heaps.iter().filter(|h| h.as_ref().is_some_and(Heap::empty)).count();
            if empty_count <= 1 {
                continue;
            }
            for slot in &mut pool.heaps {
                if empty_count <= 1 {
                    break;
                }
                if slot.as_ref().is_some_and(|h| h.empty() && h.empty_since.is_some_and(|t| now.saturating_duration_since(t) >= hold)) {
                    if let Some(h) = slot.take() {
                        released.push(h);
                        empty_count -= 1;
                    }
                }
            }
        }
    }
    for h in released {
        crate::hostmem::heap_of_pieces_gone(crate::hostmem::Place::Pc, h.size);
        COUNT[3].fetch_add(1, Ordering::Relaxed);
        drop(h);
    }
}

/// The card's spare heap of placed buffers goes back once it has been empty
/// for [`CARD_SPARE_IDLE`] with the card's use at or past the target (after
/// Kelvaroq 0.4.6's `KELVAROQ_CARD_SPARE_LET_GO`): 128 MB for the textures
/// there. Called once a second. `LARP_CARD_SPARE_LET_GO=0` keeps it.
pub(crate) fn let_spare_go() {
    static ON: std::sync::LazyLock<bool> =
        std::sync::LazyLock::new(|| std::env::var("LARP_CARD_SPARE_LET_GO").map_or(true, |v| v.trim() != "0"));
    if !*ON || !crate::cardmem::figures().is_some_and(|f| f.used >= f.target()) {
        return;
    }
    let now = std::time::Instant::now();
    let gone: Vec<Heap> = {
        let mut pools = pools();
        CARD_KINDS
            .into_iter()
            .flat_map(|k| {
                pools[k].heaps.iter_mut().filter_map(|h| h.take_if(|h| h.empty() && idle(h.empty_since, now))).collect::<Vec<_>>()
            })
            .collect()
    };
    for h in gone {
        crate::hostmem::heap_of_pieces_gone(crate::hostmem::Place::Card, h.size);
        COUNT[3].fetch_add(1, Ordering::Relaxed);
        static GONE: AtomicU64 = AtomicU64::new(0);
        let n = GONE.fetch_add(1, Ordering::Relaxed) + 1;
        if n.is_power_of_two() {
            tracing::info!(n, "card heaps: an empty spare went back, the card is at its target (LARP_CARD_SPARE_LET_GO; said at powers of two)");
        }
        drop(h);
    }
}

/// How long the card's spare heap stays empty before it goes back under pressure.
const CARD_SPARE_IDLE: std::time::Duration = std::time::Duration::from_secs(5);

fn idle(since: Option<std::time::Instant>, now: std::time::Instant) -> bool {
    since.is_some_and(|t| now.saturating_duration_since(t) >= CARD_SPARE_IDLE)
}

/// Releases every empty card-memory heap (including spares) while under VRAM pressure.
/// System-memory pools (`Upload`, `ReadBack`, `Shared`) stay kept so PC RAM caches are not churned.
pub(crate) fn release_empty() -> (u64, u64) {
    let released: Vec<Heap> = {
        let mut pools = pools();
        CARD_KINDS
            .into_iter()
            .flat_map(|k| pools[k].heaps.iter_mut().filter_map(|h| h.take_if(|heap| heap.empty())).collect::<Vec<_>>())
            .collect()
    };
    let n = released.len() as u64;
    let on_card: u64 = released.iter().map(|h| h.size).sum();
    for h in &released {
        crate::hostmem::heap_of_pieces_gone(crate::hostmem::Place::Card, h.size);
    }
    if n > 0 {
        COUNT[3].fetch_add(n, Ordering::Relaxed);
    }
    drop(released);
    (n, on_card)
}

#[cfg(test)]
mod reclaim_tests {
    use super::Kind;

    #[test]
    fn the_card_spare_goes_only_after_it_stood_empty_a_while() {
        let t = std::time::Instant::now();
        assert!(!super::idle(None, t));
        assert!(!super::idle(Some(t), t + super::CARD_SPARE_IDLE / 2));
        assert!(super::idle(Some(t), t + super::CARD_SPARE_IDLE));
    }

    #[test]
    fn a_tight_gap_keeps_the_large_hole() {
        use super::STEP;
        let free = std::collections::BTreeMap::from([(0, 8 * STEP), (9 * STEP, STEP), (11 * STEP, 3 * STEP), (15 * STEP, 2 * STEP)]);
        assert_eq!(super::tight_gap(&free, 2 * STEP, (0, 8 * STEP)), (15 * STEP, 2 * STEP));
        assert_eq!(super::tight_gap(&free, 4 * STEP, (0, 8 * STEP)), (0, 8 * STEP));
    }

    #[test]
    fn small_card_heaps_only_under_ten_gigabytes() {
        assert!(super::small_card(8 << 30));
        assert!(!super::small_card(10 << 30));
        assert!(!super::small_card(0));
        assert!(super::SMALL_CARD_HEAP >= super::MOST);
    }

    #[test]
    fn geometry_keeps_spare_heaps_only_while_the_card_has_room() {
        let g = Kind::Geometry as usize;
        assert_eq!(super::spares(g, Some(1 << 20)), super::GEOMETRY_SPARES);
        assert_eq!(super::spares(g, Some(0)), 1);
        assert_eq!(super::spares(g, None), 1);
        assert_eq!(super::spares(Kind::Card as usize, Some(1 << 30)), 1);
        assert_eq!(super::GEOMETRY_HEAP % crate::pieces::CHUNK, 0);
        assert_eq!(super::spares(Kind::Fixed as usize, Some(1 << 30)), 1);
        assert_eq!(super::heap_size(Kind::Fixed), super::FIXED_HEAP);
    }

    #[test]
    fn only_card_kind_is_in_card_place_for_pressure_reclaim() {
        assert_eq!(Kind::Card.place(), crate::hostmem::Place::Card);
        assert_eq!(Kind::Geometry.place(), crate::hostmem::Place::Card);
        assert_eq!(Kind::Fixed.place(), crate::hostmem::Place::Card);
        for pc in [Kind::Upload, Kind::ReadBack, Kind::Shared] {
            assert_eq!(pc.place(), crate::hostmem::Place::Pc);
        }
    }
}

/// The piece a placed buffer lies in, given back when the host destroys the
/// buffer: private data of the buffer, a minimal COM object (its first
/// field the table of `IUnknown`'s three methods). Its bytes are counted in
/// `pool` (`crate::hostmem`) while it is taken.
#[repr(C)]
struct Piece {
    methods: &'static Methods,
    refs: AtomicU32,
    pool: crate::hostmem::Pool,
    kind: Kind,
    heap: usize,
    at: u64,
    len: u64,
}

#[repr(C)]
struct Methods {
    query: unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT,
    add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
}

static METHODS: Methods = Methods { query: Piece::query, add_ref: Piece::add_ref, release: Piece::release };

/// The key of a [`Piece`] in a buffer's private data.
const KEY: GUID = GUID::from_u128(0x8f3a_2c51_6d0b_4e7a_9c14_5b2e_71d8_a6f3);

impl Piece {
    unsafe extern "system" fn query(this: *mut c_void, iid: *const GUID, out: *mut *mut c_void) -> HRESULT {
        if out.is_null() {
            return windows::Win32::Foundation::E_POINTER;
        }
        // SAFETY: the caller's pointers; `this` is a live `Piece`.
        unsafe {
            if !iid.is_null() && *iid == IUnknown::IID {
                Piece::add_ref(this);
                *out = this;
                return windows::Win32::Foundation::S_OK;
            }
            *out = std::ptr::null_mut();
        }
        windows::Win32::Foundation::E_NOINTERFACE
    }

    unsafe extern "system" fn add_ref(this: *mut c_void) -> u32 {
        // SAFETY: a live `Piece`.
        unsafe { &*this.cast::<Piece>() }.refs.fetch_add(1, Ordering::Relaxed) + 1
    }

    unsafe extern "system" fn release(this: *mut c_void) -> u32 {
        // SAFETY: a live `Piece`.
        let left = unsafe { &*this.cast::<Piece>() }.refs.fetch_sub(1, Ordering::AcqRel) - 1;
        if left == 0 {
            // SAFETY: the last reference: made by `Box::into_raw` in `buffer`.
            let piece = unsafe { Box::from_raw(this.cast::<Piece>()) };
            crate::hostmem::piece_back(piece.pool, piece.kind.place(), piece.len);
            give(piece.kind as usize, piece.heap, piece.at, piece.len);
        }
        left
    }
}

/// A buffer of `size` bytes of `kind` for `pool`, placed in a heap of ours,
/// starting in `state` with `flags`; `None` where it is too large for one
/// or no heap can be made (the caller makes a committed one, as before).
/// Its bytes are not zeroed.
#[track_caller]
pub(crate) fn buffer(
    device: &ID3D12Device,
    kind: Kind,
    pool: crate::hostmem::Pool,
    size: u64,
    state: D3D12_RESOURCE_STATES,
    flags: D3D12_RESOURCE_FLAGS,
) -> Option<ID3D12Resource> {
    let len = size.max(1).next_multiple_of(STEP);
    if len > MOST || (kind == Kind::Fixed && len > FIXED_HEAP) {
        return None;
    }
    let (heap, number, at) = take(device, kind, len)?;
    note_held(kind, number, at, len, pool);
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
        Width: size.max(1),
        Height: 1,
        DepthOrArraySize: 1,
        MipLevels: 1,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        Flags: flags,
        ..Default::default()
    };
    let mut made: Option<ID3D12Resource> = None;
    // SAFETY: a heap of ours and a piece of it nothing else lies in.
    let placed = unsafe { device.CreatePlacedResource(&heap, at, &desc, state, None, &mut made) };
    let Some(buffer) = placed.as_ref().ok().and(made) else {
        give(kind as usize, number, at, len);
        static SAID: std::sync::Once = std::sync::Once::new();
        SAID.call_once(|| {
            tracing::warn!(
                error = ?placed.err(),
                size,
                kind = kind as usize,
                "a buffer could not be placed in a heap of ours: committed instead (said once)"
            );
        });
        return None;
    };
    let piece = Box::into_raw(Box::new(Piece {
        methods: &METHODS,
        refs: AtomicU32::new(1),
        pool,
        kind,
        heap: number,
        at,
        len,
    }));
    // SAFETY: a COM object of ours, its first field its method table; the
    // `IUnknown` made here owns the reference it was made with.
    let unknown = unsafe { IUnknown::from_raw(piece.cast()) };
    // SAFETY: a plain call on a live buffer; the host takes a reference of
    // its own, and releases it when it destroys the buffer.
    if unsafe { buffer.SetPrivateDataInterface(&KEY, &unknown) }.is_err() {
        // The piece is given back when `unknown` goes, right here: keep it
        // out of the heap instead, so that nothing else is placed in it
        // while this buffer lives.
        std::mem::forget(unknown);
        COUNT[2].fetch_add(1, Ordering::Relaxed);
    }
    // Counted while taken; a lost piece stays counted, as it stays taken.
    crate::hostmem::piece(pool, kind.place(), len);
    COUNT[0].fetch_add(1, Ordering::Relaxed);
    Some(buffer)
}

/// A piece of a heap of ours with no buffer placed in it: memory that tiles of a reserved
/// resource are mapped to (`crate::sparse`). Counted in its pool (`crate::hostmem`) while it is
/// held, and given back when it is dropped: its holder drops it only once no tile is mapped to
/// it and no submission that may use it is running, so a piece is never another buffer's while
/// the card may reach it through a mapping.
/// A piece that was one buffer's is another's only in a later submission: D3D12 needs no
/// aliasing barrier there ("the synchronization definition of ExecuteCommandLists is equivalent
/// to an aliasing barrier", `CreatePlacedResource`), and a buffer needs no initialization.
pub(crate) struct Tiles {
    heap: ID3D12Heap,
    number: usize,
    at: u64,
    len: u64,
    kind: Kind,
    pool: crate::hostmem::Pool,
}

// SAFETY: D3D12 heaps are free-threaded.
unsafe impl Send for Tiles {}
// SAFETY: as above.
unsafe impl Sync for Tiles {}

impl Tiles {
    /// The heap it lies in.
    pub(crate) fn heap(&self) -> &ID3D12Heap {
        &self.heap
    }

    /// Its offset in the heap, in bytes (on 64 KiB, a tile's size).
    pub(crate) fn at(&self) -> u64 {
        self.at
    }
}

impl Drop for Tiles {
    fn drop(&mut self) {
        crate::hostmem::piece_back(self.pool, self.kind.place(), self.len);
        put_back(self.kind as usize, self.number, self.at, self.len);
    }
}

/// A piece of `len` bytes (whole 64 KiB tiles, at most the largest piece a buffer is cut from)
/// of a heap of `kind` for `pool`, with no buffer in it; `None` where it is larger or no heap
/// has room and none can be made.
pub(crate) fn tiles(device: &ID3D12Device, kind: Kind, pool: crate::hostmem::Pool, len: u64) -> Option<Tiles> {
    if len == 0 || !len.is_multiple_of(STEP) || len > MOST || len > heap_size(kind) {
        return None;
    }
    let (heap, number, at) = take(device, kind, len)?;
    note_held(kind, number, at, len, pool);
    crate::hostmem::piece(pool, kind.place(), len);
    Some(Tiles { heap, number, at, len, kind, pool })
}

/// The heaps of geometry alone and their free bytes, for `crate::hostmem`'s line.
pub(crate) fn geometry_heaps_held() -> (u64, u64) {
    let pools = pools();
    let heaps = pools[Kind::Geometry as usize].heaps.iter().flatten();
    heaps.fold((0, 0), |(n, free), h| (n + 1, free + h.free_bytes))
}

/// For the line of `crate::made`: buffers placed and given back since the
/// start, pieces lost, heaps held, heaps released since the start.
pub(crate) fn counts() -> [u64; 5] {
    let heaps = pools().iter().map(|p| p.heaps.iter().flatten().count() as u64).sum();
    [
        COUNT[0].load(Ordering::Relaxed),
        COUNT[1].load(Ordering::Relaxed),
        COUNT[2].load(Ordering::Relaxed),
        heaps,
        COUNT[3].load(Ordering::Relaxed),
    ]
}
