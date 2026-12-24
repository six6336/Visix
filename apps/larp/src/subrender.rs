//! More recording threads than the title's build has: eight, or what
//! `LARP_SUBRENDER_WORKERS` asks (6 to 8; 5 leaves the title as it is).
//!
//! The title records its parallel render phases on five threads, a count
//! compiled into it: its per-thread data are static arrays of five (by the
//! index byte in the thread's TLS block) or six (by index + flag, the
//! render thread first), addressed from some four thousand instructions,
//! and a setter called off those threads changes all six elements with
//! code written out six times. What is done about each, before the title
//! runs (the arrays first, the count last):
//!
//! 1. Every such array is moved to memory near the image with room behind
//!    it, and every instruction that addresses it is aimed there
//!    (`larp_loader::move_data`, which finds them itself and refuses on
//!    a count the build's table does not give). The first elements stay as
//!    they are laid out, so the title's code for its own five is unchanged.
//! 2. An added thread gets an index byte the build never used
//!    (`larp_game::subrender`, `added`), so its elements lie in that
//!    room, and the title's indexed code serves it as written.
//! 3. The setters that change "all six" are detoured to a thunk that runs
//!    each again for every added element (`larp_loader`, `replay`), from
//!    the first start of the recording threads on.
//! 4. What the title counts or encodes by thread: the count itself, the
//!    index byte a thread is given, the waiter's tag in a task's budget
//!    word (the thread's number, so it stays in four bits), the ranks that
//!    have a page reservation, and the mask of slots its contexts take in
//!    the textures' state records (a byte: eight threads at most). A record
//!    has two pointers for each of five such slots; an added thread's are
//!    kept here, by the record's address (`track_cell`).
//! 5. Arrays inside objects (the particle manager's, the async queue's
//!    events, the render-phase objects' viewports): the object is made
//!    longer and the added elements lie behind its end, or the array is
//!    used at its end. Where the title builds or rewrites an array element
//!    by element, with code written out for five, the added elements are
//!    done right after its last (`larp_loader::call_after`): the same
//!    call, or a copy of the last element where the title makes them alike.
//!
//! Async compute is turned off by the title's own switch: each recording
//! thread would have a second context for it, and the title has twelve
//! track slots for all its contexts (the render thread's and five threads'
//! two each are eleven).
//!
//! After the arrays are moved, a step that fails leaves the title's count
//! at five: the moved arrays alone change nothing it does.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use larp_game::subrender::{Act, By, Fill, Subrender, Table};

/// The build's recording threads, and the elements it has by slot.
const BUILT: usize = 5;

struct Live {
    table: &'static Subrender,
    base: usize,
    /// Where each of the table's arrays is now.
    homes: Vec<usize>,
    /// The index bytes of the threads added.
    added: &'static [u8],
}

static LIVE: OnceLock<Live> = OnceLock::new();

/// The element of an added thread (its number among the added ones, its
/// index byte) in an array addressed by `by`.
fn element(by: By, k: usize, index: u8) -> usize {
    match by {
        By::Slot => index as usize + 1,
        By::Worker => index as usize,
        By::Thread | By::Rank => BUILT + k,
    }
}

/// The elements the build has in an array, and the elements it gets.
fn elements(by: By, highest: u8) -> (usize, usize) {
    match by {
        By::Slot => (BUILT + 1, highest as usize + 2),
        By::Worker => (BUILT, highest as usize + 1),
        By::Thread | By::Rank => (BUILT, 16),
    }
}

/// The bytes a moved array gets: every row where it is, and the last one
/// as long as the highest element needs.
fn room(t: &Table, highest: u8) -> usize {
    let (built, all) = elements(t.by, highest);
    t.len - built * t.stride + all * t.stride
}

impl Live {
    /// Calls `each` with the address of every added thread's element in
    /// every row of array `i`, and of the build's last element in that row.
    fn added_elements(&self, i: usize, mut each: impl FnMut(usize, usize)) {
        let t = &self.table.tables[i];
        let (built, _) = elements(t.by, 0);
        for &row in t.rows {
            let first = self.homes[i] + row;
            for (k, &index) in self.added.iter().enumerate() {
                each(first + element(t.by, k, index) * t.stride, first + (built - 1) * t.stride);
            }
        }
    }
}

/// Fast non-cryptographic hasher for pointer/tuple keys in `TRACK` shards.
#[derive(Default)]
struct FastHash(u64);

impl std::hash::Hasher for FastHash {
    #[inline]
    fn finish(&self) -> u64 {
        self.0
    }
    #[inline]
    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 = (self.0.rotate_left(5) ^ u64::from(b)).wrapping_mul(0x517c_c1b7_2722_0a95);
        }
    }
    #[inline]
    fn write_usize(&mut self, i: usize) {
        self.0 = (self.0.rotate_left(5) ^ (i as u64)).wrapping_mul(0x517c_c1b7_2722_0a95);
    }
}

type FastMap<K, V> = std::collections::HashMap<K, V, std::hash::BuildHasherDefault<FastHash>>;

const TRACK_SHARDS: usize = 64;
const TRACK_TLS_SLOTS: usize = 512;

#[inline]
fn track_hash(entry: usize) -> usize {
    ((entry >> 6).wrapping_mul(0x9e37_79b9_7f4a_7c15) >> 55) as usize
}

/// The pointers a texture's state record would hold for the queue slots
/// behind the build's five (two for each: `first_use_rec`, `worker_xrec`),
/// by the record's address, sharded across 64 locks. A record's cells are
/// never taken away: the title clears a record it allocates, and so are
/// they then (in place), which lets each recording thread cache `(entry, ptr)`
/// lock-free in TLS forever.
static TRACK: [std::sync::RwLock<Option<FastMap<usize, &'static [std::sync::atomic::AtomicU64; 6]>>>;
    TRACK_SHARDS] = [const { std::sync::RwLock::new(None) }; TRACK_SHARDS];

thread_local! {
    static TRACK_TLS: std::cell::UnsafeCell<[(usize, *const [std::sync::atomic::AtomicU64; 6]); TRACK_TLS_SLOTS]> =
        const { std::cell::UnsafeCell::new([(0, std::ptr::null()); TRACK_TLS_SLOTS]) };
    static LOCAL_SHADOW_VIEWS: std::cell::RefCell<FastMap<(usize, usize, usize), usize>> =
        std::cell::RefCell::new(FastMap::default());
}

/// Where record `entry` keeps pointer `kind` (0, 1) of queue slot `slot`
/// (5 to 7).
extern "C" fn track_cell(entry: usize, slot: usize, kind: usize) -> *const std::sync::atomic::AtomicU64 {
    let at = ((slot - BUILT) * 2 + kind).min(5);
    let h = track_hash(entry);
    let tls_slot = h & (TRACK_TLS_SLOTS - 1);
    let cached = TRACK_TLS.with(|cell| {
        // SAFETY: thread-local cell, accessed only inside this non-reentrant
        // leaf function without holding any reference across calls.
        let entry_ref = unsafe { &(*cell.get())[tls_slot] };
        if entry_ref.0 == entry && !entry_ref.1.is_null() {
            Some(entry_ref.1)
        } else {
            None
        }
    });
    if let Some(cells) = cached {
        // SAFETY: `cells` came from a leaked `&'static [AtomicU64; 6]`.
        return unsafe { &(*cells)[at] };
    }
    let shard = &TRACK[h & (TRACK_SHARDS - 1)];
    let cells: &'static [std::sync::atomic::AtomicU64; 6] = if let Some(cells) =
        shard.read().unwrap_or_else(|e| e.into_inner()).as_ref().and_then(|map| map.get(&entry).copied())
    {
        cells
    } else {
        let mut map = shard.write().unwrap_or_else(|e| e.into_inner());
        *map.get_or_insert_with(Default::default)
            .entry(entry)
            .or_insert_with(|| Box::leak(Box::new([const { std::sync::atomic::AtomicU64::new(0) }; 6])))
    };
    let ptr = cells as *const [std::sync::atomic::AtomicU64; 6];
    TRACK_TLS.with(|cell| {
        // SAFETY: thread-local cell, single mutable write.
        unsafe { (*cell.get())[tls_slot] = (entry, ptr) };
    });
    &cells[at]
}

/// After the title cleared a record it just allocated (`entry`).
fn track_made(entry: usize, _: usize) {
    let shard = &TRACK[track_hash(entry) & (TRACK_SHARDS - 1)];
    if let Some(cells) = shard.read().unwrap_or_else(|e| e.into_inner()).as_ref().and_then(|map| map.get(&entry)) {
        for cell in cells.iter() {
            cell.store(0, Ordering::Relaxed);
        }
    }
}

/// A view as the title keeps it (`rage_tex_view`): the texture at +8, the
/// range of its last transition at +0x12, its descriptor at +0x18.
#[repr(C, align(16))]
struct View([u8; 32]);

/// The view of target `index` of the row at `row` for the thread whose
/// index byte is `scaled / 16`. The title's five views of a target differ
/// in nothing but the range each thread writes before it uses its own
/// (they have one descriptor), and a use begins and ends within one call
/// on one thread: an added thread's is a copy of the first thread's, taken
/// again at every use so that it follows the title's making the views anew.
extern "C" fn shadow_view(row: usize, scaled: usize, index: usize) -> usize {
    let key = (row, scaled >> 4, index);
    let view = LOCAL_SHADOW_VIEWS.with(|cell| {
        let mut map = cell.borrow_mut();
        *map.entry(key)
            .or_insert_with(|| Box::leak(Box::new(View([0; 32]))) as *mut View as usize)
    });
    unsafe {
        let first = *((*(row as *const usize) + index * 8) as *const usize);
        std::ptr::copy_nonoverlapping(first as *const u8, view as *mut u8, 32);
    }
    view
}

unsafe extern "C" {
    fn larp_shadow_view_r12();
    fn larp_shadow_view_r15();
    fn larp_track_load_first();
    fn larp_track_store_first();
    fn larp_track_clear_second();
    fn larp_track_load_second();
    fn larp_track_store_second();
    fn larp_track_clear_first();
}

// One routine for each of the six instructions (`track_slots`), called in
// its place: the instruction itself for a slot below five, else the same
// on the cell `track_cell` gives. `larp_track_cell` takes the record,
// the slot and the kind on the stack, returns the cell in rax and keeps
// every other register and the flags; the two that clear keep the flags
// themselves, the others stand before a `test` or a `cmp`.
std::arch::global_asm!(
    "
    .globl larp_track_cell
larp_track_cell:
    pushfq
    push rbp
    mov rbp, rsp
    push rcx
    push rdx
    push r8
    push r9
    push r10
    push r11
    lea rsp, [rsp - 0x80]
    and rsp, -16
    movups [rsp + 0x20], xmm0
    movups [rsp + 0x30], xmm1
    movups [rsp + 0x40], xmm2
    movups [rsp + 0x50], xmm3
    movups [rsp + 0x60], xmm4
    movups [rsp + 0x70], xmm5
    mov rcx, [rbp + 40]
    mov rdx, [rbp + 32]
    mov r8, [rbp + 24]
    call {cell}
    movups xmm0, [rsp + 0x20]
    movups xmm1, [rsp + 0x30]
    movups xmm2, [rsp + 0x40]
    movups xmm3, [rsp + 0x50]
    movups xmm4, [rsp + 0x60]
    movups xmm5, [rsp + 0x70]
    lea rsp, [rbp - 48]
    pop r11
    pop r10
    pop r9
    pop r8
    pop rdx
    pop rcx
    pop rbp
    popfq
    ret

    .globl larp_shadow_view
larp_shadow_view:
    pushfq
    push rbp
    mov rbp, rsp
    push rcx
    push rdx
    push r8
    push r9
    push r10
    push r11
    lea rsp, [rsp - 0x80]
    and rsp, -16
    movups [rsp + 0x20], xmm0
    movups [rsp + 0x30], xmm1
    movups [rsp + 0x40], xmm2
    movups [rsp + 0x50], xmm3
    movups [rsp + 0x60], xmm4
    movups [rsp + 0x70], xmm5
    mov rcx, [rbp + 40]
    mov rdx, [rbp + 32]
    mov r8, [rbp + 24]
    call {view}
    movups xmm0, [rsp + 0x20]
    movups xmm1, [rsp + 0x30]
    movups xmm2, [rsp + 0x40]
    movups xmm3, [rsp + 0x50]
    movups xmm4, [rsp + 0x60]
    movups xmm5, [rsp + 0x70]
    lea rsp, [rbp - 48]
    pop r11
    pop r10
    pop r9
    pop r8
    pop rdx
    pop rcx
    pop rbp
    popfq
    ret

    .globl larp_shadow_view_r12
larp_shadow_view_r12:
    pushfq
    cmp eax, 80
    jae 1f
    mov rax, [rax + rdx]
    mov r12, [rax + rcx*8]
    popfq
    ret
1:  push rdx
    push rax
    push rcx
    call larp_shadow_view
    lea rsp, [rsp + 24]
    mov r12, rax
    popfq
    ret

    .globl larp_shadow_view_r15
larp_shadow_view_r15:
    pushfq
    cmp eax, 80
    jae 1f
    mov rax, [rax + rdx]
    mov r15, [rax + rcx*8]
    popfq
    ret
1:  push rdx
    push rax
    push rcx
    call larp_shadow_view
    lea rsp, [rsp + 24]
    mov r15, rax
    popfq
    ret

    .globl larp_track_load_first
larp_track_load_first:
    cmp edi, 5
    jae 1f
    mov r12, [r13 + rdi*8]
    ret
1:  push rax
    push r13
    push rdi
    push 0
    call larp_track_cell
    lea rsp, [rsp + 24]
    mov r12, [rax]
    pop rax
    ret

    .globl larp_track_store_first
larp_track_store_first:
    cmp edi, 5
    jae 1f
    mov [r13 + rdi*8], r12
    ret
1:  push rax
    push r13
    push rdi
    push 0
    call larp_track_cell
    lea rsp, [rsp + 24]
    mov [rax], r12
    pop rax
    ret

    .globl larp_track_clear_second
larp_track_clear_second:
    pushfq
    cmp edi, 5
    jae 1f
    mov qword ptr [r13 + rdi*8 + 0x28], 0
    popfq
    ret
1:  push rax
    push r13
    push rdi
    push 1
    call larp_track_cell
    lea rsp, [rsp + 24]
    mov qword ptr [rax], 0
    pop rax
    popfq
    ret

    .globl larp_track_load_second
larp_track_load_second:
    cmp r12d, 5
    jae 1f
    mov rbx, [r14 + r12*8 + 0x28]
    ret
1:  push rax
    push r14
    push r12
    push 1
    call larp_track_cell
    lea rsp, [rsp + 24]
    mov rbx, [rax]
    pop rax
    ret

    .globl larp_track_store_second
larp_track_store_second:
    cmp r12d, 5
    jae 1f
    mov [r14 + r12*8 + 0x28], rbx
    ret
1:  push rax
    push r14
    push r12
    push 1
    call larp_track_cell
    lea rsp, [rsp + 24]
    mov [rax], rbx
    pop rax
    ret

    .globl larp_track_clear_first
larp_track_clear_first:
    pushfq
    cmp r12d, 5
    jae 1f
    mov qword ptr [r14 + r12*8], 0
    popfq
    ret
1:  push rax
    push r14
    push r12
    push 0
    call larp_track_cell
    lea rsp, [rsp + 24]
    mov qword ptr [rax], 0
    pop rax
    popfq
    ret
    ",
    cell = sym track_cell,
    view = sym shadow_view,
);

/// `frame_run_render_phases` as it was.
static RUN_PHASES: AtomicUsize = AtomicUsize::new(0);

/// In place of `frame_run_render_phases(list)`, whose first call makes the
/// recording threads: before that call, the added threads' elements of the
/// arrays marked so become copies of the build's last one (which no thread
/// has had for its own yet), their wait semaphores are made, and the
/// setters start to run for them too.
extern "system" fn run_phases(list: usize, b: usize, c: usize, d: usize) -> u64 {
    static FIRST: std::sync::Once = std::sync::Once::new();
    FIRST.call_once(|| {
        let Some(live) = LIVE.get() else { return };
        let s = live.table;
        for (i, t) in s.tables.iter().enumerate() {
            if t.fill == Fill::Copy {
                // SAFETY: elements of an array of ours, `stride` long each;
                // no thread has an added element's index yet.
                live.added_elements(i, |element, last| unsafe {
                    std::ptr::copy_nonoverlapping(last as *const u8, element as *mut u8, t.stride);
                    for &at in t.fix {
                        let pointer = (element + at) as *mut usize;
                        if let Some(inside) = pointer.read().checked_sub(last).filter(|&inside| inside < t.stride) {
                            pointer.write(element + inside);
                        }
                    }
                });
            }
        }
        // SAFETY: the title's own maker of these semaphores, on its render
        // thread; the table of handles is ours, 16 long.
        let create: extern "system" fn(u32) -> usize = unsafe { std::mem::transmute(live.base + s.semaphore_create) };
        live.added_elements(s.wait_semaphores, |element, _| unsafe { (element as *mut usize).write(create(0)) });
        larp_loader::replay_for(live.added);
    });
    // SAFETY: the address the detour stored, of the function's moved start.
    let original: extern "system" fn(usize, usize, usize, usize) -> u64 = unsafe { std::mem::transmute(RUN_PHASES.load(Ordering::Acquire)) };
    let base = LPT_BASE.load(Ordering::Acquire);
    let (split, split_3way, split_4way) = if base != 0 && lighting_split_installed() {
        inject_lighting_split(list, base)
    } else {
        (false, false, false)
    };
    let p11_split = if base != 0 && p11_split_installed() {
        inject_p11_split(list, base)
    } else {
        false
    };
    SPLIT_ACTIVE_THIS_FRAME.store(split, Ordering::Release);
    SPLIT_3WAY_ACTIVE_THIS_FRAME.store(split_3way, Ordering::Release);
    SPLIT_4WAY_ACTIVE_THIS_FRAME.store(split_4way, Ordering::Release);
    P11_SPLIT_ACTIVE_THIS_FRAME.store(p11_split, Ordering::Release);
    larp_core::phase::run_phases_enter();
    let result = original(list, b, c, d);
    SPLIT_ACTIVE_THIS_FRAME.store(false, Ordering::Release);
    SPLIT_3WAY_ACTIVE_THIS_FRAME.store(false, Ordering::Release);
    SPLIT_4WAY_ACTIVE_THIS_FRAME.store(false, Ordering::Release);
    P11_SPLIT_ACTIVE_THIS_FRAME.store(false, Ordering::Release);
    lpt_flush_pending_wakes();
    larp_core::phase::parity_finish_frame();
    larp_core::phase::run_phases_exit();
    result
}

/// Subrender worker-queue scheduling mode (`LARP_SUBRENDER_LPT`):
/// - `Off`: passthrough FIFO (baseline).
/// - `TopN(n)`: hoist the `n` heaviest independent phases to the front of the
///   parallel batch while keeping remaining tasks in original FIFO order.
/// - `Dynamic`: hoist ALL independent phases with live EMA >= 1.2 ms descending
///   by EMA duration, keeping tiny tasks in FIFO order so `T_submit` stays fed.
/// - `All`: full dynamic LPT (sort all independent phases descending by EMA).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum LptMode {
    Off,
    TopN(usize),
    Dynamic,
    All,
}

fn lpt_mode() -> LptMode {
    static MODE: OnceLock<LptMode> = OnceLock::new();
    *MODE.get_or_init(|| match std::env::var("LARP_SUBRENDER_LPT") {
        Ok(val) => {
            let s = val.trim().to_ascii_lowercase();
            match s.as_str() {
                "0" | "off" | "false" | "no" => LptMode::Off,
                "all" | "full" => LptMode::All,
                "dyn" | "dynamic" | "auto" => LptMode::Dynamic,
                "top6" => LptMode::TopN(6),
                "1" | "on" | "true" | "top4" => LptMode::TopN(4),
                _ => match s.parse::<usize>() {
                    Ok(0) => LptMode::Off,
                    Ok(n) => LptMode::TopN(n.min(32)),
                    Err(_) => LptMode::Dynamic,
                },
            }
        }
        Err(_) => LptMode::Dynamic,
    })
}

static LPT_BASE: AtomicUsize = AtomicUsize::new(0);
static LPT_PENDING_LEN: AtomicUsize = AtomicUsize::new(0);
static mut LPT_PENDING_EVENTS: [usize; 16] = [0; 16];

/// Lock-free EMA duration table (microseconds) for dynamic full-wave LPT.
/// Slots `0..499` = mixed `(pid, fn_rva)` (or `pid & 0x7F` when `LARP_LPT_DYNAMIC_POP=0`);
/// `500..506` = split sub-phases.
const EMA_LIGHT_A: usize = 500;
const EMA_LIGHT_A2: usize = 501;
const EMA_LIGHT_B: usize = 502;
const EMA_LIGHT_C: usize = 503;
const EMA_P11_A: usize = 504;
const EMA_P11_B: usize = 505;
static LPT_EMA_US: [std::sync::atomic::AtomicU32; 512] =
    [const { std::sync::atomic::AtomicU32::new(0) }; 512];

static LPT_WAVE_POPS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
/// LOCAL FIX: phases running out of FIFO order, from either the wave-start hoist
/// (`WAVE_STATIC_HOISTED`) or a dynamic pop. Upstream counted only dynamic pops
/// and zeroed the count at each wave start, so with the wave-start top-6 still
/// running a dynamic pop could put all 8 workers out of order, none draining the
/// FIFO head; they then deadlocked in the title's transient descriptor ring
/// (`+0x4d9f49c`) and the title's 30 s watchdog killed the run.
static ACTIVE_DYN_HOISTED: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
/// LOCAL FIX: how many phases the wave-start reorder placed ahead of the FIFO
/// head; the wave's first pops take exactly those.
static WAVE_STATIC_HOISTED: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
/// The recording threads the title runs: its own five, or what [`recording_threads`] gave it.
static RECORDERS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(BUILT as u32);

fn recorders() -> u32 {
    RECORDERS.load(Ordering::Acquire)
}

/// LOCAL FIX: at most this many phases may run out of FIFO order at once, so at
/// least 2 of the recording threads always drain the FIFO head: 6 of eight, 3 of
/// the title's own five (six there put all five out of order, and the title hung).
fn max_out_of_order() -> u32 {
    recorders().saturating_sub(2)
}
static DYN_HOIST_COUNT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static DYN_UNREADY_SKIP: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

thread_local! {
    static TLS_DYN_HOISTED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn lpt_dynamic_pop_enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = !matches!(
            std::env::var("LARP_LPT_DYNAMIC_POP").ok().as_deref().map(str::trim),
            Some("0" | "false" | "off" | "no")
        );
        tracing::info!("perf: dynamic ready-aware subrender pop + collision-free EMA (LARP_LPT_DYNAMIC_POP) on={on}");
        on
    })
}

#[inline]
fn lpt_ema_update(slot: usize, dt_us: u32) {
    let clamped = dt_us.min(50_000);
    let cell = &LPT_EMA_US[slot & 0x1FF];
    let old = cell.load(Ordering::Relaxed);
    let next = if old == 0 {
        clamped
    } else {
        ((old as u64 * 7 + clamped as u64) >> 3) as u32
    };
    cell.store(next, Ordering::Relaxed);
}

#[inline]
fn lpt_ema_slot(phase: usize, base: usize, fn_ptr: usize, pid: u32) -> usize {
    if phase == (&raw const PART_A2_PHASE) as usize {
        EMA_LIGHT_A2
    } else if phase == (&raw const PART_B_PHASE) as usize {
        EMA_LIGHT_B
    } else if phase == (&raw const PART_C_PHASE) as usize {
        EMA_LIGHT_C
    } else if phase == (&raw const P11_B_PHASE) as usize {
        EMA_P11_B
    } else {
        let fn_rva = fn_ptr.wrapping_sub(base);
        if fn_rva == 0x015b_4aa0 && SPLIT_ACTIVE_THIS_FRAME.load(Ordering::Relaxed) {
            EMA_LIGHT_A
        } else if fn_rva == 0x0125_8ad0 && P11_SPLIT_ACTIVE_THIS_FRAME.load(Ordering::Relaxed) {
            EMA_P11_A
        } else if lpt_dynamic_pop_enabled() {
            let h = ((pid as usize).wrapping_mul(0x9E37_79B9) ^ (fn_rva >> 4).wrapping_mul(0x85EB_CA6B)) >> 4;
            h % 499
        } else {
            (pid as usize) & 0x7F
        }
    }
}

/// Empirical open-world CPU weights (units of ~0.1 ms, used as frame-0 seed
/// before live EMA populates) for independent (`dep_sem == 0`) parallel phases.
#[inline]
fn lpt_phase_weight(pid: u32, fn_rva: usize) -> u16 {
    match fn_rva {
        0x015b_4aa0 => 230, // pid=1  lighting
        0x0125_8ad0 => 100, // pid=11 scene/water/SSR (~9.96 ms unsplit)
        0x00f0_8d20 => 95,  // pid=76 (~9.48 ms)
        0x0111_c540 => match pid {
            25 => 92, // pid=25 (~9.17 ms)
            24 => 62, // pid=24 (~6.19 ms)
            _ => 37,  // pid=23 (~3.66 ms)
        },
        0x0093_cd10 => 79,  // pid=78 (~7.90 ms)
        0x00dc_0120 => 59,  // pid=69 (~5.93 ms)
        0x00fd_2d80 => 57,  // pid=67 (~5.73 ms)
        0x0047_df60 => if pid == 84 { 55 } else { 25 },
        0x004a_db60 => 41,  // pid=15 postfx (~4.13 ms)
        0x0135_3d40 => 36,  // pid=65 (~3.62 ms)
        0x00d3_ac60 => 34,  // pid=36 (~3.43 ms)
        0x00c0_2530 => 30,  // pid=58
        0x0130_4dd0 => 28,  // pid=14
        0x011c_e190 => 25,  // pid=74
        0x0107_cbb0 => 24,  // pid=18
        0x0115_44b0 => 22,  // pid=13
        0x0122_d9c0 => 20,  // pid=42
        0x00d0_1b10 => 19,  // pid=81
        0x0065_7280 => 14,  // pid=21 paraboloid shadows
        _ => 0,
    }
}

#[inline]
fn lpt_flush_pending_wakes() {
    let n = LPT_PENDING_LEN.swap(0, Ordering::AcqRel);
    if n == 0 {
        return;
    }
    let base = LPT_BASE.load(Ordering::Acquire);
    if base == 0 {
        return;
    }
    // SAFETY: `base + 0x5930` is the title's `SetEvent` wrapper; `LPT_PENDING_EVENTS`
    // is only written/read on the single Render thread inside `run_phases`.
    unsafe {
        let set_event: extern "system" fn(usize) -> usize = std::mem::transmute(base + 0x5930);
        for i in 0..n.min(16) {
            let ev = LPT_PENDING_EVENTS[i];
            if ev != 0 {
                set_event(ev);
            }
        }
    }
}

/// Replaces `0x43c407a: call 0x5930` (`SetEvent(worker[i].start_event)` on the
/// first parallel task of a batch). Defers worker wakeups until all parallel
/// tasks of the batch have been pushed into the ring queue.
extern "system" fn lpt_defer_wake(event: usize) -> usize {
    let base = LPT_BASE.load(Ordering::Relaxed);
    if lpt_mode() == LptMode::Off || base == 0 {
        let set_event: extern "system" fn(usize) -> usize = unsafe { std::mem::transmute(base + 0x5930) };
        return set_event(event);
    }
    let idx = LPT_PENDING_LEN.load(Ordering::Relaxed);
    if idx < 16 {
        // SAFETY: only called from the Render thread inside `run_phases`.
        unsafe {
            LPT_PENDING_EVENTS[idx] = event;
        }
        LPT_PENDING_LEN.store(idx + 1, Ordering::Release);
        1
    } else {
        let set_event: extern "system" fn(usize) -> usize = unsafe { std::mem::transmute(base + 0x5930) };
        set_event(event)
    }
}

/// Replaces `0x43c3b41: call 0x4e9b640` (`lock(queue_mutex)` at the start of
/// the NULL-sentinel flush loop). While holding the queue mutex (before any
/// worker has popped a task), reorders the queued parallel batch in-place
/// (without changing the GPU submission array order) and wakes the deferred
/// worker `start_event`s.
extern "system" fn lpt_lock_and_wake(mutex: usize) -> usize {
    let base = LPT_BASE.load(Ordering::Relaxed);
    // SAFETY: `base + 0x4e9b640` is the queue mutex lock function.
    let lock_fn: extern "system" fn(usize) -> usize = unsafe { std::mem::transmute(base + 0x4E9_B640) };
    let res = lock_fn(mutex);

    let pending = LPT_PENDING_LEN.load(Ordering::Acquire);
    if pending == 0 || base == 0 {
        return res;
    }
    crate::rage_opt::bump_frame_epoch();
    LPT_WAVE_POPS.store(0, Ordering::Release);
    // LOCAL FIX: no reset of ACTIVE_DYN_HOISTED here: phases still running from
    // the last wave stay counted until they end (the completion hook lowers it).
    WAVE_STATIC_HOISTED.store(0, Ordering::Release);

    let mode = lpt_mode();
    if mode != LptMode::Off {
        // SAFETY: we exclusively hold `queue_mutex` and workers have not yet been woken.
        unsafe {
            let ring = (base + 0x9C3_BA30) as *mut usize;
            let write_idx = ((base + 0x9C3_BE48) as *const u32).read_volatile() as usize;
            let read_idx = ((base + 0x9C3_BE4C) as *const u32).read_volatile() as usize;
            let count = ((base + 0x9C3_BE50) as *const u32).read_volatile() as usize;

            if count > 1 && count <= 120 && (read_idx + count) % 128 == write_idx % 128 {
                let mut tasks: [(usize, u32, u8); 128] = [(0, 0, 0); 128];
                let use_ema = matches!(mode, LptMode::Dynamic | LptMode::All);
                // `LARP_LPT_HOIST_DEP`:
                //   "0"/"off"  -> never hoist `dep_sem != 0` phases
                //   "cap6"     -> hoist ready `dep_sem != 0` phases but cap total hoisted
                //                 ahead of FIFO task[0] to 6 (keeping 2 workers draining FIFO!)
                //   "ready"    -> hoist all ready (`sem_val < 0`) `dep_sem != 0` phases
                static DEP_CFG: OnceLock<(bool, usize, &'static str)> = OnceLock::new();
                let &(allow_dep, cap_hoist, dep_mode_name) = DEP_CFG.get_or_init(|| {
                    let s = std::env::var("LARP_LPT_HOIST_DEP")
                        .ok()
                        .unwrap_or_else(|| "cap6".to_string())
                        .trim()
                        .to_ascii_lowercase();
                    match s.as_str() {
                        "0" | "off" | "false" | "no" => (false, 128, "off"),
                        "cap5" => (true, 5, "cap5"),
                        "cap7" => (true, 7, "cap7"),
                        "ready" => (true, 128, "ready"),
                        _ => (true, max_out_of_order() as usize, "cap6"),
                    }
                });
                let mut dep_total = 0u32;
                let mut dep_ready = 0u32;
                let mut dep_neg = 0u32;
                let mut dep_zero = 0u32;
                let mut dep_pos = 0u32;
                for j in 0..count {
                    let ptr = ring.add((read_idx + 1 + j) % 128).read();
                    let weight: u32 = if ptr != 0 {
                        let phase = (ptr as *const usize).read();
                        if phase != 0 {
                            let dep_sem = (phase as *const usize).read();
                            let is_ready = if dep_sem == 0 {
                                true
                            } else {
                                dep_total += 1;
                                let sem_val = (*(dep_sem as *const std::sync::atomic::AtomicI32)).load(Ordering::Acquire);
                                if sem_val < 0 {
                                    dep_neg += 1;
                                    dep_ready += 1;
                                    allow_dep
                                } else if sem_val == 0 {
                                    dep_zero += 1;
                                    false
                                } else {
                                    dep_pos += 1;
                                    false
                                }
                            };
                            if is_ready {
                                let fn_ptr = ((phase + 0x08) as *const usize).read();
                                let pid = ((phase + 0x1C) as *const u32).read();
                                if phase == (&raw const P11_B_PHASE) as usize
                                    && !P11_READY_FAST.load(Ordering::Acquire)
                                {
                                    0
                                } else {
                                    let ema = if use_ema {
                                        let slot = lpt_ema_slot(phase, base, fn_ptr, pid);
                                        LPT_EMA_US[slot].load(Ordering::Relaxed)
                                    } else {
                                        0
                                    };
                                    if ema > 0 {
                                        ema
                                    } else if phase == (&raw const PART_A2_PHASE) as usize {
                                        6_000
                                    } else if phase == (&raw const PART_B_PHASE) as usize {
                                        if SPLIT_3WAY_ACTIVE_THIS_FRAME.load(Ordering::Acquire) { 7_500 } else { 22_500 }
                                    } else if phase == (&raw const PART_C_PHASE) as usize {
                                        5_500
                                    } else if phase == (&raw const P11_B_PHASE) as usize {
                                        5_200
                                    } else {
                                        let fn_rva = fn_ptr.wrapping_sub(base);
                                        if fn_rva == 0x015b_4aa0 && SPLIT_4WAY_ACTIVE_THIS_FRAME.load(Ordering::Acquire) {
                                            5_000
                                        } else if fn_rva == 0x015b_4aa0 && SPLIT_3WAY_ACTIVE_THIS_FRAME.load(Ordering::Acquire) {
                                            11_000
                                        } else if fn_rva == 0x0125_8ad0 && P11_SPLIT_ACTIVE_THIS_FRAME.load(Ordering::Acquire) {
                                            4_800
                                        } else {
                                            u32::from(lpt_phase_weight(pid, fn_rva)) * 100
                                        }
                                    }
                                }
                            } else {
                                0
                            }
                        } else {
                            0
                        }
                    } else {
                        0
                    };
                    tasks[j] = (ptr, weight, j as u8);
                }
                static DEP_LOG_N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
                if dep_total > 0 {
                    let n = DEP_LOG_N.fetch_add(1, Ordering::Relaxed) + 1;
                    if n == 1 || n == 5 || n == 200 || n == 2000 {
                        tracing::info!(
                            "subrender LPT dep_sem stats (wave {n}): count={count} dep_total={dep_total} neg={dep_neg} zero={dep_zero} pos={dep_pos} ready={dep_ready} p11_split={} mode={dep_mode_name} dyn_hoists={} unready_skips={}",
                            P11_SPLIT_ACTIVE_THIS_FRAME.load(Ordering::Relaxed),
                            DYN_HOIST_COUNT.load(Ordering::Relaxed),
                            DYN_UNREADY_SKIP.load(Ordering::Relaxed),
                        );
                    }
                }

                let mut out: [usize; 128] = [0; 128];
                match mode {
                    LptMode::Off => {}
                    LptMode::All => {
                        tasks[..count].sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.2.cmp(&b.2)));
                        for j in 0..count {
                            out[j] = tasks[j].0;
                        }
                    }
                    LptMode::Dynamic => {
                        // Hoist heavy ready phases (>= 1.2 ms EMA) descending, optionally
                        // capped to `cap_hoist` ahead of FIFO task[0] so at least 2 workers
                        // always drain FIFO from t=0 (preventing any hidden FIFO dep stall).
                        const HEAVY_US: u32 = 1_200;
                        let mut heavy: [(usize, u32, u8); 128] = [(0, 0, 0); 128];
                        let mut heavy_n = 0usize;
                        for j in 0..count {
                            if tasks[j].1 >= HEAVY_US {
                                heavy[heavy_n] = tasks[j];
                                heavy_n += 1;
                            }
                        }
                        heavy[..heavy_n].sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.2.cmp(&b.2)));
                        let take_n = heavy_n.min(cap_hoist);
                        // LOCAL FIX: hoisted phases count as out of order (a hoisted
                        // phase that was already first changes nothing, counted anyway).
                        WAVE_STATIC_HOISTED.store(take_n as u32, Ordering::Release);
                        let mut chosen = [false; 128];
                        let mut out_len = 0usize;
                        for j in 0..take_n {
                            chosen[heavy[j].2 as usize] = true;
                            out[out_len] = heavy[j].0;
                            out_len += 1;
                        }
                        for j in 0..count {
                            if !chosen[j] {
                                out[out_len] = tasks[j].0;
                                out_len += 1;
                            }
                        }
                    }
                    LptMode::TopN(n) => {
                        let mut chosen = [false; 128];
                        let mut out_len = 0usize;
                        for _ in 0..n.min(count) {
                            let mut best_j: Option<usize> = None;
                            let mut best_w = 0u32;
                            for j in 0..count {
                                if !chosen[j] && tasks[j].1 > best_w {
                                    best_w = tasks[j].1;
                                    best_j = Some(j);
                                }
                            }
                            let Some(bj) = best_j else { break };
                            chosen[bj] = true;
                            out[out_len] = tasks[bj].0;
                            out_len += 1;
                        }
                        for j in 0..count {
                            if !chosen[j] {
                                out[out_len] = tasks[j].0;
                                out_len += 1;
                            }
                        }
                    }
                }

                if let Some(producer) = part_c_producer() {
                    let task_of = |phase: usize| {
                        tasks[..count].iter().find(|t| t.1 != 0 && (t.0 as *const usize).read() == phase).map(|t| t.0)
                    };
                    if let (Some(p), Some(c)) = (task_of(producer), task_of((&raw const PART_C_PHASE) as usize)) {
                        order_producer(&mut out[..count], p, c);
                    }
                    // C waits for A1's exit too. A rotation keeps A2 ahead of C.
                    if let Some(a1) = part_c_a1()
                        && let Some(task) = task_of(a1)
                        && let Some(at) = out[..count].iter().position(|&t| t == task)
                        && let Some(c) = task_of((&raw const PART_C_PHASE) as usize)
                            .and_then(|c| out[..count].iter().position(|&t| t == c))
                        && c < at
                    {
                        out[..=at].rotate_right(1);
                    }
                }

                for j in 0..count {
                    ring.add((read_idx + 1 + j) % 128).write(out[j]);
                }
            }
        }
    }

    WakeAfterUnlock::current().at_lock(lpt_flush_pending_wakes);
    res
}

fn unlock_wake_enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        !matches!(
            std::env::var("LARP_SUBRENDER_UNLOCK_WAKE").ok().as_deref().map(str::trim),
            Some("0" | "false" | "off" | "no")
        )
    })
}

#[derive(Clone, Copy)]
struct WakeAfterUnlock(bool);

impl WakeAfterUnlock {
    fn current() -> Self {
        Self(UNLOCK_WAKE_READY.load(Ordering::Acquire))
    }

    fn at_lock(self, flush: impl FnOnce()) {
        if !self.0 {
            flush();
        }
    }
}

fn release_then_flush<R>(release: impl FnOnce() -> R, flush: impl FnOnce()) -> R {
    let res = release();
    flush();
    res
}

extern "system" fn lpt_unlock_and_wake(mutex: usize) -> usize {
    let base = LPT_BASE.load(Ordering::Relaxed);
    let unlock_fn: extern "system" fn(usize) -> usize = unsafe { std::mem::transmute(base + 0x4E9_B630) };
    release_then_flush(|| unlock_fn(mutex), lpt_flush_pending_wakes)
}

/// Computes the ready status and EMA/seed weight (microseconds) for a queued phase object.
#[inline]
unsafe fn lpt_eval_phase(phase: usize, base: usize, use_ema: bool) -> (bool, u32) {
    unsafe {
        if phase == 0 {
            return (true, 0);
        }
        let dep_sem = (phase as *const usize).read();
        let ready = if dep_sem == 0 {
            true
        } else {
            (*(dep_sem as *const std::sync::atomic::AtomicI32)).load(Ordering::Acquire) < 0
        };
        if !ready {
            return (false, 0);
        }
        if phase == (&raw const P11_B_PHASE) as usize && !P11_READY_FAST.load(Ordering::Acquire) {
            return (false, 0);
        }
        let fn_ptr = ((phase + 0x08) as *const usize).read();
        let pid = ((phase + 0x1C) as *const u32).read();
        let ema = if use_ema {
            let slot = lpt_ema_slot(phase, base, fn_ptr, pid);
            LPT_EMA_US[slot].load(Ordering::Relaxed)
        } else {
            0
        };
        let w = if ema > 0 {
            ema
        } else if phase == (&raw const PART_A2_PHASE) as usize {
            6_000
        } else if phase == (&raw const PART_B_PHASE) as usize {
            if SPLIT_3WAY_ACTIVE_THIS_FRAME.load(Ordering::Acquire) { 7_500 } else { 22_500 }
        } else if phase == (&raw const PART_C_PHASE) as usize {
            5_500
        } else if phase == (&raw const P11_B_PHASE) as usize {
            5_200
        } else {
            let fn_rva = fn_ptr.wrapping_sub(base);
            if fn_rva == 0x015b_4aa0 && SPLIT_4WAY_ACTIVE_THIS_FRAME.load(Ordering::Acquire) {
                5_000
            } else if fn_rva == 0x015b_4aa0 && SPLIT_3WAY_ACTIVE_THIS_FRAME.load(Ordering::Acquire) {
                11_000
            } else if fn_rva == 0x0125_8ad0 && P11_SPLIT_ACTIVE_THIS_FRAME.load(Ordering::Acquire) {
                4_800
            } else {
                u32::from(lpt_phase_weight(pid, fn_rva)) * 100
            }
        };
        (true, w)
    }
}

/// Replaces `0x43c42ac: call 0x4e9b640` (`lock(queue_mutex)` in the subrender worker pop loop).
/// While holding `queue_mutex`, if a heavy phase whose `dep_sem` was still unready at wave start
/// (e.g. RT BVH `phase=78`, `phase=67/69/76`, `phase=11`) has now become ready (`*dep_sem < 0`),
/// rotates it to the ring head so this worker pops it immediately instead of leaving it stranded
/// at the tail of FIFO. Keeps at least 2 of 8 workers draining strict FIFO (`ACTIVE_DYN_HOISTED < 6`)
/// and never swaps across a NULL wave sentinel.
extern "system" fn lpt_worker_lock_and_pick(mutex: usize) -> usize {
    let base = LPT_BASE.load(Ordering::Relaxed);
    // SAFETY: `base + 0x4e9b640` is the queue mutex lock function.
    let lock_fn: extern "system" fn(usize) -> usize = unsafe { std::mem::transmute(base + 0x4E9_B640) };
    let res = lock_fn(mutex);

    if base == 0 || lpt_mode() == LptMode::Off || !lpt_dynamic_pop_enabled() {
        return res;
    }

    // SAFETY: we exclusively hold `queue_mutex` right before `0x43c42b1` pops `ring[(read_idx + 1) % 128]`.
    unsafe {
        let count = ((base + 0x9C3_BE50) as *const u32).read_volatile() as usize;
        if count <= 1 || count > 120 {
            return res;
        }
        let read_idx = ((base + 0x9C3_BE4C) as *const u32).read_volatile() as usize;
        let ring = (base + 0x9C3_BA30) as *mut usize;
        let slot0 = (read_idx + 1) & 127;
        let head_ptr = ring.add(slot0).read();
        if head_ptr == 0 {
            return res;
        }

        let pop_idx = LPT_WAVE_POPS.fetch_add(1, Ordering::Relaxed);
        // LOCAL FIX: the wave's first pops take the wave-start hoisted phases;
        // count each as running out of order until it ends.
        if pop_idx < WAVE_STATIC_HOISTED.load(Ordering::Acquire) {
            ACTIVE_DYN_HOISTED.fetch_add(1, Ordering::AcqRel);
            TLS_DYN_HOISTED.with(|c| c.set(true));
            return res;
        }
        // Preserve the initial 8-worker wave dispatch ([top-6 ready] + [2 FIFO head]).
        if pop_idx < recorders() {
            return res;
        }
        // Always reserve >= 2 workers to drain FIFO head in strict FIFO order; the
        // count now includes the wave-start hoists still running (LOCAL FIX).
        if ACTIVE_DYN_HOISTED.load(Ordering::Acquire) >= max_out_of_order() {
            return res;
        }

        let use_ema = matches!(lpt_mode(), LptMode::Dynamic | LptMode::All);
        let head_phase = (head_ptr as *const usize).read();
        let (head_ready, head_w) = lpt_eval_phase(head_phase, base, use_ema);

        let producer = part_c_producer();
        let a1 = part_c_a1();
        let mut a1_j = None;
        let mut producer_j = None;
        let mut best_phase = 0usize;
        let mut best_j = 0usize;
        let mut best_w = 0u32;
        for j in 1..count {
            let ptr = ring.add((read_idx + 1 + j) & 127).read();
            if ptr == 0 {
                // NULL sentinel terminates the current parallel wave; never cross it.
                break;
            }
            let phase = (ptr as *const usize).read();
            let (ready, w) = lpt_eval_phase(phase, base, use_ema);
            if ready && producer == Some(phase) {
                producer_j = Some(j);
            }
            if ready && a1 == Some(phase) {
                a1_j = Some(j);
            }
            if ready && w > best_w {
                best_w = w;
                best_j = j;
                best_phase = phase;
            }
        }

        const DYN_HEAVY_US: u32 = 3_000;
        if head_ready && (best_w < DYN_HEAVY_US || best_w <= head_w) {
            best_j = 0;
        }
        if let Some(producer) = producer {
            best_j = pick_producer_first(head_ready.then_some(head_phase), best_phase, best_j, producer, producer_j);
        }
        if let Some(a1) = a1 {
            let head = head_ready.then_some(head_phase);
            let picked = if best_j == 0 {
                head
            } else {
                Some((ring.add((read_idx + 1 + best_j) & 127).read() as *const usize).read())
            };
            best_j = pick_a1_first(head, picked, best_j, a1, a1_j);
        }
        if best_j > 0 {
            let best_ptr = ring.add((read_idx + 1 + best_j) & 127).read();
            // Rotate ring[0..=best_j] right by 1 so all remaining tasks preserve exact FIFO order.
            for k in (1..=best_j).rev() {
                let src = (read_idx + 1 + k - 1) & 127;
                let dst = (read_idx + 1 + k) & 127;
                ring.add(dst).write(ring.add(src).read());
            }
            ring.add(slot0).write(best_ptr);
            ACTIVE_DYN_HOISTED.fetch_add(1, Ordering::AcqRel);
            TLS_DYN_HOISTED.with(|c| c.set(true));
            if !head_ready {
                DYN_UNREADY_SKIP.fetch_add(1, Ordering::Relaxed);
            } else {
                DYN_HOIST_COUNT.fetch_add(1, Ordering::Relaxed);
            }
        }
    }
    res
}

fn lighting_boost_enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        !matches!(
            std::env::var("LARP_LIGHTING_BOOST").ok().as_deref().map(str::trim),
            Some("0" | "false" | "off" | "no")
        )
    })
}

fn boost_priority() -> i32 {
    use windows_sys::Win32::System::Threading::{THREAD_PRIORITY_HIGHEST, THREAD_PRIORITY_TIME_CRITICAL};
    static PRIORITY: OnceLock<i32> = OnceLock::new();
    *PRIORITY.get_or_init(|| {
        let capped = boost_capped(std::env::var("LARP_BOOST_CAP").ok().as_deref());
        tracing::info!("perf: lighting/RT phase boost priority capped at HIGHEST (LARP_BOOST_CAP) on={capped}");
        if capped { THREAD_PRIORITY_HIGHEST } else { THREAD_PRIORITY_TIME_CRITICAL }
    })
}

fn boost_capped(raw: Option<&str>) -> bool {
    !matches!(raw.map(str::trim), Some("0" | "false" | "off" | "no"))
}

fn lighting_split_enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        !matches!(
            std::env::var("LARP_LIGHTING_SPLIT").ok().as_deref().map(str::trim),
            Some("0" | "false" | "off" | "no")
        )
    })
}

fn lighting_split_3way_enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        lighting_split_enabled()
            && !matches!(
                std::env::var("LARP_LIGHTING_SPLIT_3WAY").ok().as_deref().map(str::trim),
                Some("0" | "false" | "off" | "no")
            )
    })
}

fn lighting_split_4way_enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        lighting_split_3way_enabled()
            && !matches!(
                std::env::var("LARP_LIGHTING_SPLIT_4WAY").ok().as_deref().map(str::trim),
                Some("0" | "false" | "off" | "no")
            )
    })
}

fn rt_phase_boost_enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = !matches!(
            std::env::var("LARP_RT_PHASE_BOOST").ok().as_deref().map(str::trim),
            Some("0" | "false" | "off" | "no")
        );
        tracing::info!("perf: critical-path priority boost + heap-pass deferral for RT phase=78 (LARP_RT_PHASE_BOOST) on={on}");
        on
    })
}

fn p11_split_enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        !matches!(
            std::env::var("LARP_P11_SPLIT").ok().as_deref().map(str::trim),
            Some("0" | "false" | "off" | "no")
        )
    })
}

fn parity_phase_id() -> u32 {
    static PID: OnceLock<u32> = OnceLock::new();
    *PID.get_or_init(|| {
        std::env::var("LARP_PARITY_PHASE")
            .ok()
            .and_then(|s| s.trim().parse::<u32>().ok())
            .unwrap_or(1)
    })
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum ThreeWaySync {
    None,
    Past46,
    Past47,
    Full,
}

/// `LARP_LIGHTING_3WAY_SYNC`: what Part C waits for. Before Marker `0x47`
/// Part A (A2 in 4-way) writes the globals `0x8769dc0`, `0x8769dc4` and
/// `0x8769d2c` (the call at `0x15b57e3`) and reads `0x8d422a0` and
/// `0x8d422b0` (at `0x15b57f2`), which Part C writes: with no wait the two
/// raced, seen as stripes and bands over lit surfaces (Vodka 0.7.6,
/// `6fe66ca`, its #2784). Past them C still runs beside the rest of A and B.
fn parse_three_way_sync(value: Option<&str>) -> ThreeWaySync {
    match value.map(|v| v.trim().to_ascii_lowercase()).as_deref() {
        Some("none" | "0" | "off") => ThreeWaySync::None,
        Some("past47" | "47") => ThreeWaySync::Past47,
        Some("full" | "all") => ThreeWaySync::Full,
        _ => ThreeWaySync::Past46,
    }
}

fn lighting_3way_sync() -> ThreeWaySync {
    static MODE: OnceLock<ThreeWaySync> = OnceLock::new();
    *MODE.get_or_init(|| parse_three_way_sync(std::env::var("LARP_LIGHTING_3WAY_SYNC").ok().as_deref()))
}

/// The title's own lighting phase of this frame's split (Part A).
static LIGHT_SRC_PHASE: AtomicUsize = AtomicUsize::new(0);

/// The phase Part C waits for ([`light_wait_part_c`]), if it waits: Part A2
/// in a 4-way frame, Part A in a 3-way one. It is to be popped before Part
/// C, or a worker stands in C while the producer lies in the queue.
fn part_c_producer() -> Option<usize> {
    producer_of(
        SPLIT_3WAY_ACTIVE_THIS_FRAME.load(Ordering::Acquire),
        SPLIT_4WAY_ACTIVE_THIS_FRAME.load(Ordering::Acquire),
        LIGHT_SRC_PHASE.load(Ordering::Acquire),
        lighting_3way_sync(),
    )
}

fn producer_of(split_3way: bool, split_4way: bool, source: usize, sync: ThreeWaySync) -> Option<usize> {
    if !split_3way || sync == ThreeWaySync::None {
        return None;
    }
    let producer = if split_4way { (&raw const PART_A2_PHASE) as usize } else { source };
    (producer != 0).then_some(producer)
}

/// Puts `producer` in `consumer`'s place where it comes after it.
fn order_producer(tasks: &mut [usize], producer: usize, consumer: usize) {
    let at = |task| tasks.iter().position(|&t| t == task);
    if let (Some(p), Some(c)) = (at(producer), at(consumer))
        && c < p
    {
        tasks.swap(c, p);
    }
}

/// The ring place a worker takes, `0` being the head: its `pick`, or the
/// ready producer (`producer_j`) where it would take Part C ahead of it.
fn pick_producer_first(
    head: Option<usize>,
    best_phase: usize,
    pick: usize,
    producer: usize,
    producer_j: Option<usize>,
) -> usize {
    let c = (&raw const PART_C_PHASE) as usize;
    let takes = if pick == 0 { head } else { Some(best_phase) };
    if takes != Some(c) {
        return pick;
    }
    if pick != 0 && head == Some(producer) {
        return 0;
    }
    producer_j.unwrap_or(pick)
}

/// `LARP_LIGHTING_A1_SYNC` (on unless `0`): in the 4-way split Part C starts
/// after Part A1 has left the title ([`light_wait_part_c_for`]).
fn lighting_a1_sync_enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        lighting_3way_sync() != ThreeWaySync::None
            && !matches!(
                std::env::var("LARP_LIGHTING_A1_SYNC").ok().as_deref().map(str::trim),
                Some("0" | "false" | "off" | "no")
            )
    })
}

/// Part A1 of a 4-way frame that Part C waits for: taken before C too.
fn part_c_a1() -> Option<usize> {
    let source = LIGHT_SRC_PHASE.load(Ordering::Acquire);
    (SPLIT_4WAY_ACTIVE_THIS_FRAME.load(Ordering::Acquire)
        && source != 0
        && !PART_A1_DONE_FAST.load(Ordering::Acquire))
    .then_some(source)
}

/// The worker's `pick` once more: never Part C while its Part A1 (`a1`) is at
/// the head or still queued at `a1_j`.
fn pick_a1_first(head: Option<usize>, picked: Option<usize>, pick: usize, a1: usize, a1_j: Option<usize>) -> usize {
    if picked != Some((&raw const PART_C_PHASE) as usize) {
        return pick;
    }
    if head == Some(a1) { 0 } else { a1_j.unwrap_or(pick) }
}

fn lighting_prof_enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        matches!(
            std::env::var("LARP_LIGHTING_PROF").ok().as_deref().map(str::trim),
            Some("1" | "true" | "on" | "yes")
        )
    })
}

// ============================================================================
// Target #4 — Parallel Split of Lighting Phase (`phase=1`, `0x15b4aa0`/`0x15b4ab0`)
// ============================================================================
// Splits `0x15b4ab0` at the exact RT-depth=0, crossing-branches=0 boundary
// before Marker `0x49` (`0x15b5c3c`):
//   - Part A (`0x3e..0x48`): executes Prolog, Markers `0x3e..0x48`, signals
//     `PAST_46` at `0x47` (`0x15b58ae`) and `PART_A_DONE` at `0x49` (`0x15b5c66`),
//     then jumps directly to Epilog (`0x15b6d84`).
//   - Part B (`0x49..0x53`): injected right after Part A in `run_phases`'s list
//     so RAGE 9's own `subrender_exec_task` allocates adjacent GPU command lists
//     in exact submission order (`task[k]` then `task[k+1]`) with native
//     `rage_tex_track` cross-list barrier resolution. Executes Prolog, binds
//     per-thread `gctx` globals (`0x50ccb70`, `0x1d9c50`, `0x1d9cf0`), sets
//     `rdi = rbx`, jumps to `0x15b5c3c`, runs `0x49..0x4b` concurrently with
//     Part A, waits for `PAST_46` before `49b` (`0x15b6207`) and `PART_A_DONE`
//     before `0x4e` (`0x15b644a`), then completes `0x4e..0x53` + Epilog.

#[repr(C, align(64))]
struct RagePhase {
    dep_sem: usize,  // +0x00
    fn_ptr: usize,   // +0x08
    this_ptr: usize, // +0x10
    arg_u32: u32,    // +0x18
    phase_id: u32,   // +0x1C
    _pad: [u64; 4],  // +0x20..+0x40
}

static mut PART_A2_PHASE: RagePhase = RagePhase {
    dep_sem: 0,
    fn_ptr: 0,
    this_ptr: 0,
    arg_u32: 0,
    phase_id: 1,
    _pad: [0; 4],
};

static mut PART_B_PHASE: RagePhase = RagePhase {
    dep_sem: 0,
    fn_ptr: 0,
    this_ptr: 0,
    arg_u32: 0,
    phase_id: 1,
    _pad: [0; 4],
};

static mut PART_C_PHASE: RagePhase = RagePhase {
    dep_sem: 0,
    fn_ptr: 0,
    this_ptr: 0,
    arg_u32: 0,
    phase_id: 1,
    _pad: [0; 4],
};

static mut P11_B_PHASE: RagePhase = RagePhase {
    dep_sem: 0,
    fn_ptr: 0,
    this_ptr: 0,
    arg_u32: 0,
    phase_id: 0x0B,
    _pad: [0; 4],
};

static SPLIT_INSTALLED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static SPLIT_3WAY_INSTALLED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static SPLIT_4WAY_INSTALLED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static SPLIT_ACTIVE_THIS_FRAME: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static SPLIT_3WAY_ACTIVE_THIS_FRAME: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static SPLIT_4WAY_ACTIVE_THIS_FRAME: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static P11_SPLIT_INSTALLED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static P11_SPLIT_ACTIVE_THIS_FRAME: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static P11_EPOCH: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static P11_READY_FAST: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);
static P11_SYNC: (std::sync::Mutex<(u64, bool)>, std::sync::Condvar) =
    (std::sync::Mutex::new((0, true)), std::sync::Condvar::new());
static P11_PROF_FRAMES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static P11_PROF_A_US: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static P11_PROF_B_US: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static SPLIT_EPOCH: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static PAST_46_FAST: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);
static PAST_47_FAST: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);
static PART_A_DONE_FAST: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);
static PART_B_DONE_FAST: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);
/// Part A1 (4-way) has left the title, epilog included. Stays true in a set
/// that has no A1 or does not wait for it (`LARP_LIGHTING_A1_SYNC=0`).
static PART_A1_DONE_FAST: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);
// (epoch, past_46, past_47, part_a_done, part_b_done, part_a1_done)
static LIGHT_SYNC: (std::sync::Mutex<(u64, bool, bool, bool, bool, bool)>, std::sync::Condvar) =
    (std::sync::Mutex::new((0, true, true, true, true, true)), std::sync::Condvar::new());
/// The longest Part C waits for Part A1 alone. A1 signals when it leaves
/// `subrender_exec_task`, so the cap only ends a wait whose A1 never ran.
const A1_WAIT_CAP: std::time::Duration = std::time::Duration::from_millis(100);
static A1_WAIT_TIMEOUTS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

static ORIG_FREE_PHASE: AtomicUsize = AtomicUsize::new(0);
static ORIG_MARKER_369A50: AtomicUsize = AtomicUsize::new(0);
/// The unlock hooks are placed: the wakes go out after the queue unlock.
static UNLOCK_WAKE_READY: AtomicBool = AtomicBool::new(false);
static TITLE_TLS_INDEX: AtomicUsize = AtomicUsize::new(0);
#[unsafe(no_mangle)]
static LIGHT_MARKER_TARGET: AtomicUsize = AtomicUsize::new(0);
#[unsafe(no_mangle)]
static LIGHT_5120_TARGET: AtomicUsize = AtomicUsize::new(0);
#[unsafe(no_mangle)]
static LIGHT_63B4_TARGET: AtomicUsize = AtomicUsize::new(0);

// Lightweight optional profiler counters (`LARP_LIGHTING_PROF=1`)
static LIGHT_PROF_FRAMES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static LIGHT_PROF_A_US: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static LIGHT_PROF_A2_US: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static LIGHT_PROF_B_US: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static LIGHT_PROF_C_US: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static LIGHT_PROF_B_WAIT_US: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static LIGHT_PROF_C_WAIT_US: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

thread_local! {
    /// 0 = normal/unsplit, 1 = Part A / A1, 2 = Part B, 3 = Part C, 4 = Part A2 (4-way)
    static TLS_LIGHT_ROLE: std::cell::Cell<u8> = const { std::cell::Cell::new(0) };
    /// What Part C waited for its producer in the phase run now, in µs: not
    /// a part of its weight.
    static TLS_C_WAITED_US: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    static TLS_LIGHT_EPOCH: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    /// 0 = normal/unsplit, 1 = P11 Part A (0x58..0x6c), 2 = P11 Part B (0x6d..0x6f)
    static TLS_P11_ROLE: std::cell::Cell<u8> = const { std::cell::Cell::new(0) };
}

#[inline]
fn lighting_split_installed() -> bool {
    SPLIT_INSTALLED.load(Ordering::Acquire)
}

#[inline]
fn p11_split_installed() -> bool {
    P11_SPLIT_INSTALLED.load(Ordering::Acquire)
}

#[inline]
fn light_prof_now_us() -> u64 {
    static T0: OnceLock<std::time::Instant> = OnceLock::new();
    T0.get_or_init(std::time::Instant::now).elapsed().as_micros() as u64
}

#[inline]
unsafe fn read_tls_base() -> usize {
    let idx = TITLE_TLS_INDEX.load(Ordering::Relaxed);
    let table: *const usize;
    unsafe {
        std::arch::asm!("mov {}, gs:[0x58]", out(reg) table, options(nostack, readonly, preserves_flags));
        *table.add(idx)
    }
}

/// Starts a split set's sync state. `wait_for_a1`: the set has a Part A1
/// that Part C must not overtake (4-way with `LARP_LIGHTING_A1_SYNC`).
fn light_sync_reset(wait_for_a1: bool) -> u64 {
    let mut g = LIGHT_SYNC.0.lock().unwrap_or_else(|e| e.into_inner());
    g.0 = g.0.wrapping_add(1);
    g.1 = false;
    g.2 = false;
    g.3 = false;
    g.4 = false;
    g.5 = !wait_for_a1;
    let epoch = g.0;
    SPLIT_EPOCH.store(epoch, Ordering::Release);
    PAST_46_FAST.store(false, Ordering::Release);
    PAST_47_FAST.store(false, Ordering::Release);
    PART_A_DONE_FAST.store(false, Ordering::Release);
    PART_B_DONE_FAST.store(false, Ordering::Release);
    PART_A1_DONE_FAST.store(!wait_for_a1, Ordering::Release);
    epoch
}

fn light_signal_past_46() {
    if PAST_46_FAST.swap(true, Ordering::AcqRel) {
        return;
    }
    let mut g = LIGHT_SYNC.0.lock().unwrap_or_else(|e| e.into_inner());
    g.1 = true;
    LIGHT_SYNC.1.notify_all();
}

fn light_signal_past_47() {
    PAST_46_FAST.store(true, Ordering::Release);
    if PAST_47_FAST.swap(true, Ordering::AcqRel) {
        return;
    }
    let mut g = LIGHT_SYNC.0.lock().unwrap_or_else(|e| e.into_inner());
    g.1 = true;
    g.2 = true;
    LIGHT_SYNC.1.notify_all();
}

fn light_signal_part_a_done() {
    PAST_46_FAST.store(true, Ordering::Release);
    PAST_47_FAST.store(true, Ordering::Release);
    if PART_A_DONE_FAST.swap(true, Ordering::AcqRel) {
        return;
    }
    let mut g = LIGHT_SYNC.0.lock().unwrap_or_else(|e| e.into_inner());
    g.1 = true;
    g.2 = true;
    g.3 = true;
    LIGHT_SYNC.1.notify_all();
}

fn light_signal_part_b_done() {
    if PART_B_DONE_FAST.swap(true, Ordering::AcqRel) {
        return;
    }
    let mut g = LIGHT_SYNC.0.lock().unwrap_or_else(|e| e.into_inner());
    g.4 = true;
    LIGHT_SYNC.1.notify_all();
}

fn light_wait_past_46() {
    let t0 = if lighting_prof_enabled() { light_prof_now_us() } else { 0 };
    if !PAST_46_FAST.load(Ordering::Acquire) {
        let my_epoch = TLS_LIGHT_EPOCH.with(|c| c.get());
        let mut g = LIGHT_SYNC.0.lock().unwrap_or_else(|e| e.into_inner());
        while g.0 == my_epoch && !g.1 {
            g = LIGHT_SYNC.1.wait(g).unwrap_or_else(|e| e.into_inner());
        }
    }
    if t0 != 0 {
        LIGHT_PROF_B_WAIT_US.fetch_add(light_prof_now_us().saturating_sub(t0), Ordering::Relaxed);
    }
}

/// Part A1 (4-way) left `subrender_exec_task`: its depth copy, `UnlockRT` and
/// epilog are done, so Part C may take the render target lock.
fn light_signal_part_a1_done() {
    if PART_A1_DONE_FAST.swap(true, Ordering::AcqRel) {
        return;
    }
    let mut g = LIGHT_SYNC.0.lock().unwrap_or_else(|e| e.into_inner());
    g.5 = true;
    LIGHT_SYNC.1.notify_all();
}

fn light_wait_part_c() {
    let mode = lighting_3way_sync();
    if mode == ThreeWaySync::None {
        return;
    }
    let t0 = light_prof_now_us();
    light_wait_part_c_for(mode, A1_WAIT_CAP);
    if t0 != 0 {
        let waited = light_prof_now_us().saturating_sub(t0);
        TLS_C_WAITED_US.with(|c| c.set(c.get() + waited));
        LIGHT_PROF_C_WAIT_US.fetch_add(waited, Ordering::Relaxed);
    }
}

/// Holds Part C until the configured sync point of A / A2 and, in a set that
/// waits for it, until Part A1 has left the title. Part A1 unlocks the render
/// targets (`0x15b511b`) that Part C locks again right after this wait
/// (`0x15b63b4`), and both go through the title's shared lock state: a C that
/// overtook A1 showed as flickering shadows. The wait for A1 alone ends after
/// `a1_cap`, so a set whose A1 never signals costs one late frame and no hang.
/// False on that timeout. Adapts Vodka a3d61e3 (its #3666) and
/// `larp-more-better` #245 (@iPixzl, @ZakME).
fn light_wait_part_c_for(mode: ThreeWaySync, a1_cap: std::time::Duration) -> bool {
    let ready_fast = PART_A1_DONE_FAST.load(Ordering::Acquire)
        && match mode {
            ThreeWaySync::None => true,
            ThreeWaySync::Past46 => PAST_46_FAST.load(Ordering::Acquire),
            ThreeWaySync::Past47 => PAST_47_FAST.load(Ordering::Acquire),
            ThreeWaySync::Full => PART_A_DONE_FAST.load(Ordering::Acquire) && PART_B_DONE_FAST.load(Ordering::Acquire),
        };
    if ready_fast {
        return true;
    }
    let my_epoch = TLS_LIGHT_EPOCH.with(|c| c.get());
    let mut a1_deadline = None;
    let mut timed_out = false;
    let mut g = LIGHT_SYNC.0.lock().unwrap_or_else(|e| e.into_inner());
    while g.0 == my_epoch {
        let synced = match mode {
            ThreeWaySync::None => true,
            ThreeWaySync::Past46 => g.1,
            ThreeWaySync::Past47 => g.2,
            ThreeWaySync::Full => g.3 && g.4,
        };
        if !synced {
            g = LIGHT_SYNC.1.wait(g).unwrap_or_else(|e| e.into_inner());
        } else if g.5 {
            break;
        } else {
            // Only A1 is outstanding. The cap runs from here.
            let now = std::time::Instant::now();
            let deadline = *a1_deadline.get_or_insert(now + a1_cap);
            if now >= deadline {
                timed_out = true;
                break;
            }
            g = LIGHT_SYNC.1.wait_timeout(g, deadline - now).unwrap_or_else(|e| e.into_inner()).0;
        }
    }
    drop(g);
    if timed_out {
        let n = A1_WAIT_TIMEOUTS.fetch_add(1, Ordering::Relaxed) + 1;
        if n == 1 || (n >= 64 && n.is_power_of_two()) {
            tracing::warn!(
                "lighting split: Part C went on after {} ms without Part A1's exit (timeouts={n})",
                a1_cap.as_millis(),
            );
        }
    }
    !timed_out
}

fn light_wait_at_4e(role: u8) {
    if role != 2 {
        return;
    }
    let t0 = if lighting_prof_enabled() { light_prof_now_us() } else { 0 };
    if !PART_A_DONE_FAST.load(Ordering::Acquire) {
        let my_epoch = TLS_LIGHT_EPOCH.with(|c| c.get());
        let mut g = LIGHT_SYNC.0.lock().unwrap_or_else(|e| e.into_inner());
        while g.0 == my_epoch && !g.3 {
            g = LIGHT_SYNC.1.wait(g).unwrap_or_else(|e| e.into_inner());
        }
    }
    if t0 != 0 {
        LIGHT_PROF_B_WAIT_US.fetch_add(light_prof_now_us().saturating_sub(t0), Ordering::Relaxed);
    }
}

static PART_A2_CALLS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static PART_B_CALLS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static PART_C_CALLS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static P11_B_CALLS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Entry point of the injected Part A2 `RagePhase` (4-way lighting): invokes
/// `0x15b4ab0` directly so Prolog runs on Part A2's worker thread and
/// `larp_light_at_3f` redirects to `0x15b5120` (after depth copy + `UnlockRT`).
#[inline(never)]
extern "system" fn lighting_part_a2_entry(this_ptr: usize, arg_u32: u32) -> u64 {
    PART_A2_CALLS.fetch_add(1, Ordering::Relaxed);
    let base = LPT_BASE.load(Ordering::Relaxed);
    let body: extern "system" fn(usize, u32) -> u64 = unsafe { std::mem::transmute(base + 0x015B_4AB0) };
    body(this_ptr, arg_u32)
}

/// Entry point of the injected Part B `RagePhase`: invokes `0x15b4ab0` directly
/// so Prolog runs on Part B's worker thread and `larp_light_at_3f` redirects to
/// `0x15b5c3c` (`Marker 0x49`). Distinct static counter prevents `/OPT:ICF`
/// folding with `lighting_part_c_entry`.
#[inline(never)]
extern "system" fn lighting_part_b_entry(this_ptr: usize, arg_u32: u32) -> u64 {
    PART_B_CALLS.fetch_add(1, Ordering::Relaxed);
    let base = LPT_BASE.load(Ordering::Relaxed);
    let body: extern "system" fn(usize, u32) -> u64 = unsafe { std::mem::transmute(base + 0x015B_4AB0) };
    body(this_ptr, arg_u32)
}

/// Entry point of the injected Part C `RagePhase`: invokes `0x15b4ab0` directly
/// so Prolog runs on Part C's worker thread and `larp_light_at_3f` redirects to
/// `0x15b63ab` (`LockRT(1)` + `Marker 0x4e..0x53`).
#[inline(never)]
extern "system" fn lighting_part_c_entry(this_ptr: usize, arg_u32: u32) -> u64 {
    PART_C_CALLS.fetch_add(1, Ordering::Relaxed);
    let base = LPT_BASE.load(Ordering::Relaxed);
    let body: extern "system" fn(usize, u32) -> u64 = unsafe { std::mem::transmute(base + 0x015B_4AB0) };
    body(this_ptr, arg_u32)
}

/// Entry point of the injected `phase=11` Part B `RagePhase`: invokes `0x1258ae0`
/// directly so Prolog runs on Part B's worker thread and `larp_p11_at_58`
/// redirects to `0x12590b2` (`Marker 0x6d..0x6f` + Epilog).
#[inline(never)]
extern "system" fn p11_part_b_entry(this_ptr: usize, arg_u32: u32) -> u64 {
    P11_B_CALLS.fetch_add(1, Ordering::Relaxed);
    let base = LPT_BASE.load(Ordering::Relaxed);
    let body: extern "system" fn(usize, u32) -> u64 = unsafe { std::mem::transmute(base + 0x0125_8AE0) };
    body(this_ptr, arg_u32)
}

/// Detour of `0x4ea5b20(mgr, phase)` (returns a completed `RagePhase` to the
/// title's intrusive free list). Prevents our static injected phases from ever
/// entering the title's pool while still clearing `tls[0x10e8] = 0`.
extern "system" fn safe_free_phase(mgr: usize, phase: usize) -> u64 {
    if phase == (&raw const PART_A2_PHASE) as usize
        || phase == (&raw const PART_B_PHASE) as usize
        || phase == (&raw const PART_C_PHASE) as usize
        || phase == (&raw const P11_B_PHASE) as usize
    {
        // SAFETY: matches `0x4ea5b43: mov qword ptr [rax + 0x10e8], 0`.
        unsafe {
            let tls = read_tls_base();
            *((tls + 0x10E8) as *mut usize) = 0;
        }
        return 0;
    }
    let orig: extern "system" fn(usize, usize) -> u64 = unsafe { std::mem::transmute(ORIG_FREE_PHASE.load(Ordering::Acquire)) };
    orig(mgr, phase)
}

/// Scans `run_phases(list)`'s 128-entry ring buffer and inserts Lighting split
/// phases (`&PART_A2_PHASE`, `&PART_B_PHASE`, `&PART_C_PHASE`) immediately
/// after `phase=1` (`0x15b4aa0`, `dep_sem == 0`, parallel flag set).
/// Returns `(split_active, three_way_active, four_way_active)`.
fn inject_lighting_split(list: usize, base: usize) -> (bool, bool, bool) {
    if list == 0 || !lighting_split_enabled() {
        return (false, false, false);
    }
    let want_3way = SPLIT_3WAY_INSTALLED.load(Ordering::Acquire) && lighting_split_3way_enabled();
    let want_4way = want_3way && SPLIT_4WAY_INSTALLED.load(Ordering::Acquire) && lighting_split_4way_enabled();
    let add_n = if want_4way { 3usize } else if want_3way { 2usize } else { 1usize };
    // SAFETY: called on the single Render thread at entry of `run_phases(list)`
    // before `run_phases` pops from the ring buffer.
    unsafe {
        let entries = (list + 0x50) as *mut usize;
        let write_ptr = (list + 0x450) as *mut u32;
        let read_idx = *((list + 0x454) as *const u32) as usize;
        let count_ptr = (list + 0x458) as *mut u32;
        let write_idx = write_ptr.read() as usize;
        let count = count_ptr.read() as usize;

        if count < 4 || count + add_n > 121 || (read_idx + count) % 128 != write_idx % 128 {
            return (false, false, false);
        }
        let flags = *((list + 0x530) as *const usize);
        if flags == 0 || *((flags + 4) as *const u32) == 0x8000_0000 {
            return (false, false, false);
        }

        let target_fn = base + 0x015B_4AA0;
        let part_a2_addr = (&raw mut PART_A2_PHASE) as usize;
        let part_b_addr = (&raw mut PART_B_PHASE) as usize;
        let part_c_addr = (&raw mut PART_C_PHASE) as usize;
        let mut found_j: Option<usize> = None;
        for j in 0..count {
            let slot = (read_idx + 1 + j) % 128;
            let phase = entries.add(slot).read();
            if phase == 0 || phase == part_a2_addr || phase == part_b_addr || phase == part_c_addr {
                continue;
            }
            let dep_sem = (phase as *const usize).read();
            let fn_ptr = ((phase + 0x08) as *const usize).read();
            let phase_id = ((phase + 0x1C) as *const u32).read();
            if dep_sem == 0 && fn_ptr == target_fn && phase_id == 1 {
                found_j = Some(j);
                break;
            }
        }
        let Some(lj) = found_j else {
            return (false, false, false);
        };

        let src_phase = entries.add((read_idx + 1 + lj) % 128).read();
        let src_this = ((src_phase + 0x10) as *const usize).read();
        let src_arg = ((src_phase + 0x18) as *const u32).read();
        LIGHT_SRC_PHASE.store(src_phase, Ordering::Release);

        if want_4way {
            PART_A2_PHASE.dep_sem = 0;
            PART_A2_PHASE.fn_ptr = lighting_part_a2_entry as *const () as usize;
            PART_A2_PHASE.this_ptr = src_this;
            PART_A2_PHASE.arg_u32 = src_arg;
            PART_A2_PHASE.phase_id = 1;
        }

        PART_B_PHASE.dep_sem = 0;
        PART_B_PHASE.fn_ptr = lighting_part_b_entry as *const () as usize;
        PART_B_PHASE.this_ptr = src_this;
        PART_B_PHASE.arg_u32 = src_arg;
        PART_B_PHASE.phase_id = 1;

        if want_3way {
            PART_C_PHASE.dep_sem = 0;
            PART_C_PHASE.fn_ptr = lighting_part_c_entry as *const () as usize;
            PART_C_PHASE.this_ptr = src_this;
            PART_C_PHASE.arg_u32 = src_arg;
            PART_C_PHASE.phase_id = 1;
        }

        for j in (lj + 1..count).rev() {
            let from = (read_idx + 1 + j) % 128;
            let to = (read_idx + 1 + j + add_n) % 128;
            entries.add(to).write(entries.add(from).read());
        }
        if want_4way {
            entries.add((read_idx + 1 + lj + 1) % 128).write(part_a2_addr);
            entries.add((read_idx + 1 + lj + 2) % 128).write(part_b_addr);
            entries.add((read_idx + 1 + lj + 3) % 128).write(part_c_addr);
        } else {
            entries.add((read_idx + 1 + lj + 1) % 128).write(part_b_addr);
            if want_3way {
                entries.add((read_idx + 1 + lj + 2) % 128).write(part_c_addr);
            }
        }
        write_ptr.write(((write_idx + add_n) % 128) as u32);
        count_ptr.write((count + add_n) as u32);

        light_sync_reset(want_4way && lighting_a1_sync_enabled());
        (true, want_3way, want_4way)
    }
}

fn p11_sync_reset(already_ready: bool) {
    let mut g = P11_SYNC.0.lock().unwrap_or_else(|e| e.into_inner());
    g.0 = g.0.wrapping_add(1);
    g.1 = already_ready;
    P11_EPOCH.store(g.0, Ordering::Release);
    P11_READY_FAST.store(already_ready, Ordering::Release);
}

fn p11_signal_ready() {
    if P11_READY_FAST.swap(true, Ordering::AcqRel) {
        return;
    }
    let mut g = P11_SYNC.0.lock().unwrap_or_else(|e| e.into_inner());
    g.1 = true;
    P11_SYNC.1.notify_all();
}

fn p11_wait_ready() {
    if P11_READY_FAST.load(Ordering::Acquire) {
        return;
    }
    let my_epoch = P11_EPOCH.load(Ordering::Acquire);
    let mut g = P11_SYNC.0.lock().unwrap_or_else(|e| e.into_inner());
    while g.0 == my_epoch && !g.1 {
        g = P11_SYNC.1.wait(g).unwrap_or_else(|e| e.into_inner());
    }
}

/// Scans `run_phases(list)`'s 128-entry ring buffer and inserts `&P11_B_PHASE`
/// immediately after `phase=11` (`0x1258ad0`, parallel flag set) so RAGE 9
/// submits `P11-A` (`0x58..0x6c`) and `P11-B` (`0x6d..0x6f`) as adjacent GPU
/// command lists with native `rage_tex_track` barriers. When `phase=11` has a
/// non-null `dep_sem`, `P11-A` keeps it and signals `P11_READY` immediately
/// upon passing the semaphore wait (`lpt_exec_task` entry), while `P11-B`
/// waits on `P11_READY` if `dep_sem` wasn't already signaled.
fn inject_p11_split(list: usize, base: usize) -> bool {
    if list == 0 || !p11_split_enabled() {
        return false;
    }
    // SAFETY: called on the single Render thread at entry of `run_phases(list)`.
    unsafe {
        let entries = (list + 0x50) as *mut usize;
        let write_ptr = (list + 0x450) as *mut u32;
        let read_idx = *((list + 0x454) as *const u32) as usize;
        let count_ptr = (list + 0x458) as *mut u32;
        let write_idx = write_ptr.read() as usize;
        let count = count_ptr.read() as usize;

        if count < 4 || count + 1 > 121 || (read_idx + count) % 128 != write_idx % 128 {
            return false;
        }
        let flags = *((list + 0x530) as *const usize);
        if flags == 0 || *((flags + 0x0B * 4) as *const u32) == 0x8000_0000 {
            return false;
        }

        let target_fn = base + 0x0125_8AD0;
        let p11_b_addr = (&raw mut P11_B_PHASE) as usize;
        let mut found_j: Option<usize> = None;
        for j in 0..count {
            let slot = (read_idx + 1 + j) % 128;
            let phase = entries.add(slot).read();
            if phase == 0 || phase == p11_b_addr {
                continue;
            }
            let fn_ptr = ((phase + 0x08) as *const usize).read();
            let phase_id = ((phase + 0x1C) as *const u32).read();
            if fn_ptr == target_fn && phase_id == 0x0B {
                found_j = Some(j);
                break;
            }
        }
        let Some(pj) = found_j else {
            return false;
        };

        let src_phase = entries.add((read_idx + 1 + pj) % 128).read();
        let src_dep_sem = (src_phase as *const usize).read();
        let src_this = ((src_phase + 0x10) as *const usize).read();
        let src_arg = ((src_phase + 0x18) as *const u32).read();
        let already_ready = if src_dep_sem == 0 {
            true
        } else {
            (*(src_dep_sem as *const std::sync::atomic::AtomicI32)).load(Ordering::Acquire) < 0
        };

        P11_B_PHASE.dep_sem = 0;
        P11_B_PHASE.fn_ptr = p11_part_b_entry as *const () as usize;
        P11_B_PHASE.this_ptr = src_this;
        P11_B_PHASE.arg_u32 = src_arg;
        P11_B_PHASE.phase_id = 0x0B;

        for j in (pj + 1..count).rev() {
            let from = (read_idx + 1 + j) % 128;
            let to = (read_idx + 1 + j + 1) % 128;
            entries.add(to).write(entries.add(from).read());
        }
        entries.add((read_idx + 1 + pj + 1) % 128).write(p11_b_addr);
        write_ptr.write(((write_idx + 1) % 128) as u32);
        count_ptr.write((count + 1) as u32);
        p11_sync_reset(already_ready);
        true
    }
}

/// Binds a static global CBV (`base + cbv_rva`) into `gctx + 0x5540` under the
/// engine's global var ID at `base + id_rva`, matching `0x3574440` / `0x1d9c50`.
#[inline]
unsafe fn bind_static_cbv(base: usize, gctx: usize, id_rva: usize, cbv_rva: usize) {
    unsafe {
        let id = *((base + id_rva) as *const u16) as u32;
        if id == 0 {
            return;
        }
        let slot = (id >> 2) as usize;
        let cbv = (base + cbv_rva) as u64;
        let cell = (gctx + 0x5540 + slot * 8) as *mut u64;
        if cell.read() != cbv {
            cell.write(cbv);
            let dirty = (gctx + 0x20) as *mut u64;
            dirty.write(dirty.read() | (0x1000u64 << (id & 3)));
            let notify: extern "system" fn(usize, u32, u32) = std::mem::transmute(base + 0x04DA_8E20);
            notify(gctx, id, 0);
            *((gctx + 0x70C0 + slot * 2) as *mut u16) = 0;
        }
    }
}

/// What Part A1 left in `dil` (`0x15b4dd8..0x15b4e09`) and Part A2 tests
/// three times (`0x15b57e8`, `0x15b5875`, `0x15b59ea`): of the structure the
/// cell names, whether `+0x248` (8 bytes) and `+0x8` (4 bytes) are both set.
/// Part A2 begins past that code with the same cell (Vodka 0.7.6, `6fe66ca`).
///
/// # Safety
/// `cell` holds null or the address of such a structure.
unsafe fn part_a2_dil(cell: *const usize) -> usize {
    // SAFETY: the caller's.
    unsafe {
        let p = cell.read();
        if p == 0 {
            return 0;
        }
        usize::from(((p + 0x248) as *const u64).read() != 0 && ((p + 0x8) as *const u32).read() != 0)
    }
}

/// The title's `0x4addf0`: the context's "render targets are set" byte goes
/// from 1 to 0. P11 Part A leaves the function between setting it
/// (`0x1258f70`) and that call; left at 1 it leaked into the next phase the
/// worker ran (Vodka 0.7.6, `6fe66ca`).
///
/// # Safety
/// `gctx` is null or a live graphics context.
unsafe fn end_render_targets(gctx: usize) {
    if gctx == 0 {
        return;
    }
    let flag = (gctx + 0x1237C) as *mut u8;
    // SAFETY: the caller's.
    unsafe {
        if flag.read() == 1 {
            flag.write(0);
        }
    }
}

/// The code those two stand for, in the title's image (1.0.2.1).
const A2_DIL_CODE: [(usize, &[u8]); 5] = [
    (
        0x015B_4DD8,
        &[
            0x48, 0x8B, 0x05, 0x91, 0x77, 0xA2, 0x07, 0x48, 0x83, 0xB8, 0x48, 0x02, 0x00, 0x00, 0x00, 0x40, 0x0F, 0x95,
            0xC7, 0x83, 0x78, 0x08, 0x00, 0x40, 0x0F, 0x95, 0xC6,
        ],
    ),
    (0x015B_4E09, &[0x40, 0x20, 0xF7]),
    (0x015B_57E8, &[0x40, 0x84, 0xFF]),
    (0x015B_5875, &[0x40, 0x84, 0xFF]),
    (0x015B_59EA, &[0x40, 0x84, 0xFF]),
];
const END_RT_CODE: [(usize, &[u8]); 1] = [(
    0x004A_DDF0,
    &[0x80, 0xB9, 0x7C, 0x23, 0x01, 0x00, 0x01, 0x75, 0x07, 0xC6, 0x81, 0x7C, 0x23, 0x01, 0x00, 0x00, 0xC3],
)];

/// The title's upload of constants to a context, and its note to the context
/// of their address: two short wrappers, whole.
const MIRROR_UPLOAD: usize = 0x04E3_D460;
const MIRROR_NOTIFY: usize = 0x04DA_8E20;
/// The call of [`MIRROR_UPLOAD`] with a mirror's weights.
const MIRROR_WEIGHTS_CALL: usize = 0x025E_852E;
/// Its call with the mirror's 16 bytes, whose first bit lets the sun light what
/// is seen in the mirror.
const MIRROR_FLAGS_CALL: usize = 0x025E_8459;
/// The code [`light_mirror_constants`] and [`MirrorConstants::bind`] rely on: the
/// two functions, and what is around the two calls (16 and 48 bytes from the
/// stack; then the note, with the slot's flag cleared).
const MIRROR_CODE: [(usize, &[u8]); 6] = [
    (MIRROR_UPLOAD, &[0x48, 0x81, 0xC1, 0x80, 0x27, 0x01, 0x00, 0xE9, 0x54, 0xA4, 0x1F, 0xFB]),
    (MIRROR_NOTIFY, &[0x0F, 0xB7, 0xD2, 0x41, 0xB1, 0x01, 0xC1, 0xEA, 0x02, 0xE9, 0xE2, 0xDC, 0x25, 0xFB]),
    (
        0x025E_8442,
        &[
            0x41, 0x89, 0xF6, 0x4C, 0x8D, 0x44, 0x24, 0x20, 0x41, 0xB9, 0x10, 0x00, 0x00, 0x00, 0x89, 0xF2, 0x41,
            0xC1, 0xEE, 0x02, 0x48, 0x89, 0xF9,
        ],
    ),
    (
        0x025E_845E,
        &[
            0x48, 0x89, 0xF9, 0x89, 0xF2, 0x49, 0x89, 0xC0, 0xE8, 0xB5, 0x09, 0x7C, 0x02, 0x66, 0x42, 0xC7, 0x84,
            0x77, 0xC0, 0x70, 0x00, 0x00, 0x00, 0x00,
        ],
    ),
    (
        0x025E_851B,
        &[
            0x4C, 0x8D, 0x44, 0x24, 0x20, 0x41, 0xB9, 0x30, 0x00, 0x00, 0x00, 0x89, 0xF2, 0xC1, 0xEB, 0x02, 0x48,
            0x89, 0xF9,
        ],
    ),
    (
        0x025E_8533,
        &[
            0x48, 0x89, 0xF9, 0x89, 0xF2, 0x49, 0x89, 0xC0, 0xE8, 0xE0, 0x08, 0x7C, 0x02, 0x66, 0xC7, 0x84, 0x5F,
            0xC0, 0x70, 0x00, 0x00, 0x00, 0x00,
        ],
    ),
];
const MIRROR_FLAGS_BYTES: usize = 16;
const MIRROR_WEIGHTS_BYTES: usize = 48;
type UploadConstants = extern "system" fn(usize, u32, *const u8, usize) -> usize;
type NotifyConstants = extern "system" fn(usize, u32, usize);

/// One of the two blocks of constants the title sets a mirror up with: its flags,
/// and the weights of its filter over time. The title uploads them to the
/// context of the thread that sets the mirror up (Part A, or A2), and lights and
/// resolves the mirror in Part B, on another context, which read zeros: without
/// the weights the mirror went dark, without the flags the sun was missing in it.
/// Part B gets a copy of the bytes; the upload itself is its worker's own. (The
/// weights: from the Vodka source, 7fc1ea0, its #3543 by @CHampppppppp.)
#[derive(Clone, Copy)]
struct MirrorConstants {
    epoch: u64,
    id: u32,
    len: usize,
    bytes: [u8; MIRROR_WEIGHTS_BYTES],
}

/// What waits for Part B: the flags and the weights.
type MirrorPending = [Option<MirrorConstants>; 2];

static MIRROR_CONSTANTS: std::sync::Mutex<MirrorPending> = std::sync::Mutex::new([None; 2]);

/// The block's place in [`MirrorPending`], by its length.
fn mirror_block(len: usize) -> Option<usize> {
    [MIRROR_FLAGS_BYTES, MIRROR_WEIGHTS_BYTES].iter().position(|&n| n == len)
}

impl MirrorConstants {
    /// `None` off Part A and A2, and for an id outside a context's table of
    /// global constants ([`bind_static_cbv`]).
    fn capture(role: u8, epoch: u64, id: u32, data: &[u8]) -> Option<Self> {
        if !matches!(role, 1 | 4) || id == 0 || (id >> 2) >= (0x70C0 - 0x5540) / 8 {
            return None;
        }
        mirror_block(data.len())?;
        let mut bytes = [0; MIRROR_WEIGHTS_BYTES];
        bytes[..data.len()].copy_from_slice(data);
        Some(Self { epoch, id, len: data.len(), bytes })
    }

    /// Takes what is pending; constants of another split set (its Part B drew
    /// no mirror) are dropped.
    fn take_for(pending: &mut MirrorPending, epoch: u64) -> MirrorPending {
        std::mem::take(pending).map(|c| c.filter(|c| c.epoch == epoch))
    }

    /// # Safety
    /// `gctx` is the calling worker's context; the functions are the title's
    /// two ([`MIRROR_CODE`]).
    unsafe fn bind(&self, gctx: usize, upload: UploadConstants, notify: NotifyConstants) {
        let data = upload(gctx, self.id, self.bytes.as_ptr(), self.len);
        notify(gctx, self.id, data);
        // SAFETY: the caller's; the id was checked against the table's length.
        unsafe { ((gctx + 0x70C0 + (self.id >> 2) as usize * 2) as *mut u16).write(0) };
    }
}

fn record_mirror_constants(role: u8, id: u32, data: &[u8]) {
    if let (Some(c), Some(at)) =
        (MirrorConstants::capture(role, TLS_LIGHT_EPOCH.with(|c| c.get()), id, data), mirror_block(data.len()))
    {
        MIRROR_CONSTANTS.lock().unwrap_or_else(|e| e.into_inner())[at] = Some(c);
    }
}

/// Part B's, once: after the wait for the part that uploads them.
fn take_mirror_constants() -> MirrorPending {
    let epoch = TLS_LIGHT_EPOCH.with(|c| c.get());
    MirrorConstants::take_for(&mut MIRROR_CONSTANTS.lock().unwrap_or_else(|e| e.into_inner()), epoch)
}

/// Replaces `0x25e8459` and `0x25e852e: call 0x4e3d460`: the upload, with a copy kept for Part B.
extern "system" fn light_mirror_constants(ctx: usize, id: u32, src: *const u8, len: usize) -> usize {
    let role = TLS_LIGHT_ROLE.with(|c| c.get());
    if role != 0 && mirror_block(len).is_some() && !src.is_null() {
        // SAFETY: the caller filled these bytes of its stack ([`MIRROR_CODE`]).
        record_mirror_constants(role, id, unsafe { std::slice::from_raw_parts(src, len) });
    }
    // SAFETY: checked before the hook was placed.
    let upload: UploadConstants = unsafe { std::mem::transmute(LPT_BASE.load(Ordering::Relaxed) + MIRROR_UPLOAD) };
    upload(ctx, id, src, len)
}

fn bind_mirror_constants(constants: MirrorConstants) {
    static SAID: [std::sync::Once; 2] = [const { std::sync::Once::new() }; 2];
    let base = LPT_BASE.load(Ordering::Relaxed);
    // SAFETY: on Part B's worker, whose TLS names its context; the functions were checked
    // before the hooks were placed.
    unsafe {
        let gctx = *((read_tls_base() + 0x12A8) as *const usize);
        if gctx != 0 {
            constants.bind(gctx, std::mem::transmute::<usize, UploadConstants>(base + MIRROR_UPLOAD), std::mem::transmute::<usize, NotifyConstants>(base + MIRROR_NOTIFY));
            if let Some(at) = mirror_block(constants.len) {
                SAID[at].call_once(|| {
                    tracing::info!("lighting split: a mirror's {} handed to Part B", ["flags (sun light)", "filter weights"][at]);
                });
            }
        }
    }
}

static A2_DIL_KNOWN: AtomicBool = AtomicBool::new(false);
static END_RT_KNOWN: AtomicBool = AtomicBool::new(false);

/// Whether the mapped image at `base` has every piece of `code`.
///
/// # Safety
/// The title's image is mapped at `base` (its text, before our hooks there).
unsafe fn has_code(base: usize, code: &[(usize, &[u8])]) -> bool {
    // SAFETY: the caller's: addresses in the image's text.
    code.iter().all(|&(rva, bytes)| unsafe { std::slice::from_raw_parts((base + rva) as *const u8, bytes.len()) } == bytes)
}

/// Called by `larp_light_at_3f` (`0x15b4b71`). For Part A2 (`role == 4`),
/// Part B (`role == 2`), or Part C (`role == 3`), binds the pure per-thread
/// `gctx` deferred lighting globals (zero draws), writes to `out_rdi` what the
/// code jumped to expects in `rdi` (`this`, and [`part_a2_dil`] for Part A2),
/// and returns the target jump address.
extern "C" fn on_light_at_3f(this: usize, out_rdi: *mut usize) -> usize {
    let role = TLS_LIGHT_ROLE.with(|c| c.get());
    if role != 2 && role != 3 && role != 4 {
        return 0;
    }
    let base = LPT_BASE.load(Ordering::Relaxed);
    // SAFETY: called on Part A2/B/C's subrender worker after Prolog initialized TLS
    // and `gctx`; these helpers are verified pure per-thread `gctx` bindings
    // with zero draws and zero shared global writes.
    unsafe {
        let tls = read_tls_base();
        let gctx = *((tls + 0x12A8) as *const usize);
        // Depth copy (`0x11018c0`) is executed by Part A1 on GPU before Part A2/B/C submits.
        *((tls + 0x973) as *mut u8) = 1;
        *((tls + 0x974) as *mut u32) = 0;
        if role != 4 {
            // Stochastic RT Reflections per-thread TLS state set by Part A2 (`0x15b5723` ->
            // `0x358f5a0(0)` and `0x15b5728` -> `0x3598ef0`) and read by Part B & C.
            *((tls + 0x9A0) as *mut u32) = 0;
            *((tls + 0x9A4) as *mut u8) = 1;
            *((tls + 0x9A5) as *mut u8) = 0;
        }

        let bind_gbuffers: extern "system" fn(usize) = std::mem::transmute(base + 0x050D_0D10);
        if gctx != 0 {
            bind_gbuffers(gctx);
            bind_static_cbv(base, gctx, 0x0876_A790, 0x0876_A750);
            bind_static_cbv(base, gctx, 0x0876_F2E0, 0x0876_F2A0);
        }
        if role != 4 {
            let bind_depth_srv: extern "system" fn() = std::mem::transmute(base + 0x050C_CB70);
            let bind_cbv_1: extern "system" fn() = std::mem::transmute(base + 0x001D_9C50);
            let bind_cbv_2: extern "system" fn() = std::mem::transmute(base + 0x001D_9CF0);
            let bind_gi_cbv: extern "system" fn() = std::mem::transmute(base + 0x0357_4440);
            bind_depth_srv();
            bind_cbv_1();
            bind_cbv_2();
            bind_gi_cbv();
        }
        out_rdi.write(if role == 4 && A2_DIL_KNOWN.load(Ordering::Relaxed) {
            part_a2_dil((base + 0x08FD_C570) as *const usize)
        } else {
            this
        });
    }
    match role {
        4 => base + 0x015B_5120,
        3 => base + 0x015B_63AB,
        _ => base + 0x015B_5C3C,
    }
}

/// Called by `larp_light_at_5120` (`0x15b5120: call 0x50ccb70`, right after
/// depth copy + `UnlockRT(0x4fa7ab0)`, at exact RT-depth=0, crossing=0).
/// In 4-way split mode, Part A1 (`role == 1`) jumps directly to Epilog.
extern "C" fn on_light_at_5120() -> usize {
    if !SPLIT_4WAY_ACTIVE_THIS_FRAME.load(Ordering::Acquire) {
        return 0;
    }
    if TLS_LIGHT_ROLE.with(|c| c.get()) == 1 {
        return LPT_BASE.load(Ordering::Relaxed) + 0x015B_6D84;
    }
    0
}

/// Called by `larp_light_at_49` (`0x15b5c66`). For Part A (`role == 1` in 2/3-way)
/// or Part A2 (`role == 4` in 4-way), signals `PART_A_DONE` and returns Epilog.
extern "C" fn on_light_at_49() -> usize {
    let role = TLS_LIGHT_ROLE.with(|c| c.get());
    if role != 1 && role != 4 {
        return 0;
    }
    light_signal_part_a_done();
    LPT_BASE.load(Ordering::Relaxed) + 0x015B_6D84
}

/// Called by `larp_p11_at_58` (`0x1258b62: call 0x369a50`, Marker `0x58`).
/// For P11 Part B (`role == 2`), binds the per-worker viewport (`0x5003ee0`)
/// and depth/color global (`0x50cc3c0(0)`), then jumps to `0x12590b2` (`0x6d`).
extern "C" fn on_p11_at_58(this_ptr: usize) -> usize {
    if TLS_P11_ROLE.with(|c| c.get()) != 2 {
        return 0;
    }
    let base = LPT_BASE.load(Ordering::Relaxed);
    // SAFETY: called on P11 Part B's worker after Prolog set `r15 = tls+0x12a8`,
    // `rsi = gctx`, `rdi = this_ptr`. Replays the exact per-worker viewport and
    // global binding active at `0x12590b2`.
    unsafe {
        let tls = read_tls_base();
        let gctx = *((tls + 0x12A8) as *const usize);
        let worker_idx = *((tls + 0x1294) as *const u8) as usize;
        let vp_ptr = this_ptr + 0x7C0 + worker_idx * 0x730;
        let set_vp: extern "system" fn(usize) = std::mem::transmute(base + 0x0500_3EE0);
        let bind_g0: extern "system" fn(u32) = std::mem::transmute(base + 0x050C_C3C0);
        let bind_gbuffers: extern "system" fn(usize) = std::mem::transmute(base + 0x050D_0D10);
        let bind_depth_srv: extern "system" fn() = std::mem::transmute(base + 0x050C_CB70);
        let bind_cbv_1: extern "system" fn() = std::mem::transmute(base + 0x001D_9C50);
        let bind_cbv_2: extern "system" fn() = std::mem::transmute(base + 0x001D_9CF0);
        let bind_gi_cbv: extern "system" fn() = std::mem::transmute(base + 0x0357_4440);
        if gctx != 0 {
            bind_gbuffers(gctx);
            bind_static_cbv(base, gctx, 0x0876_A790, 0x0876_A750);
            bind_static_cbv(base, gctx, 0x0876_F2E0, 0x0876_F2A0);
        }
        set_vp(vp_ptr);
        bind_g0(0);
        bind_depth_srv();
        bind_cbv_1();
        bind_cbv_2();
        bind_gi_cbv();
    }
    base + 0x0125_90B2
}

/// Called by `larp_p11_at_6d` (`0x12590ba: call 0x369a50`, Marker `0x6d`).
/// For P11 Part A (`role == 1`), returns Epilog (`0x1259375`).
extern "C" fn on_p11_at_6d() -> usize {
    if TLS_P11_ROLE.with(|c| c.get()) == 1 {
        if END_RT_KNOWN.load(Ordering::Relaxed) {
            // SAFETY: on P11 Part A's worker, whose TLS names its context.
            unsafe { end_render_targets(*((read_tls_base() + 0x12A8) as *const usize)) };
        }
        return LPT_BASE.load(Ordering::Relaxed) + 0x0125_9375;
    }
    0
}

/// Called by `larp_light_at_63b4` (`0x15b63b4: call 0x52d22e0`, right before
/// `LockRT(1)` + `Marker 0x4e..0x53`, at exact RT-depth=0).
/// - In 3-way split mode, Part B (`role == 2`) signals `PART_B_DONE` and jumps
///   directly to Epilog (`0x15b6d84`).
/// - Part C (`role == 3`) waits for the configured sync point before calling
///   `0x52d22e0` (`LockRT(1)`) and executing `0x4e..0x53`.
extern "C" fn on_light_at_63b4() -> usize {
    if !SPLIT_3WAY_ACTIVE_THIS_FRAME.load(Ordering::Acquire) {
        return 0;
    }
    let role = TLS_LIGHT_ROLE.with(|c| c.get());
    if role == 2 {
        light_signal_part_b_done();
        return LPT_BASE.load(Ordering::Relaxed) + 0x015B_6D84;
    }
    if role == 3 {
        light_wait_part_c();
    }
    0
}

/// Replaces `0x15b58ae: call 0x369a50` (`Marker 0x47`). Part A / A2 signals `PAST_46`.
extern "system" fn light_at_47(ctx: usize, marker_id: u32) -> u64 {
    let role = TLS_LIGHT_ROLE.with(|c| c.get());
    if role == 1 || role == 4 {
        light_signal_past_46();
    }
    let f: extern "system" fn(usize, u32) -> u64 = unsafe { std::mem::transmute(LIGHT_MARKER_TARGET.load(Ordering::Relaxed)) };
    f(ctx, marker_id)
}

/// Replaces `0x15b5c14: call 0x369a50` (`Marker 0x48`). Part A / A2 signals `PAST_47`.
extern "system" fn light_at_48(ctx: usize, marker_id: u32) -> u64 {
    let role = TLS_LIGHT_ROLE.with(|c| c.get());
    if role == 1 || role == 4 {
        light_signal_past_47();
    }
    let f: extern "system" fn(usize, u32) -> u64 = unsafe { std::mem::transmute(LIGHT_MARKER_TARGET.load(Ordering::Relaxed)) };
    f(ctx, marker_id)
}

/// Replaces `0x15b6207: call 0x3298510` (`49b`). Part B waits for `PAST_46`
/// before `0x25eed00` could touch ping-pong history `0x076b9000`, then binds
/// the constants the mirror's lighting and resolve read ([`MirrorConstants`]).
extern "system" fn light_at_49b(a: usize, b: usize, c: usize, d: usize) -> u64 {
    if TLS_LIGHT_ROLE.with(|cell| cell.get()) == 2 {
        light_wait_past_46();
        for constants in take_mirror_constants().into_iter().flatten() {
            bind_mirror_constants(constants);
        }
    }
    let f: extern "system" fn(usize, usize, usize, usize) -> u64 =
        unsafe { std::mem::transmute(LPT_BASE.load(Ordering::Relaxed) + 0x0329_8510) };
    f(a, b, c, d)
}

/// Replaces `0x15b644a: call 0x369a50` (`Marker 0x4e`). In 2-way mode, Part B
/// waits for `PART_A_DONE`; in 3-way mode, Part C syncs at `0x15b63b4` via
/// `LARP_LIGHTING_3WAY_SYNC` (default `past46`).
extern "system" fn light_at_4e(ctx: usize, marker_id: u32) -> u64 {
    let role = TLS_LIGHT_ROLE.with(|c| c.get());
    if role == 2 || role == 3 {
        light_wait_at_4e(role);
    }
    let f: extern "system" fn(usize, u32) -> u64 = unsafe { std::mem::transmute(LIGHT_MARKER_TARGET.load(Ordering::Relaxed)) };
    f(ctx, marker_id)
}

/// Optional detour on `0x369a50` installed ONLY when `LARP_LIGHTING_PARITY` is
/// enabled, so every recorded draw/dispatch carries its exact lighting marker ID.
extern "system" fn light_parity_marker(ctx: usize, marker_id: u32) -> u64 {
    larp_core::phase::parity_set_marker(marker_id as u8);
    let orig: extern "system" fn(usize, u32) -> u64 = unsafe { std::mem::transmute(ORIG_MARKER_369A50.load(Ordering::Acquire)) };
    orig(ctx, marker_id)
}

unsafe extern "C" {
    fn larp_light_at_3f();
    fn larp_light_at_5120();
    fn larp_light_at_49();
    fn larp_light_at_63b4();
    fn larp_p11_at_58();
    fn larp_p11_at_6d();
}

std::arch::global_asm!(
    "
    .globl larp_light_at_3f
larp_light_at_3f:
    push rcx
    push rdx
    sub rsp, 0x28
    mov rcx, rbx
    lea rdx, [rsp + 0x20]
    call {on_3f}
    test rax, rax
    jnz 1f
    add rsp, 0x28
    pop rdx
    pop rcx
    mov rax, [rip + {marker_target}]
    jmp rax
1:
    mov rdi, [rsp + 0x20]
    add rsp, 0x28
    pop rdx
    pop rcx
    add rsp, 8
    jmp rax

    .globl larp_light_at_5120
larp_light_at_5120:
    push rcx
    push rdx
    sub rsp, 0x28
    call {on_5120}
    test rax, rax
    jnz 1f
    add rsp, 0x28
    pop rdx
    pop rcx
    mov rax, [rip + {target_5120}]
    jmp rax
1:
    add rsp, 0x28
    pop rdx
    pop rcx
    add rsp, 8
    jmp rax

    .globl larp_light_at_49
larp_light_at_49:
    push rcx
    push rdx
    sub rsp, 0x28
    call {on_49}
    test rax, rax
    jnz 1f
    add rsp, 0x28
    pop rdx
    pop rcx
    mov rax, [rip + {marker_target}]
    jmp rax
1:
    add rsp, 0x28
    pop rdx
    pop rcx
    add rsp, 8
    jmp rax

    .globl larp_light_at_63b4
larp_light_at_63b4:
    push rcx
    push rdx
    sub rsp, 0x28
    call {on_63b4}
    test rax, rax
    jnz 1f
    add rsp, 0x28
    pop rdx
    pop rcx
    mov rax, [rip + {target_63b4}]
    jmp rax
1:
    add rsp, 0x28
    pop rdx
    pop rcx
    add rsp, 8
    jmp rax

    .globl larp_p11_at_58
larp_p11_at_58:
    push rcx
    push rdx
    sub rsp, 0x28
    mov rcx, rdi
    call {on_p11_58}
    test rax, rax
    jnz 1f
    add rsp, 0x28
    pop rdx
    pop rcx
    mov rax, [rip + {marker_target}]
    jmp rax
1:
    add rsp, 0x28
    pop rdx
    pop rcx
    add rsp, 8
    jmp rax

    .globl larp_p11_at_6d
larp_p11_at_6d:
    push rcx
    push rdx
    sub rsp, 0x28
    call {on_p11_6d}
    test rax, rax
    jnz 1f
    add rsp, 0x28
    pop rdx
    pop rcx
    mov rax, [rip + {marker_target}]
    jmp rax
1:
    add rsp, 0x28
    pop rdx
    pop rcx
    add rsp, 8
    jmp rax
    ",
    on_3f = sym on_light_at_3f,
    on_5120 = sym on_light_at_5120,
    on_49 = sym on_light_at_49,
    on_63b4 = sym on_light_at_63b4,
    on_p11_58 = sym on_p11_at_58,
    on_p11_6d = sym on_p11_at_6d,
    marker_target = sym LIGHT_MARKER_TARGET,
    target_5120 = sym LIGHT_5120_TARGET,
    target_63b4 = sym LIGHT_63B4_TARGET,
);

/// Replaces `0x43c430f: call 0x43c4370` in the subrender worker loop so the
/// critical-path lighting phase (`Part A1/A2/B/C`) defers the ~3 ms
/// once-per-frame `heap_buffers` sweep, runs at `TIME_CRITICAL`, tracks split
/// roles / parity / profiling cleanly, and feeds the live dynamic EMA LPT table.
extern "system" fn lpt_exec_task(task: usize, gctx: usize, async_ctx: usize) -> u64 {
    use windows_sys::Win32::System::Threading::{
        GetCurrentThread, GetThreadPriority, SetThreadPriority,
    };
    const THREAD_PRIORITY_ERROR_RETURN: i32 = i32::MAX;
    let base = LPT_BASE.load(Ordering::Relaxed);
    // light_kind: 0 = normal, 1 = Part A / A1, 2 = Part B, 3 = Part C, 4 = Lighting unsplit, 5 = Part A2 (4-way)
    // p11_kind:   0 = normal, 1 = P11 Part A, 2 = P11 Part B, 3 = P11 unsplit
    let mut light_kind: u8 = 0;
    let mut p11_kind: u8 = 0;
    let mut is_rt_bvh = false;
    let mut ema_slot: Option<usize> = None;
    if task != 0 && base != 0 {
        // SAFETY: `task` is a live record in `[0x9c3be60..]`; `[task]` is the phase object.
        unsafe {
            let phase = (task as *const usize).read();
            if phase != 0 {
                let fn_ptr = ((phase + 0x08) as *const usize).read();
                let pid = ((phase + 0x1C) as *const u32).read();
                ema_slot = Some(lpt_ema_slot(phase, base, fn_ptr, pid));
                if phase == (&raw const PART_A2_PHASE) as usize {
                    light_kind = 5;
                } else if phase == (&raw const PART_B_PHASE) as usize {
                    light_kind = 2;
                } else if phase == (&raw const PART_C_PHASE) as usize {
                    light_kind = 3;
                } else if phase == (&raw const P11_B_PHASE) as usize {
                    p11_kind = 2;
                } else {
                    let fn_rva = fn_ptr.wrapping_sub(base);
                    if fn_rva == 0x015B_4AA0 {
                        light_kind = if SPLIT_ACTIVE_THIS_FRAME.load(Ordering::Acquire) { 1 } else { 4 };
                    } else if fn_rva == 0x0125_8AD0 {
                        p11_kind = if P11_SPLIT_ACTIVE_THIS_FRAME.load(Ordering::Acquire) { 1 } else { 3 };
                    } else if pid == 0x4E && fn_rva == 0x0093_CD10 {
                        is_rt_bvh = true;
                    }
                }
            }
        }
    }
    let is_lighting = light_kind != 0;
    let rt_boost = is_rt_bvh && rt_phase_boost_enabled();
    let is_4way = SPLIT_4WAY_ACTIVE_THIS_FRAME.load(Ordering::Acquire);
    let prev_prio = if is_lighting || rt_boost {
        larp_hle::set_defer_heap_pass(true);
        if rt_boost || (lighting_boost_enabled() && light_kind != 3) {
            // SAFETY: Win32 pseudo-handle for current thread.
            unsafe {
                let h = GetCurrentThread();
                let old = GetThreadPriority(h);
                if old != THREAD_PRIORITY_ERROR_RETURN && old < boost_priority() {
                    SetThreadPriority(h, boost_priority());
                    Some(old)
                } else {
                    None
                }
            }
        } else {
            None
        }
    } else {
        None
    };

    if is_lighting {
        let tls_role = match light_kind {
            1 => 1,
            2 => 2,
            3 => 3,
            5 => 4,
            _ => 0,
        };
        TLS_LIGHT_ROLE.with(|c| c.set(tls_role));
        TLS_LIGHT_EPOCH.with(|c| c.set(SPLIT_EPOCH.load(Ordering::Acquire)));
        if parity_phase_id() == 1 {
            let (parity_role, parity_start_marker) = if is_4way {
                match light_kind {
                    5 => (2, 0x46),
                    2 => (3, 0x49),
                    3 => (4, 0x49),
                    _ => (1, 0x3e),
                }
            } else {
                match light_kind {
                    2 => (2, 0x49),
                    3 => (3, 0x49),
                    _ => (1, 0x3e),
                }
            };
            larp_core::phase::parity_set_role(parity_role, parity_start_marker);
        }
    } else if p11_kind != 0 {
        if p11_kind == 1 {
            // `subrender_exec_task` runs right after `0x43c42f1` cleared `dep_sem`.
            p11_signal_ready();
        } else if p11_kind == 2 {
            p11_wait_ready();
        }
        let p11_role = if p11_kind == 1 || p11_kind == 2 { p11_kind } else { 0 };
        TLS_P11_ROLE.with(|c| c.set(p11_role));
        if parity_phase_id() == 11 {
            let (pr, pm) = if p11_kind == 2 { (2, 0x6d) } else { (1, 0x58) };
            larp_core::phase::parity_set_role(pr, pm);
        }
    }

    let track_ema = ema_slot.is_some() && matches!(lpt_mode(), LptMode::Dynamic | LptMode::All);
    let t0 = if track_ema || (is_lighting && lighting_prof_enabled()) {
        light_prof_now_us()
    } else {
        0
    };

    // SAFETY: `base + 0x43c4370` is `subrender_exec_task`.
    let exec: extern "system" fn(usize, usize, usize) -> u64 = unsafe { std::mem::transmute(base + 0x43C_4370) };
    let res = exec(task, gctx, async_ctx);

    let dt = if t0 != 0 { light_prof_now_us().saturating_sub(t0) } else { 0 };
    if track_ema {
        if let Some(slot) = ema_slot {
            let waited = TLS_C_WAITED_US.with(|c| c.take());
            lpt_ema_update(slot, dt.saturating_sub(waited) as u32);
        }
    }

    if is_lighting {
        // Deadlock-proof safety net: if Part A/A2 or Part B exits by any path, always unblock waiters.
        if (light_kind == 1 && !is_4way) || light_kind == 5 {
            light_signal_part_a_done();
        } else if light_kind == 2 {
            light_signal_part_b_done();
        }
        if light_kind == 1 && is_4way {
            // Only here: A1 is past its epilog by whatever path it left.
            light_signal_part_a1_done();
        }
        TLS_LIGHT_ROLE.with(|c| c.set(0));
        if parity_phase_id() == 1 {
            larp_core::phase::parity_set_role(0, 0);
        }

        if lighting_prof_enabled() && dt >= 1000 {
            if light_kind == 5 {
                LIGHT_PROF_A2_US.fetch_add(dt, Ordering::Relaxed);
            } else if light_kind == 2 {
                LIGHT_PROF_B_US.fetch_add(dt, Ordering::Relaxed);
            } else if light_kind == 3 {
                LIGHT_PROF_C_US.fetch_add(dt, Ordering::Relaxed);
            } else {
                LIGHT_PROF_A_US.fetch_add(dt, Ordering::Relaxed);
                let fr = LIGHT_PROF_FRAMES.fetch_add(1, Ordering::Relaxed) + 1;
                if fr % 120 == 0 {
                    let a_ms = LIGHT_PROF_A_US.swap(0, Ordering::Relaxed) as f64 / 120_000.0;
                    let a2_ms = LIGHT_PROF_A2_US.swap(0, Ordering::Relaxed) as f64 / 120_000.0;
                    let b_ms = LIGHT_PROF_B_US.swap(0, Ordering::Relaxed) as f64 / 120_000.0;
                    let c_ms = LIGHT_PROF_C_US.swap(0, Ordering::Relaxed) as f64 / 120_000.0;
                    let wb_ms = LIGHT_PROF_B_WAIT_US.swap(0, Ordering::Relaxed) as f64 / 120_000.0;
                    let wc_ms = LIGHT_PROF_C_WAIT_US.swap(0, Ordering::Relaxed) as f64 / 120_000.0;
                    tracing::info!(
                        "LIGHTING_SPLIT_PROF (120fr): partA1={a_ms:.2}ms partA2={a2_ms:.2}ms partB={b_ms:.2}ms(wait={wb_ms:.2}ms) partC={c_ms:.2}ms(wait4e={wc_ms:.2}ms)"
                    );
                }
            }
        }

        if let Some(old) = prev_prio {
            // SAFETY: restore original subrender worker priority.
            unsafe {
                SetThreadPriority(GetCurrentThread(), old);
            }
        }
        larp_hle::set_defer_heap_pass(false);
    } else if rt_boost {
        if let Some(old) = prev_prio {
            // SAFETY: restore original subrender worker priority.
            unsafe {
                SetThreadPriority(GetCurrentThread(), old);
            }
        }
        larp_hle::set_defer_heap_pass(false);
    } else if p11_kind != 0 {
        if p11_kind == 1 {
            p11_signal_ready();
        }
        TLS_P11_ROLE.with(|c| c.set(0));
        if parity_phase_id() == 11 {
            larp_core::phase::parity_set_role(0, 0);
        }
        if lighting_prof_enabled() && dt >= 500 {
            if p11_kind == 2 {
                P11_PROF_B_US.fetch_add(dt, Ordering::Relaxed);
            } else {
                P11_PROF_A_US.fetch_add(dt, Ordering::Relaxed);
                let fr = P11_PROF_FRAMES.fetch_add(1, Ordering::Relaxed) + 1;
                if fr % 120 == 0 {
                    let a_ms = P11_PROF_A_US.swap(0, Ordering::Relaxed) as f64 / 120_000.0;
                    let b_ms = P11_PROF_B_US.swap(0, Ordering::Relaxed) as f64 / 120_000.0;
                    tracing::info!("P11_SPLIT_PROF (120fr): p11A={a_ms:.2}ms p11B={b_ms:.2}ms");
                }
            }
        }
    }
    if TLS_DYN_HOISTED.with(|c| c.replace(false)) {
        let _ = ACTIVE_DYN_HOISTED.fetch_update(Ordering::AcqRel, Ordering::Acquire, |v| {
            Some(v.saturating_sub(1))
        });
    }
    res
}

fn install_lpt_scheduler(s: &Subrender, base: usize) {
    if s.run_phases != 0x43C_38A0 {
        return;
    }
    larp_core::phase::parity_init();
    LPT_BASE.store(base, Ordering::Release);
    if let Some(tls_idx) = larp_loader::title_tls_index() {
        TITLE_TLS_INDEX.store(tls_idx as usize, Ordering::Release);
    }
    LIGHT_MARKER_TARGET.store(base + 0x0036_9A50, Ordering::Release);
    LIGHT_5120_TARGET.store(base + 0x050C_CB70, Ordering::Release);
    LIGHT_63B4_TARGET.store(base + 0x052D_22E0, Ordering::Release);

    const WAKE_OLD: [u8; 5] = [0xE8, 0xB1, 0x18, 0xC4, 0xFB];
    const LOCK_OLD: [u8; 5] = [0xE8, 0xFA, 0x7A, 0xAD, 0x00];
    const POP_LOCK_OLD: [u8; 5] = [0xE8, 0x8F, 0x73, 0xAD, 0x00];
    const EXEC_OLD: [u8; 5] = [0xE8, 0x5C, 0x00, 0x00, 0x00];
    // SAFETY: exact 5-byte `call rel32` sites verified in `run_phases` (`0x43c38a0`)
    // and worker loop (`0x43c4140`) before any title thread runs.
    unsafe {
        if let Err(e) = larp_loader::call_site(base + 0x43C_407A, &WAKE_OLD, lpt_defer_wake as *const () as usize) {
            tracing::warn!("subrender LPT: wake hook not placed: {e}");
            return;
        }
        if let Err(e) = larp_loader::call_site(base + 0x43C_3B41, &LOCK_OLD, lpt_lock_and_wake as *const () as usize) {
            tracing::warn!("subrender LPT: lock hook not placed: {e}");
            return;
        }
        if unlock_wake_enabled() {
            const UNLOCK_OLD: [u8; 5] = [0xE8, 0x95, 0x7A, 0xAD, 0x00];
            const UNLOCK_FULL_OLD: [u8; 5] = [0xE8, 0x23, 0x7A, 0xAD, 0x00];
            let unlock = larp_loader::call_site(base + 0x43C_3B96, &UNLOCK_OLD, lpt_unlock_and_wake as *const () as usize);
            let unlock_full = larp_loader::call_site(base + 0x43C_3C08, &UNLOCK_FULL_OLD, lpt_unlock_and_wake as *const () as usize);
            let ready = unlock.is_ok() && unlock_full.is_ok();
            UNLOCK_WAKE_READY.store(ready, Ordering::Release);
            if ready {
                tracing::info!("subrender LPT: worker wakes fire after queue_mutex unlock (LARP_SUBRENDER_UNLOCK_WAKE=1)");
            } else {
                tracing::warn!("subrender LPT: unlock hooks not placed ({unlock:?}, {unlock_full:?}); wakes stay under queue_mutex");
            }
        } else {
            tracing::info!("subrender LPT: worker wakes fire under queue_mutex (LARP_SUBRENDER_UNLOCK_WAKE=0)");
        }
        if let Err(e) = larp_loader::call_site(base + 0x43C_42AC, &POP_LOCK_OLD, lpt_worker_lock_and_pick as *const () as usize) {
            tracing::warn!("subrender LPT: worker pop-lock hook not placed: {e}");
        }
        if let Err(e) = larp_loader::call_site(base + 0x43C_430F, &EXEC_OLD, lpt_exec_task as *const () as usize) {
            tracing::warn!("subrender LPT: exec hook not placed: {e}");
        }

        if larp_core::phase::parity_active() {
            if let Err(e) = larp_loader::detour_found(
                base + 0x0036_9A50,
                base + 0x0036_9A79,
                light_parity_marker as *const () as usize,
                &ORIG_MARKER_369A50,
            ) {
                tracing::warn!("lighting parity: marker hook not placed: {e}");
            } else {
                tracing::info!("lighting parity: marker hook installed (phase={})", parity_phase_id());
            }
        }

        let need_free_hook = (lighting_split_enabled() || p11_split_enabled()) && RUN_PHASES.load(Ordering::Acquire) != 0;
        let free_ok = if need_free_hook {
            larp_loader::detour_found(
                base + 0x04EA_5B20,
                base + 0x04EA_5B74,
                safe_free_phase as *const () as usize,
                &ORIG_FREE_PHASE,
            )
        } else {
            Ok(())
        };

        {
            // SAFETY: the title's image is mapped at `base`.
            let (a2, end_rt) = unsafe { (has_code(base, &A2_DIL_CODE), has_code(base, &END_RT_CODE)) };
            A2_DIL_KNOWN.store(a2, Ordering::Relaxed);
            END_RT_KNOWN.store(end_rt, Ordering::Relaxed);
            tracing::info!(a2, end_rt, "lighting split: Part A2's condition and P11's render target flag are the title's own");
        }
        if lighting_split_enabled() && RUN_PHASES.load(Ordering::Acquire) != 0 {
            const AT_3F_OLD: [u8; 5] = [0xE8, 0xDA, 0x4E, 0xDB, 0xFE];
            const AT_5120_OLD: [u8; 5] = [0xE8, 0x4B, 0x7A, 0xB1, 0x03];
            const AT_47_OLD: [u8; 5] = [0xE8, 0x9D, 0x41, 0xDB, 0xFE];
            const AT_48_OLD: [u8; 5] = [0xE8, 0x37, 0x3E, 0xDB, 0xFE];
            const AT_49_OLD: [u8; 5] = [0xE8, 0xE5, 0x3D, 0xDB, 0xFE];
            const AT_49B_OLD: [u8; 5] = [0xE8, 0x04, 0x23, 0xCE, 0x01];
            const AT_63B4_OLD: [u8; 5] = [0xE8, 0x27, 0xBF, 0xD1, 0x03];
            const AT_4E_OLD: [u8; 5] = [0xE8, 0x01, 0x36, 0xDB, 0xFE];

            const MIRROR_OLD: [u8; 5] = [0xE8, 0x2D, 0x4F, 0x85, 0x02];
            const MIRROR_FLAGS_OLD: [u8; 5] = [0xE8, 0x02, 0x50, 0x85, 0x02];

            // First: a split without them darkens the mirrors. Alone they change nothing.
            // SAFETY: the title's image is mapped at `base`.
            let mirror = if unsafe { has_code(base, &MIRROR_CODE) } {
                let hook = light_mirror_constants as *const () as usize;
                larp_loader::call_site(base + MIRROR_WEIGHTS_CALL, &MIRROR_OLD, hook)
                    .and_then(|()| larp_loader::call_site(base + MIRROR_FLAGS_CALL, &MIRROR_FLAGS_OLD, hook))
                    .map_err(|e| e.to_string())
            } else {
                Err("the code around the mirror's constants is not the title's".to_owned())
            };
            let free_ok = match (&free_ok, mirror) {
                (Ok(()), mirror) => mirror,
                (Err(e), _) => Err(e.to_string()),
            };
            let h1 = larp_loader::call_site(base + 0x015B_4B71, &AT_3F_OLD, larp_light_at_3f as *const () as usize);
            let h2 = larp_loader::call_site(base + 0x015B_58AE, &AT_47_OLD, light_at_47 as *const () as usize);
            let h3 = larp_loader::call_site(base + 0x015B_5C66, &AT_49_OLD, larp_light_at_49 as *const () as usize);
            let h4 = larp_loader::call_site(base + 0x015B_6207, &AT_49B_OLD, light_at_49b as *const () as usize);
            let h5 = larp_loader::call_site(base + 0x015B_644A, &AT_4E_OLD, light_at_4e as *const () as usize);
            match (&free_ok, h1, h2, h3, h4, h5) {
                (Ok(()), Ok(()), Ok(()), Ok(()), Ok(()), Ok(())) => {
                    SPLIT_INSTALLED.store(true, Ordering::Release);
                    let h6 = larp_loader::call_site(base + 0x015B_5C14, &AT_48_OLD, light_at_48 as *const () as usize);
                    let h7 = larp_loader::call_site(base + 0x015B_63B4, &AT_63B4_OLD, larp_light_at_63b4 as *const () as usize);
                    if h6.is_ok() && h7.is_ok() {
                        SPLIT_3WAY_INSTALLED.store(true, Ordering::Release);
                        let h8 = larp_loader::call_site(base + 0x015B_5120, &AT_5120_OLD, larp_light_at_5120 as *const () as usize);
                        if h8.is_ok() {
                            SPLIT_4WAY_INSTALLED.store(true, Ordering::Release);
                        }
                        tracing::info!(
                            "lighting split: installed (3-way={} 4-way={} sync={:?} a1_sync={}: A1=0x3e..0x15b511b, A2=0x15b5120..0x48, B=0x49..0x4b, C=0x15b63ab..0x53)",
                            lighting_split_3way_enabled(),
                            h8.is_ok() && lighting_split_4way_enabled(),
                            lighting_3way_sync(),
                            lighting_a1_sync_enabled()
                        );
                    } else {
                        tracing::warn!("lighting split: 3-way hooks failed ({h6:?}, {h7:?}); falling back to 2-way");
                    }
                }
                res => {
                    tracing::warn!("lighting split: hook failed, disabled: {res:?}");
                }
            }
        }

        if p11_split_enabled() && RUN_PHASES.load(Ordering::Acquire) != 0 {
            const P11_AT_58_OLD: [u8; 5] = [0xE8, 0xE9, 0x0E, 0x11, 0xFF];
            const P11_AT_6D_OLD: [u8; 5] = [0xE8, 0x91, 0x09, 0x11, 0xFF];
            let p1 = larp_loader::call_site(base + 0x0125_8B62, &P11_AT_58_OLD, larp_p11_at_58 as *const () as usize);
            let p2 = larp_loader::call_site(base + 0x0125_90BA, &P11_AT_6D_OLD, larp_p11_at_6d as *const () as usize);
            match (&free_ok, p1, p2) {
                (Ok(()), Ok(()), Ok(())) => {
                    P11_SPLIT_INSTALLED.store(true, Ordering::Release);
                    tracing::info!("phase=11 split: installed (Part A=0x58..0x6c, Part B=0x6d..0x6f)");
                }
                res => {
                    tracing::warn!("phase=11 split: hook failed, disabled: {res:?}");
                }
            }
        }
    }
    tracing::info!("subrender LPT: installed (mode={:?})", lpt_mode());
}

/// The function of `reset` as it was.
static RESET: AtomicUsize = AtomicUsize::new(0);

/// In place of the function that sets every element of an array to -1: the
/// function, then the same for the added threads' elements.
extern "system" fn reset(a: usize, b: usize, c: usize, d: usize) -> u64 {
    // SAFETY: the address the detour stored, of the function's moved start.
    let original: extern "system" fn(usize, usize, usize, usize) -> u64 = unsafe { std::mem::transmute(RESET.load(Ordering::Acquire)) };
    let result = original(a, b, c, d);
    if let Some(live) = LIVE.get() {
        let i = live.table.reset.1;
        let stride = live.table.tables[i].stride;
        // SAFETY: elements of an array of ours.
        live.added_elements(i, |element, _| unsafe { std::ptr::write_bytes(element as *mut u8, 0xFF, stride) });
    }
    result
}

/// After call `k` of `built`, whose rcx was `first`: the same for each
/// added thread's element, which lies as far behind the build's last as
/// its index says.
fn built(first: usize, k: usize) {
    let Some(live) = LIVE.get() else { return };
    let built = &live.table.built[k];
    let (count, _) = elements(built.by, 0);
    let rel = i32::from_le_bytes([built.call.bytes[1], built.call.bytes[2], built.call.bytes[3], built.call.bytes[4]]);
    let callee = (live.base + built.call.rva + 5).wrapping_add_signed(rel as isize);
    for &row in built.rows {
        let last = first.wrapping_add_signed(row);
        for (k, &index) in live.added.iter().enumerate() {
            let added = match built.into {
                Some(table) => live.homes[table] + element(built.by, k, index) * built.stride,
                None => last + (element(built.by, k, index) - (count - 1)) * built.stride,
            };
            // SAFETY: an element of an array of ours, or of an object the
            // title allocated as long as `grown` says; the function is the
            // one the title's call names, which takes the element only.
            unsafe {
                match built.act {
                    Act::Call => {
                        let call: extern "system" fn(usize) -> usize = std::mem::transmute(callee);
                        call(added);
                    }
                    Act::Copy => std::ptr::copy_nonoverlapping(last as *const u8, added as *mut u8, built.stride),
                }
            }
        }
    }
}

/// The functions that make and that refresh the slots' viewports, as they
/// were.
static VIEWPORTS_CREATE: AtomicUsize = AtomicUsize::new(0);
static VIEWPORTS_REFRESH: AtomicUsize = AtomicUsize::new(0);

/// The added threads' viewports of the table of seven: allocated if the
/// build's last is and they are not, and its bytes.
fn slot_viewports() {
    let Some(live) = LIVE.get() else { return };
    let v = &live.table.slot_viewports;
    let table = live.homes[v.table] as *mut usize;
    // SAFETY: the table of ours, as long as the highest index needs; the
    // title's allocator, on a thread of the title's.
    unsafe {
        let last = table.add(BUILT + 1).read();
        if last == 0 {
            return;
        }
        let allocate: extern "system" fn(usize) -> usize = std::mem::transmute(live.base + v.allocate);
        for &index in live.added {
            // A thread's slot, and the one after it.
            for entry in [index as usize + 1, index as usize + 2] {
                let mut viewport = table.add(entry).read();
                if viewport == 0 {
                    viewport = allocate(v.size);
                    if viewport == 0 {
                        continue;
                    }
                }
                std::ptr::copy_nonoverlapping(last as *const u8, viewport as *mut u8, v.size);
                table.add(entry).write(viewport);
            }
        }
    }
}

extern "system" fn viewports_create(a: usize, b: usize, c: usize, d: usize) -> u64 {
    // SAFETY: the address the detour stored, of the function's moved start.
    let original: extern "system" fn(usize, usize, usize, usize) -> u64 = unsafe { std::mem::transmute(VIEWPORTS_CREATE.load(Ordering::Acquire)) };
    let result = original(a, b, c, d);
    slot_viewports();
    result
}

extern "system" fn viewports_refresh(a: usize, b: usize, c: usize, d: usize) -> u64 {
    // SAFETY: the address the detour stored, of the function's moved start.
    let original: extern "system" fn(usize, usize, usize, usize) -> u64 = unsafe { std::mem::transmute(VIEWPORTS_REFRESH.load(Ordering::Acquire)) };
    let result = original(a, b, c, d);
    slot_viewports();
    result
}

/// The particle manager's three arrays at its end: (offset, bytes, fill).
fn particle_arrays(s: &Subrender) -> ([(usize, usize, u8); 3], usize) {
    let all = *s.added.iter().max().unwrap_or(&0) as usize + 1;
    let mut at = s.particles.size;
    let arrays = s.particles.arrays.map(|(_, stride, fill)| {
        let array = (at, all * stride, fill);
        at += (all * stride).next_multiple_of(8);
        array
    });
    (arrays, at.next_multiple_of(16))
}

/// The particle manager's constructor as it was.
static PARTICLES: AtomicUsize = AtomicUsize::new(0);

/// In place of the particle manager's constructor: the constructor, then
/// the arrays at the object's end filled as it fills the build's.
extern "system" fn particles(this: usize, b: usize, c: usize, d: usize) -> usize {
    // SAFETY: the address the detour stored, of the function's moved start.
    let original: extern "system" fn(usize, usize, usize, usize) -> usize = unsafe { std::mem::transmute(PARTICLES.load(Ordering::Acquire)) };
    let result = original(this, b, c, d);
    if let Some(live) = LIVE.get() {
        for (at, bytes, fill) in particle_arrays(live.table).0 {
            // SAFETY: the object is allocated as long as these arrays need.
            unsafe { std::ptr::write_bytes((this + at) as *mut u8, fill, bytes) };
        }
    }
    result
}

/// The async queue's length with an event for every slot.
fn async_queue_size(s: &Subrender) -> usize {
    (s.async_queue.events_at + (*s.added.iter().max().unwrap_or(&0) as usize + 2) * 8).next_multiple_of(16)
}

/// In place of the call of the async queue's constructor: the call, then
/// an event for every slot behind the build's six.
extern "system" fn async_queue(this: usize, b: usize, c: usize, d: usize) -> usize {
    let Some(live) = LIVE.get() else { return 0 };
    let q = &live.table.async_queue;
    let rel = i32::from_le_bytes([q.construct.bytes[1], q.construct.bytes[2], q.construct.bytes[3], q.construct.bytes[4]]);
    let target = (live.base + q.construct.rva + 5).wrapping_add_signed(rel as isize);
    // SAFETY: the constructor the title's call names, and its own maker of
    // these events; the object is allocated as long as the events need.
    unsafe {
        let constructor: extern "system" fn(usize, usize, usize, usize) -> usize = std::mem::transmute(target);
        let result = constructor(this, b, c, d);
        let create: extern "system" fn() -> usize = std::mem::transmute(live.base + q.event_create);
        for slot in BUILT + 1..(async_queue_size(live.table) - q.events_at) / 8 {
            ((this + q.events_at + slot * 8) as *mut usize).write(create());
        }
        result
    }
}

/// `mov byte [rax + flag], 1` as the title has it, then the index byte:
/// the thread's number (sil) for the build's five, an added one's from
/// `added`, which are consecutive.
fn index_store_stub(s: &Subrender) -> Vec<u8> {
    let mut stub = s.index_store.old.to_vec();
    stub.extend([0x40, 0x80, 0xFE, BUILT as u8, 0x72, 0x04]); // cmp sil, 5; jb +4
    stub.extend([0x40, 0x80, 0xC6, s.added[0] - BUILT as u8]); // add sil, first - 5
    stub.extend([0x40, 0x88, 0xB0]); // mov [rax + index], sil
    stub.extend((s.index_at as u32).to_le_bytes());
    stub.push(0xC3);
    stub
}

/// `movzx r10d, byte [rax + index]` as the title has it, then the
/// thread's number from an added thread's index byte.
fn tag_stub(s: &Subrender) -> Vec<u8> {
    let mut stub = s.tag_index.old.to_vec();
    stub.extend([0x41, 0x80, 0xFA, s.added[0], 0x72, 0x04]); // cmp r10b, first; jb +4
    stub.extend([0x41, 0x83, 0xEA, s.added[0] - BUILT as u8]); // sub r10d, first - 5
    stub.push(0xC3);
    stub
}

/// The recording threads to run, if more than the build's: what
/// `LARP_SUBRENDER_WORKERS` asks for, else `most`.
fn asked(most: usize) -> Option<usize> {
    let Ok(text) = std::env::var("LARP_SUBRENDER_WORKERS") else {
        return (most > BUILT).then_some(most);
    };
    match text.trim().parse::<usize>() {
        Ok(n) if n == BUILT => None,
        Ok(n) if (BUILT + 1..=most).contains(&n) => Some(n),
        _ => {
            tracing::warn!("recording threads: LARP_SUBRENDER_WORKERS={text} is not {BUILT} to {most}; the title keeps its {BUILT}");
            None
        }
    }
}

/// Gives the title in the image at `base` the recording threads
/// [`asked`] says, if it is a build we have the table
/// for. Call before any other hook is placed (a detour's moved
/// instructions would keep an address this aims elsewhere) and before the
/// title runs.
pub fn recording_threads(blake3_hex: &str, base: usize) {
    let Some(s) = larp_game::hooks::hooks(blake3_hex).and_then(|h| h.subrender) else {
        tracing::warn!("hook: none for this build (recording threads); the title keeps its {BUILT}");
        return;
    };
    // Eight at most: a recording thread's context takes a bit of a byte.
    let Some(threads) = asked((BUILT + s.added.len().min(larp_loader::MAX_ADDED)).min(8)) else {
        install_lpt_scheduler(s, base);
        return;
    };
    let added = &s.added[..threads - BUILT];
    let Some(tls) = larp_loader::title_tls_index() else {
        tracing::warn!("recording threads: the title's TLS index is not known; the title keeps its {BUILT}");
        return;
    };
    let highest = *s.added.iter().max().unwrap_or(&0);

    // 1. The arrays.
    let moved: Vec<larp_loader::Moved> = s
        .tables
        .iter()
        .map(|t| larp_loader::Moved { rva: t.rva as u32, len: t.len as u32, room: room(t, highest) as u32, sites: t.sites, extra: t.extra, fields: t.fields })
        .collect();
    // SAFETY: the table is for this exact image (its hash), mapped at
    // `base`; no title code has run and no hook is placed.
    let homes = match unsafe { larp_loader::move_data(base, &moved) } {
        Ok(homes) => homes,
        Err(e) => {
            tracing::warn!("recording threads: the title's arrays not moved: {e}; the title keeps its {BUILT}");
            return;
        }
    };
    let sites: u32 = s.tables.iter().map(|t| t.sites).sum();
    tracing::debug!("hook: recording threads: {} arrays moved, {sites} instructions aimed at them", s.tables.len());
    let live = LIVE.get_or_init(|| Live { table: s, base, homes, added });
    for (i, t) in s.tables.iter().enumerate() {
        if t.fill == Fill::Ones {
            // SAFETY: elements of an array of ours.
            live.added_elements(i, |element, _| unsafe { std::ptr::write_bytes(element as *mut u8, 0xFF, t.stride) });
        }
    }

    match place(s, base, tls, threads) {
        Ok(replayed) => {
            RECORDERS.store(threads as u32, Ordering::Release);
            install_lpt_scheduler(s, base);
            tracing::info!(
                "recording threads: {threads} (index bytes {added:?} for the added ones), {replayed} setters reach each; async compute off"
            );
        }
        Err(e) => tracing::warn!("recording threads: {e}; the title keeps its {BUILT}"),
    }
}

/// Steps 3 to 5, the count last: with any of them missing the title keeps
/// its five threads.
fn place(s: &'static Subrender, base: usize, tls: u32, threads: usize) -> Result<usize, String> {
    // SAFETY (every call below): the table is for this exact image (its
    // hash), mapped at `base`; each patch compares the bytes it replaces,
    // each detour decodes the function it is placed in, and no title code
    // runs yet.
    let patch = |what: &str, rva: usize, old: &[u8], new: &[u8]| unsafe {
        larp_loader::patch(base + rva, old, new).map_err(|e| format!("{what} at title+{rva:#x} not patched: {e}"))
    };
    let ends = |starts: &[usize]| -> Result<Vec<(usize, usize)>, String> {
        let rvas: Vec<u32> = starts.iter().map(|&f| f as u32).collect();
        unsafe { larp_loader::function_ends(base, &rvas) }
            .iter()
            .zip(starts)
            .map(|(end, &start)| end.map(|end| (base + start, base + end as usize)).ok_or(format!("title+{start:#x} is no function of the image")))
            .collect()
    };
    let detour = |what: &str, rva: usize, hook: usize, original: &AtomicUsize| -> Result<(), String> {
        let (start, end) = ends(&[rva])?[0];
        unsafe { larp_loader::detour_found(start, end, hook, original) }.map_err(|e| format!("{what} at title+{rva:#x} not placed: {e}"))
    };
    let with_last = |site: &larp_game::subrender::Site, last: &[u8]| -> Vec<u8> {
        let mut new = site.old.to_vec();
        let at = new.len() - last.len();
        new[at..].copy_from_slice(last);
        new
    };

    // 3. The setters.
    larp_loader::replay_bytes(tls, s.flag_at, s.index_at);
    let dirty = LIVE.get().map_or(0, |live| live.homes[s.dirty_words]);
    larp_loader::replay_dirty(std::array::from_fn(|row| dirty + s.tables[s.dirty_words].rows[row]));
    let starts: Vec<usize> = s.replay.iter().map(|&(start, _)| start).collect();
    let functions: Vec<(usize, usize, u32)> = ends(&starts)?.iter().zip(s.replay).map(|(&(start, end), &(_, dirty))| (start, end, dirty)).collect();
    let failed = unsafe { larp_loader::replay_install(&functions) };
    if let Some((at, e)) = failed.first() {
        return Err(format!("{} of {} setters not detoured, the first at {at:#x}: {e}", failed.len(), s.replay.len()));
    }

    // 5. Arrays inside objects, and elements the title constructs.
    let p = &s.particles;
    let (arrays, size) = particle_arrays(s);
    patch("the particle manager's size", p.alloc.rva, p.alloc.old, &with_last(&p.alloc, &(size as u32).to_le_bytes()))?;
    patch("the particle manager's size", p.free.rva, p.free.old, &with_last(&p.free, &(size as u32).to_le_bytes()))?;
    detour("the particle manager's constructor", p.constructor, particles as *const () as usize, &PARTICLES)?;
    for &(rva, array) in p.uses {
        patch("a particle array's offset", rva, &(p.arrays[array].0 as u32).to_le_bytes(), &(arrays[array].0 as u32).to_le_bytes())?;
    }
    let q = &s.async_queue;
    let size = (async_queue_size(s) as u32).to_le_bytes();
    patch("the async queue's size", q.alloc.rva, q.alloc.old, &with_last(&q.alloc, &size))?;
    patch("the async queue's size", q.free.rva, q.free.old, &with_last(&q.free, &size))?;
    unsafe { larp_loader::call_site(base + q.construct.rva, &q.construct.bytes, async_queue as *const () as usize) }
        .map_err(|e| format!("the async queue's constructor call not replaced: {e}"))?;
    for (k, b) in s.built.iter().enumerate() {
        unsafe { larp_loader::call_after(base + b.call.rva, &b.call.bytes, built, k) }
            .map_err(|e| format!("the call at title+{:#x} not replaced: {e}", b.call.rva))?;
    }
    for (site, size) in s.grown {
        patch("an object's size", site.rva, site.old, &with_last(site, &size.to_le_bytes()))?;
    }
    detour("the slot viewports' maker", s.slot_viewports.create, viewports_create as *const () as usize, &VIEWPORTS_CREATE)?;
    detour("the slot viewports' refresh", s.slot_viewports.refresh, viewports_refresh as *const () as usize, &VIEWPORTS_REFRESH)?;
    detour("the reset of an array", s.reset.0, reset as *const () as usize, &RESET)?;

    // 4. Counted or encoded by thread.
    unsafe { larp_loader::call_stub(base + s.tag_index.rva, s.tag_index.old, &tag_stub(s)) }
        .map_err(|e| format!("the waiter's tag at title+{:#x} not patched: {e}", s.tag_index.rva))?;
    unsafe { larp_loader::call_stub(base + s.index_store.rva, s.index_store.old, &index_store_stub(s)) }
        .map_err(|e| format!("the index byte's store at title+{:#x} not patched: {e}", s.index_store.rva))?;
    // Every rank the table of ours has an entry for; the title fills as
    // many as it has threads and the rest stay 0, which is what a rank
    // without an entry gets.
    for bound in &s.rank_bounds {
        patch("a rank bound", bound.rva, bound.old, &with_last(bound, &[(BUILT + s.added.len() - 1) as u8]))?;
    }
    let routines: [unsafe extern "C" fn(); 6] = [
        larp_track_load_first,
        larp_track_store_first,
        larp_track_clear_second,
        larp_track_load_second,
        larp_track_store_second,
        larp_track_clear_first,
    ];
    for (site, routine) in s.track_slots.iter().zip(routines) {
        // `jmp [rip]` and the routine's address: the title's call of the
        // stub goes on into the routine, which returns to the title.
        let mut stub = vec![0xFF, 0x25, 0, 0, 0, 0];
        stub.extend((routine as usize as u64).to_le_bytes());
        unsafe { larp_loader::call_stub(base + site.rva, site.old, &stub) }
            .map_err(|e| format!("a state record's slot at title+{:#x} not patched: {e}", site.rva))?;
    }
    let views: [unsafe extern "C" fn(); 2] = [larp_shadow_view_r12, larp_shadow_view_r15];
    for (site, routine) in s.shadow_views.iter().zip(views) {
        let mut stub = vec![0xFF, 0x25, 0, 0, 0, 0];
        stub.extend((routine as usize as u64).to_le_bytes());
        unsafe { larp_loader::call_stub(base + site.rva, site.old, &stub) }
            .map_err(|e| format!("a shadow map's view at title+{:#x} not patched: {e}", site.rva))?;
    }
    unsafe { larp_loader::call_after(base + s.track_made.rva, &s.track_made.bytes, track_made, 0) }
        .map_err(|e| format!("the state record's clearing at title+{:#x} not replaced: {e}", s.track_made.rva))?;
    patch("the contexts' slot mask", s.context_slots.rva, s.context_slots.old, &with_last(&s.context_slots, &[((1u32 << threads) - 1) as u8]))?;
    detour("frame_run_render_phases", s.run_phases, run_phases as *const () as usize, &RUN_PHASES)?;
    patch("async compute's switch", s.async_compute.rva, s.async_compute.old, &with_last(&s.async_compute, &[0]))?;
    patch("the count", s.count.rva, s.count.old, &with_last(&s.count, &(threads as u32).to_le_bytes()))?;
    Ok(s.replay.len())
}

#[cfg(test)]
mod unlock_wake_tests {
    use super::*;
    use std::sync::{Arc, Condvar, Mutex};
    use std::time::{Duration, Instant};

    const WORKERS: usize = 8;
    const ROUNDS: usize = 150;
    const HOLD: Duration = Duration::from_micros(40);
    const STRANDED: Duration = Duration::from_secs(5);

    struct Event {
        set: Mutex<bool>,
        cv: Condvar,
    }

    impl Event {
        fn signal(&self) {
            *self.set.lock().unwrap() = true;
            self.cv.notify_one();
        }

        fn wait(&self) -> bool {
            let guard = self.set.lock().unwrap();
            let (mut guard, timeout) = self.cv.wait_timeout_while(guard, STRANDED, |set| !*set).unwrap();
            *guard = false;
            !timeout.timed_out()
        }
    }

    struct Shared {
        queue: Mutex<Vec<usize>>,
        producer_holds: AtomicBool,
        events: Vec<Event>,
        popped: AtomicUsize,
        convoys: AtomicUsize,
        stranded: AtomicUsize,
    }

    struct Outcome {
        convoys: usize,
        stranded: usize,
        elapsed: Duration,
    }

    fn spin_for(d: Duration) {
        let end = Instant::now() + d;
        while Instant::now() < end {
            std::hint::spin_loop();
        }
    }

    fn run(placement: WakeAfterUnlock, count: usize) -> Outcome {
        let shared = Arc::new(Shared {
            queue: Mutex::new(Vec::new()),
            producer_holds: AtomicBool::new(false),
            events: (0..count).map(|_| Event { set: Mutex::new(false), cv: Condvar::new() }).collect(),
            popped: AtomicUsize::new(0),
            convoys: AtomicUsize::new(0),
            stranded: AtomicUsize::new(0),
        });
        let workers: Vec<_> = (0..count)
            .map(|i| {
                let shared = Arc::clone(&shared);
                std::thread::spawn(move || {
                    for _ in 0..ROUNDS {
                        if !shared.events[i].wait() {
                            shared.stranded.fetch_add(1, Ordering::SeqCst);
                            return;
                        }
                        let mut queue = match shared.queue.try_lock() {
                            Ok(queue) => queue,
                            Err(_) => {
                                if shared.producer_holds.load(Ordering::SeqCst) {
                                    shared.convoys.fetch_add(1, Ordering::SeqCst);
                                }
                                shared.queue.lock().unwrap()
                            }
                        };
                        queue.pop();
                        drop(queue);
                        shared.popped.fetch_add(1, Ordering::SeqCst);
                    }
                })
            })
            .collect();

        let start = Instant::now();
        let pending = Mutex::new(Vec::<usize>::new());
        let flush = || {
            for i in pending.lock().unwrap().drain(..) {
                shared.events[i].signal();
            }
        };
        for round in 0..ROUNDS {
            pending.lock().unwrap().extend(0..count);
            let mut queue = shared.queue.lock().unwrap();
            shared.producer_holds.store(true, Ordering::SeqCst);
            queue.extend(0..count);
            placement.at_lock(flush);
            spin_for(HOLD);
            release_then_flush(
                || {
                    shared.producer_holds.store(false, Ordering::SeqCst);
                    drop(queue);
                },
                flush,
            );
            let deadline = Instant::now() + STRANDED;
            while shared.popped.load(Ordering::SeqCst) < (round + 1) * count {
                if Instant::now() > deadline || shared.stranded.load(Ordering::SeqCst) != 0 {
                    break;
                }
                std::thread::yield_now();
            }
            if shared.popped.load(Ordering::SeqCst) < (round + 1) * count {
                break;
            }
        }
        let elapsed = start.elapsed();
        for event in &shared.events {
            event.signal();
        }
        for worker in workers {
            worker.join().unwrap();
        }
        Outcome {
            convoys: shared.convoys.load(Ordering::SeqCst),
            stranded: shared.stranded.load(Ordering::SeqCst) + ROUNDS * count - shared.popped.load(Ordering::SeqCst).min(ROUNDS * count),
            elapsed,
        }
    }

    #[test]
    fn wakes_after_unlock_never_strand_a_worker_or_convoy_on_the_held_queue_lock() {
        let under = run(WakeAfterUnlock(false), WORKERS);
        let after = run(WakeAfterUnlock(true), WORKERS);
        println!(
            "queue-lock convoys under producer hold: under_lock={} after_unlock={} ({} wakes each); elapsed under_lock={:?} after_unlock={:?}",
            under.convoys,
            after.convoys,
            ROUNDS * WORKERS,
            under.elapsed,
            after.elapsed,
        );
        assert_eq!(under.stranded, 0, "legacy placement stranded a wake");
        assert_eq!(after.stranded, 0, "after-unlock placement stranded a wake");
        assert_eq!(after.convoys, 0, "a woken worker found the producer still holding the queue lock");
    }

    #[test]
    fn a_single_recorder_drains_repeated_queue_waves() {
        for unlock_first in [false, true] {
            let outcome = run(WakeAfterUnlock(unlock_first), 1);
            assert_eq!(outcome.stranded, 0);
        }
    }

    #[test]
    fn exactly_one_placement_flushes_each_pending_wake() {
        for ready in [false, true] {
            let flushes = std::cell::Cell::new(0);
            let released = std::cell::Cell::new(false);
            let flushed_after_release = std::cell::Cell::new(false);
            let flush = || {
                flushes.set(flushes.get() + 1);
                flushed_after_release.set(released.get());
            };
            WakeAfterUnlock(ready).at_lock(flush);
            if !ready {
                assert_eq!(flushes.get(), 1);
                assert!(!flushed_after_release.get());
            }
            flushes.set(0);
            release_then_flush(|| released.set(true), flush);
            assert_eq!(flushes.get(), 1, "unlock hook must always drain");
            assert!(flushed_after_release.get(), "unlock hook drained before release");
        }
    }
}

#[cfg(test)]
#[test]
fn boost_cap_defaults_to_highest_with_zero_restoring_time_critical() {
    for raw in [None, Some(""), Some("1"), Some("on")] {
        assert!(boost_capped(raw), "{raw:?}");
    }
    for raw in ["0", " off ", "false", "no"] {
        assert!(!boost_capped(Some(raw)), "{raw}");
    }
}

#[cfg(test)]
mod lighting_order_tests {
    use super::*;

    #[test]
    fn part_c_waits_by_default_and_the_switch_still_says_otherwise() {
        for v in [None, Some(""), Some("unknown"), Some("past46"), Some("46")] {
            assert_eq!(parse_three_way_sync(v), ThreeWaySync::Past46);
        }
        assert_eq!(parse_three_way_sync(Some("47")), ThreeWaySync::Past47);
        assert_eq!(parse_three_way_sync(Some("all")), ThreeWaySync::Full);
        assert_eq!(parse_three_way_sync(Some("0")), ThreeWaySync::None);
    }

    #[test]
    fn the_phase_part_c_waits_for_is_taken_before_it() {
        let a2 = (&raw const PART_A2_PHASE) as usize;
        let c = (&raw const PART_C_PHASE) as usize;
        assert_eq!(producer_of(true, true, 12, ThreeWaySync::Past46), Some(a2));
        assert_eq!(producer_of(true, false, 12, ThreeWaySync::Past46), Some(12));
        assert_eq!(producer_of(true, true, 12, ThreeWaySync::None), None);
        assert_eq!(producer_of(false, false, 12, ThreeWaySync::Past46), None);

        let mut wave = [33, 11, 22];
        order_producer(&mut wave, 22, 33);
        assert_eq!(wave, [22, 11, 33]);
        order_producer(&mut wave, 22, 33);
        assert_eq!(wave, [22, 11, 33]);

        assert_eq!(pick_producer_first(Some(c), 0, 0, a2, Some(2)), 2, "C at the head");
        assert_eq!(pick_producer_first(Some(99), c, 1, a2, Some(2)), 2, "C the heaviest");
        assert_eq!(pick_producer_first(Some(a2), c, 1, a2, None), 0, "the producer at the head");
        assert_eq!(pick_producer_first(Some(99), c, 1, a2, None), 1, "the producer runs already");
        assert_eq!(pick_producer_first(Some(99), 5, 3, a2, Some(2)), 3, "not about C");
        assert_eq!(pick_producer_first(None, 0, 0, a2, Some(2)), 0, "a head not ready, nothing ready behind it");
    }

    /// The sync state is one for the process: its tests take turns.
    static SYNC_TESTS: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn a1_is_taken_before_part_c() {
        let c = (&raw const PART_C_PHASE) as usize;
        assert_eq!(pick_a1_first(Some(99), Some(c), 1, 12, Some(3)), 3, "C the heaviest");
        assert_eq!(pick_a1_first(Some(c), Some(c), 0, 12, Some(3)), 3, "C at the head");
        assert_eq!(pick_a1_first(Some(12), Some(c), 2, 12, None), 0, "A1 at the head");
        assert_eq!(pick_a1_first(Some(99), Some(c), 2, 12, None), 2, "A1 runs already");
        assert_eq!(pick_a1_first(Some(99), Some(77), 1, 12, Some(3)), 1, "not about C");
    }

    #[test]
    fn part_c_is_held_until_a1_and_the_sync_point_in_either_order() {
        let _turn = SYNC_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        let pause = std::time::Duration::from_millis(20);
        let orders: [[fn(); 2]; 2] = [
            [light_signal_part_a1_done, light_signal_past_46],
            [light_signal_past_46, light_signal_part_a1_done],
        ];
        for [first, second] in orders {
            let epoch = light_sync_reset(true);
            let c = std::thread::spawn(move || {
                TLS_LIGHT_EPOCH.with(|c| c.set(epoch));
                light_wait_part_c_for(ThreeWaySync::Past46, std::time::Duration::from_secs(60))
            });
            std::thread::sleep(pause);
            assert!(!c.is_finished());
            first();
            std::thread::sleep(pause);
            assert!(!c.is_finished(), "one signal alone released Part C");
            second();
            assert!(c.join().unwrap());
        }
    }

    #[test]
    fn a_set_without_a1_does_not_wait_and_a_lost_a1_ends_at_the_cap() {
        let _turn = SYNC_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        let epoch = light_sync_reset(false);
        TLS_LIGHT_EPOCH.with(|c| c.set(epoch));
        light_signal_past_46();
        assert!(light_wait_part_c_for(ThreeWaySync::Past46, std::time::Duration::ZERO));

        let epoch = light_sync_reset(true);
        TLS_LIGHT_EPOCH.with(|c| c.set(epoch));
        light_signal_past_46();
        assert!(!light_wait_part_c_for(ThreeWaySync::Past46, std::time::Duration::from_millis(20)));
        light_signal_part_a1_done();
        assert!(light_wait_part_c_for(ThreeWaySync::Past46, std::time::Duration::ZERO));
        light_sync_reset(false);
    }

    #[test]
    fn a_mirrors_constants_go_once_to_part_b_of_their_own_set() {
        for (role, len) in [(1, 48), (4, 48), (1, 16), (4, 16)] {
            let mut src: Vec<u8> = (1..=len as u8).collect();
            let original = src.clone();
            let mut pending = [None, MirrorConstants::capture(role, 23, 9, &src)];
            src.fill(0);
            let [none, taken] = MirrorConstants::take_for(&mut pending, 23);
            let taken = taken.unwrap();
            assert!(none.is_none());
            assert_eq!((taken.id, taken.len, &taken.bytes[..len]), (9, len, &original[..]));
            assert!(MirrorConstants::take_for(&mut pending, 23).iter().all(Option::is_none), "taken once");
            let mut skipped = [Some(taken); 2];
            assert!(MirrorConstants::take_for(&mut skipped, 24).iter().all(Option::is_none), "of another set");
            assert!(skipped.iter().all(Option::is_none));
        }
        let data = [0; MIRROR_WEIGHTS_BYTES];
        for role in [0, 2, 3] {
            assert!(MirrorConstants::capture(role, 23, 9, &data).is_none());
        }
        assert!(MirrorConstants::capture(1, 23, 0, &data).is_none());
        assert!(MirrorConstants::capture(1, 23, u32::MAX, &data).is_none());
        for len in [0, 15, 17, 47] {
            assert!(MirrorConstants::capture(1, 23, 9, &data[..len]).is_none(), "{len}");
        }
    }

    #[test]
    fn part_b_takes_the_constants_part_a2_uploaded_before_its_signal() {
        let _turn = SYNC_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        let epoch = light_sync_reset(false);
        let b = std::thread::spawn(move || {
            TLS_LIGHT_EPOCH.with(|c| c.set(epoch));
            light_wait_past_46();
            let taken = take_mirror_constants().map(|c| c.map(|c| (c.id, c.bytes[..c.len].to_vec())));
            (taken, take_mirror_constants().iter().all(Option::is_none))
        });
        TLS_LIGHT_EPOCH.with(|c| c.set(epoch));
        record_mirror_constants(4, 8, &[1; MIRROR_FLAGS_BYTES]);
        record_mirror_constants(4, 9, &[7; MIRROR_WEIGHTS_BYTES]);
        record_mirror_constants(0, 10, &[0xFF; MIRROR_WEIGHTS_BYTES]);
        light_signal_past_46();
        assert_eq!(b.join().unwrap(), ([Some((8, vec![1; 16])), Some((9, vec![7; 48]))], true));
    }

    #[test]
    fn the_constants_are_uploaded_to_the_context_that_reads_them() {
        extern "system" fn upload(ctx: usize, id: u32, src: *const u8, size: usize) -> usize {
            // SAFETY: the test's context has room for the trace in its first 64 bytes.
            unsafe {
                (ctx as *mut u32).write(id);
                std::ptr::copy_nonoverlapping(src, (ctx + 16) as *mut u8, size);
            }
            ctx + 16
        }
        extern "system" fn notify(ctx: usize, id: u32, data: usize) {
            // SAFETY: as in `upload`.
            unsafe {
                ((ctx + 4) as *mut u32).write(id);
                ((ctx + 8) as *mut usize).write(data);
            }
        }
        let mut context = vec![u64::MAX; 0x7100 / 8];
        let ctx = context.as_mut_ptr() as usize;
        let weights = MirrorConstants::capture(4, 23, 9, &[0xAB; MIRROR_WEIGHTS_BYTES]).unwrap();
        // SAFETY: the context covers the slots' flags.
        unsafe { weights.bind(ctx, upload, notify) };
        assert_eq!(context[0], 9 | (9 << 32));
        assert_eq!(context[1], (ctx + 16) as u64);
        assert_eq!(&context[2..8], &[0xABAB_ABAB_ABAB_ABAB; 6]);
        assert_eq!(context[0x70C0 / 8], 0xFFFF_0000_FFFF_FFFF, "slot 2's flag alone");
    }

    #[test]
    fn part_a2s_condition_needs_both_fields() {
        let null = 0usize;
        let mut s = vec![0u64; 0x50];
        let cell = s.as_mut_ptr() as usize;
        // SAFETY: the structure's 0x280 bytes are there.
        unsafe {
            assert_eq!(part_a2_dil(&null), 0);
            assert_eq!(part_a2_dil(&cell), 0);
            ((cell + 0x248) as *mut u64).write(1 << 40);
            assert_eq!(part_a2_dil(&cell), 0);
            ((cell + 0x8) as *mut u32).write(1);
            assert_eq!(part_a2_dil(&cell), 1);
            ((cell + 0x248) as *mut u64).write(0);
            assert_eq!(part_a2_dil(&cell), 0);
        }
    }

    #[test]
    fn only_a_set_render_target_flag_is_cleared() {
        let mut gctx = vec![0u8; 0x12380];
        let at = gctx.as_mut_ptr() as usize;
        for (before, after) in [(0, 0), (1, 0), (2, 2)] {
            gctx[0x1237C] = before;
            // SAFETY: the flag's byte is there; null is passed over.
            unsafe {
                end_render_targets(0);
                end_render_targets(at);
            }
            assert_eq!(gctx[0x1237C], after);
        }
    }
}
