//! The card's memory as one budget for the whole layer: what the system
//! allows, what the layer aims to stay under, and what each pool may be
//! asked to give up for it.
//!
//! The system accounts a budget of the card's own memory to the process and
//! does not refuse what goes past it: it moves the excess to the PC's
//! memory, the card then reads it from there, and frames take seconds until
//! the device is removed (two release runs on a card with a budget of
//! 7.1 GB, as a Series S: 11.8 and 13.6 GB in use at the removal). Nothing
//! of the title's sizes itself by the host's card (its budgets are constants
//! by console), so the bound is the layer's to keep. `crate::hostmem` is
//! the account of what each pool holds; this module is what is done with it.
//!
//! **The figures.** The system's budget and use ([`figures`]) are asked once
//! a frame and held: every reader in a frame goes by the same figures, and
//! a copy made on a title thread costs no call into the system. The launch
//! may name a lower budget (`larp run --card-budget`, [`ask`]): for a
//! card other programs share, and for a run on a large card that is to
//! behave as a small one.
//!
//! **The target** is the budget less a margin ([`Figures::target`]): the
//! system's budget moves by hundreds of MB while a title runs, and what no
//! pool names (the runtime's and the driver's own) grows with it. The layer
//! aims to keep the use at or under the target.
//!
//! **The classes.** A pool is of one class ([`Class`]), which says what is
//! done with it when the use nears the target, in this order:
//! - a cache is dropped (the kept mip textures, `crate::mips` `Store::trim`;
//!   free space of the layer's heaps);
//! - what can be placed in the PC's memory instead is placed there
//!   ([`may_place`], asked when a copy is made);
//! - the title's own demand is left to the title, which bounds it by its
//!   stream budget: that budget stepped down while the world ran had the
//!   title retry refused loads tens of thousands of times a frame and shed
//!   slowly, so nothing here moves it; the player can ask for coarser
//!   streamed textures (the texture detail, [`ask_texture_drop`]), which the
//!   title then streams by its own level choice;
//! - the rest is required and is never refused.
//!
//! What was given up is counted in every build and said with the account's
//! line ([`line`]).

use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::{Duration, Instant};

use crate::hostmem::Pool;

/// What may be done with a pool's memory when the use nears the target
/// (module comment), in the order it is done.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(usize)]
pub(crate) enum Class {
    /// Held to save work, made again from what the title or the layer still
    /// has: dropped first.
    Cache = 0,
    /// On the card for speed, with a variant in the PC's memory.
    Placeable,
    /// What the title streams, bounded by its own stream budget.
    TitleDemand,
    /// What the title's frame cannot do without.
    Required,
}

/// Every class, in [`Class`]'s order, with its name in the line.
pub(crate) const CLASSES: [(Class, &str); 4] = [
    (Class::Cache, "cache"),
    (Class::Placeable, "placeable"),
    (Class::TitleDemand, "the title's streaming"),
    (Class::Required, "required"),
];

/// The class of `pool`'s memory on the card. The streamed textures are two
/// classes in one pool: the kept ones are a cache, counted apart by the
/// caller (`crate::mips::kept_bytes`).
pub(crate) fn class(pool: Pool) -> Class {
    match pool {
        Pool::Streamed | Pool::Geometry => Class::TitleDemand,
        Pool::Copies | Pool::Bind => Class::Placeable,
        Pool::Textures
        | Pool::FedHeap
        | Pool::RayTracing
        | Pool::FrameGen
        | Pool::RayReconstruction
        | Pool::Sharpen
        | Pool::Stabilise
        | Pool::Upload
        | Pool::ReadBack
        | Pool::Diagnostics
        | Pool::AliasPool => Class::Required,
    }
}

/// The budget the launch asked for, in bytes; 0: the system's.
static ASKED: AtomicU64 = AtomicU64::new(0);

/// The launch names a budget of the card's memory (`larp run
/// --card-budget`), in bytes: it takes the place of the system's where it
/// is lower. Call before the title runs.
pub fn ask(budget: Option<u64>) {
    ASKED.store(budget.unwrap_or(0), Relaxed);
    if let Some(b) = budget {
        tracing::info!("card memory: budget {} MB (--card-budget); the lower of it and the system's holds", b >> 20);
    }
}

/// The card's memory as the layer goes by it, in bytes.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Figures {
    /// The budget: the system's, or the launch's where that is lower.
    pub(crate) budget: u64,
    /// The system's own budget.
    pub(crate) system: u64,
    /// The card's own memory in use, by the system's count.
    pub(crate) used: u64,
}

impl Figures {
    /// What the layer aims to stay under: the budget less a sixteenth of
    /// it, at least [`MARGIN_LEAST`].
    pub(crate) fn target(&self) -> u64 {
        self.budget.saturating_sub((self.budget / 16).max(MARGIN_LEAST))
    }

    /// The free space the streamed textures' heaps are held at while the
    /// use is near the target (`crate::mips` `Store::trim`): what the
    /// textures of the next frames take with no heap made. A sixteenth of
    /// the budget, between [`RESERVE_LEAST`] and [`RESERVE_MOST`].
    pub(crate) fn reserve(&self) -> u64 {
        (self.budget / 16).clamp(RESERVE_LEAST, RESERVE_MOST)
    }
}

/// The least margin between the budget and the target.
const MARGIN_LEAST: u64 = 256 << 20;
/// The bounds of [`Figures::reserve`].
const RESERVE_LEAST: u64 = 256 << 20;
const RESERVE_MOST: u64 = 1 << 30;

/// How long figures are held when no frame begins (a load).
const HELD: Duration = Duration::from_millis(50);

/// The last look at the system: the frame and the time of it, what it
/// gave, and the bytes of the streamed textures' heaps then.
struct Look {
    frame: u64,
    at: Option<Instant>,
    figures: Option<Figures>,
    heaps: u64,
    placed: u64,
}

static LOOK: Mutex<Look> = Mutex::new(Look { frame: 0, at: None, figures: None, heaps: 0, placed: 0 });

/// The card's room under the target at the last look, with the count of
/// looks it is from, in one word ([`room`]): the count in the high 32 bits,
/// the room in the low 32 in [`ROOM_UNIT`]s, [`NO_FIGURES`] where the system
/// reports none.
static ROOM_LOOK: AtomicU64 = AtomicU64::new(NO_FIGURES as u64);
const ROOM_UNIT: u64 = 64 << 10;
const NO_FIGURES: u32 = u32::MAX;

fn publish_room(word: &AtomicU64, room: Option<u64>) {
    let units = room.map_or(NO_FIGURES, |r| (r / ROOM_UNIT).min(u64::from(NO_FIGURES - 1)) as u32);
    let _ = word.fetch_update(std::sync::atomic::Ordering::Release, Relaxed, |w| {
        Some(((w >> 32).wrapping_add(1) & 0xFFFF_FFFF) << 32 | u64::from(units))
    });
}

fn read_room(word: &AtomicU64) -> (u64, Option<u64>) {
    let w = word.load(std::sync::atomic::Ordering::Acquire);
    let units = w as u32;
    (w >> 32, (units != NO_FIGURES).then(|| u64::from(units) * ROOM_UNIT))
}

/// The card's room under the target as of the last look ([`ROOM_LOOK`]),
/// lock-free so `crate::pager`'s loan can read it under title locks.
pub(crate) fn room() -> (u64, Option<u64>) {
    read_room(&ROOM_LOOK)
}

#[cfg(test)]
pub(crate) fn set_room(room: Option<u64>) {
    publish_room(&ROOM_LOOK, room);
}

/// The figures of this frame and the streamed textures' heaps' bytes at the
/// look that gave them; the system is asked at the first call of a frame
/// (and after [`HELD`] where none begins). `None`: the system reports none.
fn look() -> (std::sync::MutexGuard<'static, Look>, Option<Option<Figures>>) {
    let frame = crate::frame::current();
    let mut l = LOOK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if l.at.is_some_and(|at| l.frame == frame && at.elapsed() < HELD) {
        return (l, None);
    }
    let asked = ASKED.load(Relaxed);
    l.figures = crate::host::host().and_then(|h| h.video_memory()).map(|[system, used, ..]| Figures {
        budget: if asked == 0 { system } else { system.min(asked) },
        system,
        used,
    });
    l.heaps = crate::texheap::bytes().map_or(0, |[heaps, _]| heaps);
    publish_room(&ROOM_LOOK, l.figures.map(|f| f.target().saturating_sub(f.used)));
    l.placed = 0;
    (l.frame, l.at) = (frame, Some(Instant::now()));
    add(LOOKS, 1);
    if l.figures.is_some_and(|f| f.used > f.target()) {
        add(LOOKS_OVER, 1);
    }
    let refreshed = l.figures;
    (l, Some(refreshed))
}

fn trim_empty_heaps(refreshed: Option<Option<Figures>>) {
    if let Some(figures) = refreshed {
        if let Some(host) = crate::host::host() {
            vram_reserve_look(host, figures);
        }
        let empty = crate::texheap::empty_bytes();
        let limit = spare_bytes(figures, empty);
        if adaptive_vram() {
            crate::texheap::trim_reserve(limit, empty, figures.map(|f| f.target().saturating_sub(f.used)));
        } else {
            crate::texheap::keep_empty(limit);
        }
    }
}

/// `LARP_ADAPTIVE_VRAM=1` on a card under 10 GB (after DelusionFix 2.0's
/// Adaptive VRAM): card buffers take the tightest hole of their heap
/// (`crate::heaps`), idle empty texture heaps go back one a second after
/// five quiet seconds (`crate::texheap::trim_reserve`), and compaction
/// places the largest textures first and counts only holes in occupied
/// heaps (`crate::mips`). Texture detail is left as asked.
pub(crate) fn adaptive_vram() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if let Some(&on) = ON.get() {
        return on;
    }
    if !std::env::var("LARP_ADAPTIVE_VRAM").is_ok_and(|v| v.trim() == "1") {
        return *ON.get_or_init(|| false);
    }
    crate::texheap::card_vram().is_some_and(|vram| {
        *ON.get_or_init(|| {
            let on = crate::texheap::compacting_card(vram);
            tracing::info!(on, vram_mb = vram >> 20, "adaptive VRAM (LARP_ADAPTIVE_VRAM): tight holes, idle heaps back, largest textures placed first");
            on
        })
    })
}

/// The most bytes of empty heaps the streamed textures' pools keep
/// together, however much room the card has.
pub(crate) const SPARE_MOST: u64 = 1 << 30;
/// The bytes of empty heaps the pools keep together however tight the card
/// is: the two heaps emptied last.
pub(crate) const SPARE_LEAST: u64 = 2 * crate::texheap::BLOCK;

/// How many bytes of empty heaps the streamed textures' pools keep
/// together, by the card's room: half of what the use other than the
/// `kept` empty heaps leaves under the target, between [`SPARE_LEAST`] and
/// [`SPARE_MOST`]; with no figures, [`SPARE_LEAST`].
pub(crate) fn spare_bytes(figures: Option<Figures>, kept: u64) -> u64 {
    let room = figures.map_or(0, |f| {
        f.target().saturating_sub(f.used.saturating_sub(kept))
    });
    // (With no room at all but the empty heaps' own, the one emptied last:
    // the rest are the card's only memory to give back. The heaps are 32 or
    // 16 MB on a card under 10 GB, `crate::texheap::block`.)
    let least = if figures.is_some() && room == 0 { crate::texheap::block() } else { SPARE_LEAST };
    (room / 2).clamp(least, SPARE_MOST)
}

/// The card's memory as the layer goes by it this frame; `None`: the
/// system reports no figures.
pub(crate) fn figures() -> Option<Figures> {
    let (l, refreshed) = look();
    let figures = l.figures;
    drop(l);
    trim_empty_heaps(refreshed);
    figures
}

/// Whether the card's memory in use is at least `least` bytes under its budget (no figures: no), by the last look.
pub fn room_under_budget(least: u64) -> bool {
    LOOK.lock().unwrap_or_else(std::sync::PoisonError::into_inner).figures.is_some_and(|f| f.used.saturating_add(least) <= f.budget)
}

/// A card under this much memory of its own is a small one: the automatic
/// stream budget (`crate::pager`) and the card's memory reservation
/// ([`vram_reserve_for`]) apply under it. 4, 6 and 8 GB cards, and a 10 GB
/// card that reports a little under 10 GiB; not 12 GB cards and larger.
pub(crate) const SMALL_CARD: u64 = 10 << 30;

/// The card's memory a small card is told by: the card's own (`adapter`,
/// `DedicatedVideoMemory`), or the launch's budget (`asked`, `--card-budget`,
/// 0 for none) where that is lower or the card's is not known (0).
fn card_memory_of(adapter: u64, asked: u64) -> u64 {
    if asked != 0 && (adapter == 0 || asked < adapter) { asked } else { adapter }
}

/// What `LARP_VRAM_RESERVE` asks: on, off, or nothing for an unset, empty or unknown value.
fn reserve_asked(value: Option<&str>) -> Option<bool> {
    match value?.trim().trim_matches('"').trim().to_ascii_lowercase().as_str() {
        "1" | "on" | "true" | "yes" => Some(true),
        "0" | "off" | "false" | "no" => Some(false),
        _ => None,
    }
}

/// `LARP_VRAM_RESERVE`: whether the process asks the system to keep its
/// card memory, up to the layer's budget, as its own
/// (`IDXGIAdapter3::SetVideoMemoryReservation`, `Host::reserve_video_memory`).
/// Memory under the reservation is the last the system moves to the PC's
/// memory when others want the card. On 8 GB cards one spike past the budget
/// left frames 30-50% slower until the title was started again, with the use
/// back under the budget: the system had moved memory of ours off the card
/// and did not bring it back. Nothing of the picture, the pipelines or the
/// layer's budgets changes. Settled once, at the first look with a host.
///
/// Opt-in ([`vram_reserve_for`]): the reservation is a hint for the process's
/// least working set, so the system demotes other programs (the desktop
/// included) first. Off by default until an A/B on an 8 GB card (or
/// `--card-budget 7178`) shows frame times after a spike improve with no
/// other program the worse for it.
fn vram_reserve_on(host: &crate::host::Host) -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        let memory = card_memory_of(host.adapter_memory(), ASKED.load(Relaxed));
        let uma = host.uma_classification();
        let asked = reserve_asked(std::env::var("LARP_VRAM_RESERVE").ok().as_deref());
        let on = vram_reserve_for(asked, uma, memory);
        tracing::debug!(
            on,
            card_mb = memory >> 20,
            integrated = ?uma,
            asked = ?asked,
            "card memory: reservation of the card's memory for this process (LARP_VRAM_RESERVE=1, opt-in, on \
             discrete cards under {} MB of their own or of --card-budget)",
            SMALL_CARD >> 20
        );
        on
    })
}

/// Whether the reservation is made, with `LARP_VRAM_RESERVE` `asked`
/// (`larp_core::switch::asked`), on a card whose memory is the PC's or not
/// (`uma`) and with `memory` bytes of its own or of the launch's lower
/// budget ([`card_memory_of`]; 0: not known). Off unless asked (`1`), and
/// then only on a known discrete card (`Some(false)`) under [`SMALL_CARD`]:
/// never on an integrated GPU (`Some(true)`), whose memory is the PC's, nor
/// where that is not known. Unset and `0`: off.
fn vram_reserve_for(asked: Option<bool>, uma: Option<bool>, memory: u64) -> bool {
    asked == Some(true) && uma == Some(false) && memory != 0 && memory < SMALL_CARD
}

/// How often the reservation is looked at ([`vram_reserve_look`]) at most.
const VRAM_RESERVE_EVERY: Duration = Duration::from_secs(1);
/// The change that sets the reservation again ([`vram_reserve_due`]).
const VRAM_RESERVE_STEP: u64 = 32 << 20;
/// Refusals in a row after which the reservation is not asked again.
const VRAM_RESERVE_TRIES: u32 = 5;

/// What to reserve: the layer's `budget` ([`Figures::budget`], the system's
/// or `--card-budget` where lower), at most what the system says can be
/// reserved (AvailableForReservation is the maximum total, not additional
/// headroom). CurrentReservation is reported separately.
///
/// The budget and not [`Figures::target`]: the margin under the budget
/// (a thirty-second, at least [`MARGIN_LEAST`]) is for the runtime's and the
/// driver's own memory, which is the process's too and is counted in its use,
/// so it is not taken off again here. The reservation takes no memory, so
/// nothing is taken off the target, the automatic stream budget or the
/// heaps' keep for it either.
fn vram_reserve_target(available: u64, budget: u64) -> u64 {
    available.min(budget)
}

/// Whether the reservation is set again for `target`: none set yet (`set`),
/// the target moved by [`VRAM_RESERVE_STEP`] since it was set, or the system
/// holds (current) differs from the target by more than that much in either
/// direction. A target of 0 (nothing can be reserved now) gives back a
/// reservation this layer set (`SetVideoMemoryReservation(0)`), and is a no-op
/// when it never set one.
fn vram_reserve_due(target: u64, set: Option<u64>, current: u64) -> bool {
    if target == 0 {
        return set.is_some_and(|s| s != 0) || (set.is_some() && current != 0);
    }
    set.is_none_or(|s| s.abs_diff(target) >= VRAM_RESERVE_STEP)
        || current.abs_diff(target) > VRAM_RESERVE_STEP
}

/// The line of a reservation of `target` bytes set: what the system then
/// holds (`now`), what it could reserve, the layer's and the system's
/// budgets, and what was held before.
fn vram_reserve_line(target: u64, now: u64, available: u64, budget: u64, system: u64, before: u64) -> String {
    format!(
        "card memory: {} MB of the card's own reserved for this process (LARP_VRAM_RESERVE): asked {} MB, the system \
         could reserve {} MB, budget {} MB (the system's {} MB), held before {} MB",
        now >> 20,
        target >> 20,
        available >> 20,
        budget >> 20,
        system >> 20,
        before >> 20
    )
}

/// The reservation's state ([`vram_reserve_look`]).
struct VramReserve {
    /// The last look at it.
    at: Option<Instant>,
    /// What was last set.
    set: Option<u64>,
    /// Refusals in a row.
    refused: u32,
    /// Whether the info line was said.
    said: bool,
    /// Whether a look has claimed the next ask ([`vram_reserve_claim`]) and
    /// not yet settled it, with the lock let go.
    out: bool,
}

static VRAM_RESERVE: Mutex<VramReserve> =
    Mutex::new(VramReserve { at: None, set: None, refused: 0, said: false, out: false });

/// What a claimed look found once the lock was let go
/// ([`vram_reserve_settle`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum VramReserveOutcome {
    /// Nothing was asked of the system.
    Untouched,
    /// The system set this reservation.
    Set(u64),
    /// The system refused.
    Refused,
}

/// Claims the next ask under the lock. `None` while another look holds the
/// claim, after [`VRAM_RESERVE_TRIES`] refusals in a row, or within
/// [`VRAM_RESERVE_EVERY`] of the last claim; else the reservation last set,
/// with the claim held until [`vram_reserve_settle`].
fn vram_reserve_claim(r: &mut VramReserve, now: Instant) -> Option<Option<u64>> {
    if r.out
        || r.refused >= VRAM_RESERVE_TRIES
        || r.at.is_some_and(|at| now.saturating_duration_since(at) < VRAM_RESERVE_EVERY)
    {
        return None;
    }
    (r.at, r.out) = (Some(now), true);
    Some(r.set)
}

/// Publishes a claimed look's `outcome` and lets the claim go. Returns
/// whether a set is the first to be said, and the refusals in a row.
fn vram_reserve_settle(r: &mut VramReserve, outcome: VramReserveOutcome) -> (bool, u32) {
    r.out = false;
    let mut first = false;
    match outcome {
        VramReserveOutcome::Untouched => {}
        VramReserveOutcome::Set(target) => {
            first = !r.said;
            (r.set, r.refused, r.said) = (Some(target), 0, true);
        }
        VramReserveOutcome::Refused => r.refused += 1,
    }
    (first, r.refused)
}

/// The reservation ([`vram_reserve_on`]) at a look with these `figures`,
/// after the look's lock is let go; a caller that finds another in it goes
/// on. At most once every [`VRAM_RESERVE_EVERY`]. The first reservation set
/// is said at info, later changes at debug; the first refusal at warn.
fn vram_reserve_look(host: &crate::host::Host, figures: Option<Figures>) {
    let Some(f) = figures else { return };
    if !vram_reserve_on(host) {
        return;
    }
    let set = {
        let mut r = match VRAM_RESERVE.try_lock() {
            Ok(r) => r,
            Err(std::sync::TryLockError::Poisoned(e)) => e.into_inner(),
            Err(std::sync::TryLockError::WouldBlock) => return,
        };
        match vram_reserve_claim(&mut r, Instant::now()) {
            Some(set) => set,
            None => return,
        }
    };
    // The lock is let go before every call into DXGI (docs/agents/concurrency.md);
    // the claim keeps another look from asking while this one is out.
    let mut asked = None;
    let outcome = match host.video_memory_groups() {
        Some([[_, _, available, current], _]) => {
            let target = vram_reserve_target(available, f.budget);
            if vram_reserve_due(target, set, current) {
                let result = host
                    .reserve_video_memory(target)
                    .map(|()| host.video_memory_groups().map_or(target, |[own, _]| own[3]));
                let outcome = match result {
                    Ok(_) => VramReserveOutcome::Set(target),
                    Err(_) => VramReserveOutcome::Refused,
                };
                asked = Some((target, available, current, result));
                outcome
            } else {
                VramReserveOutcome::Untouched
            }
        }
        None => VramReserveOutcome::Untouched,
    };
    let (first, refused) = {
        let mut r = VRAM_RESERVE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        vram_reserve_settle(&mut r, outcome)
    };
    let Some((target, available, current, result)) = asked else { return };
    match result {
        Ok(now) => {
            let line = vram_reserve_line(target, now, available, f.budget, f.system, current);
            if first {
                tracing::info!("{line}");
            } else {
                tracing::debug!("{line}");
            }
        }
        Err(e) => {
            let message = format!(
                "card memory: the system refused to reserve {} MB of the card's own ({e}; it could reserve {} MB, {} MB \
                 held), {} of {VRAM_RESERVE_TRIES} tries",
                target >> 20,
                available >> 20,
                current >> 20,
                refused
            );
            if refused == 1 {
                tracing::warn!("{message}");
            } else {
                tracing::debug!("{message}");
            }
        }
    }
}

/// The texture detail the player asked for (`larp_game` `settings.rs`
/// `Target::TextureDetail`): how many levels below the title's choice every
/// streamed texture is asked for, 0 to 2. The title's own band choice is
/// replaced whole by one that takes this many bands off its answer
/// (`apps/larp` `hooks.rs` `stream_band`); the title then drops the
/// levels through its own jobs and sets its own views. Textures loaded
/// whole with their resource have no bands and keep every level.
static TEXTURE_DROP: AtomicU64 = AtomicU64::new(0);

/// Whether the title's band choice is the layer's (`stream_band` placed).
static TEXTURE_DROP_PLACED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The player's texture detail: `levels` below the title's choice.
pub fn ask_texture_drop(levels: u32) {
    let levels = levels.min(MOST_TEXTURE_DROP);
    if TEXTURE_DROP.swap(u64::from(levels), Relaxed) != u64::from(levels) {
        tracing::info!("card memory: streamed textures {levels} levels below the title's choice");
    }
}

/// The most levels [`ask_texture_drop`] takes: the bands are four, and the
/// coarsest stays.
const MOST_TEXTURE_DROP: u32 = 2;

static GOVERNED_DROP: AtomicU64 = AtomicU64::new(0);
static TEXTURE_DROP_NAMED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Applies the player's `texture_detail` setting (`None` leaves it eligible for governor step-down).
pub fn ask_texture_drop_setting(levels: Option<u32>) {
    TEXTURE_DROP_NAMED.store(levels.is_some(), Relaxed);
    ask_texture_drop(levels.unwrap_or(0));
}

pub(crate) fn govern_texture_drop(levels: u32) -> bool {
    let named = TEXTURE_DROP_NAMED.load(Relaxed);
    let levels = if named { 0 } else { levels.min(MOST_TEXTURE_DROP) };
    if GOVERNED_DROP.swap(u64::from(levels), Relaxed) != u64::from(levels) {
        tracing::info!("card memory: pressure governor set streamed textures {levels} levels below the title's choice");
    }
    !named
}

fn effective_drop(asked: u32, governed: u32, named: bool) -> u32 {
    if named { asked } else { asked.max(governed) }.min(MOST_TEXTURE_DROP)
}

/// The levels below the title's choice; read at every band the title
/// chooses.
pub fn texture_drop() -> u32 {
    effective_drop(
        TEXTURE_DROP.load(Relaxed) as u32,
        GOVERNED_DROP.load(Relaxed) as u32,
        TEXTURE_DROP_NAMED.load(Relaxed),
    )
}

/// The title's band choice is the layer's: [`ask_texture_drop`] reaches it.
pub fn texture_drop_placed() {
    TEXTURE_DROP_PLACED.store(true, Relaxed);
}

/// The texture detail's line for the menu: empty when it takes effect.
pub fn texture_drop_status() -> String {
    if TEXTURE_DROP_PLACED.load(Relaxed) {
        String::new()
    } else {
        larp_core::i18n::text("status.texture_drop_inactive").to_owned()
    }
}

/// Whether the streamed textures' heaps may grow by `bytes`: the use, with
/// what those heaps grew by since the frame's look, stays at or under the
/// target. With no figures, they may.
pub(crate) fn may_grow(bytes: u64) -> bool {
    let (l, refreshed) = look();
    let res = match l.figures {
        None => true,
        Some(f) => {
            let grown = crate::texheap::bytes().map_or(0, |[heaps, _]| heaps.saturating_sub(l.heaps));
            bytes <= f.target().saturating_sub(f.used).saturating_sub(l.placed).saturating_sub(grown)
        }
    };
    drop(l);
    trim_empty_heaps(refreshed);
    res
}

/// Extra VRAM headroom reserved under the 80% placement cap on tight-budget
/// GPUs (`< SHARE_UNDER`) while frame generation is active (input copies &
/// runtime working memory not tracked by a named pool; PR #150).
const UPSCALER_ROOM: u64 = 512 << 20;

fn placement_cap(budget: u64, upscaler: bool) -> u64 {
    let cap = budget / 10 * 8;
    if upscaler && budget < SHARE_UNDER { cap.saturating_sub(UPSCALER_ROOM) } else { cap }
}

fn fg_active() -> bool {
    crate::dlssfg::generated_each() > 0 || crate::slfg::shown_per_frame() > 1 || crate::xefg::presents()
}

/// Whether a copy of title memory of `bytes` may be made in the card's
/// memory instead of the PC's (`crate::shadow`): with it the use stays
/// under four fifths of the budget ([`placement_cap`]). Copies are made as
/// the world loads, before its textures and targets are on the card: the
/// fifth is theirs. With no figures, it may. What was allowed since the
/// frame's look is counted with the use: a load makes many copies between
/// two looks.
pub(crate) fn may_place(bytes: u64) -> bool {
    let (mut l, refreshed) = look();
    let res = match l.figures {
        None => true,
        Some(f) => {
            let headroom = placement_cap(f.budget, fg_active()).saturating_sub(f.used);
            if bytes > headroom.saturating_sub(l.placed) {
                false
            } else {
                l.placed += bytes;
                true
            }
        }
    };
    drop(l);
    trim_empty_heaps(refreshed);
    res
}

/// Whether the host copies of the title's alias pool share memory as the
/// title's resources share pages (`crate::poolheap`): on a card whose
/// budget is under [`SHARE_UNDER`]. Sharing saves memory and nothing else,
/// so a card with room keeps a host copy of its own for each resource.
/// `LARP_ALIAS_SHARE=1` or `0` says it for the run, whatever the card.
pub(crate) fn share_pool() -> bool {
    static ASKED: std::sync::LazyLock<Option<bool>> =
        std::sync::LazyLock::new(|| match std::env::var("LARP_ALIAS_SHARE").as_deref() {
            Ok("1") => Some(true),
            Ok("0") => Some(false),
            _ => None,
        });
    // By the first figures there are, and then for the run: the budget
    // moves while the title runs, and a pool laid out is not taken apart.
    static BY_BUDGET: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    ASKED.unwrap_or_else(|| match BY_BUDGET.get() {
        Some(&share) => share,
        None => figures().is_some_and(|f| *BY_BUDGET.get_or_init(|| f.budget < SHARE_UNDER)),
    })
}

/// The budget under which the alias pool's host copies share memory
/// ([`share_pool`]): as a Series S, with a host copy each, the layer held
/// 9.4 to 9.7 GB on the card. (The system's budget is under the card's
/// size: a card of 10 GB has about 9.)
const SHARE_UNDER: u64 = 10 << 30;

// What was given up and what went past the target, since the last line.
const LOOKS: usize = 0;
const LOOKS_OVER: usize = 1;
/// Kept textures dropped for the target, and their bytes.
pub(crate) const KEPT_DROPPED: usize = 2;
pub(crate) const KEPT_DROPPED_BYTES: usize = 3;
/// Textures placed in a heap made past the target (no room in the heaps
/// there were), and textures larger than a heap, given one of their own.
pub(crate) const PAST_TARGET: usize = 4;
pub(crate) const OWN_HEAP: usize = 5;
/// Streamed textures placed; those of them placed on 4 KiB, and the bytes
/// that took less than the default alignment would have
/// (`crate::texheap`).
pub(crate) const PLACED: usize = 6;
pub(crate) const PLACED_SMALL: usize = 7;
pub(crate) const PLACED_SMALL_SAVED: usize = 8;
pub(crate) const REUSED_HEAP: usize = 9;
pub(crate) const REUSED_ALLOCATION_INFO: usize = 10;
const COUNTS: usize = 11;

static COUNT: [AtomicU64; COUNTS] = [const { AtomicU64::new(0) }; COUNTS];

/// Counts `n` of `what` (one of the constants above).
pub(crate) fn add(what: usize, n: u64) {
    COUNT[what].fetch_add(n, Relaxed);
}

/// The budget's part of the account's line (`crate::hostmem` `line`), with
/// `kept` bytes of kept textures and the account `a`; the counts are since
/// the last call.
pub(crate) fn line(a: &crate::hostmem::Account, kept: u64) -> String {
    let c: [u64; COUNTS] = std::array::from_fn(|i| COUNT[i].swap(0, Relaxed));
    let mb = |b: u64| b >> 20;
    let Some(f) = figures() else {
        return "; the card's budget: the system reports no figures, so nothing is bounded".to_owned();
    };
    let mut by = [0u64; CLASSES.len()];
    for (pool, bytes) in a.largest(crate::hostmem::Place::Card) {
        by[class(pool) as usize] += bytes;
    }
    // The kept textures are the streamed pool's cache; the heaps' free
    // space is nobody's.
    let kept = kept.min(by[Class::TitleDemand as usize]);
    by[Class::TitleDemand as usize] -= kept;
    by[Class::Cache as usize] += kept + a.free[crate::hostmem::Place::Card as usize];
    let named: u64 = by.iter().sum();
    by[Class::Required as usize] += f.used.saturating_sub(named);
    let classes = CLASSES.iter().map(|&(class, name)| format!("{name} {}", mb(by[class as usize]))).collect::<Vec<_>>().join(", ");
    let heaps = crate::texheap::blocks().zip(crate::texheap::empty_since_line()).map_or(
        String::new(),
        |([blocks, pooled, all, spare], [most, ceiling, oldest])| {
            format!(
                "; the streamed textures' heaps: {blocks} of {} MB, {spare} of them empty and kept (the oldest for {} s; \
                 at most {} MB of empty heaps at a look since the last line, under a ceiling of {} MB now), {} MB in \
                 heaps of one texture",
                mb(crate::texheap::block()),
                oldest / 1000,
                mb(most),
                mb(ceiling),
                mb(all.saturating_sub(pooled))
            )
        },
    );
    format!(
        "; the card's budget: target {} of a budget of {}{}, the use {} it by {}; by class: {classes} (what no pool names \
         is with the required){heaps}; since the last line: {} of {} looks over the target, {} kept textures dropped for \
         it ({} MB), {} textures placed in a heap made past it, {} given a heap of their own; of {} streamed textures \
         placed {} reused existing heaps without a budget check, {} reused allocation requirements, {} on 4 KiB, {} MB less than at 64 KiB",
        mb(f.target()),
        mb(f.budget),
        if f.budget < f.system { " (--card-budget)" } else { "" },
        if f.used > f.target() { "over" } else { "under" },
        mb(f.used.abs_diff(f.target())),
        c[LOOKS_OVER],
        c[LOOKS],
        c[KEPT_DROPPED],
        mb(c[KEPT_DROPPED_BYTES]),
        c[PAST_TARGET],
        c[OWN_HEAP],
        c[PLACED],
        c[REUSED_HEAP],
        c[REUSED_ALLOCATION_INFO],
        c[PLACED_SMALL],
        mb(c[PLACED_SMALL_SAVED]),
    )
}

#[cfg(test)]
mod tests {
    use super::{MOST_TEXTURE_DROP, effective_drop};

    #[test]
    fn governed_texture_detail_respects_bounds_and_user_override() {
        assert_eq!(MOST_TEXTURE_DROP, crate::pressure::MOST_DROP);
        for asked in 0..=4 {
            for governed in 0..=4 {
                assert_eq!(effective_drop(asked, governed, true), asked.min(MOST_TEXTURE_DROP));
                assert_eq!(effective_drop(asked, governed, false), asked.max(governed).min(MOST_TEXTURE_DROP));
            }
            if asked <= MOST_TEXTURE_DROP {
                assert_eq!(effective_drop(asked, 0, false), asked);
            }
        }
    }
}

#[cfg(test)]
mod vram_reserve_tests {
    use super::*;

    const MB: u64 = 1 << 20;
    const GB: u64 = 1 << 30;

    fn fresh() -> VramReserve {
        VramReserve { at: None, set: None, refused: 0, said: false, out: false }
    }

    #[test]
    fn a_claim_holds_off_other_looks_until_settled() {
        let mut r = fresh();
        let t0 = Instant::now();
        assert_eq!(vram_reserve_claim(&mut r, t0), Some(None));
        // Another look while the first is out with the lock let go: no second ask,
        // even past the interval.
        assert_eq!(vram_reserve_claim(&mut r, t0 + VRAM_RESERVE_EVERY * 3), None);
        assert_eq!(vram_reserve_settle(&mut r, VramReserveOutcome::Set(7 * GB)), (true, 0));
        let t1 = t0 + VRAM_RESERVE_EVERY * 3;
        assert_eq!(vram_reserve_claim(&mut r, t1), Some(Some(7 * GB)));
        // A look that asks nothing still lets the claim go.
        assert_eq!(vram_reserve_settle(&mut r, VramReserveOutcome::Untouched), (false, 0));
        let t2 = t1 + VRAM_RESERVE_EVERY;
        assert_eq!(vram_reserve_claim(&mut r, t2), Some(Some(7 * GB)));
        // Only the first set is said at info.
        assert_eq!(vram_reserve_settle(&mut r, VramReserveOutcome::Set(6 * GB)), (false, 0));
        assert_eq!(r.set, Some(6 * GB));
    }

    #[test]
    fn claims_wait_out_the_interval_and_stop_after_the_refusals() {
        let mut r = fresh();
        let t0 = Instant::now();
        assert!(vram_reserve_claim(&mut r, t0).is_some());
        assert_eq!(vram_reserve_settle(&mut r, VramReserveOutcome::Refused), (false, 1));
        assert_eq!(vram_reserve_claim(&mut r, t0 + VRAM_RESERVE_EVERY / 2), None);
        for n in 2..=VRAM_RESERVE_TRIES {
            let t = t0 + VRAM_RESERVE_EVERY * n;
            assert!(vram_reserve_claim(&mut r, t).is_some(), "try {n}");
            assert_eq!(vram_reserve_settle(&mut r, VramReserveOutcome::Refused), (false, n));
        }
        let late = t0 + VRAM_RESERVE_EVERY * (VRAM_RESERVE_TRIES + 5);
        assert_eq!(vram_reserve_claim(&mut r, late), None);
        assert!(!r.out);
    }

    /// `LARP_VRAM_RESERVE`'s value as the reader takes it.
    fn asked(value: &str) -> Option<bool> {
        reserve_asked(Some(value))
    }

    #[test]
    fn off_by_default_on_every_card() {
        // What DXGI gives for 4, 6 and 8 GB cards, a 10 GB card that gives a
        // little under 10 GiB, the 8 GB simulation on a 16 GB card, and larger cards.
        for memory in [4 * GB, 6 * GB, 8176 * MB, 8 * GB, 10_067 * MB, card_memory_of(16 * GB, 7178 * MB), 16 * GB] {
            for uma in [Some(false), Some(true), None] {
                assert!(!vram_reserve_for(None, uma, memory), "{} MB {uma:?}", memory >> 20);
                assert!(!vram_reserve_for(asked(""), uma, memory), "{} MB {uma:?}", memory >> 20);
            }
        }
    }

    #[test]
    fn one_turns_it_on_for_a_small_discrete_card_only() {
        for value in ["1", "on", " true ", "\"1\""] {
            assert_eq!(asked(value), Some(true), "{value:?}");
            for memory in [4 * GB, 6 * GB, 8176 * MB, 8 * GB, 10_067 * MB, card_memory_of(16 * GB, 7178 * MB)] {
                assert!(vram_reserve_for(asked(value), Some(false), memory), "{value:?} {} MB", memory >> 20);
            }
            // 10 GiB and over, and a --card-budget over the card's own.
            for memory in [SMALL_CARD, 11 * GB, 12 * GB, 16 * GB, 24 * GB, card_memory_of(16 * GB, 20 * GB)] {
                assert!(!vram_reserve_for(asked(value), Some(false), memory), "{value:?} {} MB", memory >> 20);
            }
            // Memory not known, or not known to be the card's own.
            assert!(!vram_reserve_for(asked(value), Some(false), 0));
            assert!(!vram_reserve_for(asked(value), None, 8 * GB));
        }
    }

    #[test]
    fn integrated_gpus_never_reserve_whatever_is_asked() {
        for value in [None, Some(true), Some(false)] {
            assert!(!vram_reserve_for(value, Some(true), 512 * MB));
            assert!(!vram_reserve_for(value, Some(true), 8 * GB));
        }
    }

    #[test]
    fn zero_turns_it_off() {
        for value in ["0", " 0 ", "off", "False", "no", "\"0\""] {
            assert_eq!(asked(value), Some(false), "{value:?}");
            assert!(!vram_reserve_for(asked(value), Some(false), 8 * GB), "{value:?}");
            assert!(!vram_reserve_for(asked(value), Some(false), card_memory_of(16 * GB, 7178 * MB)), "{value:?}");
        }
        // Not a switch word: the default (off) is kept.
        assert!(!vram_reserve_for(asked("auto"), Some(false), 8 * GB));
        assert!(!vram_reserve_for(asked("auto"), Some(false), 16 * GB));
    }

    #[test]
    fn the_card_memory_is_the_launchs_budget_where_lower() {
        assert_eq!(card_memory_of(16 * GB, 0), 16 * GB);
        assert_eq!(card_memory_of(16 * GB, 7178 * MB), 7178 * MB);
        assert_eq!(card_memory_of(8 * GB, 12 * GB), 8 * GB);
        assert_eq!(card_memory_of(0, 7178 * MB), 7178 * MB);
        assert_eq!(card_memory_of(0, 0), 0);
    }

    #[test]
    fn the_reservation_is_the_layers_budget_at_most_what_the_system_can_reserve() {
        // A real 8 GB card: the budget, or less where the system can reserve less.
        assert_eq!(vram_reserve_target(7300 * MB, 7300 * MB), 7300 * MB);
        assert_eq!(vram_reserve_target(3900 * MB, 7300 * MB), 3900 * MB);
        // The simulation: --card-budget 7178 on a 16 GB card, by the figures' budget.
        let f = Figures { budget: 7178 * MB, system: 15_800 * MB, used: 2 * GB };
        assert_eq!(vram_reserve_target(15_000 * MB, f.budget), 7178 * MB);
        // The budget, not the target: the margin under it is not taken off again.
        assert!(f.target() < f.budget);
        assert_eq!(vram_reserve_target(u64::MAX, f.budget), f.budget);
        // AvailableForReservation is the maximum total, even if an older reservation
        // is higher; never send a value above it back to SetVideoMemoryReservation.
        assert_eq!(vram_reserve_target(100 * MB, 7300 * MB), 100 * MB);
        assert_eq!(vram_reserve_target(100 * MB, 7000 * MB), 100 * MB);
        assert_eq!(vram_reserve_target(0, 7300 * MB), 0);
    }

    #[test]
    fn the_reservation_is_set_again_on_a_change_of_32_mb_or_when_the_system_holds_less() {
        assert!(vram_reserve_due(7178 * MB, None, 0));
        // Nothing can be reserved: a no-op when this layer never set one...
        assert!(!vram_reserve_due(0, None, 0));
        assert!(!vram_reserve_due(0, None, 7178 * MB));
        // ...and a release of one it set, until the system holds none.
        assert!(vram_reserve_due(0, Some(7178 * MB), 7178 * MB));
        assert!(vram_reserve_due(0, Some(7178 * MB), 0));
        assert!(vram_reserve_due(0, Some(0), 7178 * MB));
        assert!(!vram_reserve_due(0, Some(0), 0));
        // Moved by less than 32 MB either way.
        assert!(!vram_reserve_due(7178 * MB, Some(7178 * MB), 7178 * MB));
        assert!(!vram_reserve_due(7200 * MB, Some(7178 * MB), 7178 * MB));
        assert!(!vram_reserve_due(7150 * MB, Some(7178 * MB), 7178 * MB));
        // Moved by 32 MB or more.
        assert!(vram_reserve_due(7210 * MB, Some(7178 * MB), 7178 * MB));
        assert!(vram_reserve_due(7146 * MB, Some(7178 * MB), 7178 * MB));
        // Reconcile a reservation that differs in either direction.
        assert!(vram_reserve_due(7178 * MB, Some(7178 * MB), 7146 * MB - 1));
        assert!(!vram_reserve_due(7178 * MB, Some(7178 * MB), 7146 * MB));
        assert!(!vram_reserve_due(7146 * MB, Some(7146 * MB), 7178 * MB));
        assert!(vram_reserve_due(7146 * MB, Some(7146 * MB), 7178 * MB + 1));
        assert!(!vram_reserve_due(7178 * MB, Some(7178 * MB), 7178 * MB));
    }

    #[test]
    fn the_reservations_line_says_what_was_asked_and_what_the_system_holds() {
        assert_eq!(
            vram_reserve_line(7178 * MB, 7178 * MB, 8100 * MB, 7178 * MB, 15_800 * MB, 0),
            "card memory: 7178 MB of the card's own reserved for this process (LARP_VRAM_RESERVE): asked 7178 MB, \
             the system could reserve 8100 MB, budget 7178 MB (the system's 15800 MB), held before 0 MB"
        );
    }
}
