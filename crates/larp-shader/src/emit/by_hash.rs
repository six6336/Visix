//! Rules for single programs, keyed by hash: what the general forms cannot give a program, and
//! what in its console code justifies the exception. The title is never updated, so a program's
//! code never changes and a rule here is for good. A rule belongs here when only that program
//! needs it; what many programs need is a rule of the translation itself.
//!
//! Three kinds of rule, each with the key available where it is consulted:
//!
//! - Replaced code ([`CODE`]): a stretch of the program's GFX10 code is swapped for other
//!   GFX10 code before the program is decoded (a program may have several such stretches),
//!   on a host of 32-lane waves or on every host as the rule says ([`replace_code`],
//!   consulted from [`crate::native::NativeProgram::patched_code`], which every translation
//!   path builds its IR from). What follows – IR, structurisation, lowering – then treats the
//!   program like any other. The key is the length and FNV-1a of the code, the only bytes
//!   that path holds.
//! - Lowering rules ([`Rules`], [`TABLE`]): what the lowering does differently for the
//!   program ([`rules`], entered in `emit` for every form tried). The key is the first 8
//!   bytes of the BLAKE3 hash of the container's `DXIL` part (the console code and its stage
//!   data): the 16 hex digits whose first 8 the `translate` tool prints as `~code` beside a
//!   container's `#hash`.
//!
//! - Rules by the program's own hash ([`Rule`], [`WHOLE`], [`IDLE_LDS_READS`], and the
//!   lowering lists [`ALIKE`], [`HALF_WAVE_LDS`], [`BATCHED_LANE_READS`], [`COUNTED_VIEWS`],
//!   [`CHOSEN_SAMPLERS`], [`OWN_BARRIERS`], [`ORDERED_VIEWS`], [`EXCHANGED_ADDS`],
//!   [`STRIPPED_GONE`]): a
//!   form chosen for the program in `emit`, or a lowering detail ([`rule`], [`idle_lds_reads`],
//!   [`lowering`], [`stripped_gone`]: the lists' analyses are general, the lists say for which
//!   programs they are on). The key is the hash a program is known by ([`hash`]): the first 16 hex digits of the BLAKE3 of
//!   its container, which the saved shaders, the logs and the crash reports name it with.
//!
//! Containers that differ only around the code share either of the first two keys, so such a
//! rule holds for each of them; a rule of the third kind is for the one container.

use crate::dxbc::{Container, FourCC};
use crate::ir::Reg;

/// A stretch of one program's code replaced by other code.
pub(crate) struct Code {
    /// The key: the length in bytes and the FNV-1a (64-bit) of the program's GFX10 code as
    /// stored, which is what is replaced. (Containers that differ only around the code share a
    /// rule.)
    pub len: usize,
    pub fnv: u64,
    /// The bytes replaced, `from..to`: `words`, then `s_nop` up to `to`.
    pub from: usize,
    pub to: usize,
    pub words: &'static [u32],
    /// Whether the rule holds on every host, or only on one of 32-lane waves (code that has
    /// no form there; a host with the console's waves runs the title's code as it is).
    pub every_host: bool,
}

/// The table.
pub(crate) const CODE: &[Code] = include!("by_hash/code.rs");

/// The replacement of CS_DefragHeap_ComputeRelocations' scan (0xcc..0x5dc), for the two builds
/// of the program in [`CODE`]: see the comment of the first.
const DEFRAG_SCAN: &[u32] = include!("by_hash/defrag_scan.rs");

/// `LARP_FOG_TILE_BOUNDS` (on unless `=0`): entries of [`CODE`]'s kind that keep the padding lanes
/// of the fog reconstruction's tile classifier out of its work lists (sky-coloured rectangles left
/// on foreground objects while panning past a bright sky); see the file. larpcity/larp PR #2998,
/// by way of larp-dilih 1.3 and Golden Hour 0.6.0.
const FOG_TILE_BOUNDS: &[Code] = include!("by_hash/fog_tile_bounds.rs");
const FOG_TILE_GUARD: &[u32] = include!("by_hash/fog_tile_guard.rs");

fn fog_tile_bounds() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("LARP_FOG_TILE_BOUNDS").is_none_or(|v| v != "0"))
}

/// `LARP_SUN_TILE_PACK` (on unless `=0`): entries of [`CODE`]'s kind for the sun shadow's tile
/// pass (2f03a2df10503cef), black squares in sunlight. @frizzynero (nerofrizzy/Whiskey v0.1.1,
/// GPL-3.0), by way of Vodka 0.8; what they change: with the entries.
const SUN_TILE_PACK: &[Code] = include!("by_hash/sun_tile_pack.rs");

/// Whether the switch `name` is on: unless it is set to 0.
fn on_unless_zero(name: &str) -> bool {
    std::env::var(name).ok().as_deref().map(str::trim) != Some("0")
}

fn sun_tile_pack() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| on_unless_zero("LARP_SUN_TILE_PACK"))
}

const S_NOP: u32 = 0xBF80_0000;

/// `LARP_GI_ULTRA_REFLECT_FIX` (on unless `=0`): entries of [`CODE`]'s kind for GI Ultra's
/// full-resolution reflections (see the file): the two temporal resolves' cache of reflection
/// texels made to hold what a group reads at the screen's resolution (with [`LDS_BYTES`]), and the
/// two spatial filters' stores and tiles at that resolution. Ported from zeldapkmn/larp-RT
/// (60d5d4a16, GPL-3.0-or-later) through RicerBoy/DropItLikeItsHot (3cce948); every rule's range
/// was compared with the title's code in the shader dump (see CREDITS.md).
///
/// Cache: PARTIAL. The switch is not in `SWITCHES`: [`rules_for`] digests what applies to each
/// program ([`code_rules`], [`lds_rule`]), so only the four programs' keys change with it.
const GI_ULTRA_REFLECT: &[Code] = include!("by_hash/gi_ultra_reflect.rs");

/// Whether [`GI_ULTRA_REFLECT`] and [`LDS_BYTES`] apply: on unless `LARP_GI_ULTRA_REFLECT_FIX` is
/// `0`, `off`, `false` or `no` (read once).
pub fn gi_ultra_reflect_fix() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| gi_ultra_fix_for(std::env::var("LARP_GI_ULTRA_REFLECT_FIX").ok().as_deref()))
}

/// `LARP_GI_ULTRA_PROBE_FIX` (on unless `=0`): entries of [`CODE`]'s kind for GI Ultra's screen
/// probes (see the file): the two programs that read maps made for blocks of 16 x 16 pixels by the
/// number of a probe's cell read them by the block the cell is in, where cells are 8 x 8. Legend
/// c85b4d8 (fixafail, GPL-3.0-or-later).
const GI_ULTRA_PROBES: &[Code] = include!("by_hash/gi_ultra_probes.rs");

/// Whether [`GI_ULTRA_PROBES`] applies: on unless `LARP_GI_ULTRA_PROBE_FIX` is an off word.
pub fn gi_ultra_probe_fix() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| gi_ultra_fix_for(std::env::var("LARP_GI_ULTRA_PROBE_FIX").ok().as_deref()))
}

/// `LARP_GI_ULTRA_LIGHT_PROBE_FIX` (on unless `=0`): entries of [`CODE`]'s kind for the world's
/// light probes, 32 x 32 texels at GI Ultra where the console's have 16 x 16 (see the file): the
/// program that integrates a probe's light keeps all of its texels, apart from its sums.
const GI_ULTRA_LIGHT_PROBES: &[Code] = include!("by_hash/gi_ultra_light_probes.rs");

/// The LDS that program needs for 32 x 32 texels, as [`LDS_BYTES`]' entries and with
/// [`gi_ultra_light_probe_fix`]. The title gives it 5,120 bytes. The two others that integrate a probe
/// (88427a63493a5fe2, CS_Primary_IntegrateDepth, and 2696f3313bf3f628, CS_Primary_IntegrateIrradianceOcta)
/// have the room for 32 x 32 from the title: 4,096 and 12,288 bytes.
const GI_ULTRA_LIGHT_PROBE_LDS: &[(usize, u64, u32)] = &[
    // 5ed77e9e8f084dea, CS_Primary_PrefilterAndIntegrateIrradianceSH: 0x1400 + 12 * 1024
    (14528, 0x6adf_0d11_6bee_b3e7, 17408),
];

/// Whether [`GI_ULTRA_LIGHT_PROBES`] and [`GI_ULTRA_LIGHT_PROBE_LDS`] apply: on unless
/// `LARP_GI_ULTRA_LIGHT_PROBE_FIX` is an off word.
pub fn gi_ultra_light_probe_fix() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| gi_ultra_fix_for(std::env::var("LARP_GI_ULTRA_LIGHT_PROBE_FIX").ok().as_deref()))
}

/// Which of GI Ultra's code rules apply.
#[derive(Clone, Copy)]
struct GiUltra {
    reflect: bool,
    probes: bool,
    light_probes: bool,
}

impl GiUltra {
    /// What the switches say.
    fn asked() -> Self {
        Self {
            reflect: gi_ultra_reflect_fix(),
            probes: gi_ultra_probe_fix(),
            light_probes: gi_ultra_light_probe_fix(),
        }
    }
}

/// A GI Ultra switch for a value of its variable: only an off word (surrounding whitespace
/// and case ignored, as the other switches' words) turns it off.
fn gi_ultra_fix_for(env: Option<&str>) -> bool {
    !env.map(str::trim).is_some_and(|s| {
        s == "0" || s.eq_ignore_ascii_case("off") || s.eq_ignore_ascii_case("false") || s.eq_ignore_ascii_case("no")
    })
}

/// Compute programs that get more LDS than their header allocates
/// (`native::ComputeIo::lds_bytes`), with [`gi_ultra_reflect_fix`]: (the length and the FNV-1a of
/// the program's code as stored, the bytes of thread-group shared memory the program has on the
/// host). For code that [`GI_ULTRA_REFLECT`] changes, on every host, to keep more in LDS than the
/// title's build of the program does, and keyed as those rules are so that the two cannot part:
/// the lowering takes an LDS address to be inside the program's LDS (the shortcut at `lower`'s
/// `ds_*` instructions).
const LDS_BYTES: &[(usize, u64, u32)] = include!("by_hash/lds_bytes.rs");

/// The entry of [`LDS_BYTES`] or [`GI_ULTRA_LIGHT_PROBE_LDS`] for a program's code as stored, where
/// its switch is on.
fn lds_rule(code: &[u8]) -> Option<u32> {
    lds_rule_in(code, GiUltra::asked())
}

fn lds_rule_in(code: &[u8], gi_ultra: GiUltra) -> Option<u32> {
    let len = code.len();
    let entries = [(gi_ultra.reflect, LDS_BYTES), (gi_ultra.light_probes, GI_ULTRA_LIGHT_PROBE_LDS)];
    let of_length = || entries.iter().filter(|e| e.0).flat_map(|e| e.1).filter(|e| e.0 == len);
    of_length().next()?;
    let fnv = code_key(code);
    of_length().find(|e| e.1 == fnv).map(|e| e.2)
}

/// The LDS of a compute program, in bytes: [`lds_rule`]'s for its code (as stored), or what its
/// header allocates.
pub(super) fn lds_bytes(code: &[u8], cs: &crate::native::ComputeIo) -> u32 {
    lds_rule(code).unwrap_or_else(|| cs.lds_bytes())
}

/// The rules of [`CODE`] (and, switched on, [`GI_ULTRA_REFLECT`]) for a program's GFX10 code as
/// stored, on this host, in the table's order: a program may have several, each a stretch of its
/// own.
fn code_rules(code: &[u8]) -> impl Iterator<Item = &'static Code> {
    code_rules_in(code, GiUltra::asked())
}

fn code_rules_in(code: &[u8], gi_ultra: GiUltra) -> impl Iterator<Item = &'static Code> {
    code_rules_keyed(code.len(), code_key(code), gi_ultra)
}

/// [`code_rules`] by the key ([`Code::len`], [`Code::fnv`]) of the program's code.
fn code_rules_keyed(len: usize, fnv: u64, gi_ultra: GiUltra) -> impl Iterator<Item = &'static Code> {
    let opt_in = [
        (gi_ultra.reflect, GI_ULTRA_REFLECT),
        (gi_ultra.probes, GI_ULTRA_PROBES),
        (gi_ultra.light_probes, GI_ULTRA_LIGHT_PROBES),
    ];
    CODE.iter()
        .chain(fog_tile_bounds().then_some(FOG_TILE_BOUNDS).into_iter().flatten())
        .chain(sun_tile_pack().then_some(SUN_TILE_PACK).into_iter().flatten())
        .chain(opt_in.into_iter().filter(|&(on, _)| on).flat_map(|(_, entries)| entries))
        .filter(|r| r.every_host || super::host_uses_wave32())
        .filter(move |r| r.len == len && r.fnv == fnv)
}

/// `code` (a program's GFX10 code as stored) with what [`CODE`] replaces in that program on
/// this host.
pub(crate) fn replace_code(code: &mut Vec<u8>) {
    let rules: Vec<&Code> = code_rules(code).collect();
    for rule in rules {
        apply(code, rule);
    }
}

/// `code` with one stretch replaced (or, behind its end, added): the rule's words, then `s_nop` up
/// to its end.
fn apply(code: &mut Vec<u8>, rule: &Code) {
    if rule.to > code.len() {
        code.resize(rule.to, 0);
    }
    let words = rule.words.iter().copied().chain(std::iter::repeat(S_NOP));
    for (at, word) in (rule.from..rule.to).step_by(4).zip(words) {
        code[at..at + 4].copy_from_slice(&word.to_le_bytes());
    }
}

/// The FNV-1a (64-bit) of a program's code as stored: with the code's length, the key of a
/// [`Code`] rule.
pub fn code_key(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, &b| {
        (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

/// What is overridden for one program. The default overrides nothing.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Rules {
    /// `ds_swizzle_b32` gives 0 for a source lane outside EXEC, as the ISA has it (the
    /// instruction reads `thread_valid[j] ? data[j] : 0`), where every lane of the wave walks
    /// the code and EXEC is each lane's guard. Without the rule a swizzle reads whatever the
    /// source lane's register holds.
    pub swizzle_exec: bool,
    /// Registers whose values coming into a join over one of its edges the console never
    /// reads ([`Unread`]): the lowering takes those edges for dead (`Lower::live_edges`), so a
    /// value without a host form there stops nothing. The entry's comment says why no lane
    /// that comes that way reads them.
    pub unread: &'static [Unread],
}

/// Registers no lane carries to a read over one edge into a join: the join's and the
/// predecessor's block, each by the offset of its first instruction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Unread {
    pub join: usize,
    pub from: usize,
    pub regs: &'static [Reg],
}

/// (code hash, the saved container and the program's name, what is overridden).
const TABLE: &[(u64, &str, Rules)] = include!("by_hash/rules.rs");

/// The key of the program in `c`: see the module notes. None without a `DXIL` part.
fn key(c: &Container) -> Option<u64> {
    let code = c.part(FourCC::DXIL)?.data;
    let hash = blake3::hash(code);
    let mut first = [0u8; 8];
    first.copy_from_slice(&hash.as_bytes()[..8]);
    Some(u64::from_be_bytes(first))
}

/// The rules of the program in `c`.
pub(super) fn rules(c: &Container) -> Rules {
    let Some(key) = key(c) else {
        return Rules::default();
    };
    let Some(row) = TABLE.iter().find(|row| row.0 == key) else {
        return Rules::default();
    };
    row.2
}

thread_local! {
    /// The rules of the program being emitted on this thread ([`enter`]).
    static CURRENT: std::cell::Cell<Rules> =
        const { std::cell::Cell::new(Rules { swizzle_exec: false, unread: &[] }) };
}

/// Restores the rules that held before [`enter`] when dropped.
pub(super) struct Entered(Rules);

impl Drop for Entered {
    fn drop(&mut self) {
        CURRENT.set(self.0);
    }
}

/// Makes `rules` the current ones on this thread until the result is dropped: the lowering
/// reads them ([`current`]) for every form of the program it tries.
pub(super) fn enter(rules: Rules) -> Entered {
    Entered(CURRENT.replace(rules))
}

/// The rules of the program being emitted on this thread; none outside [`enter`].
pub(super) fn current() -> Rules {
    CURRENT.get()
}

thread_local! {
    /// The hash of the program being emitted on this thread ([`enter_hash`]).
    static HASH: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Restores the hash that held before [`enter_hash`] when dropped.
pub(super) struct EnteredHash(u64);

impl Drop for EnteredHash {
    fn drop(&mut self) {
        HASH.set(self.0);
    }
}

/// Makes `hash` ([`hash`]) the current program's on this thread until the result is dropped.
pub(super) fn enter_hash(hash: u64) -> EnteredHash {
    EnteredHash(HASH.replace(hash))
}

/// The hash of the program being emitted on this thread; 0 outside [`enter_hash`].
pub(super) fn current_hash() -> u64 {
    HASH.get()
}

/// What is done differently for a program.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Rule {
    /// A console wave64 compute program whose thread group is one console wave, on a host of
    /// 32-lane waves: the program as it is, with the per-lane branches around its cross-lane
    /// code taken by the whole console wave (`widen` in the parent module) and the two host
    /// waves exchanging through group memory – before the forms that leave skips out and
    /// before any approximate form. For a program whose wave is its unit of work (a tile, a probe):
    /// each half-wave on its own would compute half-tile results.
    WaveWide,
    /// A console wave64 compute program on a host of 32-lane waves: before any other form
    /// for such a host, the program as the console runs it with every thread carrying two
    /// console lanes (`lane_pairs` in the parent module). A host wave then is a whole console
    /// wave and gives the wave-wide values itself: no group barrier, no group memory but the
    /// dword the host waves count themselves with. The entry's comment names the wave-wide
    /// values and why each half-wave's own would be wrong.
    LanePairs,
    /// A console wave64 compute program whose thread group is one console wave, on a host of
    /// 32-lane waves: before any approximate form, the program as the console runs it. The
    /// per-lane branches around its wave-wide values are taken by the whole console wave
    /// (`widen` in the parent module, on the program with every skip left in), and the two
    /// host waves exchange those values through group memory. The entry's comment names the
    /// wave-wide values and why each half-wave's own would be wrong.
    ///
    /// Unlike [`Rule::WaveWide`] it is tried after the exact forms, with the resources
    /// (waterfall proofs) tracked on the per-lane form of the program and with the lowering's
    /// rules for console branches (`lower::with_console_branches`: lane loops kept whole in
    /// their regions, values made of scalars read without an exchange).
    ConsoleBranches,
    /// A console wave64 compute program whose thread group is one console wave, on a host of
    /// 32-lane waves: the program as it is, with the per-lane branches around its cross-lane
    /// code taken by the whole console wave (`widen` in the parent module) and the two host
    /// waves exchanging through group memory – before the forms that leave skips out and
    /// before any approximate form – and its first-lane reads of values made of scalars alone
    /// given as what each thread's scalars make (`lower::with_made`, `made`), with no
    /// exchange. For a program whose wave is its unit of work: each half-wave on its own would
    /// compute half-wave results.
    ///
    /// Not `emit`'s own wave-wide form, which starts from the program with its skips left
    /// out: there a wave with no lane in EXEC walks into loops the console never enters with
    /// EXEC empty, and a loop left by a VCC test (`s_cbranch_vccz` back while no lane's compare
    /// holds) never ends, since no lane's compare can hold. It runs to the iteration limit
    /// with every group barrier inside it, which is what stood on the card in four runs
    /// (`ptfx_CS_lightAtlas_Sprite`, 0x3898..0x612c, entered with the skip at 0x377c gone).
    WaveWideMade,
    /// A console wave64 compute program on a host of 32-lane waves whose only wave-wide values
    /// are the allocation idiom's (`lower::wave_local` proves it, or the rule does nothing):
    /// before any other form, each host wave as a wave of its own (`lower::with_local_waves`).
    /// Each host wave counts its own lanes and reserves its own slots with its own atomic add:
    /// no group barrier and no group memory but the dword the host waves count themselves with.
    /// For a program whose first form translates, with the two host waves exchanging lane masks
    /// and the reservation's base through group memory, and loses one host wave's slots on a
    /// host: the entry's comment says what was seen.
    LocalWaves,
}

const WHOLE: &[(u64, Rule)] = include!("by_hash/whole.rs");

/// Programs whose LDS reads stay inside the group's memory in the lanes outside EXEC
/// (`lower::with_idle_lds_reads`). Each of them runs on a host of 32-lane waves in a form that
/// leaves skips or early-outs out, so that every lane walks to the group barriers its LDS
/// accesses need; the lanes the console keeps out of a region then stand at its `ds_read`s
/// with whatever their address registers last held (the places of each program with its
/// entries).
// The same holds for every program that reads LDS under a guard; the rule is by hash only so
// that the other programs' translations stay as they are.
const IDLE_LDS_READS: &[u64] = include!("by_hash/idle_lds_reads.rs");

/// Whether the program in `c` is one of [`IDLE_LDS_READS`].
pub(super) fn idle_lds_reads(c: &Container) -> bool {
    idle_lds_reads_of(hash(c))
}

/// The programs whose legacy multiplies keep their guards ([`super::with_sound_legacy_muls`]):
/// the ray traced reflection and lighting denoisers, the shadow masks, the bloom and corona
/// passes, and the decal passes (lmb 0.6.1).
const SOUND_LEGACY_MULS: &[u64] = include!("by_hash/sound_legacy_muls.rs");

/// Whether the program in `c` is one of [`SOUND_LEGACY_MULS`].
pub(super) fn sound_legacy_muls(c: &Container) -> bool {
    sound_legacy_muls_of(hash(c))
}

fn sound_legacy_muls_of(h: u64) -> bool {
    SOUND_LEGACY_MULS.contains(&h)
}

fn idle_lds_reads_of(h: u64) -> bool {
    IDLE_LDS_READS.contains(&h)
}

/// Programs that are one console wave per group and keep wave-uniform data in VGPRs: the
/// lowering asks [`super::alike`] what every lane of the console wave holds alike and which
/// blocks the wave reaches together, instead of the plainer `lower::lane_uniform` and
/// `lower::all_lane_blocks`. A first-lane read of a value alike in every lane is then the
/// lane's own value (no exchange), and a branch on such values is one the wave takes
/// together (the two host waves can meet behind it).
const ALIKE: &[u64] = include!("by_hash/alike.rs");

/// Programs whose LDS is read and written in one lane-branch region that only lanes of one
/// half of the console wave enter (`lower::lds_meetings` with the lane's number): one host wave
/// holds all of them, and the halves meet before and after the region.
const HALF_WAVE_LDS: &[u64] = include!("by_hash/half_wave_lds.rs");

/// Programs whose lane reads (`v_readlane_b32` at a lane of the other host wave, in a block
/// every lane runs) that stand together in one block share their two group barriers, one LDS
/// dword each (`Lower::lane_reads`).
const BATCHED_LANE_READS: &[u64] = include!("by_hash/batched_lane_reads.rs");

/// Programs that load a 4-dword buffer view from their table only to read its record count
/// (dword 2) as a number, and use the view for nothing else (`Lower::descriptor_data`): the
/// count is the host view's size over the stride of the program's used-resource entry, as for
/// a view an instruction uses.
const COUNTED_VIEWS: &[u64] = include!("by_hash/counted_views.rs");

/// Programs that keep the raw reads of their constants ([`super::shader::PROMO_CBV_SPACE`]):
/// the sun shadow's tile pass and the shadow classifier, whose tiles came out dark with their
/// constants in root constant buffers.
const UNPROMOTED: &[u64] = &[0x2f03a2df10503cef, 0x9991e29feaa26e3e];

/// Programs whose immediate sampler is one of two constants by the branch the wave took
/// (`Lower::chosen_samplers`): each constant gets a static sampler of its own, the sample is made
/// with each at the same place and coordinates, and each channel is taken from the sample of the
/// edge the wave came into the join by. The host has no sampler handle that control flow picks
/// (neither a phi nor a select of handles), so the program does not translate otherwise. What
/// the console code does, and the places of each program: with the entries.
const CHOSEN_SAMPLERS: &[u64] = include!("by_hash/chosen_samplers.rs");

/// Programs of several console waves per group, on a host of 32-lane waves, whose LDS needs no
/// barrier beyond the console's own when each host wave runs as a wave of its own (local waves,
/// `lower::with_local_waves`): between two of the console's `s_barrier`s, every LDS dword that
/// one lane writes and another lane reads is touched only by atomics, or by one lane alone. The
/// two host waves of a console wave then keep every order the program relies on without the
/// group barriers a console wave split in two otherwise gets before its LDS accesses
/// (`lower::lds_meetings`), and the wave-wide values are the allocation idiom's, whose
/// reservation may be an atomic add on a counter in LDS (`lower::wave_local`), shared by the
/// whole group as a buffer counter is by every group. These programs' local waves reserve no
/// exchange dwords. (The host waves' own count, `wave_base`, keeps its barrier in the prologue.)
///
/// The number is the LDS the program's own arrays take, in dwords (the console allocates in
/// 512-byte steps): the dword the host waves count themselves with (`wave_base`) goes after it,
/// inside the 32 KiB a host group may have. Every form of the program gets its LDS cut to that
/// number, so the program must not reach past it: say in the entry what bounds its addresses.
const OWN_BARRIERS: &[(u64, u32)] = include!("by_hash/own_barriers.rs");

/// Pixel programs whose unordered views are all rasterizer ordered on the console (its
/// primitive-ordered section, which waits for the earlier overlapping waves before it reads
/// and writes them): every UAV handle of the program is declared rasterizer ordered
/// (`Shader::heap_handle`). What in the console code shows which views the section orders:
/// with the entries.
const ORDERED_VIEWS: &[u64] = include!("by_hash/ordered_views.rs");

/// Compute programs whose LDS atomic adds (`ds_add_u32`, `ds_add_rtn_u32`) are emitted as a
/// compare-exchange loop on the dword (`lower::Lower::lds_exchanged_add`) instead of an
/// `atomicrmw add`: the same value stored, the same old value returned, for a host driver that
/// refuses the pipeline of the program with the atomic add. What the program adds and what
/// the driver refuses: with the entries.
const EXCHANGED_ADDS: &[u64] = include!("by_hash/exchanged_adds.rs");

/// Programs whose point samples through an immediate sampler that rounds (truncation bit clear)
/// move their coordinates up by 1/512 of a texel, half the 1/256 grid read back on PC RDNA2 (the
/// console's own is not measured), so the host reads the texel that grid rounds to at an edge
/// (`lower`, `point_rounds`). Each entry's comment says which samples read at texel edges and
/// what reading the texel before them breaks.
const ROUNDED_POINT_SAMPLES: &[u64] = include!("by_hash/rounded_point_samples.rs");

/// Programs whose scalar buffer reads (`s_buffer_load_dword*`) of a table's SRV at an offset
/// the code computes must stop at the title's view (`Lower::smem`): each such entry is taken
/// as a slot alone (`HostShader::slot_views`), so the host binds a raw view with the title's
/// bounds and D3D12 gives zero past it, as the console's range check does.
const BOUNDED_SCALAR_READS: &[u64] = include!("by_hash/bounded_scalar_reads.rs");

/// Programs whose samples of the console's 2D array dimension read a cube array
/// (`LARP_CUBE_ARRAYS`, on unless `=0`): the code works out a face (`v_cubeid`) and adds 8 times
/// the slice, and the title binds a cube array view (`lower`, `array_kind`). The byte offset of
/// the sample. What each reads: with the entries.
const CUBE_ARRAYS: &[(u64, usize)] = include!("by_hash/cube_arrays.rs");

fn cube_arrays_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| on_unless_zero("LARP_CUBE_ARRAYS"))
}

/// Programs of [`Rule::WaveWide`] with a byte range `[from, to)` in which each host wave may take
/// its own lanes' answers (`LARP_LOCAL_WAVE_BODY`, on unless `=0`), with no exchange through group
/// memory. What makes that enough there: with the entries.
const LOCAL_WAVE_BODY: &[(u64, usize, usize)] = include!("by_hash/local_wave_body.rs");

fn local_wave_body_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| on_unless_zero("LARP_LOCAL_WAVE_BODY"))
}

/// The lowering details switched on for one program. The default switches nothing on.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Lowering {
    /// [`ALIKE`].
    pub alike: bool,
    /// [`HALF_WAVE_LDS`].
    pub halves: bool,
    /// [`BATCHED_LANE_READS`].
    pub batch: bool,
    /// [`COUNTED_VIEWS`].
    pub counted: bool,
    /// [`CHOSEN_SAMPLERS`].
    pub chosen_samplers: bool,
    /// [`OWN_BARRIERS`]: the dwords of LDS the program's own arrays take.
    pub own_barriers: Option<u32>,
    /// [`ORDERED_VIEWS`].
    pub ordered_views: bool,
    /// [`EXCHANGED_ADDS`].
    pub exchanged_adds: bool,
    /// [`ROUNDED_POINT_SAMPLES`].
    pub rounded_points: bool,
    /// [`BOUNDED_SCALAR_READS`].
    pub bounded_scalar_reads: bool,
    /// [`CUBE_ARRAYS`].
    pub cube_array_sample: Option<usize>,
    /// [`LOCAL_WAVE_BODY`]: the byte range `[from, to)`.
    pub local_wave_body: Option<(usize, usize)>,
    /// Table view containing a scalar unsigned UAV: user-data index and table dword.
    pub uint_buffer: Option<(u8, u32)>,
    /// [`TILED_SHADOWS`]: fused multiply-adds are a product and a sum.
    pub split_fma: bool,
    /// [`UNPROMOTED`].
    pub unpromoted: bool,
}

/// The lowering details of the program in `c`.
pub(super) fn lowering(c: &Container) -> Lowering {
    lowering_of(hash(c))
}

fn lowering_of(h: u64) -> Lowering {
    Lowering {
        alike: ALIKE.contains(&h),
        halves: HALF_WAVE_LDS.contains(&h),
        batch: BATCHED_LANE_READS.contains(&h),
        counted: COUNTED_VIEWS.contains(&h),
        chosen_samplers: CHOSEN_SAMPLERS.contains(&h),
        own_barriers: OWN_BARRIERS.iter().find(|e| e.0 == h).map(|e| e.1),
        ordered_views: ORDERED_VIEWS.contains(&h),
        exchanged_adds: EXCHANGED_ADDS.contains(&h),
        rounded_points: ROUNDED_POINT_SAMPLES.contains(&h),
        bounded_scalar_reads: BOUNDED_SCALAR_READS.contains(&h),
        cube_array_sample: CUBE_ARRAYS.iter().find(|e| e.0 == h && cube_arrays_on()).map(|e| e.1),
        local_wave_body: LOCAL_WAVE_BODY
            .iter()
            .find(|e| e.0 == h && super::host_uses_wave32() && local_wave_body_on())
            .map(|e| (e.1, e.2)),
        // The shadow and raster classifiers access packed tile flags through R32_UINT.
        uint_buffer: matches!(h, 0x9991e29feaa26e3e | 0x67353810417f6c19 | 0x4e9b58cc637d9272)
            .then_some((4, 480)),
        split_fma: TILED_SHADOWS.contains(&h),
        unpromoted: UNPROMOTED.contains(&h),
    }
}

thread_local! {
    /// The lowering details of the program being emitted on this thread ([`enter_lowering`]).
    static LOWERING: std::cell::Cell<Lowering> =
        const { std::cell::Cell::new(Lowering {
            alike: false,
            halves: false,
            batch: false,
            counted: false,
            chosen_samplers: false,
            own_barriers: None,
            ordered_views: false,
            exchanged_adds: false,
            rounded_points: false,
            bounded_scalar_reads: false,
            cube_array_sample: None,
            local_wave_body: None,
            uint_buffer: None,
            split_fma: false,
            unpromoted: false,
        }) };
}

/// Restores the details that held before [`enter_lowering`] when dropped.
pub(super) struct EnteredLowering(Lowering);

impl Drop for EnteredLowering {
    fn drop(&mut self) {
        LOWERING.set(self.0);
    }
}

/// Makes `l` the current details on this thread until the result is dropped: the lowering
/// reads them ([`current_lowering`]) for every form of the program it tries.
pub(super) fn enter_lowering(l: Lowering) -> EnteredLowering {
    EnteredLowering(LOWERING.replace(l))
}

/// The lowering details of the program being emitted on this thread; none outside
/// [`enter_lowering`].
pub(super) fn current_lowering() -> Lowering {
    LOWERING.get()
}

/// Programs whose stripped forms (`ir::without_early_outs`, `ir::without_skips`, alone or under
/// the wave-wide branches) keep each `s_cbranch_execz` they leave out as a mark, and keep a wave
/// that has no lane left there from what the console does not run behind it (`ir::gone_on`,
/// `lower::Lower::gone`): at an early-out it ends; behind a skip it loads and stores nothing and
/// leaves every loop at its next test. What in the console code asks for it: with the entries.
///
/// Keyed by hash so that no other program reaches the code: CS_ClusterLightsWorldSpace
/// (d3e5b737ea7cc150), whose APPROXIMATE local-waves form also leaves early-outs out, chose
/// another form with it and stays as it was.
pub(super) const STRIPPED_GONE: &[u64] = include!("by_hash/stripped_gone.rs");

/// Whether the program in `c` is one of [`STRIPPED_GONE`].
pub(super) fn stripped_gone(c: &Container) -> bool {
    stripped_gone_of(hash(c))
}

fn stripped_gone_of(h: u64) -> bool {
    if tiled_shadow_larpcity() && TILED_SHADOW_LARPCITY.contains(&h) {
        return false;
    }
    STRIPPED_GONE.contains(&h)
}

/// The host is an NVIDIA card on Windows' own D3D12 (set when the host device is made, before any
/// program is translated): [`tiled_shadows_mode`]'s default.
static HOST_NVIDIA_WINDOWS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Called by the GPU layer when its device is made.
pub fn set_host_nvidia_windows(on: bool) {
    HOST_NVIDIA_WINDOWS.store(on, std::sync::atomic::Ordering::Relaxed);
}

/// What [`set_host_nvidia_windows`] said.
pub(super) fn host_nvidia_windows() -> bool {
    HOST_NVIDIA_WINDOWS.load(std::sync::atomic::Ordering::Relaxed)
}

/// `LARP_TILED_SHADOWS` (read once): unset or `default` takes `larpcity` on an NVIDIA card on
/// native Windows (clears 16x16 shadow stair-stepping on RTX 40/50 without affecting Wine/AMD),
/// `stripped` forces the stripped forms anywhere, and `larpcity` enables them anywhere.
fn tiled_shadows_mode() -> &'static str {
    static MODE: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    MODE.get_or_init(|| {
        let asked = std::env::var("LARP_TILED_SHADOWS")
            .map(|v| v.trim().to_ascii_lowercase())
            .unwrap_or_default();
        match asked.as_str() {
            "" | "default" if HOST_NVIDIA_WINDOWS.load(std::sync::atomic::Ordering::Relaxed) => {
                "larpcity".to_owned()
            }
            "" | "default" | "stripped" => String::new(),
            _ => asked,
        }
    })
}

fn tiled_shadow_larpcity() -> bool {
    matches!(tiled_shadows_mode(), "larpcity" | "all" | "pairs")
}

/// Tiled shadow programs (no LDS, no `s_barrier`, no cross-lane value moves) whose stripped forms
/// leave 16x16 stair-step blocks on native Windows NVIDIA cards (RTX 40/50); running them as lane
/// pairs removes the blocks (`R16 b89833a` / LarpCity #2586).
const TILED_SHADOW_LARPCITY: &[u64] = &[
    0x65de113e23fa4fdd, // CS_ShadowRenderTiledMisc
    0x466ec41d3f9d24c0, // CS_ShadowRenderTiledMiscPPPC
    0x56f3bf2d9388e5a7, // CS_ShadowRenderTiledMiscCBPPPC
    0x31d703207b51549a, // CS_ShadowRenderTiledMiscAlpha
    0x240cb516c1af0bc3, // CS_ShadowRenderTiledMiscHair
    0x1d44a723bdebbf27, // CS_ShadowRenderTiledMiscHairAlpha
    0xb4b0427232707598, // CS_ShadowRenderTiledMiscHairPPPC
    0xabd7a22106898c66, // CS_ShadowRenderTiledMiscHairAlphaPPPC
    0xab5455fc6abb804f, // CS_ShadowRenderTiledCascadesAlpha
    0xd7db57731ada919b, // CS_ShadowRenderTiledCascadesAlphaPPPC
    0x804b342cb4b9d1e9, // CS_ShadowRenderTiledMiscCB
];

/// Every tiled shadow program (`CS_ShadowRenderTiled*`): the family whose fused multiply-adds
/// come out wrong as DXIL `FMad` on NVIDIA (hard 16 x 16 blocks and an X-shaped cross on sunlit
/// faces, seen with CascadesAlpha), so theirs are a product and a sum
/// (`lower::fma_split_on`).
const TILED_SHADOWS: &[u64] = &[
    0x191ecaed66eea3b1, // CS_ShadowRenderTiledCascades
    0xbe6ce5d849d51127, // CS_ShadowRenderTiledCascadesCB
    0xce79e9eba7ae0348, // CS_ShadowRenderTiledCascadesPPPC
    0x20b78ee12ecdb57d, // CS_ShadowRenderTiledCascadesCBPPPC
    0xab5455fc6abb804f, // CS_ShadowRenderTiledCascadesAlpha
    0x922e1d0ee1e19a85, // CS_ShadowRenderTiledCascadesAlphaCB
    0xd7db57731ada919b, // CS_ShadowRenderTiledCascadesAlphaPPPC
    0xf133e35efed2a48a, // CS_ShadowRenderTiledCascadesAlphaCBPPPC
    0x65de113e23fa4fdd, // CS_ShadowRenderTiledMisc
    0x804b342cb4b9d1e9, // CS_ShadowRenderTiledMiscCB
    0x466ec41d3f9d24c0, // CS_ShadowRenderTiledMiscPPPC
    0x56f3bf2d9388e5a7, // CS_ShadowRenderTiledMiscCBPPPC
    0x31d703207b51549a, // CS_ShadowRenderTiledMiscAlpha
    0xfa0bd10a35bfef3c, // CS_ShadowRenderTiledMiscAlphaPPPC
    0x240cb516c1af0bc3, // CS_ShadowRenderTiledMiscHair
    0xb4b0427232707598, // CS_ShadowRenderTiledMiscHairPPPC
    0x1d44a723bdebbf27, // CS_ShadowRenderTiledMiscHairAlpha
    0xabd7a22106898c66, // CS_ShadowRenderTiledMiscHairAlphaPPPC
];

/// The hash `c` is known by, as a number (its 16 hex digits).
pub(super) fn hash(c: &Container) -> u64 {
    let h = blake3::hash(c.raw);
    u64::from_be_bytes(h.as_bytes()[..8].try_into().expect("8 bytes"))
}

/// The rule for the program in `c`, if it has one.
pub(super) fn rule(c: &Container) -> Option<Rule> {
    rule_of(hash(c))
}

fn rule_of(h: u64) -> Option<Rule> {
    if tiled_shadow_larpcity() && TILED_SHADOW_LARPCITY.contains(&h) {
        return Some(Rule::LanePairs);
    }
    WHOLE.iter().find(|e| e.0 == h).map(|e| e.1)
}

/// [`rules_for`] of a program no table names.
pub const NO_RULES: [u8; 32] = [0; 32];

/// The rules by hash that apply to the program in `container`, as one digest of their values
/// (not of their source text, so that a comment or the order of a table's entries changes
/// nothing): what each lookup above gives for it, the same lookups [`super::translate`]
/// consults, and the [`super::sites`] entry ([`super::sites::feed`]), each in a canonical
/// encoding behind a tag of its own; [`NO_RULES`] when none applies. The shader cache keys
/// each translation on it (`larp-gpu` `shader_cache`), and the tables' data files
/// (`by_hash/`, `sites/`) are not among the translator's sources ([`crate::sources`]): an
/// entry edited, added or removed changes the key of the programs it applies to and of no
/// other. What an entry's fields mean is this file's and the lowering's code, which are.
pub fn rules_for(container: &[u8]) -> [u8; 32] {
    let Ok(c) = Container::parse(container) else {
        return NO_RULES;
    };
    let program = super::translated_program(&c).ok();
    rules_for_program(&c, program.as_ref())
}

/// [`rules_for`] of the parsed `c`, whose program `translate` builds is `program`.
pub(super) fn rules_for_program(c: &Container, program: Option<&crate::native::NativeProgram>) -> [u8; 32] {
    let h = hash(c);
    let mut f = Feed(blake3::Hasher::new());
    let mut any = false;
    // [`CODE`], by the code of the program `translate` builds from
    // (`NativeProgram::patched_code`), on this host
    for rule in program.into_iter().flat_map(|p| code_rules(&p.code)) {
        let Code { len, fnv, from, to, words, every_host } = rule;
        f.u64(1);
        f.usize(*len);
        f.u64(*fnv);
        f.usize(*from);
        f.usize(*to);
        f.list(words, |f, &w| f.u32(w));
        f.bool(*every_host);
        any = true;
    }
    // [`lds_rule`]'s, by the same code
    if let Some(bytes) = program.and_then(|p| lds_rule(&p.code)) {
        f.u64(0x4c44_535f_4259_5445); // "LDS_BYTE"
        f.u32(bytes);
        any = true;
    }
    // [`TABLE`], by the code's key
    let r = rules(c);
    if r != Rules::default() {
        let Rules { swizzle_exec, unread } = r;
        f.u64(2);
        f.bool(swizzle_exec);
        f.list(unread, |f, u| {
            let Unread { join, from, regs } = u;
            f.usize(*join);
            f.usize(*from);
            f.list(regs, |f, &r| f.reg(r));
        });
        any = true;
    }
    // [`WHOLE`]
    if let Some(rule) = rule_of(h) {
        f.u64(3);
        f.u64(match rule {
            Rule::WaveWide => 0,
            Rule::LanePairs => 1,
            Rule::ConsoleBranches => 2,
            Rule::WaveWideMade => 3,
            Rule::LocalWaves => 4,
        });
        any = true;
    }
    // the lowering lists
    let l = lowering_of(h);
    if l != Lowering::default() {
        let Lowering {
            alike,
            halves,
            batch,
            counted,
            chosen_samplers,
            own_barriers,
            ordered_views,
            exchanged_adds,
            rounded_points,
            bounded_scalar_reads,
            cube_array_sample,
            local_wave_body,
            uint_buffer,
            split_fma,
            unpromoted,
        } = l;
        f.u64(4);
        for on in [alike, halves, batch, counted, chosen_samplers] {
            f.bool(on);
        }
        match own_barriers {
            None => f.u64(0),
            Some(dwords) => {
                f.u64(1);
                f.u32(dwords);
            }
        }
        f.bool(ordered_views);
        f.bool(exchanged_adds);
        if let Some((user_data, dword)) = uint_buffer {
            f.u64(8);
            f.u64(u64::from(user_data));
            f.u32(dword);
        }
        // (fed only when on, so the keys of the programs listed before it stay as they were)
        if rounded_points {
            f.u64(9);
        }
        if bounded_scalar_reads {
            f.u64(10);
        }
        if let Some(offset) = cube_array_sample {
            f.u64(15);
            f.usize(offset);
        }
        if let Some((from, to)) = local_wave_body {
            f.u64(16);
            f.usize(from);
            f.usize(to);
        }
        if split_fma {
            f.u64(17);
        }
        if unpromoted {
            f.u64(18);
        }
        any = true;
    }
    if idle_lds_reads_of(h) {
        f.u64(5);
        any = true;
    }
    if stripped_gone_of(h) {
        f.u64(6);
        any = true;
    }
    if sound_legacy_muls_of(h) {
        f.u64(14);
        any = true;
    }
    // (tag 7)
    any |= super::sites::feed(h, &mut f);
    if any { *f.0.finalize().as_bytes() } else { NO_RULES }
}

/// The encoding [`rules_for`] digests: every number as 8 bytes little-endian, a list with its
/// length first, a choice by a number of its own.
pub(super) struct Feed(blake3::Hasher);

impl Feed {
    pub(super) fn u64(&mut self, v: u64) {
        self.0.update(&v.to_le_bytes());
    }

    pub(super) fn usize(&mut self, v: usize) {
        self.u64(v as u64);
    }

    pub(super) fn u32(&mut self, v: u32) {
        self.u64(u64::from(v));
    }

    pub(super) fn u8(&mut self, v: u8) {
        self.u64(u64::from(v));
    }

    pub(super) fn bool(&mut self, v: bool) {
        self.u64(u64::from(v));
    }

    pub(super) fn reg(&mut self, r: Reg) {
        match r {
            Reg::S(n) => {
                self.u64(0);
                self.u8(n);
            }
            Reg::Scc => self.u64(1),
            Reg::V(n) => {
                self.u64(2);
                self.u8(n);
            }
        }
    }

    pub(super) fn list<T>(&mut self, items: &[T], mut each: impl FnMut(&mut Self, &T)) {
        self.usize(items.len());
        for item in items {
            each(self, item);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: GiUltra = GiUltra { reflect: true, probes: true, light_probes: true };
    const NONE: GiUltra = GiUltra { reflect: false, probes: false, light_probes: false };

    /// The listed programs' legacy multiplies keep their guards, and the rule is part of their
    /// key and of no other program's.
    #[test]
    fn sound_legacy_muls_names_each_program_once() {
        assert_eq!(SOUND_LEGACY_MULS.len(), 57);
        let distinct: std::collections::HashSet<u64> = SOUND_LEGACY_MULS.iter().copied().collect();
        assert_eq!(distinct.len(), 57);
        assert!(sound_legacy_muls_of(0x93cb_d0fb_e56c_13e3));
        assert!(!sound_legacy_muls_of(0x93cb_d0fb_e56c_13e2));
    }

    /// Each program once per table: of a hash [`TABLE`], [`WHOLE`] or [`OWN_BARRIERS`] names
    /// twice only the first entry would be read, and a list that names one twice holds a copy
    /// meant for another program. ([`CODE`] may hold several stretches of one program's code.)
    /// The tables are grouped by program family, not sorted; lookups and [`rules_for`] do not
    /// depend on the order.
    #[test]
    fn rounded_point_samples_reach_the_lowering() {
        assert!(!ROUNDED_POINT_SAMPLES.is_empty());
        for &h in ROUNDED_POINT_SAMPLES {
            assert!(lowering_of(h).rounded_points, "{h:016x}");
        }
        assert!(!lowering_of(0).rounded_points);
    }

    #[test]
    fn cube_array_programs_reach_the_lowering() {
        assert_eq!(CUBE_ARRAYS.len(), 6);
        for &(h, offset) in CUBE_ARRAYS {
            assert_eq!(lowering_of(h).cube_array_sample, cube_arrays_on().then_some(offset));
        }
        assert_eq!(lowering_of(0).cube_array_sample, None);
    }

    #[test]
    fn local_wave_bodies_are_of_wave_wide_programs() {
        assert_eq!(LOCAL_WAVE_BODY.len(), 3);
        for &(h, from, to) in LOCAL_WAVE_BODY {
            assert_eq!(rule_of(h), Some(Rule::WaveWide));
            assert!(from < to);
            let on = super::super::host_uses_wave32() && local_wave_body_on();
            assert_eq!(lowering_of(h).local_wave_body, on.then_some((from, to)));
        }
        assert_eq!(lowering_of(0).local_wave_body, None);
    }

    #[test]
    fn listed_programs_keep_their_constants_raw() {
        for h in [0x2f03_a2df_1050_3cef, 0x9991_e29f_eaa2_6e3e] {
            assert!(lowering_of(h).unpromoted, "{h:016x}");
        }
        assert!(!lowering_of(0).unpromoted);
    }

    #[test]
    fn tables_name_each_program_once() {
        let tables: [(&str, Vec<u64>); 18] = [
            ("TILED_SHADOWS", TILED_SHADOWS.to_vec()),
            ("UNPROMOTED", UNPROMOTED.to_vec()),
            ("CUBE_ARRAYS", CUBE_ARRAYS.iter().map(|e| e.0).collect()),
            ("LOCAL_WAVE_BODY", LOCAL_WAVE_BODY.iter().map(|e| e.0).collect()),
            ("TABLE", TABLE.iter().map(|e| e.0).collect()),
            ("WHOLE", WHOLE.iter().map(|e| e.0).collect()),
            ("OWN_BARRIERS", OWN_BARRIERS.iter().map(|e| e.0).collect()),
            ("IDLE_LDS_READS", IDLE_LDS_READS.to_vec()),
            ("ALIKE", ALIKE.to_vec()),
            ("HALF_WAVE_LDS", HALF_WAVE_LDS.to_vec()),
            ("BATCHED_LANE_READS", BATCHED_LANE_READS.to_vec()),
            ("COUNTED_VIEWS", COUNTED_VIEWS.to_vec()),
            ("CHOSEN_SAMPLERS", CHOSEN_SAMPLERS.to_vec()),
            ("ORDERED_VIEWS", ORDERED_VIEWS.to_vec()),
            ("EXCHANGED_ADDS", EXCHANGED_ADDS.to_vec()),
            ("ROUNDED_POINT_SAMPLES", ROUNDED_POINT_SAMPLES.to_vec()),
            ("BOUNDED_SCALAR_READS", BOUNDED_SCALAR_READS.to_vec()),
            ("STRIPPED_GONE", STRIPPED_GONE.to_vec()),
        ];
        for (name, table) in tables {
            let mut seen = std::collections::HashSet::new();
            let twice: Vec<String> = table
                .iter()
                .filter(|&&h| !seen.insert(h))
                .map(|h| format!("{h:016x}"))
                .collect();
            assert!(twice.is_empty(), "{name} names {twice:?} more than once");
        }
    }

    /// An entry of [`LDS_BYTES`] goes with code [`GI_ULTRA_REFLECT`] replaces on every host (the
    /// header's LDS is right for the title's own code), in a header's 512-byte steps and inside the
    /// 32 KiB a host group may have; no other table replaces code in those programs, and the
    /// rules' stretches lie inside their program and apart from each other.
    #[test]
    fn gi_ultra_lds_bytes_go_with_its_replaced_code() {
        for &(len, fnv, bytes) in LDS_BYTES {
            assert!(
                GI_ULTRA_REFLECT.iter().any(|r| r.len == len && r.fnv == fnv && r.every_host),
                "{len} bytes, {fnv:#018x}: LDS for code no rule of GI_ULTRA_REFLECT replaces on every host"
            );
            assert!(bytes.is_multiple_of(512) && bytes <= 32 * 1024, "{fnv:#018x}: {bytes} bytes of LDS");
            assert_eq!(LDS_BYTES.iter().filter(|e| e.0 == len && e.1 == fnv).count(), 1);
        }
        for r in CODE {
            assert!(
                !GI_ULTRA_REFLECT.iter().any(|g| g.len == r.len && g.fnv == r.fnv),
                "{:#018x}: another table replaces code in a GI Ultra program",
                r.fnv
            );
        }
        for (i, a) in GI_ULTRA_REFLECT.iter().enumerate() {
            assert!(a.every_host, "{:#x}", a.from);
            assert!(a.from < a.to && a.to <= a.len && a.from % 4 == 0 && a.to % 4 == 0, "{:#x}", a.from);
            assert!(a.words.len() * 4 <= a.to - a.from, "{:#018x} at {:#x}: too many words", a.fnv, a.from);
            for b in &GI_ULTRA_REFLECT[i + 1..] {
                assert!(
                    a.fnv != b.fnv || a.to <= b.from || b.to <= a.from,
                    "{:#018x}: {:#x} and {:#x} overlap",
                    a.fnv,
                    a.from,
                    b.from
                );
            }
        }
        let code = vec![0u8; 8512];
        assert_eq!(lds_rule_in(&code, ALL), None, "an unlisted program of a listed length");
        assert_eq!(lds_rule_in(&code, NONE), None);
    }

    /// [`GI_ULTRA_PROBES`] has rules for exactly its two programs, under its own switch alone, and
    /// no other table replaces code in them. A stretch lies inside the code or starts right behind
    /// it, its words fit, and no two of a program overlap.
    #[test]
    fn gi_ultra_probe_rules_are_for_their_two_programs() {
        let programs = [(488960, 0xcd23_0f7c_c5d9_725e, 6), (333760, 0x8631_d364_a1b0_2e46, 2)];
        assert_eq!(GI_ULTRA_PROBES.len(), 8);
        for (len, fnv, n) in programs {
            let rules = |on| code_rules_keyed(len, fnv, on).count();
            assert_eq!(rules(ALL), n);
            assert_eq!(rules(GiUltra { probes: true, ..NONE }), n);
            assert_eq!(rules(GiUltra { probes: false, ..ALL }), 0, "{fnv:#018x}: rules of another table");
            assert_eq!(rules(NONE), 0);
            assert_eq!(code_rules_keyed(len, fnv ^ 1, ALL).count(), 0);
        }
        for (i, r) in GI_ULTRA_PROBES.iter().enumerate() {
            let at = format!("{:#018x} at {:#x}", r.fnv, r.from);
            assert!(r.every_host, "{at}");
            assert!(r.from < r.to && r.from % 4 == 0 && r.to % 4 == 0, "{at}");
            assert!(r.to <= r.len || r.from == r.len, "{at}: neither in the code nor right behind it");
            assert!(r.words.len() * 4 <= r.to - r.from, "{at}: too many words");
            for b in &GI_ULTRA_PROBES[i + 1..] {
                assert!(r.fnv != b.fnv || r.to <= b.from || b.to <= r.from, "{at}: overlaps {:#x}", b.from);
            }
        }
    }

    /// The light probes' rules are for one program, inside its code and apart, under their own switch, and
    /// its LDS is a header's and one a host group may have.
    #[test]
    fn gi_ultra_light_probe_rules_are_for_their_own_program() {
        let [(len, fnv, bytes)] = *GI_ULTRA_LIGHT_PROBE_LDS else { panic!("one program") };
        let only = GiUltra { light_probes: true, ..NONE };
        assert_eq!(code_rules_keyed(len, fnv, ALL).count(), 7);
        assert_eq!(code_rules_keyed(len, fnv, only).count(), 7);
        assert_eq!(code_rules_keyed(len, fnv, GiUltra { light_probes: false, ..ALL }).count(), 0);
        let mut end = 0;
        for r in GI_ULTRA_LIGHT_PROBES {
            assert!((r.len, r.fnv) == (len, fnv) && r.every_host, "{:#x}", r.from);
            assert!(end <= r.from && r.to <= len && r.words.len() * 4 == r.to - r.from, "{:#x}", r.from);
            end = r.to;
        }
        assert_eq!(bytes, (0x1400u32 + 12 * 32 * 32).next_multiple_of(512));
        assert!(bytes <= 32 * 1024 && !LDS_BYTES.iter().any(|e| e.1 == fnv));
        assert_eq!(lds_rule_in(&vec![0; len], ALL), None);
    }

    /// The stretch behind a program's end is reached from the place it stands in for and leads back
    /// to the instruction after it: in a program of the same length that does nothing else, the
    /// decoder walks the jump, the stretch and the way back, and from there to the end.
    #[test]
    fn gi_ultra_probe_stretches_behind_the_end_lead_back() {
        use crate::gfx10::{Flow, control, decode};
        for (len, fnv, from, back) in
            [(488960, 0xcd23_0f7c_c5d9_725e, 0x2f8, 0x34c), (333760, 0x8631_d364_a1b0_2e46, 0xc50, 0xc68)]
        {
            let mut code: Vec<u8> = S_NOP.to_le_bytes().repeat(len / 4);
            code[len - 4..].copy_from_slice(&0xBF81_0000u32.to_le_bytes()); // s_endpgm
            for rule in code_rules_keyed(len, fnv, ALL) {
                apply(&mut code, rule);
            }
            let list = decode(&code).unwrap();
            let jumps: Vec<(usize, usize)> = list
                .iter()
                .enumerate()
                .filter(|(_, i)| i.name() == Some("s_setpc_b64"))
                .map(|(n, i)| match control(i, code.len(), |at| list[..n].iter().rfind(|b| b.offset < at)).unwrap() {
                    Flow::Jump(to) => (i.offset, to),
                    flow => panic!("{:#x}: {flow:?}", i.offset),
                })
                .collect();
            assert_eq!(jumps, [(from + 16, len), (code.len() - 4, back)], "{fnv:#018x}");
            // nothing of what the jump goes over is left to run, and the rest of the program is
            assert!(!list.iter().any(|i| (from + 20..back).contains(&i.offset)));
            assert!(list.iter().any(|i| i.offset == back) && list.iter().any(|i| i.offset == len - 4));
            let last = list.last().unwrap();
            assert_eq!(last.offset + 4, code.len());
        }
    }

    #[test]
    fn gi_ultra_switch_words() {
        assert!(gi_ultra_fix_for(None), "on by default");
        for on in ["1", "on", "true", "yes", "", "garbage", " 1 "] {
            assert!(gi_ultra_fix_for(Some(on)), "{on:?}");
        }
        for off in ["0", "off", "OFF", "false", "No", " 0", "0 ", "0\r"] {
            assert!(!gi_ultra_fix_for(Some(off)), "{off:?}");
        }
    }

    /// With the switch off nothing of [`GI_ULTRA_REFLECT`] applies and, with it on, rules exist for
    /// exactly the four programs of the table (by length and FNV-1a of the code as stored): any other
    /// program, whatever its code, gets the same rules (none) either way, which is what keeps GI
    /// Low, Medium and High and every other program of the title as they are.
    #[test]
    fn gi_ultra_switch_touches_only_its_four_programs() {
        let mut keys: Vec<(usize, u64)> = GI_ULTRA_REFLECT.iter().map(|r| (r.len, r.fnv)).collect();
        keys.dedup();
        keys.sort_unstable();
        keys.dedup();
        assert_eq!(keys.len(), 4, "the four programs of GI Ultra's reflections");
        assert_eq!(LDS_BYTES.len(), 2);
        assert_eq!(
            keys,
            [
                (5504, 0x5760_82ff_a6c8_171c),
                (8512, 0x425f_4f8e_ab8c_7578),
                (9728, 0x4a91_3b36_d8c4_f41d),
                (14336, 0x0af3_8db4_05c5_9ec3)
            ]
        );
        for (len, fnv) in &keys {
            // A program of the key's length with other code is none of them.
            let other = vec![0xA5u8; *len];
            assert_ne!(code_key(&other), *fnv);
            assert_eq!(code_rules_in(&other, ALL).count(), 0, "{len}: rules for code that is not the program's");
            assert_eq!(code_rules_in(&other, NONE).count(), 0);
            // The program's own key: its rules with the switch on, none with it off.
            let on = code_rules_keyed(*len, *fnv, ALL).count();
            let n = GI_ULTRA_REFLECT.iter().filter(|r| r.len == *len && r.fnv == *fnv).count();
            assert!(n >= 8, "{len}: {n} rules");
            assert_eq!(on, n);
            assert_eq!(code_rules_keyed(*len, *fnv, GiUltra { reflect: false, ..ALL }).count(), 0);
            assert!(!CODE.iter().any(|r| r.len == *len && r.fnv == *fnv));
        }
        // A replaced stretch stays inside the code and leaves the words of every other offset alone.
        let mut code = vec![0x11u8; 8512];
        let before = code.clone();
        // rules of the opaque resolve applied to a buffer of its length: only `from..to` ranges change
        for rule in GI_ULTRA_REFLECT.iter().filter(|r| r.len == 8512) {
            apply(&mut code, rule);
        }
        let changed: Vec<usize> = (0..code.len()).filter(|&i| code[i] != before[i]).collect();
        assert!(!changed.is_empty());
        for i in changed {
            assert!(
                GI_ULTRA_REFLECT.iter().any(|r| r.len == 8512 && (r.from..r.to).contains(&i)),
                "byte {i:#x} changed outside the rules' stretches"
            );
        }
    }

    #[test]
    fn bounded_scalar_reads_name_the_decoration_blur_only() {
        for h in [0xfd67_a8f1_ed9d_bd52, 0x99c7_7b68_6a2d_332c] {
            let on = Lowering { bounded_scalar_reads: true, ..Lowering::default() };
            assert_eq!(lowering_of(h), on, "{h:016x}");
        }
        assert!(!lowering_of(0xfd67_a8f1_ed9d_bd53).bounded_scalar_reads);
        assert_eq!(BOUNDED_SCALAR_READS.len(), 2);
    }

    /// CS_Slod_BatchCull and its siblings: the halves of a group meet before its first lane takes
    /// the group off the batch's count, and again before that count is read, on hosts of 32-lane
    /// waves only.
    #[test]
    fn slod_batches_wait_for_both_halves_of_a_group() {
        const BARRIER: u32 = 0xbf8a_0000;
        // The length and the key of the code, the patch before the branch, the wait after the count.
        const PROGRAMS: [(usize, u64, usize, usize); 6] = [
            (21376, 0x0d55_91d8_3a5a_8bcb, 0x4ee8, 0x4f30),
            (11136, 0x0454_e1ad_b35e_9aac, 0x26c8, 0x2710),
            (8832, 0x3038_4946_b5c4_c819, 0x1e74, 0x1eb0),
            (8832, 0x9b23_a084_7bc3_2624, 0x1e74, 0x1eb0),
            (19584, 0x3f88_2082_9385_7e16, 0x4808, 0x4850),
            (19584, 0xf37f_3f88_02d6_64ce, 0x4800, 0x4848),
        ];
        for (len, fnv, before, after) in PROGRAMS {
            let rules: Vec<&Code> = CODE.iter().filter(|r| r.len == len && r.fnv == fnv).collect();
            let [count, read] = rules[..] else {
                panic!("{fnv:#018x}: {} rules", rules.len());
            };
            assert_eq!((count.from, read.from, read.to), (before, after, after + 4), "{fnv:#018x}");
            // The code moves by the room of a dropped wait: it fills its stretch exactly.
            assert_eq!(count.to, before + 4 * count.words.len(), "{fnv:#018x}");
            assert!(count.to <= read.from && read.to <= len, "{fnv:#018x}");
            // Every lane waits: the barrier stands before exec is cut down to the first lane.
            assert_eq!(count.words[0], BARRIER, "{fnv:#018x}");
            assert_eq!(count.words[1] & 0xff80_ff00, 0xbe80_2400, "{fnv:#018x}: s_and_saveexec_b64");
            assert_eq!(read.words, [BARRIER], "{fnv:#018x}");
            // The other lanes' branch still passes the count, and not the second wait.
            assert_eq!(count.words[2] >> 16, 0xbf88, "{fnv:#018x}: s_cbranch_execz");
            let target = before + 12 + 4 * (count.words[2] & 0xffff) as usize;
            assert!((count.to..=read.from).contains(&target), "{fnv:#018x}: to {target:#x}");
            // A host with the console's waves keeps the title's code.
            assert!(!count.every_host && !read.every_host, "{fnv:#018x}");
        }
    }
}
