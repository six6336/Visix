//! What a context of the engine draws and dispatches, recorded into lists of ours (`docs/PC_RENDER.md`, "The recorder").
//!
//! One recorder for each context of the engine, used by the thread that has the context. At a draw it reads the state passes stored in the
//! context ([`super::engine`]), compares it with what its list has, and sets what differs. The engine's bits say only which of its tables
//! changed; everything else is read again each time, so nothing can be forgotten because a bit was missed.
//!
//! **Lists.** A list of ours is one of the things a list of the engine's has its queue do (its *token*: the engine goes on taking, closing and
//! publishing those; [`super::submit`]). Before the engine puts a wait or a write into its list, ours is ended ([`Recorder::end`]): what is
//! drawn then comes behind it, in the next one.
//!
//! **Tables.** A program's word for a table says where the words of its entries lie ([`super::views`]). A ready table of the engine's is a
//! run of persistent records, whose words are always there. One the engine would put together for the draw becomes a run of words of ours:
//! the slot of each persistent view, the short address of constants and raw bytes in the engine's arena, and a slot of the ring for the few
//! other views made for one draw.
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Acquire, Ordering::Relaxed, Ordering::Release};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::core::Interface;

use super::ends::Ends;
use super::engine::{self, Engine, Pipe, Roots, at, block};
use super::fast::{Map, Rows};
use super::kept::Kept;
use super::clock;
use super::corners::{self, Corners, Draw, Form, Front};
use super::crash;
use super::layouts::{Bound, Range, Tracker};
use super::listing;
use super::many;
use super::pipelines::{Made, Rectangles};
use super::plan::{Plan, Run, Source, StagePlan, TableWords, WordsAt};
use super::programs::{Program, Programs};
use super::rays::Rays;
use super::rr;
use super::records::{Says, Words};
use super::resources::{self, Name, What};
use super::slow;
use super::space::{Space, Wants};
use super::targets::Targets;
use super::textures::{Shape, Tex, Textures};
use super::work;
use super::decode::BufferView;
use super::views::{BLOCK, Blocks, Mapped, NULL, RawView, SYSTEM, TITLE, Views, WORDS, short_word};
use crate::d3d::err;
use crate::title::get;

/// A piece of the tables' buffer a recorder writes words and constants to.
const PIECE: u64 = 64 << 10;
/// Zeros that stand for constants and raw bytes nobody bound.
const NOTHING: u64 = 1 << 20;
/// No slot, no place, no value.
const NONE: u32 = u32::MAX;
/// Bytes that are written down of what a program that is looked at reads.
const LOOKED: u64 = 4096;
/// Entries of a table whose layout does not say how many it has.
const UNSAID: u32 = 64;

/// A list of ours that is being recorded.
pub(crate) struct Open {
    pub(crate) list: ID3D12GraphicsCommandList7,
    /// Whatever the lists' keeper wants to know it by.
    pub(crate) number: usize,
    /// Its number in a frame that is written down ([`listing`]).
    pub(crate) name: u64,
    /// The kinds of its work, while the card's time is taken ([`clock`]).
    pub(crate) marks: Vec<u64>,
    /// What its markers stand for, while the runtime keeps its commands ([`crash`]).
    pub(crate) crumbs: Vec<crash::Crumb>,
    /// A closed list that runs right in front of this one ([`super::corners`]).
    pub(crate) ahead: Option<Box<Open>>,
}

/// What the engine says of textures' states and of memory.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Said {
    /// It wants a texture in a state for the first time in its segment (`written`: shaders write it).
    First { object: usize, range: [u16; 3], written: bool },
    /// A barrier: the layouts before and after, the texture, the part.
    Texture { layouts: [u32; 2], object: usize, sub: [u32; 6] },
    /// Buffers, or all memory: what was written must be seen.
    Memory,
}

/// What the engine says outside a draw or dispatch of ours, from inside functions of its own that a recorder calls or that call one: it is
/// written down here, and the recorder reads it before the next thing it records.
#[derive(Default)]
pub(crate) struct Inbox(Mutex<Vec<Said>>, AtomicBool);

impl Inbox {
    pub(crate) fn put(&self, said: impl IntoIterator<Item = Said>) {
        let mut pending = self.0.lock().unwrap_or_else(|e| e.into_inner());
        pending.extend(said);
        self.1.store(true, Release);
    }

    /// Take earlier callbacks first, then append the block's barriers to the same storage.
    /// Both changes to the flag happen under the mutex. An empty poll only reads it.
    ///
    /// # Safety
    /// As for [`waiting`]. The scratch vector is empty between calls.
    #[inline]
    unsafe fn collect(&self, block: usize, scratch: &mut Vec<Said>) {
        debug_assert!(scratch.is_empty());
        if self.1.load(Acquire) {
            let mut pending = self.0.lock().unwrap_or_else(|e| e.into_inner());
            std::mem::swap(&mut *pending, scratch);
            self.1.store(false, Relaxed);
        }
        // SAFETY: the caller's. No inbox lock held while reading the block.
        unsafe { waiting(block, scratch) };
    }
}

/// The barriers that wait in the engine's block at `b`: they are taken out of it and come behind what is in `said`.
///
/// # Safety
/// `b` is a block of a context of the engine's, on the thread that records into it.
pub(crate) unsafe fn waiting(b: usize, said: &mut Vec<Said>) {
    // SAFETY: the caller's; groups and records as the engine wrote them ([`block`]).
    unsafe {
        let groups = get::<u32>(b + block::GROUP_COUNT);
        if groups == 0 {
            return;
        }
        for g in 0..groups as usize {
            let group = b + block::GROUPS + 16 * g;
            let (kind, count, records) = (get::<u32>(group), get::<u32>(group + 4), get::<usize>(group + 8));
            if kind != 1 {
                said.push(Said::Memory);
                continue;
            }
            said.extend((0..count as usize).map(|i| {
                let record = records + 64 * i;
                Said::Texture { layouts: get(record + 16), object: get(record + 24), sub: get(record + 32) }
            }));
        }
        ((b + block::GROUP_COUNT) as *mut [u64; 2]).write([0; 2]);
        ((b + block::GROUP_ROOM) as *mut u64).write(0);
    }
}

/// Who keeps our lists and runs them in the engine's order ([`super::submit`]).
pub(crate) trait Lists: Send + Sync {
    /// `compute`: for the context of a compute queue.
    fn open(&self, compute: bool) -> Result<Open, String>;
    /// The list is closed and runs in front of the engine's list `token`.
    fn send(&self, open: Open, token: usize);
    /// Nothing in it is worth running.
    fn waste(&self, open: Open);
    /// Runs `f` when there is no list that was begun and that the card is not through with; none is begun meanwhile. An error: it did not come to
    /// that soon; so many were not sent yet, and so many the card had.
    fn still(&self, f: &mut dyn FnMut()) -> Result<(), [usize; 2]>;
    /// The same, for what can wait: only when every list that was begun is sent already (else it is over at once), and then as long as the card is
    /// behind, whoever wants to begin one waits (at most 100 ms).
    fn quiet(&self, f: &mut dyn FnMut()) -> Result<(), [usize; 2]> {
        self.still(f)
    }
    /// Whether the card is through with every list that was begun before `when`, and none of those is still being recorded.
    fn through(&self, when: Instant) -> bool;
}

/// Everything recorders share.
pub(crate) struct Renderer {
    pub(crate) device: ID3D12Device,
    pub(crate) engine: Engine,
    pub(crate) space: Arc<Space>,
    pub(crate) textures: Arc<Textures>,
    pub(crate) views: Arc<Views>,
    /// Pieces of the tables' buffer behind the persistent words.
    pieces: Blocks,
    pub(crate) programs: Programs,
    pub(crate) lists: Arc<dyn Lists>,
    pub(crate) ends: Ends,
    uploads: Uploads,
    queries: Queries,
    /// Indirect arguments: draws, indexed draws, dispatches, mesh draws.
    signatures: [ID3D12CommandSignature; 4],
    nothing: Mapped,
    corners: Option<Corners>,
    pub(crate) kept: Kept,
    pub(crate) rays: Rays,
    estimate: Estimate,
    pub(crate) counts: Counts,
    whys: Mutex<HashMap<String, u64>>,
}

/// Makes the numbers since the start ([`Counts`], for all recorders) and those a recorder has counted since it gave its own in ([`Tally`]). A line
/// of the processor's cache that several threads write costs each of them more than the work that is counted there.
macro_rules! counts {
    ($($(#[$doc:meta])* $name:ident,)*) => {
        /// Since the start.
        #[derive(Default)]
        pub(crate) struct Counts {
            $($(#[$doc])* pub(crate) $name: AtomicU64,)*
        }

        #[derive(Default)]
        pub(crate) struct Tally {
            $($name: u64,)*
        }

        impl Counts {
            fn take(&self, tally: &mut Tally) {
                let t = std::mem::take(tally);
                $(if t.$name != 0 {
                    self.$name.fetch_add(t.$name, Relaxed);
                })*
            }
        }
    };
}

counts! {
    /// Calls with barriers, the layouts they change, and of those what a list began with and what copies did.
    barriers,
    changes,
    entered,
    handed,
    draws,
    dispatches,
    indirect,
    clears,
    /// Those of a depth or stencil through a view that only tests it: nothing is cleared.
    kept,
    copies,
    lists,
    wasted,
    /// Left out: no target or no program (those the engine has not made a pipeline for yet: it leaves them out too), a quad mask that
    /// leaves nothing.
    left_out,
    not_made,
    masked,
    /// Tables put together for a draw, their words, and ready ones that needed words of their own.
    tables,
    table_words,
    ready_copied,
    /// Those whose words were in the tables' buffer already, and how many that spared.
    tables_reused,
    words_reused,
    /// The same for a program's words behind a constant view.
    spills_reused,
    /// Tables the engine has made itself, bound anew.
    ready,
    runs,
    runs_kept,
    /// Those that lie in a row already, and those another draw of the frame had copied.
    runs_in_place,
    runs_again,
    /// Entries of ready tables the engine has written.
    ready_written,
    /// Constants copied for a list, and their bytes.
    beside,
    beside_bytes,
}

impl Renderer {
    #[expect(clippy::too_many_arguments, reason = "the parts it is made of")]
    pub(crate) fn new(
        device: &ID3D12Device,
        engine: Engine,
        space: Arc<Space>,
        textures: Arc<Textures>,
        views: Arc<Views>,
        programs: Programs,
        lists: Arc<dyn Lists>,
    ) -> Result<Renderer, String> {
        let signature = |kind, stride| {
            let argument = D3D12_INDIRECT_ARGUMENT_DESC { Type: kind, ..Default::default() };
            let desc = D3D12_COMMAND_SIGNATURE_DESC { ByteStride: stride, NumArgumentDescs: 1, pArgumentDescs: &argument, NodeMask: 0 };
            let mut s: Option<ID3D12CommandSignature> = None;
            // SAFETY: the description lives for the call.
            unsafe { device.CreateCommandSignature(&desc, None, &mut s) }.map_err(err("an indirect signature"))?;
            s.ok_or_else(|| "no indirect signature".to_owned())
        };
        let of = Arc::downgrade(&views);
        textures.on_birth(Box::new(move |object| {
            if let Some(views) = of.upgrade() {
                views.born(object);
            }
        }));
        let of = Arc::downgrade(&views);
        textures.on_rest(Box::new(move |these| {
            if let Some(views) = of.upgrade() {
                views.rest(these);
            }
        }));
        let of = Arc::downgrade(&space);
        textures.on_leaving(Box::new(move |address, len| {
            if let Some(space) = of.upgrade() {
                space.no_longer(address, len);
            }
        }));
        let (of, all) = (Arc::downgrade(&views), lists.clone());
        textures.on_want_of_room(Box::new(move |these| {
            all.still(&mut || {
                if let Some(views) = of.upgrade() {
                    views.let_go_of(these);
                }
            })
        }));
        Ok(Renderer {
            signatures: [
                signature(D3D12_INDIRECT_ARGUMENT_TYPE_DRAW, 16)?,
                signature(D3D12_INDIRECT_ARGUMENT_TYPE_DRAW_INDEXED, 20)?,
                signature(D3D12_INDIRECT_ARGUMENT_TYPE_DISPATCH, 12)?,
                signature(D3D12_INDIRECT_ARGUMENT_TYPE_DISPATCH_MESH, 12)?,
            ],
            pieces: Blocks::new((views.tables.bytes - WORDS) / PIECE),
            nothing: Mapped::new(device, NOTHING)?,
            corners: match programs.pipelines.pack().has_vertices() {
                true => Corners::new(device).inspect_err(|why| tracing::warn!(why, "PC renderer: mesh programs stay mesh programs")).ok(),
                false => None,
            },
            kept: Kept::new(space.clone()),
            rays: Rays::new(device, space.mapper())?,
            estimate: Estimate::default(),
            uploads: Uploads::new(device),
            queries: Queries::default(),
            device: device.clone(),
            engine,
            space,
            textures,
            views,
            programs,
            lists,
            ends: Ends::default(),
            counts: Counts::default(),
            whys: Mutex::default(),
        })
    }

    /// The texture of an object, if something was done with it so far or is now (`written`: shaders are to write it).
    pub(crate) fn texture(&self, object: usize, written: bool) -> Option<Arc<Tex>> {
        let there = self.textures.get(object);
        if let Some(t) = there.as_ref().filter(|_| written) {
            self.textures.is_written(t);
            self.textures.twinned(object, t);
        }
        if there.is_some() || !written {
            return there;
        }
        let made = match resources::what(object) {
            Some(What::Texture { desc, .. }) if Shape::of(&desc).drawn() => self.textures.of(object, &desc)?,
            _ => return None,
        };
        self.textures.twinned(object, &made);
        Some(made)
    }

    /// The texture of the API object `object` is one the card writes: what is in it is in ours, and not in the title's memory.
    pub(crate) fn draws(&self, object: usize) -> bool {
        let drawn = || matches!(resources::what(object), Some(What::Texture { desc, .. }) if Shape::of(&desc).drawn());
        match self.textures.get(object) {
            Some(t) => !t.depth() && t.title.samples == 1,
            None => drawn(),
        }
    }

    /// Counts why something was not drawn, or not as the engine wants it.
    pub(crate) fn why(&self, why: &str) {
        let mut n = self.whys.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(c) = n.get_mut(why) {
            *c += 1;
        } else if n.len() < 200 {
            tracing::warn!(why, "PC renderer: something is not drawn as the engine wants it (counted from here on)");
            n.insert(why.to_owned(), 1);
        }
    }

    /// The same, and says the first few whole.
    pub(crate) fn why_of(&self, why: &str, what: impl FnOnce() -> String) {
        let first = self.whys.lock().unwrap_or_else(|e| e.into_inner()).get(why).is_none_or(|n| *n < 6);
        if first {
            tracing::info!(what = what(), why, "PC renderer: for example");
        }
        self.why(why);
    }

    /// The bytes at a title address as the card has them now, for people: 16 a line, as words and as numbers.
    fn bytes_at(&self, address: u64, len: u64) -> String {
        let len = len.min(LOOKED) & !3;
        let mut words = vec![0u32; (len / 4) as usize];
        // SAFETY: the room is that large. (Somebody may write the bytes meanwhile: they are for people to look at.)
        if !unsafe { self.space.read(address, words.as_mut_ptr().cast(), len) } {
            return "  no memory\n".into();
        }
        let mut text = String::new();
        for (i, row) in words.chunks(4).enumerate() {
            let hex: Vec<String> = row.iter().map(|w| format!("{w:08x}")).collect();
            let numbers: Vec<String> = row.iter().map(|&w| format!("{:.6e}", f32::from_bits(w))).collect();
            text.push_str(&format!("  {:4x}: {} | {}\n", 16 * i, hex.join(" "), numbers.join(" ")));
        }
        text
    }

    /// What a view's record says, for people.
    ///
    /// # Safety
    /// A record of the engine's, or 0.
    pub(crate) unsafe fn of_record(&self, record: u64) -> String {
        if record == 0 {
            return "-".into();
        }
        let of = |resource: Name| match resource.what() {
            Some(What::Buffer { address, bytes }) => format!("buffer {:#x}+{bytes:#x}", self.space.title_address(address)),
            Some(What::Texture { desc, .. }) => match self.textures.get(resource.object) {
                Some(t) => format!("tex{}", t.id),
                None => format!("file({}x{} format {})", desc[4], desc[6], desc[8]),
            },
            None => format!("nobody's {:#x}", resource.object),
        };
        // SAFETY: the caller's.
        unsafe {
            match self.views.read(record) {
                Some(Says::Constant { address, size }) => format!("{:#x}+{size:#x}", self.space.title_address(address)),
                Some(Says::Shader { resource, desc } | Says::Unordered { resource, desc }) => {
                    let words = desc.filter(|d| d[1] == 1 || self.textures.get(resource.object).is_none());
                    of(resource) + &words.map_or(String::new(), |d| format!("{d:x?}").replace(", ", ","))
                }
                Some(Says::Placed { resource, desc, .. }) => {
                    let address = u64::from(desc[10]) | u64::from(desc[11]) << 32;
                    let ours = || {
                        let object = self.textures.target_at(address).or_else(|| self.textures.copied_at(address))?;
                        self.textures.get(object).map(|t| format!("tex{}", t.id))
                    };
                    match ours().filter(|_| resource[0] != D3D12_RESOURCE_DIMENSION_BUFFER.0 as u32) {
                        Some(tex) => format!("{tex}@{address:#x}[{:x},{:x}]", desc[0], desc[1]),
                        None => format!("placed({}x{},f{},{address:#x})", resource[4], resource[6], desc[0]),
                    }
                }
                None => format!("nothing{:x?}", get::<[u32; 8]>(record as usize)).replace(", ", ","),
            }
        }
    }

    /// The engine comes to the end of a frame, and none of the lists of that end is begun yet: where the card is nearly full (and opted in),
    /// buffers move together so that some of its memory comes free ([`Space::put_together`]).
    pub(crate) fn before_the_end(&self) {
        if !self.space.wants_together(super::card::short()) {
            return;
        }
        let began = Instant::now();
        match self.lists.quiet(&mut || self.space.put_together(began.elapsed())) {
            Ok(()) => {}
            Err([0, _]) => self.space.not_together(began.elapsed()),
            Err([unsent, sent]) => self.space.not_quiet_unsent(unsent, sent),
        }
    }

    /// The engine ended a frame. What is given back by the number of frames goes on if it counts ([`super::ends`]).
    pub(crate) fn frame(&self) {
        super::card::look();
        rr::frame();
        if !self.ends.frame(Instant::now(), |when| self.lists.through(when)) {
            return;
        }
        self.pieces.frame();
        self.kept.frame();
        self.uploads.frame();
        self.space.frame();
        self.textures.let_rest(super::rest::Left::now());
        self.textures.frame();
        self.views.frame();
        self.rays.frame();
        if let Some(corners) = &self.corners {
            corners.frame();
        }
    }

    pub(crate) fn line(&self) -> String {
        let c = &self.counts;
        let n = |v: &AtomicU64| v.load(Relaxed);
        let mut whys: Vec<(String, u64)> = self.whys.lock().unwrap_or_else(|e| e.into_inner()).iter().map(|(k, v)| (k.clone(), *v)).collect();
        whys.sort_by_key(|(_, c)| std::cmp::Reverse(*c));
        whys.truncate(16);
        format!(
            "recorded: {} draws, {} dispatches ({} of both with arguments of the card's), {} clears ({} of a depth that is only tested: kept), {} copies in {} lists ({} with nothing in them); left out {} ({} of them because the engine has no pipeline for them yet) and {} by \
             their quad mask; {} tables of {} words, {} ready ones ({} copied); {} runs of views copied, {} kept, {} in place, {} copied before in the frame; {} entries of ready tables written; {} constants copied for a list ({} KiB); pieces: at most {} a frame, {} too \
             many; {} tables of {} words and {} blocks of constants were there already; {whys:?}",
            n(&c.draws),
            n(&c.dispatches),
            n(&c.indirect),
            n(&c.clears),
            n(&c.kept),
            n(&c.copies),
            n(&c.lists),
            n(&c.wasted),
            n(&c.left_out),
            n(&c.not_made),
            n(&c.masked),
            n(&c.tables),
            n(&c.table_words),
            n(&c.ready),
            n(&c.ready_copied),
            n(&c.runs),
            n(&c.runs_kept),
            n(&c.runs_in_place),
            n(&c.runs_again),
            n(&c.ready_written),
            n(&c.beside),
            n(&c.beside_bytes) >> 10,
            n(&self.pieces.most),
            n(&self.pieces.over),
            n(&c.tables_reused),
            n(&c.words_reused),
            n(&c.spills_reused),
        ) + &format!(
            "; {} barriers with {} changes of layouts ({} at the beginning of a list, {} by a copy)",
            n(&c.barriers),
            n(&c.changes),
            n(&c.entered),
            n(&c.handed)
        ) + &self.corners.as_ref().map_or(String::new(), Corners::line)
    }
}

/// What a draw draws.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Work {
    Vertices { count: u32, instances: u32, first: u32 },
    Indices { count: u32, instances: u32, first: u32, base: i32 },
    Groups { count: u32 },
    /// Arguments the card reads at a title address: of [`Work::Vertices`], [`Work::Indices`] or [`Work::Groups`] (0, 1, 3).
    Indirect { kind: usize, address: u64 },
}

/// The pixel program that draws the lit windows of buildings far away.
const FAR_WINDOWS: u64 = 0xa09d_cf11_2c93_45a7;

/// Whether a draw waits for what dispatches wrote although the engine does not say so. One dispatch writes which windows far away are to be seen,
/// and how many, right before the draw whose arguments and shaders read both; the engine's own barriers do not cover that (windows stay white or
/// flash at night). Found by BUZZARDGTA, the wait by Obuk0: VODKA 0.9.0 (`larp-gpu`, #4360), GPL-3.0-or-later.
fn waits_for_windows(pixel: Option<u64>, work: Work) -> bool {
    pixel == Some(FAR_WINDOWS) && matches!(work, Work::Indirect { .. })
}

/// The program that sums up how bright the picture is. It reads what the dispatch before it wrote, and the engine asks for no wait: now and then the exposure
/// jumped. After Tequila 0.7.2 (`render/recorder.rs`, GPL-3.0-or-later). `DARNER_EXPOSURE_UAV_BARRIER=0`: as the engine asks.
const EXPOSURE_SUMS: u64 = 0x214c_ae4f_6e1e_f745;

fn exposure_waits() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        let v = std::env::var("DARNER_EXPOSURE_UAV_BARRIER").or_else(|_| std::env::var("LARP_EXPOSURE_UAV_BARRIER"));
        !v.is_ok_and(|v| v.trim() == "0")
    })
}

// Encode the unresolved state in the slot. Neither sentinel names a
// descriptor. Keeping a cell compact matters on every table rebuild.
const UNRESOLVED: u32 = NONE - 1;
const _: () = assert!(super::views::SLOTS <= UNRESOLVED);

/// Where a table's entry leads.
#[derive(Clone, Copy, Debug)]
struct Cell {
    /// The engine's record (0: nobody bound anything and the layout does not say what stands for it).
    record: u64,
    /// A heap slot, [`UNRESOLVED`] before lookup, or [`NONE`] for a resolved
    /// transient view that has no descriptor yet.
    slot: u32,
    /// The word with its short address, 0 where it has none (persistent records: ask their slot).
    short: u32,
    /// The card's address of its bytes (0: no bytes).
    va: u64,
}

const EMPTY: Cell = Cell { record: 0, slot: NULL, short: 0, va: 0 };

/// Which table words a cached entry of a table holds: the plan and stage whose special entries it was built for, the
/// title's slot and whether raw views carry their shift. (Of a table without such entries plan, stage and slot are 0.)
#[derive(Clone, Copy, PartialEq, Eq)]
struct WordsKey {
    packed: bool,
    plan: usize,
    stage: u32,
    slot: u8,
}

/// One of the engine's tables as it is bound now.
#[derive(Default)]
struct Table {
    /// What it was made from: the layout and the ready table's address.
    layout: usize,
    ready: u64,
    dirty: bool,
    /// The slot of the first record of a ready table; [`NONE`]: the cells say what is in it.
    run: u32,
    cells: Vec<Cell>,
    /// A number no other content has (0: there is no table).
    stamp: u64,
    /// Words written for it: for whose special entries, and where.
    words: Vec<(WordsKey, u64)>,
    /// Some of its entries are records in the engine's heap, which may change while a list is recorded.
    persistent_cells: bool,
    /// Runs of views that are of this table alone, for as long as it has its stamp.
    local: LocalRuns,
}

impl Table {
    /// There is no table here. (Its memory stays for the next one: layouts with a table and without one take turns all the time.)
    fn none(&mut self) {
        self.cells.clear();
        self.words.clear();
        *self = Table { dirty: true, run: NONE, cells: std::mem::take(&mut self.cells), words: std::mem::take(&mut self.words), ..Default::default() };
    }
}

/// A table rebuild gives it a new, never-repeated stamp. Most tables use
/// few distinct runs. Keep the first four here, so single-use tables do
/// not leave unreachable entries in the command list's hash map.
#[derive(Default)]
struct LocalRuns {
    stamp: u64,
    len: usize,
    entries: [(usize, (u32, u32)); 4],
}

/// A small two-way cache of immutable, frame-local upload offsets. The shader receives
/// the same words even when two different layouts happen to encode them alike.
/// Keep a CPU copy: the upload buffer is write-combined, never read it back here.
const SHORT_TABLE: usize = 16;
const UPLOAD_BUCKETS: usize = 256;
// Keep larger material tables out of the hot short-table cache. A separate
// 16 KiB of word storage covers 64 tables of up to 256 bytes each.
const WIDE_TABLE: usize = 64;
const WIDE_BUCKETS: usize = 64;

// Keep the 256-byte aligned CBV arena separate from the 16-byte aligned tables.
// Both refer to immutable slices in the current frame's pieces.
type Upload = SavedWords<SHORT_TABLE>;
type WideUpload = SavedWords<WIDE_TABLE>;
type Spill = SavedWords<64>;
const SPILL_BUCKETS: usize = 64;

/// Rebuilt material tables often have the same size and contents as the
/// previous draw. The hint names a cache entry, never a GPU offset. Validate
/// the complete entry even if a different length has since evicted it.
#[derive(Default)]
struct UploadHints {
    tables: [u8; 16],
    wide: [u8; 16],
    spills: [u8; 16],
}

impl UploadHints {
    #[inline]
    fn find<const N: usize>(hints: &mut [u8; 16], cache: &[SavedWords<N>], frame: u64, words: &[u32]) -> Result<u64, usize> {
        let hint = &mut hints[words.len() & 15];
        if let Some(entry) = cache.get(*hint as usize)
            && entry.matches(frame, words)
        {
            return Ok(entry.at);
        }
        let result = SavedWords::locate(cache, frame, words);
        *hint = result.0 as u8;
        result.1.ok_or(result.0)
    }
}

#[derive(Clone)]
struct SavedWords<const N: usize> {
    frame: u64,
    at: u64,
    len: usize,
    words: [u32; N],
}

impl<const N: usize> Default for SavedWords<N> {
    fn default() -> Self {
        Self { frame: 0, at: 0, len: 0, words: [0; N] }
    }
}

impl<const N: usize> SavedWords<N> {
    #[inline]
    fn bucket(words: &[u32]) -> usize {
        let mut sum = super::fast::Sum::default();
        words.hash(&mut sum);
        sum.finish() as usize % UPLOAD_BUCKETS
    }

    /// The bucket on a miss lets the caller publish a freshly allocated
    /// offset without hashing a large table a second time.
    #[cfg(test)]
    fn lookup(cache: &[Self], frame: u64, words: &[u32]) -> Result<u64, usize> {
        let (index, found) = Self::locate(cache, frame, words);
        found.ok_or(index)
    }

    #[inline]
    fn locate(cache: &[Self], frame: u64, words: &[u32]) -> (usize, Option<u64>) {
        debug_assert!(cache.len().is_power_of_two() && cache.len() <= UPLOAD_BUCKETS);
        let b = Self::bucket(words) & (cache.len() - 1);
        let entry = &cache[b];
        if entry.matches(frame, words) {
            return (b, Some(entry.at));
        }
        // Prefer the home bucket. Its opposite half can hold a colliding
        // immutable upload, but never trust just the hash or a stale frame.
        let other = b ^ (cache.len() >> 1);
        let spare = &cache[other];
        if spare.matches(frame, words) {
            return (other, Some(spare.at));
        }
        let free = if entry.frame == frame && entry.len != 0 && (spare.frame != frame || spare.len == 0) { other } else { b };
        (free, None)
    }

    /// A collision can only evict an entry. Neither the hash nor the table's
    /// original record addresses suffice to establish identity.
    #[inline]
    fn matches(&self, frame: u64, words: &[u32]) -> bool {
        self.frame == frame && self.len == words.len() && self.words[..self.len] == *words
    }

    #[inline]
    fn remember(&mut self, frame: u64, at: u64, words: &[u32]) {
        self.words[..words.len()].copy_from_slice(words);
        (self.frame, self.at, self.len) = (frame, at, words.len());
    }
}

/// Whether what is the same as before in the frame is taken again (`DARNER_PC_RENDER_REUSE=0`: words and runs of views are always put together anew).
fn reuses() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| !std::env::var("DARNER_PC_RENDER_REUSE").is_ok_and(|v| v.trim() == "0"))
}

/// What one kind of root arguments is set to in the list.
struct Set {
    signature: usize,
    system: bool,
    valid: u64,
    values: [u64; 64],
    /// The signature puts the two stages' word blocks first. Zero length means unset.
    lengths: [usize; 2],
    words: [[u32; 64]; 2],
}

impl Default for Set {
    fn default() -> Self {
        Set { signature: 0, system: false, valid: 0, values: [0; 64], lengths: [0; 2], words: [[0; 64]; 2] }
    }
}

impl Set {
    /// Another root signature is set: nothing of its arguments is.
    fn anew(&mut self, signature: usize) {
        (self.signature, self.system, self.valid, self.lengths) = (signature, false, 0, [0; 2]);
    }

    /// Root descriptors have no sentinel. A signature switch invalidates all
    /// bindings at once, without touching eight cache lines of old addresses.
    #[inline]
    fn update(&mut self, param: u32, value: u64) -> bool {
        let old = &mut self.values[param as usize];
        let bit = 1u64 << param;
        if self.valid & bit != 0 && *old == value {
            return false;
        }
        *old = value;
        self.valid |= bit;
        true
    }

    /// One contiguous write covers all changed root constants. A view can stay bound
    /// when identical, but any change needs a fresh, complete, immutable upload.
    #[inline]
    fn change(&mut self, at: WordsAt, words: &[u32]) -> std::ops::Range<usize> {
        let n = match at {
            WordsAt::Constants { param } | WordsAt::View { param } => param as usize,
        };
        let Some(len) = self.lengths.get_mut(n) else { return 0..words.len() };
        let kept = &mut self.words[n][..words.len()];
        if *len == words.len() {
            if *kept == *words {
                return 0..0;
            }
            if matches!(at, WordsAt::Constants { .. }) {
                let mut first = 0;
                let mut end = words.len();
                // At least one word differs, so neither scan can pass it.
                while kept[first] == words[first] {
                    first += 1;
                }
                while kept[end - 1] == words[end - 1] {
                    end -= 1;
                }
                kept[first..end].copy_from_slice(&words[first..end]);
                return first..end;
            }
        }
        *len = words.len();
        kept.copy_from_slice(words);
        0..words.len()
    }
}

#[derive(Clone, Copy)]
enum Kind {
    Constants,
    Shader,
    Unordered,
    Views,
}

/// The fixed state the list has.
#[derive(Default, PartialEq, Clone, Copy)]
struct Fixed {
    viewport: Option<[u32; 6]>,
    scissor_pass: Option<[i32; 4]>,
    scissor: Option<[i32; 4]>,
    blend: Option<[u32; 4]>,
    stencil: Option<u32>,
    bounds: Option<[u32; 2]>,
    topology: Option<i32>,
    index: Option<(u64, u32, bool)>,
}

impl Fixed {
    /// A pass and the bit-exact viewport determine the clipped rectangle.
    /// A changed pass may still clip to the very same rectangle.
    #[inline]
    fn clip(&mut self, viewport: [u32; 6], pass: [i32; 4]) -> Option<[i32; 4]> {
        if self.viewport == Some(viewport) && self.scissor_pass == Some(pass) {
            return None;
        }
        self.viewport = Some(viewport);
        self.scissor_pass = Some(pass);
        let [x, y, w, h, ..] = viewport.map(f32::from_bits);
        let next = engine::scissor(pass, [x, y, w, h]);
        (self.scissor.replace(next) != Some(next)).then_some(next)
    }
}

/// The compacted input streams bound on this list. IASetVertexBuffers only
/// writes its specified range. A draw using a shorter prefix leaves the tail
/// bound, and our indirect signatures never contain vertex-buffer arguments.
#[derive(Default)]
struct VertexBindings {
    views: [D3D12_VERTEX_BUFFER_VIEW; 16],
    bound: usize,
}

impl VertexBindings {
    /// Extend a single binding command to cover each change, including new slots.
    #[inline]
    fn update(&mut self, slot: usize, view: D3D12_VERTEX_BUFFER_VIEW, changed: &mut std::ops::Range<usize>) {
        debug_assert!(slot <= self.bound);
        if slot >= self.bound || self.views[slot] != view {
            self.bound = self.bound.max(slot + 1);
            self.views[slot] = view;
            if changed.start == changed.end {
                changed.start = slot;
            }
            changed.end = slot + 1;
        }
    }
}

/// See the module.
pub(crate) struct Recorder {
    r: Arc<Renderer>,
    ctx: usize,
    /// The engine's block of the context's queue.
    block: usize,
    compute_queue: bool,
    /// The engine's list `open` was begun for is closed, but its segment goes on: so does ours, which runs in front of the next one.
    loose: bool,
    open: Option<Open>,
    /// The engine's list that has ours run.
    token: usize,
    /// Our list's number and the calls written down of it ([`listing`]).
    number: u64,
    calls: u32,
    inbox: Arc<Inbox>,
    /// Room for what [`Self::barriers`] reads: empty between its calls.
    said: Vec<Said>,
    /// Something was recorded that is worth running.
    worked: bool,
    pub(crate) tracker: Tracker,
    tally: Tally,
    /// Graphics, compute.
    sets: [Set; 2],
    tables: [[Table; 4]; 2],
    /// What lies in the tables' buffer already, of this frame and this recorder.
    uploads: Box<[Upload]>,
    wide_uploads: Box<[WideUpload]>,
    spills: Box<[Spill]>,
    upload_hints: UploadHints,
    stamps: u64,
    fixed: Fixed,
    vertices: VertexBindings,
    state: usize,
    targets: Targets,
    /// The targets bound in the list are the context's (views and depth's sampled byte).
    targets_of: Option<([usize; 9], u32)>,
    bound: Vec<Bound>,
    /// The engine's pipeline record of the last draw, and the program of the API object in use.
    object: usize,
    program: Option<(usize, Arc<Program>)>,
    /// Local single-table non-persistent runs of views that overflowed a table's inline slots in this list.
    runs: RunMap,
    /// The runs of views copied in a frame, by the slots they were copied from: most draws with other tables show the same ones.
    copies: CopyRuns,
    /// How often textures went from under the views so far ([`Views::let_go_of`]): copies from before that may show one.
    went: u64,
    /// The frame in which the piece and the block of the ring were taken.
    frame: u64,
    /// Constants copied for this list, by the title's address and size: their places in the tables' buffer.
    beside: Map<(u64, u32), (u64, u64)>,
    /// Queries that have begun in this list.
    asking: Vec<Asking>,
    /// Our piece of the tables' buffer and our block of the ring, and what is used of them.
    piece: (u64, u64),
    ring: (u64, u32),
    /// What builds of structures work in.
    bench: Option<structures::Bench>,
    /// The picture the engine lays the light under skin over right now ([`rr`]).
    pub(super) skin: Option<Arc<Tex>>,
    /// A draw's own buffer view decoded by [`Self::look_up`], for [`Self::slot_of`] to write without decoding the record again.
    last_view: Option<(u64, BufferView)>,
    /// Words gathered for a table before they are copied into the tables' buffer.
    word_scratch: Vec<u32>,
    /// Draws of this list with vertex programs in the place of mesh programs ([`super::corners`]).
    front: Front,
    /// This list wrote memory that a following vertex-form draw's front list may read.
    wrote: bool,
    /// Whether the current draw needs `first_words` / `first_views` captured for its numbers compute program.
    wanted: bool,
    first_words: [u32; corners::WORDS],
    first_views: [u32; corners::VIEWS],
    first_addrs: [u64; corners::ADDRS],
}

/// Reads a `T` of the context.
macro_rules! ctx {
    ($s:expr, $at:expr) => {
        peek($s.ctx + $at)
    };
    ($s:expr, $at:expr, $t:ty) => {
        peek::<$t>($s.ctx + $at)
    };
}

/// See [`ctx`].
#[inline(always)]
fn peek<T: Copy>(place: usize) -> T {
    // SAFETY: a place in the context, whose thread we are on (every caller's promise).
    unsafe { get(place) }
}

#[path = "transfer.rs"]
mod transfer;
use transfer::{Asking, Queries, Uploads};
#[path = "structures.rs"]
mod structures;
#[path = "estimate.rs"]
pub(crate) mod estimate;
use estimate::{Estimate, Role};

impl Recorder {
    /// `compute_queue`: the context records for a compute queue.
    pub(crate) fn new(r: Arc<Renderer>, ctx: usize, compute_queue: bool, inbox: Arc<Inbox>) -> Result<Recorder, String> {
        Ok(Recorder {
            targets: Targets::new(&r.device)?,
            r,
            ctx,
            block: ctx + if compute_queue { engine::COMPUTE_BLOCK } else { engine::GRAPHICS_BLOCK },
            compute_queue,
            loose: false,
            open: None,
            token: 0,
            number: 0,
            calls: 0,
            inbox,
            said: Vec::new(),
            worked: false,
            tracker: Tracker::default(),
            tally: Tally::default(),
            sets: Default::default(),
            tables: Default::default(),
            uploads: vec![Upload::default(); UPLOAD_BUCKETS].into_boxed_slice(),
            wide_uploads: vec![WideUpload::default(); WIDE_BUCKETS].into_boxed_slice(),
            spills: vec![Spill::default(); SPILL_BUCKETS].into_boxed_slice(),
            upload_hints: UploadHints::default(),
            stamps: 0,
            fixed: Fixed::default(),
            vertices: VertexBindings::default(),
            state: 0,
            targets_of: None,
            bound: Vec::new(),
            object: 0,
            program: None,
            runs: Map::default(),
            copies: CopyRuns::default(),
            went: 0,
            frame: 0,
            beside: Map::default(),
            asking: Vec::new(),
            piece: (0, PIECE),
            ring: (0, BLOCK),
            bench: None,
            skin: None,
            last_view: None,
            word_scratch: Vec::new(),
            front: Front::default(),
            wrote: false,
            wanted: false,
            first_words: [0; corners::WORDS],
            first_views: [NULL; corners::VIEWS],
            first_addrs: [0; corners::ADDRS],
        })
    }

    pub(crate) fn renderer(&self) -> Arc<Renderer> {
        self.r.clone()
    }

    /// The same for the time of a call, without another count of it: all threads that record would change that count, in one line of the
    /// processor's cache, dozens of times a draw.
    #[inline(always)]
    pub(super) fn shared<'a>(&self) -> &'a Renderer {
        // SAFETY: `self.r` is there until the recorder is gone and never becomes another; nobody keeps this longer than the call it is asked in.
        unsafe { &*Arc::as_ptr(&self.r) }
    }

    /// The work recorded from here on is of this kind ([`clock`], [`crash`]).
    #[inline]
    pub(super) fn mark(&mut self, kind: u64, name: impl Fn() -> String) {
        self.crumb(&name);
        if let Some(clock) = clock::running()
            && let Some(open) = &mut self.open
        {
            clock.mark(open, kind, name);
        }
    }

    /// Says of what comes next what it is, for when the card stops at it ([`crash`]).
    #[inline]
    pub(super) fn crumb(&mut self, name: impl Fn() -> String) {
        if crash::on()
            && let Some(open) = &mut self.open
        {
            crash::mark(open, name());
        }
    }

    /// Gives in what was counted here.
    pub(super) fn tell(&mut self) {
        let c = std::mem::take(&mut self.tracker.counts);
        self.tally.barriers += c.emitted;
        self.tally.changes += c.textures;
        self.tally.entered += c.entered;
        self.tally.handed += c.handed;
        self.r.counts.take(&mut self.tally);
    }

    fn put<T>(&self, at: usize, value: T) {
        // SAFETY: a place in the context, whose thread we are on (every caller's promise).
        unsafe { ((self.ctx + at) as *mut T).write(value) }
    }

    /// Where the arguments of an indirect draw or dispatch lie: `offset` bytes into a buffer of the engine's.
    ///
    /// # Safety
    /// `buffer` is a buffer object of the engine's, alive for the call.
    pub(crate) unsafe fn arguments_in(&self, buffer: usize, offset: u32) -> u64 {
        // SAFETY: the caller's.
        unsafe { (self.r.engine.address_of)(buffer) + transfer::within(buffer) + u64::from(offset) }
    }

    /// The list, as long as one is open.
    fn list(&self) -> ID3D12GraphicsCommandList7 {
        self.open.as_ref().expect("a list is open").list.clone()
    }

    /// Opens a list of ours: the next thing the engine's list has its queue do ([`super::submit::Order`]). `false`: there is none to be had.
    ///
    /// # Safety
    /// This and every other `unsafe` function here: the recorder's context is one of the engine's, and this is the thread that records
    /// into it.
    pub(crate) unsafe fn begin(&mut self) -> bool {
        let r = self.shared();
        let list = self.block + block::LIST;
        let take = if self.compute_queue { r.engine.take_async } else { r.engine.take };
        // SAFETY: the caller's; the engine's own functions for a block of a context of its.
        unsafe {
            let token = get::<usize>(list);
            if self.open.is_some() {
                if self.loose && token != 0 {
                    (self.loose, self.token) = (false, token);
                }
                if token == self.token || self.loose {
                    return true;
                }
                // (The engine closed its list without telling us: a way out we do not know.)
                r.why("a list of the engine's went before ours was ended");
                self.end();
            }
            if get::<usize>(list) == 0 {
                take(self.block);
            }
            self.token = get::<usize>(list);
        }
        if self.token == 0 {
            r.why("no list of the engine's to run ours in front of");
            return false;
        }
        match r.lists.open(self.compute_queue) {
            Ok(mut open) => {
                self.number = listing::number();
                open.name = self.number;
                // SAFETY: a fresh list of ours; heaps that live as long as we do.
                unsafe { open.list.SetDescriptorHeaps(&r.views.heaps()) };
                work::begins(&open);
                self.open = Some(open);
            }
            Err(why) => {
                r.why(&why);
                return false;
            }
        }
        self.worked = false;
        self.front.clear();
        self.wrote = false;
        self.calls = 0;
        self.sets.iter_mut().for_each(|set| set.anew(0));
        self.fixed = Fixed::default();
        self.vertices.bound = 0;
        self.state = 0;
        self.targets_of = None;
        self.runs.clear();
        self.beside.clear();
        // What is left of a piece or a block goes with its frame: some frames on it is another recorder's. (Each of the engine's: a copy shows what a
        // view was then.)
        let frame = r.ends.all();
        if self.frame != frame {
            (self.frame, self.piece.1, self.ring.1) = (frame, PIECE, BLOCK);
            self.copies.clear();
        }
        if std::mem::replace(&mut self.went, r.views.went()) != self.went {
            self.copies.clear();
        }
        // (Runs noted with a table lie where they were put for the last list.)
        self.tables.iter_mut().flatten().for_each(|t| (t.dirty, t.local.len) = (true, 0));
        self.tracker.enter();
        true
    }

    /// The engine does something with its own list that ours need not end for; `closes`: it begins another one in the same segment. (The lists of a
    /// segment run one after the other, with nothing of others between.)
    pub(super) fn goes_on(&mut self, closes: bool) {
        self.loose |= closes && self.open.is_some();
    }

    /// Our list ends here, if one is open: it runs in front of the engine's list it was begun for.
    pub(crate) fn end(&mut self) {
        self.loose = false;
        let Some(mut open) = self.open.take() else { return };
        let r = self.shared();
        self.end_queries(&open.list);
        let read = self.tracker.leave();
        r.views.settle();
        if self.worked {
            if let Some(clock) = clock::running() {
                clock.mark(&mut open, clock::HOME, || "back to the layouts between lists".into());
            }
            self.tracker.emit(&open.list);
            if self.compute_queue {
                // (The frame's end is on the other queue, which this one need not have come to by then.)
                read.iter().for_each(|t| self.put_in_place(&open.list, t));
            } else {
                r.textures.wrote(read);
            }
            if listing::on() {
                // SAFETY: the list's end; everything went home.
                unsafe { listing::left(self.number, &open.list, &r.device, self.tracker.seen()) };
            }
            clock::closes(&mut open);
            work::ends(&open);
            // SAFETY: a list of ours, recorded on this thread.
            if let Err(e) = unsafe { open.list.Close() } {
                r.why(&format!("a list that does not close: {e}"));
                r.lists.waste(open);
                return;
            }
            if self.front.len() != 0 {
                open.ahead = self.list_ahead();
                if open.ahead.is_none() {
                    r.lists.waste(open);
                    return;
                }
            }
            self.tally.lists += 1;
            crash::sent(&mut open);
            r.lists.send(open, self.token);
        } else {
            self.tracker.forget();
            self.tally.wasted += 1;
            // SAFETY: as above.
            let _ = unsafe { open.list.Close() };
            r.lists.waste(open);
        }
        self.tell();
    }

    /// Records something of our own in a list by itself, with textures of ours at home for it. `false`: there is no list to be had.
    ///
    /// # Safety
    /// See [`Self::begin`].
    pub(crate) unsafe fn aside(&mut self, textures: &[Arc<Tex>], f: impl FnOnce(&ID3D12GraphicsCommandList7)) -> bool {
        self.end();
        // SAFETY: the caller's.
        if !unsafe { self.begin() } {
            return false;
        }
        textures.iter().for_each(|t| self.tracker.visit(t, Range::whole(t)));
        self.mark(clock::ASIDE, || "lists of our own".into());
        let list = self.list();
        self.tracker.emit(&list);
        match &mut self.open {
            Some(open) => clock::parts(clock::running(), open, || f(&list)),
            None => f(&list),
        }
        textures.iter().for_each(|t| self.tracker.after_visit(t, Range::whole(t)));
        self.tracker.memory();
        self.worked = true;
        self.end();
        true
    }

    /// The number of the list begun last ([`Open::name`]).
    pub(crate) fn last(&self) -> u64 {
        self.number
    }

    /// The engine's segment ended: what it said of textures is said anew.
    pub(crate) fn segment(&mut self) {
        self.end();
        self.tracker.segment();
        // (Between two segments a recorder keeps no texture alive.)
        self.bound.clear();
        self.skin = None;
        self.program = None;
        self.object = 0;
    }

    /// The bits raised for a draw or dispatch, after the passes that want to be called were; and those before that.
    ///
    /// The graphics context keeps two sets, one for its draws and one for its dispatches: what is raised counts for both, and each takes its
    /// own away. A compute queue's context has the raised bits alone.
    unsafe fn raised(&mut self, pipe: Pipe) -> (u64, u64) {
        const SETS: [(usize, u64); 2] = [(at::DRAW_BITS, engine::DRAW_MASK), (at::DISPATCH_BITS, engine::DISPATCH_MASK)];
        let pending: u64 = ctx!(self, at::PENDING);
        let own = usize::from(pipe == Pipe::Compute);
        let before = if pipe == Pipe::Async {
            pending
        } else {
            SETS.iter().for_each(|&(place, mask)| self.put(place, ctx!(self, place, u64) | pending & mask));
            self.put(at::PENDING, 0u64);
            ctx!(self, SETS[own].0)
        };
        let callback: usize = ctx!(self, at::CALLBACK);
        if before & engine::CALL_BACK != 0 && callback != 0 {
            let status: usize = ctx!(self, at::STATUS);
            // SAFETY: the context's status word, which the engine changes with locked instructions too; its callback, as it calls it.
            unsafe {
                let status = &*(status as *const std::sync::atomic::AtomicU32);
                status.fetch_add(0x400_0000, Relaxed);
                std::mem::transmute::<usize, extern "system" fn(usize, u64, usize)>(callback)(self.ctx, before, ctx!(self, at::CALLBACK_DATA));
                status.fetch_sub(0x400_0000, Relaxed);
            }
        }
        // With what the callback raised.
        let more: u64 = ctx!(self, at::PENDING);
        self.put(at::PENDING, 0u64);
        if pipe == Pipe::Async {
            return (before | more, before);
        }
        let ((mine, _), (others, mask)) = (SETS[own], SETS[1 - own]);
        let bits = ctx!(self, mine, u64) | more;
        self.put(mine, 0u64);
        self.put(others, ctx!(self, others, u64) | more & mask);
        (bits, before)
    }

    /// Notes which tables a pipe's bits say are others now.
    fn note_tables(&mut self, pipe: usize, bits: u64) {
        for (i, t) in self.tables[pipe].iter_mut().enumerate() {
            t.dirty |= bits & engine::table_bits(i) != 0;
        }
    }

    /// The engine's barriers that wait in the context: what they say of our textures.
    ///
    /// # Safety
    /// See [`Self::begin`].
    pub(crate) unsafe fn barriers(&mut self) {
        // SAFETY: the caller's.
        unsafe { self.inbox.collect(self.block, &mut self.said) };
        if self.said.is_empty() {
            return;
        }
        let mut said = std::mem::take(&mut self.said);
        for s in said.drain(..) {
            match s {
                Said::First { object, range, written } => self.first_use(object, range, written),
                Said::Texture { layouts, object, sub } => self.texture_barrier(layouts, object, sub),
                Said::Memory => self.tracker.memory(),
            }
        }
        self.said = said;
    }

    /// One texture barrier of the engine's: its layouts before and after, the texture, the part.
    pub(crate) fn texture_barrier(&mut self, layouts: [u32; 2], object: usize, sub: [u32; 6]) {
        const WRITTEN: u32 = 3;
        let [before, after] = layouts;
        // What a copy or shaders wrote, without a change of our layout to wait for it.
        if matches!(before, WRITTEN | 8 | 10) {
            self.tracker.memory();
        }
        if let Some(tex) = self.r.texture(object, after == WRITTEN) {
            // (Targets become ones when they are bound.)
            let target = matches!(after, 2 | 4);
            self.tracker.state(&tex, Range::of_barrier(sub, &tex), after == WRITTEN, self.open.is_some() && !target);
        }
    }

    /// The engine wants a texture in a state for the first time in its segment (`written`: shaders write it).
    pub(crate) fn first_use(&mut self, object: usize, range: [u16; 3], written: bool) {
        if let Some(tex) = self.r.texture(object, written) {
            self.tracker.state(&tex, Range::of_engine(range, &tex), written, self.open.is_some());
        }
    }

    /// Records a draw with the state in the context.
    ///
    /// # Safety
    /// See [`Self::begin`].
    pub(crate) unsafe fn draw(&mut self, work: Work) {
        // SAFETY: the caller's, all the way down.
        unsafe {
            if !self.begin() {
                return;
            }
            let (bits, before) = self.raised(Pipe::Graphics);
            if before & engine::SHARED != 0 {
                self.put(at::DISPATCH_BITS, ctx!(self, at::DISPATCH_BITS, u64) | engine::SHARED);
            }
            self.note_tables(0, bits);
            if bits & engine::TARGETS != 0 {
                self.targets_of = None;
            }
            self.put(at::WORKED, 1u8);
            self.barriers();
            let r = self.shared();
            let list = self.list();
            let Some((mut made, mut quad, mut form)) = self.graphics_program(bits, work) else {
                r.counts.left_out.fetch_add(1, Relaxed);
                self.write_down(Pipe::Graphics, "LEFT OUT (no pipeline)", None, None, None);
                return;
            };
            if let Err(why) = self.bind_targets(&list) {
                r.why(&why);
                r.counts.left_out.fetch_add(1, Relaxed);
                self.write_down(Pipe::Graphics, "LEFT OUT (targets)", None, None, None);
                return;
            }
            if (self.skin.is_some() || rr::on()) && self.skin_turns() {
                // (Ours went between: this draw begins a list of its own, which knows nothing yet.)
                let again = if self.begin() { self.graphics_program(bits, work) } else { None };
                let bound = again.is_some() && self.bind_targets(&self.list()).is_ok();
                let Some(again) = again.filter(|_| bound) else {
                    r.counts.left_out.fetch_add(1, Relaxed);
                    return;
                };
                (made, quad, form) = again;
            }
            if !matches!(form, Form::Itself) && self.wrote {
                if !self.divide() {
                    return;
                }
                if let Err(why) = self.bind_targets(&self.list()) {
                    r.why(&why);
                    r.counts.left_out.fetch_add(1, Relaxed);
                    self.write_down(Pipe::Graphics, "LEFT OUT (targets)", None, None, None);
                    return;
                }
            }
            let list = self.list();
            self.wanted = matches!(form, Form::Vertices(_));
            if self.wanted {
                (self.first_words, self.first_views, self.first_addrs) = ([0; corners::WORDS], [NULL; corners::VIEWS], [r.nothing.va; corners::ADDRS]);
            }
            self.mark_draw();
            let role = self.role();
            let mut fixed = self.fixed_state(&list, made, work);
            if role == Some(Role::MirrorSky) && fixed.is_some() && self.light_mirror(&list) {
                fixed = self.bind_targets(&list).ok().and_then(|()| self.fixed_state(&list, made, work));
            }
            let Some(work) = fixed else {
                r.counts.left_out.fetch_add(1, Relaxed);
                self.write_down(Pipe::Graphics, "LEFT OUT (state)", None, None, None);
                return;
            };
            if !self.arguments(&list, Pipe::Graphics, made, quad) {
                r.counts.left_out.fetch_add(1, Relaxed);
                self.write_down(Pipe::Graphics, "LEFT OUT (arguments)", None, None, None);
                return;
            }
            if waits_for_windows(self.hashes()[2], work) {
                self.tracker.memory();
            }
            self.tracker.emit(&list);
            let counted = if listing::on() { listing::count(&list) } else { None };
            let mut drawn = true;
            let began = slow::begins();
            match work {
                Work::Vertices { count, instances, first } => list.DrawInstanced(count, instances, first, 0),
                Work::Indices { count, instances, first, base } => list.DrawIndexedInstanced(count, instances, first, base, 0),
                Work::Groups { count } if matches!(form, Form::Quarters) => list.DispatchMesh(4, count, 1),
                Work::Groups { .. } | Work::Indirect { .. } if !matches!(form, Form::Itself) => drawn = self.draw_instead(&list, work, form),
                Work::Groups { count } => list.DispatchMesh(count, 1, 1),
                Work::Indirect { kind, address } => drawn = self.indirect(&list, kind, address),
            }
            slow::is_over(began, || format!("to draw with {} ({work:?})", made.past()));
            if let Some(n) = counted {
                listing::counted(&list, n);
            }
            if !drawn {
                return;
            }
            if listing::on() {
                let (what, from) = match work {
                    Work::Vertices { count, instances, first } => (format!("draw {count} x {instances} from {first}"), None),
                    Work::Indices { count, instances, first, base } => (format!("indexed {count} x {instances} from {first} base {base}"), None),
                    Work::Groups { count } => (format!("mesh {count}"), None),
                    Work::Indirect { kind, address } => (format!("{} at {address:#x}", ["draw", "indexed", "", "mesh"][kind]), Some((kind, address))),
                };
                self.write_down(Pipe::Graphics, &what, from, Some((made, quad)), counted);
            }
            if listing::watches() {
                self.tell_of_writes(Pipe::Graphics, made, &format!("{work:?}"));
            }
            self.worked = true;
            self.tally.draws += 1;
            if rr::on() {
                self.tell_of_rays(Pipe::Graphics);
            }
            if role == Some(Role::MirrorColours) {
                self.note_mirror(&made.plan);
            }
        }
    }

    /// What an entry of a table of the last draw or dispatch says, by the table's place among the root's parameters.
    ///
    /// # Safety
    /// See [`Self::begin`]; nothing of the engine's ran since that draw.
    pub(super) unsafe fn says(&mut self, pipe: Pipe, slot: u8, entry: u32) -> Option<Says> {
        // SAFETY: the caller's.
        unsafe {
            let i = pipe.roots(self.ctx)?.table_at(slot)?;
            let record = self.cell(usize::from(pipe != Pipe::Graphics), i, entry).record;
            if record == 0 { None } else { self.r.views.read(record) }
        }
    }

    /// The bytes such an entry shows, whatever its kind: the title's address, and how many.
    ///
    /// # Safety
    /// As [`Self::says`].
    pub(super) unsafe fn bytes_said(&mut self, pipe: Pipe, slot: u8, entry: u32) -> Option<(u64, u64)> {
        // SAFETY: the caller's.
        unsafe {
            let i = pipe.roots(self.ctx)?.table_at(slot)?;
            let record = self.cell(usize::from(pipe != Pipe::Graphics), i, entry).record;
            if record == 0 { None } else { self.r.views.bytes_shown(record) }
        }
    }

    /// The structure for rays such an entry names (the card's address).
    ///
    /// # Safety
    /// As [`Self::says`].
    pub(super) unsafe fn structure_said(&mut self, pipe: Pipe, slot: u8, entry: u32) -> Option<u64> {
        // SAFETY: the caller's.
        unsafe {
            let i = pipe.roots(self.ctx)?.table_at(slot)?;
            self.structure_named(usize::from(pipe != Pipe::Graphics), i, entry)
        }
    }

    /// The programs of the last draw or dispatch: compute, vertex, pixel.
    pub(super) fn hashes(&self) -> [Option<u64>; 3] {
        self.program.as_ref().map_or([None; 3], |(_, p)| p.hashes())
    }

    /// The first target that is bound for colours.
    pub(super) fn bound_colour(&self) -> Option<Arc<Tex>> {
        self.bound.iter().map(|b| &b.tex).find(|t| !t.depth()).cloned()
    }

    /// Before a draw whose program and targets are known: does the light under skin begin or end with it? Whether ours was recorded for that.
    unsafe fn skin_turns(&mut self) -> bool {
        // SAFETY: the caller's.
        unsafe {
            if self.skin.is_some() && !rr::scatters(self.hashes()[2]) { self.skin_is_over() } else { self.skin_begins() }
        }
    }

    /// The depth texture that is bound.
    pub(super) fn bound_depth(&self) -> Option<Arc<Tex>> {
        self.bound.iter().map(|b| &b.tex).find(|t| t.depth()).cloned()
    }

    /// The engine's context.
    pub(super) fn ctx(&self) -> usize {
        self.ctx
    }

    /// Records a dispatch with the state in the context; `indirect`: the card reads the numbers of groups at a title address.
    ///
    /// # Safety
    /// See [`Self::begin`].
    pub(crate) unsafe fn dispatch(&mut self, groups: [u32; 3], indirect: Option<u64>) {
        // SAFETY: the caller's, all the way down.
        unsafe {
            if self.skin.is_some() {
                self.skin_is_over();
            }
            if !self.begin() {
                return;
            }
            let pipe = if self.compute_queue { Pipe::Async } else { Pipe::Compute };
            let (bits, before) = self.raised(pipe);
            if pipe == Pipe::Compute && before & engine::SHARED != 0 {
                self.put(at::DRAW_BITS, ctx!(self, at::DRAW_BITS, u64) | engine::SHARED);
            }
            self.note_tables(1, bits);
            self.put(at::WORKED, 1u8);
            self.barriers();
            let r = self.shared();
            let program: usize = ctx!(self, at::PROGRAM);
            // (A program whose pipeline the engine has not made yet has another number there.)
            let object = if program == 0 || get::<u64>(program + 0x50) & 0x300_0000_0000_0000 == 0x200_0000_0000_0000 { 0 } else { get::<usize>(program + 0x120) };
            let made = self.program_of(object).and_then(|p| r.programs.ready(p, false));
            let Some(made) = made else {
                r.counts.left_out.fetch_add(1, Relaxed);
                self.write_down(pipe, "LEFT OUT (no pipeline)", None, None, None);
                return;
            };
            let list = self.list();
            if clock::running().is_some() || crash::on() {
                let names = self.program.as_ref().map(|(_, p)| p.names()).unwrap_or_default();
                self.mark(object as u64, || names.clone());
            }
            if !self.arguments(&list, pipe, made, 0) {
                r.counts.left_out.fetch_add(1, Relaxed);
                self.write_down(pipe, "LEFT OUT (arguments)", None, None, None);
                return;
            }
            if self.hashes()[0] == Some(EXPOSURE_SUMS) && exposure_waits() {
                self.tracker.memory();
            }
            self.tracker.emit(&list);
            self.wrote = true;
            let role = self.role();
            if role == Some(Role::Misses) && self.misses_nothing(pipe) {
                self.reflect_nothing(&list, pipe);
                self.worked = true;
                r.counts.left_out.fetch_add(1, Relaxed);
                self.write_down(pipe, "LEFT OUT (no rays)", None, None, None);
                return;
            }
            let began = slow::begins();
            match indirect {
                None => list.Dispatch(groups[0], groups[1], groups[2]),
                Some(address) => {
                    if !self.indirect(&list, 2, address) {
                        return;
                    }
                }
            }
            slow::is_over(began, || format!("to dispatch {} ({pipe:?}, {indirect:x?})", made.past()));
            if many::OURS.counts() {
                let program = self.program.as_ref().map(|(_, p)| p);
                many::OURS.takes(object, indirect.is_none().then_some(groups), || program.map(|p| p.names()).unwrap_or_default());
            }
            if listing::on() {
                let what = indirect.map_or_else(|| format!("dispatch {} {} {}", groups[0], groups[1], groups[2]), |a| format!("dispatch at {a:#x}"));
                self.write_down(pipe, &what, indirect.map(|a| (2, a)), Some((made, 0)), None);
            }
            if listing::watches() {
                self.tell_of_writes(pipe, made, &format!("{groups:?} {indirect:x?}"));
            }
            self.worked = true;
            self.tally.dispatches += 1;
            if rr::on() {
                self.tell_of_rays(pipe);
            }
            if let Some(role) = role {
                self.follow(&list, pipe, &made.plan, role);
            }
            if rr::on() {
                self.even_out(pipe);
                self.own_rays(pipe);
            }
            self.smooth(pipe);
        }
    }

    /// The work of a draw begins: into these targets, and by these programs if that is asked for.
    fn mark_draw(&mut self) {
        if crash::on() {
            let names = self.program.as_ref().map(|(_, p)| p.names()).unwrap_or_default();
            self.crumb(|| format!("draw {names}"));
        }
        if let Some(clock) = clock::running()
            && let Some(open) = &mut self.open
        {
            let mut kind = DefaultHasher::new();
            let by_program = clock::wanted() > 1;
            (self.targets_of, by_program.then_some(self.object)).hash(&mut kind);
            let (bound, program) = (&self.bound, &self.program);
            clock.mark(open, kind.finish() | 1 << 63, || {
                let to: Vec<String> = bound.iter().map(|b| b.says()).collect();
                let names = program.as_ref().filter(|_| by_program).map(|(_, p)| p.names()).unwrap_or_default();
                format!("draws {names} to [{}]", to.join(" "))
            });
        }
    }

    unsafe fn indirect(&mut self, list: &ID3D12GraphicsCommandList7, kind: usize, address: u64) -> bool {
        let r = self.shared();
        let address = r.space.title_address(address);
        self.reach("arguments of the card's", address, 20);
        let Some((buffer, at)) = r.space.place(address) else {
            r.why("arguments of the card's outside the space");
            return false;
        };
        if crash::on()
            && let Some(open) = &mut self.open
        {
            // SAFETY: the list being recorded and a live buffer.
            unsafe { crash::sized(open, kind, &buffer, at) };
        }
        // SAFETY: a live buffer, a signature of ours; the caller's list.
        unsafe { list.ExecuteIndirect(&r.signatures[kind], 1, buffer, at, None, 0) };
        self.tally.indirect += 1;
        true
    }

    /// Sees to it that memory stands behind bytes named by an address alone.
    fn reach(&self, who: &'static str, address: u64, len: u64) {
        if address != 0 && !self.r.space.backed(address, len) {
            if let Err(why) = self.r.space.show(address, len, Wants::Always(who)) {
                self.r.why_of(&format!("an address without memory: {}", why.split(" at ").next().unwrap_or(&why)), || why.clone());
            }
        }
    }

    /// The program of an API object.
    /// Writes a call down, if the frame is ([`listing`]): just behind the call.
    ///
    /// # Safety
    /// As [`Self::draw`].
    unsafe fn write_down(&mut self, pipe: Pipe, call: &str, from: Option<(usize, u64)>, made: Option<(&Made, u32)>, counted: Option<u32>) {
        if !listing::on() {
            return;
        }
        let r = self.shared();
        let list = self.list();
        let mut what = format!(
            "{} {:x} {} {call}",
            match pipe {
                Pipe::Graphics => "G",
                Pipe::Compute => "C",
                Pipe::Async => "A",
            },
            self.ctx,
            self.program.as_ref().map_or_else(|| "?".to_owned(), |(_, p)| p.names()),
        );
        if pipe == Pipe::Graphics {
            let to: Vec<String> = self.bound.iter().map(|b| b.says()).collect();
            what.push_str(&format!(" TO [{}]", to.join(" ")));
        }
        // SAFETY: the caller's.
        unsafe {
            if let (Some((made, quad)), Some(roots)) = (made, pipe.roots(self.ctx)) {
                if pipe == Pipe::Graphics && quad != 0xf {
                    what.push_str(&format!(" QUAD {quad:x}"));
                }
                let n = usize::from(pipe != Pipe::Graphics);
                let (_, _, shader, unordered) = pipe.values();
                let plan = made.plan.clone();
                let looked = self.program.as_ref().is_some_and(|(_, p)| listing::wanted(&p.names()));
                let mut bytes = String::new();
                if looked {
                    for stage in &plan.stages {
                        let views = [("t", &stage.srvs), ("u", &stage.uavs)];
                        let views = views.iter().flat_map(|(l, runs)| runs.iter().flat_map(|run| &run.views).map(move |(_, v)| (*l, v.slot, v.entry)));
                        let plain = stage.cbvs.iter().map(|v| ("b", v.slot, v.entry)).chain(stage.raw_srvs.iter().map(|v| ("r", v.slot, v.entry)));
                        for (letter, slot, entry) in plain.chain(views) {
                            let Some(i) = roots.table_at(slot) else { continue };
                            let record = self.cell(n, i, entry).record;
                            if let Some((address, len)) = r.views.bytes_shown(record) {
                                bytes.push_str(&format!("{letter}{slot}.{entry} at {address:#x}, {len:#x} bytes\n"));
                                bytes.push_str(&r.bytes_at(address, len));
                            }
                        }
                        for (letter, all, (first, count), values) in [("T", &stage.root_srvs, roots.shader, shader), ("U", &stage.root_uavs, roots.unordered, unordered)] {
                            for v in all {
                                let i = v.slot.wrapping_sub(first);
                                let address = if i < count { r.space.title_address(ctx!(self, values + 8 * usize::from(i))) } else { 0 };
                                bytes.push_str(&format!("{letter}{} at {address:#x}\n", v.slot));
                                bytes.push_str(&r.bytes_at(address, LOOKED));
                            }
                        }
                    }
                }
                for stage in &plan.stages {
                    for v in &stage.cbvs {
                        what.push_str(&format!(" b{}.{}={}", v.slot, v.entry, self.of_entry(n, &roots, v.slot, v.entry)));
                    }
                    for v in &stage.raw_srvs {
                        what.push_str(&format!(" r{}.{}={}", v.slot, v.entry, self.of_entry(n, &roots, v.slot, v.entry)));
                    }
                    for (letter, runs) in [("t", &stage.srvs), ("u", &stage.uavs)] {
                        for (_, v) in runs.iter().flat_map(|run| &run.views) {
                            what.push_str(&format!(" {letter}{}.{}={}", v.slot, v.entry, self.of_entry(n, &roots, v.slot, v.entry)));
                        }
                    }
                    for (letter, all, (first, count), values) in [("T", &stage.root_srvs, roots.shader, shader), ("U", &stage.root_uavs, roots.unordered, unordered)] {
                        for v in all {
                            let i = v.slot.wrapping_sub(first);
                            let address = if i < count { r.space.title_address(ctx!(self, values + 8 * usize::from(i))) } else { 0 };
                            what.push_str(&format!(" {letter}{}={address:#x}", v.slot));
                        }
                    }
                    for s in &stage.structures {
                        let at = roots.table_at(s.slot).and_then(|i| self.structure_named(n, i, s.entry)).unwrap_or(0);
                        what.push_str(&format!(" S{}.{}={at:#x}", s.slot, s.entry));
                    }
                }
                // (What a program takes by its number alone, which hand-written ones do: whether it reads or writes there only it knows.)
                for &(slot, entry) in &plan.slot_entries {
                    what.push_str(&format!(" n{slot}.{entry}={}", self.of_entry(n, &roots, slot, entry)));
                }
                if looked {
                    let from: Vec<String> = super::hooks::base().map(engine::callers).unwrap_or_default().iter().map(|at| format!("+{at:x}")).collect();
                    listing::look(&format!("{}.{} {what}\ncalled from {}", self.number, self.calls, from.join(" < ")), &bytes);
                    // Its buffers whole, as they are behind it.
                    let names: String = self.program.as_ref().map(|(_, p)| p.names()).unwrap_or_default().split_whitespace().collect::<Vec<_>>().join("+");
                    for stage in &plan.stages {
                        for (letter, runs) in [("t", &stage.srvs), ("u", &stage.uavs)] {
                            for (_, v) in runs.iter().flat_map(|run| &run.views) {
                                let Some(i) = roots.table_at(v.slot) else { continue };
                                let record = self.cell(n, i, v.entry).record;
                                if let Some((address, len)) = r.views.bytes_shown(record)
                                    && let Some((buffer, at)) = r.space.place(address)
                                {
                                    listing::keep(&list, &r.device, format!("-{names}-{letter}{}.{}.buf", v.slot, v.entry), buffer, at, len);
                                }
                            }
                        }
                    }
                }
            }
            let place = from.and_then(|(kind, address)| r.space.place(r.space.title_address(address)).map(|(b, at)| (kind, b, at)));
            listing::say(self.number, self.calls, what, &list, place, counted);
        }
        self.calls += 1;
    }

    /// Writes down what is neither a draw nor a dispatch.
    fn note(&mut self, what: impl FnOnce() -> String) {
        if listing::on() {
            let list = self.list();
            // SAFETY: the list that is open.
            unsafe { listing::say(self.number, self.calls, format!("- {:x} {}", self.ctx, what()), &list, None, None) };
            self.calls += 1;
        }
    }

    /// Has it logged when the call just recorded writes a texture somebody watches ([`listing::watches`]), or names one by its number alone.
    ///
    /// # Safety
    /// As [`Self::draw`].
    unsafe fn tell_of_writes(&mut self, pipe: Pipe, made: &Made, call: &str) {
        let mut all: Vec<(u32, String)> = Vec::new();
        if pipe == Pipe::Graphics {
            all.extend(self.bound.iter().map(|b| (b.tex.id, "drawn into".to_owned())));
        }
        // SAFETY: the caller's.
        unsafe {
            let Some(roots) = pipe.roots(self.ctx) else { return };
            let n = usize::from(pipe != Pipe::Graphics);
            let plan = made.plan.clone();
            let views = plan.stages.iter().flat_map(|s| &s.uavs).flat_map(|run| &run.views).map(|(_, v)| (v.slot, v.entry, "u"));
            for (slot, entry, how) in views.chain(plan.slot_entries.iter().map(|&(slot, entry)| (slot, entry, "n"))) {
                let says = self.of_entry(n, &roots, slot, entry);
                let number = says.strip_prefix("tex").and_then(|t| t.split(|c: char| !c.is_ascii_digit()).next()?.parse().ok());
                all.extend(number.map(|id| (id, format!("{how}{slot}.{entry}"))));
            }
        }
        let names = || self.program.as_ref().map_or_else(|| "?".to_owned(), |(_, p)| p.names());
        for (id, how) in all.iter().filter(|(id, _)| listing::watched(*id)) {
            tracing::info!("PC renderer: watched: tex{id} {how} in frame {} by {} {call} (list {})", self.r.space.frames(), names(), self.number);
        }
    }

    /// What an entry of a table shows, for people.
    unsafe fn of_entry(&mut self, n: usize, roots: &Roots, slot: u8, entry: u32) -> String {
        let Some(i) = roots.table_at(slot) else { return "no table".into() };
        // SAFETY: the caller's: the record is the engine's, bound now.
        unsafe {
            let c = self.cell(n, i, entry);
            let mut says = self.r.of_record(c.record);
            // (What our slot really shows, where that is not what the record says.)
            if let Some(shown) = self.r.views.shown(c.slot)
                && !says.starts_with(&shown)
            {
                says.push_str(&format!("~{shown}"));
            }
            says
        }
    }

    /// The program of an object of the engine's API. The recorder holds it until the next one is asked for or the segment ends; nobody keeps what
    /// this gives longer than that (another count of it would be another line the threads fight over, see [`Self::shared`]).
    fn program_of<'a>(&mut self, object: usize) -> Option<&'a Program> {
        // SAFETY: as said: `self.program` holds it meanwhile.
        let of = |p: &Arc<Program>| unsafe { &*Arc::as_ptr(p) };
        if object == 0 {
            self.r.counts.not_made.fetch_add(1, Relaxed);
            return None;
        }
        if let Some((o, p)) = &self.program
            && *o == object
        {
            return Some(of(p));
        }
        match self.r.programs.of(object) {
            Some(p) => {
                let (_, p) = self.program.insert((object, p));
                Some(of(p))
            }
            None => {
                self.r.why("a pipeline object nobody described");
                None
            }
        }
    }

    /// The pipeline of the next draw, and its quad mask. (For how long: see [`Self::program_of`].)
    unsafe fn graphics_program<'a>(&mut self, bits: u64, work: Work) -> Option<(&'a Made, u32, Form<'a>)> {
        // SAFETY: the caller's.
        unsafe {
            let r = self.shared();
            let object = r.engine.graphics_pipeline(self.ctx, bits, self.object);
            self.object = object;
            if object == 0 {
                self.program_of(0)?;
            }
            if ctx!(self, at::PIPELINE_WAIT, u8) == 1 {
                // The engine waits here for its own thread that makes the object.
                while get::<i8>(object + 0x1d) >= 0 && ctx!(self, at::PIPELINE_WAIT, u8) != 0 {
                    std::thread::yield_now();
                }
            }
            let p = self.program_of(get::<usize>(object + 0x38))?;
            let quad = engine::quad_pixels(ctx!(self, at::QUAD_MASK), p.samples, p.sample_mask);
            if quad == Some(0) {
                r.counts.masked.fetch_add(1, Relaxed);
                return None;
            }
            let (made, form) = self.as_vertices(p, work, quad.is_some()).or_else(|| r.programs.ready(p, quad.is_some()).map(|m| (&**m, Form::Itself)))?;
            Some((made, quad.unwrap_or(0xf), form))
        }
    }

    /// What a mesh draw is drawn with instead ([`super::corners`]), if this one can be.
    fn as_vertices<'a>(&mut self, program: &'a Program, work: Work, quad: bool) -> Option<(&'a Made, Form<'a>)> {
        let r = self.shared();
        let corners = r.corners.as_ref()?;
        if !program.has_vertex_form() {
            return None;
        }
        let why = 'why: {
            match work {
                _ if self.compute_queue => break 'why corners::Kept::Other,
                Work::Indirect { kind: 3, .. } => {}
                Work::Groups { count } if count <= corners::GROUPS => {}
                Work::Groups { .. } => break 'why corners::Kept::Groups,
                _ => break 'why corners::Kept::Other,
            }
            if corners.off() {
                break 'why corners::Kept::Ring;
            }
            if !self.wrote && (corners.full(&self.front) || !corners.reserve(&mut self.front)) {
                self.wrote = true;
            }
            if self.wrote && !self.asking.is_empty() {
                break 'why corners::Kept::Query;
            }
            let Some((made, form)) = r.programs.vertex(program, quad) else { break 'why corners::Kept::Pipeline };
            if matches!(form, Form::Vertices(_)) && made.plan.stages.first().is_some_and(|s| s.words.as_ref().is_some_and(|w| w.count as usize > corners::WORDS)) {
                break 'why corners::Kept::Words;
            }
            return Some((made, form));
        };
        corners.kept(why);
        None
    }

    /// Ends this list and begins another so the front list for a vertex-form draw runs behind what this list wrote.
    unsafe fn divide(&mut self) -> bool {
        self.end();
        // SAFETY: the caller's.
        if !unsafe { self.begin() } {
            return false;
        }
        if let Some(corners) = &self.shared().corners {
            corners.counts.divided.fetch_add(1, Relaxed);
        }
        true
    }

    /// Draws groups of the card's with a vertex program or a mesh program in quarters ([`super::corners`]).
    unsafe fn draw_instead(&mut self, list: &ID3D12GraphicsCommandList7, work: Work, form: Form<'_>) -> bool {
        const TRIANGLES: i32 = 4;
        let r = self.shared();
        let Some(corners) = r.corners.as_ref() else { return false };
        let (base, at) = match work {
            Work::Indirect { address, .. } => {
                let from = r.space.title_address(address);
                self.reach("arguments of the card's", from, 12);
                let Some((_, at)) = r.space.place(from) else {
                    r.why("arguments of the card's outside the space");
                    return false;
                };
                (r.space.va(from) - at, at as u32)
            }
            Work::Groups { count } => {
                let (place, to) = self.room(12, 4);
                // SAFETY: so much room.
                unsafe { to.cast::<[u32; 3]>().write_unaligned([count, 1, 1]) };
                (r.views.tables.va, place as u32)
            }
            _ => return false,
        };
        let program = if let Form::Vertices(numbers) = form { std::ptr::from_ref(numbers) } else { std::ptr::null() };
        let draw = Draw { base, at, program, words: self.first_words, views: self.first_views, addrs: self.first_addrs };
        if program.is_null() {
            // SAFETY: the caller's.
            unsafe { corners.draw(list, &r.signatures[3], &mut self.front, draw) };
            self.tally.indirect += 1;
            return true;
        }
        let (va, bytes) = corners.numbers();
        // SAFETY: the caller's; plain settings on a list of ours, and memory of the pool.
        unsafe {
            if self.fixed.topology != Some(TRIANGLES) {
                self.fixed.topology = Some(TRIANGLES);
                list.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY(TRIANGLES));
            }
            if self.fixed.index != Some((va, bytes, true)) {
                self.fixed.index = Some((va, bytes, true));
                list.IASetIndexBuffer(Some(&D3D12_INDEX_BUFFER_VIEW { BufferLocation: va, SizeInBytes: bytes, Format: DXGI_FORMAT_R32_UINT }));
            }
            corners.draw(list, &r.signatures[1], &mut self.front, draw);
        }
        self.tally.indirect += 1;
        true
    }

    /// The list in front of this one: arguments and numbers of corners for its draws with vertex programs.
    fn list_ahead(&mut self) -> Option<Box<Open>> {
        let r = self.shared();
        let corners = r.corners.as_ref()?;
        let mut open = match r.lists.open(false) {
            Ok(open) => open,
            Err(why) => {
                r.why(&why);
                return None;
            }
        };
        if let Some(clock) = clock::running() {
            clock.mark(&mut open, clock::CORNERS, || "numbers of corners for vertex programs".into());
        }
        let mut front = std::mem::take(&mut self.front);
        // SAFETY: a fresh list of ours, recorded on this thread; heaps, signatures and memory that live as long as we do.
        let closed = unsafe {
            open.list.SetDescriptorHeaps(&r.views.heaps());
            corners.record(&open.list, &mut front, &r.views, &r.signatures[2], |bytes| {
                let (at, to) = self.room(bytes, 16);
                (r.views.tables.va + at, to)
            });
            clock::closes(&mut open);
            open.list.Close()
        };
        front.clear();
        self.front = front;
        if let Err(e) = closed {
            r.why(&format!("a list of numbers of corners that does not close: {e}"));
            r.lists.waste(open);
            return None;
        }
        Some(Box::new(open))
    }

    /// Binds the context's targets, in their layouts.
    pub(crate) unsafe fn bind_targets(&mut self, list: &ID3D12GraphicsCommandList7) -> Result<(), String> {
        let r = self.shared();
        let count = ctx!(self, at::TARGET_COUNT, u32).min(8);
        let mut views = [0usize; 9];
        let mut colours = 0;
        for (i, v) in views.iter_mut().enumerate().take(count as usize) {
            *v = ctx!(self, at::TARGETS + 8 * i);
            if *v == 0 {
                break;
            }
            colours += 1;
        }
        views[8] = ctx!(self, at::DEPTH);
        if self.targets_of != Some((views, colours)) {
            self.targets_of = None;
            self.targets.room();
            self.bound.clear();
            let mut handles = [D3D12_CPU_DESCRIPTOR_HANDLE::default(); 8];
            let mut formats = [0; 8];
            for (i, h) in handles.iter_mut().enumerate().take(colours as usize) {
                // SAFETY: a target view the engine has bound.
                let (tex, t) = unsafe { self.targets.get(&r.textures, views[i], false) }?;
                *h = t.at;
                formats[i] = t.format();
                if colours == 1 {
                    super::laid::drawn_into(&tex.title);
                }
                self.bound.extend(t.with(&tex));
            }
            let depth = match views[8] {
                0 => None,
                v => {
                    // SAFETY: as above.
                    let (tex, t) = unsafe { self.targets.get(&r.textures, v, true) }?;
                    self.bound.extend(t.with(&tex));
                    Some(t.at)
                }
            };
            // SAFETY: descriptors of our own heaps, read during the call.
            unsafe {
                list.OMSetRenderTargets(colours, (colours != 0).then_some(handles.as_ptr()), false, depth.as_ref().map(std::ptr::from_ref));
            }
            self.targets_of = Some((views, colours));
            if rr::on() {
                rr::targets(&formats[..colours as usize], &self.bound, r.space.frames());
            }
        }
        self.tracker.bind(&self.bound);
        Ok(())
    }

    /// The viewport, scissor, factors, vertex and index buffers and the topology of a draw; the draw as the card has to make it.
    unsafe fn fixed_state(&mut self, list: &ID3D12GraphicsCommandList7, made: &Made, work: Work) -> Option<Work> {
        let r = self.shared();
        // SAFETY: the caller's; plain settings on a list of ours, with values on our stack.
        unsafe {
            let viewport: [u32; 6] = ctx!(self, at::VIEWPORT);
            if self.fixed.viewport != Some(viewport) {
                let [x, y, w, h, from, to] = viewport.map(f32::from_bits);
                list.RSSetViewports(&[D3D12_VIEWPORT { TopLeftX: x, TopLeftY: y, Width: w, Height: h, MinDepth: from, MaxDepth: to }]);
            }
            if let Some(scissor) = self.fixed.clip(viewport, ctx!(self, at::SCISSOR)) {
                let [left, top, right, bottom] = scissor;
                list.RSSetScissorRects(&[RECT { left, top, right, bottom }]);
            }
            let blend: [u32; 4] = ctx!(self, at::BLEND_FACTOR);
            if self.fixed.blend != Some(blend) {
                self.fixed.blend = Some(blend);
                list.OMSetBlendFactor(Some(&blend.map(f32::from_bits)));
            }
            let stencil = ctx!(self, at::STENCIL, u32) & 0xff;
            if self.fixed.stencil != Some(stencil) {
                self.fixed.stencil = Some(stencil);
                list.OMSetStencilRef(stencil);
            }
            let bounds = r.engine.depth_bounds(self.ctx).map(f32::to_bits);
            if self.fixed.bounds != Some(bounds) {
                self.fixed.bounds = Some(bounds);
                list.OMSetDepthBounds(f32::from_bits(bounds[0]), f32::from_bits(bounds[1]));
            }
            if let Work::Groups { .. } | Work::Indirect { kind: 3, .. } = work {
                return Some(work);
            }
            self.vertex_buffers(list);
            let topology: u8 = ctx!(self, at::TOPOLOGY);
            let (card, work) = match (topology, work) {
                (engine::RECTANGLES, w) => (4, rectangles(made.rectangles, w).or_else(|| why(&r, "rectangles drawn in a way we cannot"))?),
                (engine::FAN | engine::QUADS, Work::Vertices { count, instances, first }) => {
                    let (object, count) =
                        if topology == engine::FAN { (r.engine.fan_indices, (count * 3).saturating_sub(6)) } else { (r.engine.quad_indices, count * 6 / 4) };
                    self.index_buffer(list, get::<usize>(object));
                    (4, Work::Indices { count, instances, first: 0, base: first as i32 })
                }
                (engine::FAN | engine::QUADS, _) => why(&r, "fans or quads with indices of their own")?,
                (1..=5, w) => (i32::from(topology), w),
                _ => why(&r, &format!("topology {topology}"))?,
            };
            if self.fixed.topology != Some(card) {
                self.fixed.topology = Some(card);
                list.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY(card));
            }
            if matches!(work, Work::Indices { .. } | Work::Indirect { kind: 1, .. }) && !matches!(topology, engine::FAN | engine::QUADS) {
                self.index_buffer(list, ctx!(self, at::INDEX));
            }
            Some(work)
        }
    }

    unsafe fn index_buffer(&mut self, list: &ID3D12GraphicsCommandList7, object: usize) {
        // SAFETY: the caller's: an index buffer object of the engine's, or none.
        unsafe {
            let set = if object == 0 {
                (0, 0, false)
            } else {
                let (address, count, stride) = (get::<u64>(object + 0x38), get::<u32>(object + 8), u32::from(get::<u16>(object + 0xc)) & 0xfff);
                let address = self.r.space.title_address(address);
                self.reach("indices", address, u64::from(count) * u64::from(stride));
                (self.r.space.va(address), count * stride, stride == 4)
            };
            if self.fixed.index != Some(set) {
                self.fixed.index = Some(set);
                let view = D3D12_INDEX_BUFFER_VIEW {
                    BufferLocation: set.0,
                    SizeInBytes: set.1,
                    Format: if set.2 { DXGI_FORMAT_R32_UINT } else { DXGI_FORMAT_R16_UINT },
                };
                list.IASetIndexBuffer((set.0 != 0).then_some(&raw const view));
            }
        }
    }

    unsafe fn vertex_buffers(&mut self, list: &ID3D12GraphicsCommandList7) {
        let count = ctx!(self, at::VERTEX_COUNT, u32).min(16) as usize;
        let mut changed = 0..0;
        let mut n = 0;
        for i in 0..count {
            let object: usize = ctx!(self, at::VERTEX + 8 * i);
            // (Places with nothing in them are left out and the rest moves up, as the engine does it.)
            if object == 0 {
                continue;
            }
            let place: u64 = ctx!(self, at::VERTEX_PLACE + 8 * i);
            let (offset, step) = (place >> 32, place as u32);
            // SAFETY: the caller's: a vertex buffer object of the engine's.
            let (address, elements, stride) =
                unsafe { (get::<u64>(object + 0x38), get::<u32>(object + 8), u32::from(get::<u16>(object + 0xc)) & 0xfff) };
            let bytes = u64::from(stride) * u64::from(elements);
            let address = self.r.space.title_address(address) + offset;
            let remaining = bytes.saturating_sub(offset);
            self.reach("vertices", address, remaining.max(1));
            let view = D3D12_VERTEX_BUFFER_VIEW {
                BufferLocation: self.r.space.va(address),
                SizeInBytes: remaining as u32,
                StrideInBytes: step,
            };
            self.vertices.update(n, view, &mut changed);
            n += 1;
        }
        if changed.start != changed.end {
            // SAFETY: the recorder owns this range of compacted views for the call.
            unsafe { list.IASetVertexBuffers(changed.start as u32, Some(&self.vertices.views[changed])) };
        }
    }

    /// Sets a pipeline, its root signature and everything its plan names. `false`: it cannot run.
    unsafe fn arguments(&mut self, list: &ID3D12GraphicsCommandList7, pipe: Pipe, made: &Made, quad: u32) -> bool {
        let (Some(state), Some(signature)) = (made.state(), made.signature.as_ref()) else { return false };
        let n = usize::from(pipe != Pipe::Graphics);
        // SAFETY: the caller's.
        let Some(roots) = (unsafe { pipe.roots(self.ctx) }) else {
            self.r.why("a draw or dispatch without the engine's layout");
            return false;
        };
        for i in 0..4 {
            // SAFETY: the caller's.
            unsafe { self.table(pipe, n, i, &roots) };
        }
        // SAFETY: objects that live as long as the pipelines do; a list of ours.
        unsafe {
            if self.state != state.as_raw() as usize {
                self.state = state.as_raw() as usize;
                made.set(&list);
            }
            if self.sets[n].signature != signature.as_raw() as usize {
                self.sets[n].anew(signature.as_raw() as usize);
                if n == 0 { list.SetGraphicsRootSignature(signature) } else { list.SetComputeRootSignature(signature) }
            }
        }
        let plan = &made.plan;
        if let Some(param) = plan.system
            && !self.sets[n].system
        {
            self.sets[n].system = true;
            let value = self.r.views.card(SYSTEM).ptr;
            self.set(list, n, param, Kind::Views, value);
        }
        for (stage_no, stage) in plan.stages.iter().enumerate() {
            // SAFETY: the caller's.
            unsafe { self.stage(list, pipe, n, &roots, plan, stage_no as u32, stage, quad) };
        }
        true
    }

    #[inline]
    fn set(&mut self, list: &ID3D12GraphicsCommandList7, n: usize, param: u32, kind: Kind, value: u64) {
        if !self.sets[n].update(param, value) {
            return;
        }
        let handle = D3D12_GPU_DESCRIPTOR_HANDLE { ptr: value };
        // SAFETY: a parameter of the root signature in place, of this kind (the plan is made with it), and a value for it.
        unsafe {
            match (n, kind) {
                (0, Kind::Constants) => list.SetGraphicsRootConstantBufferView(param, value),
                (0, Kind::Shader) => list.SetGraphicsRootShaderResourceView(param, value),
                (0, Kind::Unordered) => list.SetGraphicsRootUnorderedAccessView(param, value),
                (0, Kind::Views) => list.SetGraphicsRootDescriptorTable(param, handle),
                (_, Kind::Constants) => list.SetComputeRootConstantBufferView(param, value),
                (_, Kind::Shader) => list.SetComputeRootShaderResourceView(param, value),
                (_, Kind::Unordered) => list.SetComputeRootUnorderedAccessView(param, value),
                (_, Kind::Views) => list.SetComputeRootDescriptorTable(param, handle),
            }
        }
    }

    /// Brings table `i` of a pipe up to date: a ready one of the engine's, or the entries of what is bound to the engine's slots now.
    unsafe fn table(&mut self, pipe: Pipe, n: usize, i: usize, roots: &Roots) {
        let Some(layout) = roots.layout(i) else {
            self.tables[n][i].none();
            return;
        };
        let ready: u64 = ctx!(self, pipe.values().0 + 8 * i);
        let r = self.shared();
        let t = &mut self.tables[n][i];
        if !t.dirty && t.stamp != 0 && t.layout == layout.address() && t.ready == ready {
            return;
        }
        (t.dirty, t.layout, t.ready) = (false, layout.address(), ready);
        t.words.clear();
        t.cells.clear();
        if ready != 0 {
            // SAFETY: variables of the engine's.
            let (first, delta) = unsafe { (get::<u64>(r.engine.views), get::<u64>(r.engine.views_delta)) };
            let slot = ready.wrapping_sub(delta).wrapping_sub(first) / 32;
            if slot < u64::from(TITLE) {
                (t.run, t.stamp) = (slot as u32, 1 << 40 | slot);
                self.tally.ready += 1;
                return;
            }
            r.why("a ready table outside the engine's heap");
        }
        self.stamps += 1;
        (t.run, t.stamp) = (NONE, 2 << 40 | self.stamps);
        // SAFETY: the caller's; a layout of the engine's.
        unsafe {
            let size = layout.size();
            t.cells.resize(size as usize, EMPTY);
            if ready != 0 {
                return;
            }
            let first = get::<u64>(r.engine.views);
            t.persistent_cells = false;
            let (counts, mut lines) = layout.lines();
            for (kind, count) in counts.into_iter().enumerate() {
                for line in lines.by_ref().take(count) {
                    let record = r.engine.record(self.ctx, pipe, kind, line);
                    if let Some(c) = t.cells.get_mut(line.entry as usize) {
                        // (The rest is as in [`EMPTY`] already.)
                        (c.record, c.slot) = (record, if record == 0 { NULL } else { UNRESOLVED });
                        t.persistent_cells |= record != 0 && record.wrapping_sub(first) / 32 < u64::from(TITLE);
                    }
                }
            }
        }
        self.tally.tables += 1;
    }

    /// The persistent place of a record of the engine's, if it has one.
    fn persistent(&self, record: u64) -> Option<u32> {
        // SAFETY: a variable of the engine's.
        let first = unsafe { get::<u64>(self.r.engine.views) };
        let place = record.wrapping_sub(first) / 32;
        (place < u64::from(TITLE)).then_some(place as u32)
    }

    /// The entry of a table, looked up.
    unsafe fn cell(&mut self, n: usize, i: usize, entry: u32) -> Cell {
        let t = &self.tables[n][i];
        if t.run != NONE {
            return ready_value(t.run, entry, EMPTY, |place| {
                // SAFETY: a variable of the engine's.
                let record = unsafe { get::<u64>(self.r.engine.views) } + 32 * u64::from(place);
                let slot = self.r.views.of(place);
                Cell { record, slot, short: 0, va: self.r.views.va(slot) }
            });
        }
        let Some(&c) = t.cells.get(entry as usize) else { return EMPTY };
        if c.slot != UNRESOLVED {
            return c;
        }
        // SAFETY: the caller's: a record the engine wrote.
        let c = unsafe { self.look_up(c.record) };
        self.tables[n][i].cells[entry as usize] = c;
        c
    }

    unsafe fn look_up(&mut self, record: u64) -> Cell {
        if record == 0 {
            return EMPTY;
        }
        let r = self.shared();
        if let Some(place) = self.persistent(record) {
            let slot = r.views.of(place);
            return Cell { record, slot, short: 0, va: r.views.va(slot) };
        }
        // Made for this draw. Constants stand whole in their record.
        // SAFETY: the caller's: 32 bytes the engine wrote.
        let words = unsafe { get::<Words>(record as usize) };
        let constants = super::records::constants_of(&words);
        let bytes = match constants {
            Some((address, size)) => Some((address, u64::from(size))),
            None => match r.views.raw_view_of(&words) {
                RawView::Buffer(v) => {
                    let raw = (v.form == super::decode::Form::Raw && !v.unordered)
                        .then(|| (v.address + u64::from(v.shift), v.bytes() - u64::from(v.shift)));
                    self.last_view = Some((record, v));
                    raw
                }
                RawView::Other => {
                    // SAFETY: the caller's: a record the engine wrote.
                    unsafe { r.views.raw_bytes(record) }
                }
                RawView::None => None,
            },
        };
        match bytes {
            Some((address, len)) => {
                let address = r.space.title_address(address);
                let (short, va) = match r.space.known_bytes(address, len) {
                    Some((va, short)) => (if short != 0 { short_word(short) } else { 0 }, va),
                    None => {
                        self.reach("a view of bytes", address, len);
                        let short = if address % 16 == 0 { r.space.short(address, len).map_or(0, short_word) } else { 0 };
                        (short, r.space.va(address))
                    }
                };
                if short == 0 && constants.is_some() {
                    // SAFETY: bytes the card would read.
                    if let Some((va, short)) = unsafe { self.copy_constants(address, len as u32) } {
                        return Cell { record, slot: NONE, short: short_word(short), va };
                    }
                    r.why_of("constants of a draw the programs cannot name", || format!("{len} bytes at {address:#x}"));
                }
                Cell { record, slot: NONE, short, va }
            }
            None => Cell { record, slot: NONE, short: 0, va: 0 },
        }
    }

    /// The view in the slot is about to be read, by work that may be done only once: a texture that is on its way is waited for ([`Views::bring`]).
    /// (Entries a program names itself, nearly all of them the engine's own. What it looks up by numbers of its material comes when it comes.)
    #[inline]
    fn bring(&self, slot: u32) {
        if self.r.views.is_coming(slot) {
            self.r.views.bring(slot);
        }
    }

    /// The slot with the view of an entry, made now if it is a draw's own.
    #[inline]
    unsafe fn slot_of(&mut self, n: usize, i: usize, entry: u32) -> u32 {
        // Ready tables are a run of persistent records: their slot is known without making a Cell
        // (which would also read the record and its card address, neither needed here).
        let run = self.tables[n][i].run;
        if run != NONE {
            return ready_slot(run, entry, |place| self.r.views.of(place));
        }
        self.last_view = None;
        // SAFETY: the caller's.
        let c = unsafe { self.cell(n, i, entry) };
        // SAFETY: `c` is the cell of this entry, and `last_view` (if any) is the view `cell` just decoded for it.
        unsafe { self.slot_of_cell(n, i, entry, c) }
    }

    /// The slot of an entry whose cell is already looked up. A ready table resolves its place anew, as [`Self::slot_of`] did (its
    /// persistent place may borrow another's slot); one put together for the draw reuses `c` and the view its lookup decoded.
    unsafe fn slot_after_cell(&mut self, n: usize, i: usize, entry: u32, c: Cell) -> u32 {
        let run = self.tables[n][i].run;
        if run != NONE {
            return ready_slot(run, entry, |place| self.r.views.of(place));
        }
        if c.slot != NONE {
            return c.slot;
        }
        // SAFETY: the caller's cell and the view its lookup may have decoded.
        unsafe { self.slot_of_cell(n, i, entry, c) }
    }

    /// The slot with the view of an entry whose cell is already looked up. `last_view`, when set, is the buffer view that
    /// lookup just decoded for `c`, so it is used instead of decoding the record a second time.
    unsafe fn slot_of_cell(&mut self, n: usize, i: usize, entry: u32, c: Cell) -> u32 {
        if c.slot != NONE {
            return c.slot;
        }
        let slot = self.ring_slots(1);
        // SAFETY: the engine's record of this draw.
        unsafe {
            match if c.record != 0 && c.va != 0 { Views::constants_at(c.record) } else { None } {
                Some((_, size)) => {
                    let va = if c.va % 256 == 0 { c.va } else { self.beside(n, i, entry).map_or(0, |(va, _)| va) };
                    self.r.views.copied(slot, va, size);
                }
                None => {
                    if let Some((record, v)) = self.last_view.take()
                        && record == c.record
                    {
                        self.r.views.buffer_ring(slot, &v);
                    } else {
                        self.r.views.transient(slot, c.record);
                    }
                }
            }
        }
        if let Some(cell) = self.tables[n][i].cells.get_mut(entry as usize) {
            cell.slot = slot;
            if cell.va == 0 {
                cell.va = self.r.views.va(slot);
            }
        }
        slot
    }

    /// The card's address of an entry's bytes (0: it has none).
    unsafe fn bytes_of(&mut self, n: usize, i: usize, entry: u32) -> u64 {
        // Ready tables: only the slot's card address is needed, not a whole Cell.
        let run = self.tables[n][i].run;
        if run != NONE {
            return ready_value(run, entry, 0, |place| self.r.views.va(self.r.views.of(place)));
        }
        // SAFETY: the caller's.
        unsafe {
            let c = self.cell(n, i, entry);
            if c.va == 0 && c.slot == NONE {
                let slot = self.slot_of(n, i, entry);
                return self.r.views.va(slot);
            }
            c.va
        }
    }

    /// The card's address of a copy of an entry's constants that begins on 256 bytes, made once a list, and their size. (Blocks of constants in
    /// the game's files begin on 16 bytes, which a card of a PC does not take as constants.) `None`: they are no constants, or have no memory.
    unsafe fn beside(&mut self, n: usize, i: usize, entry: u32) -> Option<(u64, u32)> {
        // SAFETY: the caller's: a record the engine wrote, and bytes the card would read.
        unsafe {
            let record = self.cell(n, i, entry).record;
            if record == 0 {
                return None;
            }
            let (address, size) = Views::constants_at(record)?;
            let (va, _) = self.copy_constants(self.r.space.title_address(address), size)?;
            Some((va, size.min(65536)))
        }
    }

    /// A copy of constants of the title's on a multiple of 256 bytes: its address on the card, and the short one. It serves until their memory
    /// is written again ([`Kept`]); where nobody sees that it is one of this list's, in the tables' buffer. `None`: they have no memory.
    unsafe fn copy_constants(&mut self, address: u64, size: u32) -> Option<(u64, u64)> {
        let size = size.min(65536);
        if let Some(&found) = self.beside.get(&(address, size)) {
            return Some(found);
        }
        // SAFETY: the caller's: bytes the card would read.
        if let Some(found) = unsafe { self.r.kept.get(address, size) } {
            self.beside.insert((address, size), found);
            return Some(found);
        }
        let (at, to) = self.room(u64::from(size), 256);
        // SAFETY: the caller's: bytes the card would read; the room is this long.
        if !unsafe { self.r.space.read(address, to.cast(), u64::from(size)) } {
            return None;
        }
        self.tally.beside += 1;
        self.tally.beside_bytes += u64::from(size);
        let t = &self.r.views.tables;
        let found = (t.va + at, t.short + at);
        self.beside.insert((address, size), found);
        Some(found)
    }

    /// `count` slots of the ring in a row.
    fn ring_slots(&mut self, count: u32) -> u32 {
        debug_assert!(count <= BLOCK);
        if self.ring.1 + count > BLOCK {
            self.ring = (self.r.views.blocks.take(), 0);
        }
        let slot = Views::ring_slot(self.ring.0, self.ring.1);
        self.ring.1 += count;
        slot
    }

    /// Room in the tables' buffer: its place there and where to write.
    fn room(&mut self, bytes: u64, align: u64) -> (u64, *mut u32) {
        debug_assert!(bytes <= PIECE);
        let mut at = self.piece.1.next_multiple_of(align);
        if at + bytes > PIECE {
            self.piece.0 = WORDS + self.r.pieces.take() * PIECE;
            at = 0;
        }
        self.piece.1 = at + bytes;
        let place = self.piece.0 + at;
        (place, (self.r.views.tables.cpu + place as usize) as *mut u32)
    }

    /// Where the words of table `i` lie in the tables' buffer, for a program that wants them so.
    ///
    /// Most programs take a word with a short address as well as a slot's number. `plan` names the entries it takes as a number only, and
    /// `halves` those it wants shown another way: a table with such an entry gets words of its own.
    #[expect(clippy::too_many_arguments, reason = "all of it is the call's")]
    unsafe fn words(&mut self, n: usize, i: usize, table: &TableWords, packed: bool, plan: &Plan, stage_no: u32, halves: &[(u8, u32)]) -> u64 {
        let r = self.shared();
        let (numbers, halves) = (&plan.slot_entries[table.numbers.clone()], &halves[table.halves.clone()]);
        if n == 1 {
            for &(_, e) in numbers {
                // SAFETY: the caller's.
                let slot = unsafe { self.slot_of(n, i, e) };
                self.bring(slot);
            }
        }
        let run = self.tables[n][i].run;
        let special = if run != NONE {
            !halves.is_empty() || numbers.iter().any(|&(_, e)| run + e < TITLE && r.views.is_short(r.views.of(run + e)))
        } else {
            !halves.is_empty() || !numbers.is_empty()
        };
        if run != NONE && !special {
            return Views::table(run, packed);
        }
        // (Words without special entries are the same for every program: they are made once a table.)
        let (of_plan, stage, slot) = if special { (std::ptr::from_ref(plan) as usize, stage_no, table.slot) } else { (0, 0, 0) };
        let key = WordsKey { packed, plan: of_plan, stage, slot };
        if let Some(&(_, at)) = self.tables[n][i].words.iter().find(|w| w.0 == key) {
            return at;
        }
        // SAFETY: the caller's.
        unsafe {
            let last = numbers.last().into_iter().chain(halves.last()).map(|e| e.1 + 1).max().unwrap_or(0);
            let count = if run != NONE {
                self.tally.ready_copied += 1;
                let said = u32::from(get::<u16>(self.tables[n][i].layout + 8));
                if said == 0 { UNSAID.max(last) } else { said.max(last) }
            } else {
                self.tables[n][i].cells.len() as u32
            };
            // (Looked up first: a view made on the way takes room of the ring, not of the words.)
            let mut words = std::mem::take(&mut self.word_scratch);
            words.clear();
            if words.capacity() < count as usize {
                words.reserve(count as usize);
            }
            if halves.is_empty() && numbers.is_empty() {
                for e in 0..count {
                    self.last_view = None;
                    let c = self.cell(n, i, e);
                    let word = if c.short != 0 {
                        c.short
                    } else {
                        let slot = self.slot_after_cell(n, i, e, c);
                        r.views.word(slot, packed)
                    };
                    words.push(word);
                }
            } else {
                // Both lists are sorted: one cursor each replaces a binary search for every entry.
                let (mut numbers, mut halves) = (numbers, halves);
                for e in 0..count {
                    self.last_view = None;
                    let c = self.cell(n, i, e);
                    let half = take_entry(&mut halves, e);
                    let number = take_entry(&mut numbers, e);
                    let word = if half {
                        let twin = self.ring_slots(1);
                        if c.record != 0 && r.views.twin(twin, c.record) {
                            r.views.slot_word(twin, packed)
                        } else {
                            let slot = self.slot_after_cell(n, i, e, c);
                            r.views.slot_word(slot, packed)
                        }
                    } else if number {
                        let copy = if c.va % 256 != 0 { self.beside(n, i, e) } else { None };
                        if let Some((va, size)) = copy {
                            let slot = self.ring_slots(1);
                            r.views.copied(slot, va, size);
                            slot
                        } else {
                            let slot = self.slot_after_cell(n, i, e, c);
                            r.views.slot_word(slot, packed)
                        }
                    } else if c.short != 0 {
                        c.short
                    } else {
                        let slot = self.slot_after_cell(n, i, e, c);
                        r.views.word(slot, packed)
                    };
                    words.push(word);
                }
            }
            // (All views are made by now, whether the words are there already or not. When pieces are taken again too early nothing in them is trusted.)
            let wide = words.len() > SHORT_TABLE;
            let lookup = ((1..=WIDE_TABLE).contains(&words.len()) && reuses() && r.pieces.over.load(Relaxed) == 0).then(|| {
                if wide {
                    UploadHints::find(&mut self.upload_hints.wide, &self.wide_uploads, self.frame, &words)
                } else {
                    UploadHints::find(&mut self.upload_hints.tables, &self.uploads, self.frame, &words)
                }
            });
            let at = if let Some(Ok(at)) = lookup {
                self.tally.tables_reused += 1;
                self.tally.words_reused += u64::from(count);
                at
            } else {
                let (at, to) = self.room(u64::from(count.max(1)) * 4, 16);
                std::ptr::copy_nonoverlapping(words.as_ptr(), to, words.len());
                match lookup {
                    Some(Err(b)) if wide => self.wide_uploads[b].remember(self.frame, at, &words),
                    Some(Err(b)) => self.uploads[b].remember(self.frame, at, &words),
                    _ => {}
                }
                self.tally.table_words += u64::from(count);
                at
            };
            self.word_scratch = words;
            self.tables[n][i].words.push((key, at));
            at
        }
    }

    /// Sets what one program of a pipeline wants.
    #[expect(clippy::too_many_arguments, reason = "all of it is the draw's")]
    unsafe fn stage(&mut self, list: &ID3D12GraphicsCommandList7, pipe: Pipe, n: usize, roots: &Roots, plan: &Plan, stage_no: u32, stage: &StagePlan, quad: u32) {
        let r = self.shared();
        let nothing = r.nothing.va;
        let (_, constants, shader, unordered) = pipe.values();
        // SAFETY: the caller's, all the way down.
        unsafe {
            let mut shifts = 0u32;
            for v in &stage.raw_srvs {
                let va = match roots.table_at(v.slot) {
                    Some(i) => self.bytes_of(n, i, v.entry),
                    None => 0,
                };
                shifts |= ((va % 16 / 4) as u32) << (2 * v.shift_index);
                let bound = if va == 0 { nothing } else { va & !15 };
                if self.wanted && stage.stage == super::desc::Stage::Vertex && v.shift_index == 0 {
                    self.first_addrs[2] = bound;
                }
                self.set(list, n, v.param, Kind::Shader, bound);
            }
            for v in &stage.structures {
                let at = roots.table_at(v.slot).map_or(0, |i| self.structure_of(n, i, v.entry));
                self.set(list, n, v.param, Kind::Shader, at);
                if let Some(param) = v.places {
                    let places = r.rays.beside(at).map_or(nothing, |place| r.rays.pool() + place);
                    self.set(list, n, param, Kind::Unordered, places);
                }
            }
            if let Some(param) = stage.pool {
                self.set(list, n, param, Kind::Unordered, r.rays.pool());
            }
            for v in &stage.cbvs {
                let va = match roots.table_at(v.slot) {
                    Some(i) => match self.bytes_of(n, i, v.entry) {
                        va if va % 256 == 0 => va,
                        _ => self.beside(n, i, v.entry).map_or(0, |(va, _)| va),
                    },
                    None => 0,
                };
                if va == 0 {
                    let c = roots.table_at(v.slot).map(|i| self.cell(n, i, v.entry)).filter(|c| c.record != 0);
                    let says = c.and_then(|c| Views::constants_at(c.record));
                    // (The engine has records that say there are none.)
                    if !matches!(says, Some((0, _) | (_, 0))) && !c.is_some_and(|c| r.engine.no_constants(c.record as usize)) {
                        r.why_of("a program's constants that are nowhere", || format!("entry {} of table {}: {:?} says {}", v.entry, v.slot, c.map(|c| (c.slot, c.short)), r.of_record(c.map_or(0, |c| c.record))));
                    }
                }
                let bound = if va == 0 { nothing } else { va };
                if self.wanted && stage.stage == super::desc::Stage::Vertex && v.register == 128 {
                    self.first_addrs[3] = bound;
                }
                self.set(list, n, v.param, Kind::Constants, bound);
            }
            for (all, (first, count), values, kind) in
                [(&stage.root_srvs, roots.shader, shader, Kind::Shader), (&stage.root_uavs, roots.unordered, unordered, Kind::Unordered)]
            {
                for v in all {
                    let i = v.slot.wrapping_sub(first);
                    let mut va = 0;
                    if i < count {
                        let address = r.space.title_address(ctx!(self, values + 8 * usize::from(i)));
                        self.reach("a root address", address, 4);
                        va = r.space.va(address);
                    }
                    let bound = if va == 0 { nothing } else { va };
                    if self.wanted && stage.stage == super::desc::Stage::Vertex && matches!(kind, Kind::Shader) {
                        match v.slot {
                            2 => self.first_addrs[0] = bound,
                            3 => self.first_addrs[1] = bound,
                            _ => {}
                        }
                    }
                    self.set(list, n, v.param, kind, bound);
                }
            }
            if !stage.root_cbvs.is_empty() {
                r.why("a root constant view of the title's");
                stage.root_cbvs.iter().for_each(|v| self.set(list, n, v.param, Kind::Constants, nothing));
            }
            for (is_uav, run) in stage.srvs.iter().map(|r| (false, r)).chain(stage.uavs.iter().map(|r| (true, r))) {
                let (slot, of_run) = self.run(n, roots, run, &stage.halves);
                shifts |= of_run;
                if !is_uav && self.wanted && stage.stage == super::desc::Stage::Vertex {
                    for &(place, _) in &run.views {
                        if let Some(to) = self.first_views.get_mut((run.first + place) as usize) {
                            *to = slot + place;
                        }
                    }
                }
                self.set(list, n, run.param, Kind::Views, r.views.card(slot).ptr);
            }
            for s in &stage.samplers {
                // (All of them name the engine's sampler heap itself, by number.)
                if s.slot != 0xff {
                    r.why("samplers out of a table");
                }
                self.set(list, n, s.param, Kind::Views, r.views.sampler_card(s.first).ptr);
            }
            let Some(w) = &stage.words else { return };
            let mut words = [0u32; 64];
            let mut tables = stage.table_words.iter();
            for &(i, from) in &w.from {
                let word = match from {
                    Source::Constant { dword, .. } => ctx!(self, constants + 4 * dword as usize),
                    Source::Table { slot, packed } => {
                        let table = tables.next().expect("one for each table among the words");
                        debug_assert_eq!(table.slot, slot);
                        match roots.table_at(slot) {
                            Some(i) => (self.words(n, i, table, packed, plan, stage_no, &stage.halves) * 8) as u32,
                            None => {
                                r.why("a program wants a table the engine's layout does not have");
                                0
                            }
                        }
                    }
                    Source::Zero | Source::FirstGroupX => 0,
                    Source::Address { slot, entry, high } => {
                        let at = roots.table_at(slot).and_then(|i| self.structure_named(n, i, entry)).unwrap_or(0);
                        if high { (at >> 32) as u32 } else { at as u32 }
                    }
                    Source::QuadMask => quad,
                    Source::RawShifts => shifts,
                    Source::Frames => r.space.frames() as u32,
                    Source::Other(what) => {
                        r.why(&format!("a program wants a word of kind {what:#x}"));
                        0
                    }
                };
                if let Some(to) = words.get_mut(i as usize) {
                    *to = word;
                }
            }
            if self.wanted && stage.stage == super::desc::Stage::Vertex {
                self.first_words.copy_from_slice(&words[..corners::WORDS]);
            }
            let words = &words[..(w.count as usize).min(64)];
            let changed = self.sets[n].change(w.at, words);
            if changed.start == changed.end {
                return;
            }
            match w.at {
                WordsAt::Constants { param } => {
                    let (first, words) = (changed.start as u32, &words[changed]);
                    if n == 0 {
                        list.SetGraphicsRoot32BitConstants(param, words.len() as u32, words.as_ptr().cast(), first);
                    } else {
                        list.SetComputeRoot32BitConstants(param, words.len() as u32, words.as_ptr().cast(), first);
                    }
                }
                WordsAt::View { param } => {
                    let lookup = (reuses() && r.pieces.over.load(Relaxed) == 0)
                        .then(|| UploadHints::find(&mut self.upload_hints.spills, &self.spills, self.frame, words));
                    let at = if let Some(Ok(at)) = lookup {
                        self.tally.spills_reused += 1;
                        at
                    } else {
                        let (at, to) = self.room(256, 256);
                        std::ptr::copy_nonoverlapping(words.as_ptr(), to, words.len());
                        if let Some(Err(b)) = lookup {
                            self.spills[b].remember(self.frame, at, words);
                        }
                        at
                    };
                    self.set(list, n, param, Kind::Constants, r.views.tables.va + at);
                }
            }
        }
    }

    /// The first of the slots with a run of views: the view's own where it is one, else copies in the ring. And the bits of
    /// [`Source::RawShifts`] that belong to the raw views among them: their descriptors begin on 16 bytes, the program adds the rest.
    ///
    /// (What came of a run is not kept by its tables: that answered 15 of 1000 in 326 runs of players, and a place that names another slot, a
    /// shift that changed or other slots of the same tables all have to be in such a key.)
    unsafe fn run(&mut self, n: usize, roots: &Roots, run: &Run, halves: &[(u8, u32)]) -> (u32, u32) {
        let r = self.shared();
        let shift = |v: &super::plan::TableView, slot: u32| if v.shift_index < 16 { r.views.shift(slot) << (2 * v.shift_index) } else { 0 };
        // SAFETY: the caller's.
        unsafe {
            if let (1, [(0, v)]) = (run.count, &run.views[..])
                && halves.binary_search(&(v.slot, v.entry)).is_err()
            {
                return match roots.table_at(v.slot) {
                    Some(i) => {
                        let slot = self.slot_of(n, i, v.entry);
                        self.bring(slot);
                        (slot, shift(v, slot))
                    }
                    None => (NULL, 0),
                };
            }
            let id = std::ptr::from_ref(run) as usize;
            let single = run.single_table.and_then(|slot| roots.table_at(slot));
            let destination = match run_stamps(&self.tables[n], single).map(|key| key.lookup(&mut self.tables[n], &self.runs, id)) {
                Some(Ok(known)) => {
                    self.tally.runs_kept += 1;
                    return known;
                }
                Some(Err(destination)) => Some(destination),
                None => None,
            };
            /// Nearly all runs are shorter: those take no memory of the heap's.
            const SHORT: usize = 64;
            let (mut few, mut many);
            let from: &mut [u32] = if run.count as usize <= SHORT {
                few = [NULL; SHORT];
                &mut few[..run.count as usize]
            } else {
                many = vec![NULL; run.count as usize];
                &mut many
            };
            let mut shifts = 0;
            for (place, v) in &run.views {
                let Some(i) = roots.table_at(v.slot) else { continue };
                let mut slot = self.slot_of(n, i, v.entry);
                self.bring(slot);
                if halves.binary_search(&(v.slot, v.entry)).is_ok() {
                    let (twin, record) = (self.ring_slots(1), self.cell(n, i, v.entry).record);
                    if record != 0 && r.views.twin(twin, record) {
                        slot = twin;
                    }
                }
                if let Some(f) = from.get_mut(*place as usize) {
                    *f = slot;
                }
                shifts |= shift(v, slot);
            }
            if from.windows(2).all(|w| w[1] == w[0] + 1) {
                self.tally.runs_in_place += 1;
                if let Some(destination) = destination {
                    destination.save(&mut self.tables[n], &mut self.runs, id, (from[0], shifts));
                }
                return (from[0], shifts);
            }
            if let Some(first) = self.copies.get(from) {
                self.tally.runs_again += 1;
                if let Some(destination) = destination {
                    destination.save(&mut self.tables[n], &mut self.runs, id, (first, shifts));
                }
                return (first, shifts);
            }
            let first = self.ring_slots(run.count);
            r.views.copy_run(first, &from);
            self.tally.runs += 1;
            self.copies.insert(from, first);
            if let Some(destination) = destination {
                destination.save(&mut self.tables[n], &mut self.runs, id, (first, shifts));
            }
            (first, shifts)
        }
    }
}

/// Keep four candidates per short length so alternating materials need
/// not evict each other on every draw. The endpoints only pick a candidate.
/// Compare the entire live sequence before accepting any cached offset.
const INLINE_SLOTS: usize = 6;

#[derive(Default)]
struct CopyRuns {
    all: Rows,
    last: [[([u32; INLINE_SLOTS], Option<u32>); 4]; INLINE_SLOTS],
}

impl CopyRuns {
    #[inline]
    fn hint(&self, from: &[u32]) -> Option<(usize, usize)> {
        let row = from.len().wrapping_sub(1);
        if row >= INLINE_SLOTS {
            return None;
        }
        let lane = (from[0].rotate_left(1) ^ from[row]) as usize & 3;
        Some((row, lane))
    }

    #[inline]
    fn get(&mut self, from: &[u32]) -> Option<u32> {
        let Some((row, lane)) = self.hint(from) else {
            return self.all.get(from);
        };
        let (slots, first) = &mut self.last[row][lane];
        let prior = &mut slots[..from.len()];
        if first.is_some() && *prior == *from {
            return *first;
        }
        let found = self.all.get(from)?;
        prior.copy_from_slice(from);
        *first = Some(found);
        Some(found)
    }

    #[inline]
    fn insert(&mut self, from: &[u32], first: u32) {
        if let Some((row, lane)) = self.hint(from) {
            let (slots, at) = &mut self.last[row][lane];
            slots[..from.len()].copy_from_slice(from);
            *at = Some(first);
        }
        self.all.insert(from, first);
    }

    fn clear(&mut self) {
        self.all.clear();
        self.last.iter_mut().flatten().for_each(|(_, at)| *at = None);
    }
}

type RunMap = Map<(usize, [u64; 4]), (u32, u32)>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct LocalRun {
    table: usize,
    stamp: u64,
}

enum RunDestination {
    Inline { table: usize, entry: usize },
    Map([u64; 4]),
}

impl LocalRun {
    #[inline]
    fn lookup(self, tables: &mut [Table; 4], runs: &RunMap, id: usize) -> Result<(u32, u32), RunDestination> {
        let local = &mut tables[self.table].local;
        if local.stamp != self.stamp {
            local.stamp = self.stamp;
            local.len = 0;
        }
        for &(run, result) in &local.entries[..local.len] {
            if run == id {
                return Ok(result);
            }
        }
        if local.len < local.entries.len() {
            return Err(RunDestination::Inline { table: self.table, entry: local.len });
        }
        let mut stamps = [u64::MAX; 4];
        stamps[self.table] = self.stamp;
        runs.get(&(id, stamps)).copied().ok_or(RunDestination::Map(stamps))
    }
}

impl RunDestination {
    #[inline]
    fn save(self, tables: &mut [Table; 4], runs: &mut RunMap, id: usize, result: (u32, u32)) {
        match self {
            Self::Inline { table, entry } => {
                let local = &mut tables[table].local;
                debug_assert_eq!(local.len, entry);
                local.entries[entry] = (id, result);
                local.len += 1;
            }
            Self::Map(stamps) => {
                runs.insert((id, stamps), result);
            }
        }
    }
}

/// A rebuilt non-persistent table has a unique stamp for its lifetime on this list.
/// Unrelated material changes cannot affect a run drawn entirely from that table.
/// Persistent and mixed sources are never cached here because persistent slots may change mid-list.
#[inline]
fn run_stamps(tables: &[Table; 4], single: Option<usize>) -> Option<LocalRun> {
    if reuses()
        && let Some(i) = single
        && tables[i].run == NONE
        && tables[i].ready == 0
        && !tables[i].persistent_cells
        && tables[i].stamp != 0
    {
        return Some(LocalRun { table: i, stamp: tables[i].stamp });
    }
    None
}

#[inline]
fn ready_slot(run: u32, entry: u32, owner: impl FnOnce(u32) -> u32) -> u32 {
    ready_value(run, entry, NULL, owner)
}

#[inline]
fn ready_value<T>(run: u32, entry: u32, missing: T, resolve: impl FnOnce(u32) -> T) -> T {
    match run.checked_add(entry) {
        Some(place) if place < TITLE => resolve(place),
        _ => missing,
    }
}

/// Scan the sorted entries of one table alongside its consecutive words, starting at zero.
#[inline]
fn take_entry(entries: &mut &[(u8, u32)], entry: u32) -> bool {
    let mut found = false;
    while let Some(&(_, e)) = entries.first() {
        if e > entry {
            break;
        }
        found |= e == entry;
        *entries = &entries[1..];
    }
    found
}

/// Counts why and gives nothing.
fn why<T>(r: &Renderer, why: &str) -> Option<T> {
    r.why(why);
    None
}

/// A list of rectangles as the pipeline draws them.
fn rectangles(how: Rectangles, work: Work) -> Option<Work> {
    match (how, work) {
        (Rectangles::GeometryStage, w) => Some(w),
        (Rectangles::Itself, Work::Vertices { count, instances, first }) => Some(Work::Vertices { count: 2 * count, instances, first: 2 * first }),
        _ => None,
    }
}

#[cfg(test)]
#[path = "recorder_tests.rs"]
mod tests;
