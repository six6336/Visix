//! The title's screen effects left out at the settings' request: depth of field, the vignette
//! and heat haze (the `F10` rows; `LARP_DEPTH_OF_FIELD`,
//! `LARP_VIGNETTE`, `LARP_HEAT_HAZE` = 0). Each is kept unless asked. (Beer's dark screen edges
//! option is not here: the exposure grid's copy of that gradient, fd46520032208bed, has a rule of
//! its own here and keeps it, and the two must change together or blocks the grid's size show.)
//!
//! The matchers are Beer 0.13.2's (`beer-shader` `emit/postfx.rs`, GPL-3.0-or-later), shape for
//! shape. Beer changes the program inside its translator. Here the title's container is changed
//! before the translator is given it ([`given`]): the translator's sources, and with them the
//! key of every translation kept on disk, stay as they were, and only the few programs an effect
//! is left out of are translated again, under a key of their own (their content differs).
//!
//! A program one of the translator's rules by hash applies to is left as it is: those rules find
//! a program by its content, which the change would alter.

use std::borrow::Cow;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use larp_shader::gfx10::{self, Fields, Operand};
use larp_shader::{Container, FourCC, HwStage, NativeProgram};

/// Which effects are left out.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Strips {
    pub(crate) vignette: bool,
    pub(crate) dof: bool,
    pub(crate) heat_haze: bool,
}

impl Strips {
    pub(crate) fn any(self) -> bool {
        self != Strips::default()
    }
}

/// An effect's option.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Effect {
    DepthOfField,
    Vignette,
    HeatHaze,
}

/// Whether each effect is kept, as the options asked, by [`Effect`].
static KEPT: [AtomicBool; 3] = [const { AtomicBool::new(true) }; 3];
/// The effects left out, read once at the first translation ([`asked`]).
static ASKED: OnceLock<Strips> = OnceLock::new();

/// Keeps `effect` or leaves it out. Given before the title runs; asked later it takes effect at
/// the next start, as the title's programs are translated once.
pub fn ask(effect: Effect, kept: bool) {
    KEPT[effect as usize].store(kept, Ordering::Relaxed);
}

fn asked() -> Strips {
    *ASKED.get_or_init(|| {
        let out = |e: Effect| !KEPT[e as usize].load(Ordering::Relaxed);
        let strips = Strips {
            vignette: out(Effect::Vignette),
            dof: out(Effect::DepthOfField),
            heat_haze: out(Effect::HeatHaze),
        };
        if strips.any() {
            tracing::info!(
                depth_of_field = !strips.dof,
                vignette = !strips.vignette,
                heat_haze = !strips.heat_haze,
                "screen effects: some are left out (F10, picture); the programs they change are translated without them"
            );
        }
        strips
    })
}

/// `container` as the translator is to have it: with the effects asked left out of its program,
/// or as it is (nearly every program).
pub(crate) fn given(container: &[u8]) -> Cow<'_, [u8]> {
    let strips = asked();
    if !strips.any() {
        return Cow::Borrowed(container);
    }
    match without(container, strips) {
        Some(made) => Cow::Owned(made),
        None => Cow::Borrowed(container),
    }
}

/// Whether an effect is left out of `container`'s program: its replacement, written from the
/// program with the effect, is then not used.
pub(crate) fn stripped(container: &[u8]) -> bool {
    matches!(given(container), Cow::Owned(_))
}

/// Whether the program may be one of those `strips` change, by the names it carries: asked of
/// every program, so nothing is parsed for the others.
fn named(container: &[u8], strips: Strips) -> bool {
    let has = |name: &[u8]| container.windows(name.len()).any(|w| w == name);
    let small = container.len() <= 16_384;
    strips.vignette && small && has(b"Composite")
        || strips.dof
            && small
            && [&b"CoC"[..], b"DOF", b"Composite", b"TileDownsample", b"Downsample8x8"].iter().any(|n| has(n))
        || strips.heat_haze && small && has(b"HeatHaze")
}

/// `container` with `strips` left out of its programs; None where nothing changes.
fn without(container: &[u8], strips: Strips) -> Option<Vec<u8>> {
    if !named(container, strips) {
        return None;
    }
    let c = Container::parse(container).ok()?;
    let part = c.part(FourCC::DXIL)?;
    let programs = larp_shader::native_programs(part.data).ok()?;
    let changes: Vec<(Vec<u8>, Vec<(usize, u32)>)> = programs
        .iter()
        .map(|p| (p.code.clone(), patches(p, strips)))
        .filter(|(_, words)| !words.is_empty())
        .collect();
    if changes.is_empty() {
        return None;
    }
    static SAID: AtomicU32 = AtomicU32::new(0);
    let hash = blake3::hash(container).to_hex();
    let hash = &hash[..16];
    if larp_shader::emit::rules_for(container) != [0; 32] {
        if SAID.fetch_add(1, Ordering::Relaxed) < 16 {
            tracing::info!(hash, "screen effects: a program with a rule of its own keeps its effects");
        }
        return None;
    }
    let made = rewritten(container, &changes);
    match &made {
        Some(_) => tracing::debug!(hash, ?strips, "screen effects: left out of this program"),
        None => {
            if SAID.fetch_add(1, Ordering::Relaxed) < 16 {
                tracing::warn!(hash, "screen effects: this program could not be changed and keeps its effects");
            }
        }
    }
    made
}

/// Where the DXIL part's table of extra data begins, its entry kind for console programs, and
/// the packed programs' header (`larp_shader::native`).
const XDAT: usize = 0x18;
const NATIVE: u32 = 0x0d;
const PACKED_HEADER: usize = 0x18;

fn word(data: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(data.get(at..at + 4)?.try_into().ok()?))
}

fn set_word(data: &mut [u8], at: usize, value: u32) -> Option<()> {
    data.get_mut(at..at + 4)?.copy_from_slice(&value.to_le_bytes());
    Some(())
}

/// `container` with the console code of `changes` (each a program's code and its words to
/// replace, by byte offset) changed. The code lies in a packed blob, which is written again,
/// stored without compression, behind the DXIL part's data; the parts behind it move up. The
/// result is read back: None unless it holds exactly the programs wanted.
fn rewritten(container: &[u8], changes: &[(Vec<u8>, Vec<(usize, u32)>)]) -> Option<Vec<u8>> {
    let c = Container::parse(container).ok()?;
    let part = c.part(FourCC::DXIL)?;
    let before = larp_shader::native_programs(part.data).ok()?;
    let mut data = part.data.to_vec();
    if data.get(XDAT..XDAT + 4)? != b"XDAT" {
        return None;
    }
    let mut left: Vec<&(Vec<u8>, Vec<(usize, u32)>)> = changes.iter().collect();
    for i in 0..word(&data, XDAT + 4)? as usize {
        let at = XDAT + 12 + 12 * i;
        if word(&data, at)? != NATIVE {
            continue;
        }
        let (offset, size) = (word(&data, at + 4)? as usize, word(&data, at + 8)? as usize);
        let blob = data.get(offset..offset.checked_add(size)?)?;
        let mut header = blob.get(..PACKED_HEADER)?.to_vec();
        let mut plain = unpacked(blob)?;
        let mut changed = false;
        left.retain(|(code, words)| {
            // (found once only: a code that lies there twice is not told apart)
            let mut found = plain.windows(code.len()).enumerate().filter(|(_, w)| w == code).map(|(n, _)| n);
            let (Some(base), None) = (found.next(), found.next()) else { return true };
            for &(at, value) in words {
                plain[base + at..base + at + 4].copy_from_slice(&value.to_le_bytes());
            }
            changed = true;
            false
        });
        if !changed {
            continue;
        }
        let packed = zlib_stored(&plain);
        header[8..16].copy_from_slice(&(packed.len() as u64).to_le_bytes());
        while data.len() % 4 != 0 {
            data.push(0);
        }
        let (new_at, new_size) = (data.len(), header.len() + packed.len());
        data.extend(header);
        data.extend(packed);
        set_word(&mut data, at + 4, u32::try_from(new_at).ok()?)?;
        set_word(&mut data, at + 8, u32::try_from(new_size).ok()?)?;
    }
    while data.len() % 4 != 0 {
        data.push(0);
    }
    if !left.is_empty() {
        return None;
    }
    let total = word(container, 0x18)? as usize;
    let grown = data.len() - part.data.len();
    let body = part.offset + 8;
    let mut out = container.get(..body)?.to_vec();
    out.extend(&data);
    out.extend(container.get(body + part.data.len()..total)?);
    set_word(&mut out, part.offset + 4, u32::try_from(data.len()).ok()?)?;
    set_word(&mut out, 0x18, u32::try_from(total + grown).ok()?)?;
    for i in 0..word(container, 0x1C)? as usize {
        let at = 0x20 + 4 * i;
        let offset = word(container, at)?;
        if offset as usize > part.offset {
            set_word(&mut out, at, offset + grown as u32)?;
        }
    }
    let after = larp_shader::native_programs(Container::parse(&out).ok()?.part(FourCC::DXIL)?.data).ok()?;
    let wanted: Vec<NativeProgram> = before
        .into_iter()
        .map(|mut p| {
            if let Some((_, words)) = changes.iter().find(|(code, _)| *code == p.code) {
                put_words(&mut p.code, words);
            }
            p
        })
        .collect();
    (after == wanted).then_some(out)
}

fn put_words(code: &mut [u8], words: &[(usize, u32)]) {
    for &(at, value) in words {
        code[at..at + 4].copy_from_slice(&value.to_le_bytes());
    }
}

/// What a packed blob holds (as `larp_shader::native` reads it: version 3 of the format).
fn unpacked(blob: &[u8]) -> Option<Vec<u8>> {
    if blob.get(..4)? != b"XBCH" || word(blob, 4)? != 3 {
        return None;
    }
    let size = |at: usize| Some(u64::from_le_bytes(blob.get(at..at + 8)?.try_into().ok()?) as usize);
    let (packed, plain) = (size(8)?, size(16)?);
    if plain > 16 << 20 {
        return None;
    }
    let stream = blob.get(PACKED_HEADER..PACKED_HEADER.checked_add(packed)?)?;
    let mut out = vec![0; plain];
    let mut inflate = zlib_rs::Inflate::new(true, 15);
    let _ = inflate.decompress(stream, &mut out, zlib_rs::InflateFlush::Finish).ok()?;
    (inflate.total_out() as usize == plain).then_some(out)
}

/// `data` as a zlib stream of stored blocks.
fn zlib_stored(data: &[u8]) -> Vec<u8> {
    let mut out = vec![0x78, 0x01];
    let mut blocks = data.chunks(0xffff).peekable();
    if blocks.peek().is_none() {
        out.extend([1, 0, 0, 0xff, 0xff]);
    }
    while let Some(block) = blocks.next() {
        out.push(u8::from(blocks.peek().is_none()));
        out.extend((block.len() as u16).to_le_bytes());
        out.extend((!(block.len() as u16)).to_le_bytes());
        out.extend(block);
    }
    let (mut a, mut b) = (1u32, 0u32);
    for &byte in data {
        a = (a + u32::from(byte)) % 65521;
        b = (b + a) % 65521;
    }
    out.extend((b << 16 | a).to_be_bytes());
    out
}

/// `s_cbranch_scc1 +83` and the `s_branch +83` that replaces it.
const GUARD: u32 = 0xbf85_0053;
const ALWAYS: u32 = 0xbf82_0053;

/// The vignette's guard (`PS_Composite*` and `PS_LateComposite` share an
/// inline `ApplyVignette` block behind one constant): `s_buffer_load_dwordx4 s[d:d+3], _, 544` ; `s_waitcnt` ;
/// `s_cmp_eq_u32 s[d+3], 0` ; `s_cbranch_scc1 +83`. The branch's byte offset.
fn vignette_branch(native: &NativeProgram) -> Option<(usize, u32)> {
    if native.stage != HwStage::Ps {
        return None;
    }
    let insns = gfx10::decode(&native.code).ok()?;
    insns.windows(4).find_map(|w| {
        let [load, wait, cmp, branch] = w else {
            return None;
        };
        if load.name() != Some("s_buffer_load_dwordx4")
            || wait.name() != Some("s_waitcnt")
            || cmp.name() != Some("s_cmp_eq_u32")
            || branch.name() != Some("s_cbranch_scc1")
            || branch.words.first().copied() != Some(GUARD)
        {
            return None;
        }
        let Fields::Smem {
            data: Some(Operand::Scalar { code: d, dwords: 4 }),
            offset: 544,
            ..
        } = load.fields(native.wave64)
        else {
            return None;
        };
        let Fields::Sop { src, .. } = cmp.fields(native.wave64) else {
            return None;
        };
        let weight = [
            Operand::Scalar {
                code: d.saturating_add(3),
                dwords: 1,
            },
            Operand::Const(128),
        ];
        (src.as_slice() == weight).then_some((branch.offset, ALWAYS))
    })
}

/// Depth of field (`BEER_DEPTH_OF_FIELD=0`): the programs that need a pixel's
/// circle of confusion work it out inline and end with a clamp to 23 pixels,
/// `v_med3_f32 coc, x, low, 23.0`, `low` being -23.0 (`s_mov_b32 low, -23.0`
/// earlier) or, where one side only is wanted, 0. Each such clamp becomes
/// `v_mov_b32 coc, 0` and two `s_nop` (the same three dwords): everything is
/// in focus. The branches that skip the sum already give 0. Seen in
/// `PS_CopyColorAndCoC`, `PS_DownsampleColorAndCoC`, the tile
/// classifications, the `DOFAware` temporal resolves and some composites.
fn dof_clamps(native: &NativeProgram) -> Vec<(usize, u32)> {
    const MAX: u32 = 0x41b8_0000; // 23.0
    const MIN: u32 = 0xc1b8_0000; // -23.0
    const LITERAL: u32 = 0xff;
    const ZERO: u32 = 0x80; // the inline constant 0
    const NOP: u32 = 0xbf80_0000;
    if !matches!(native.stage, HwStage::Ps | HwStage::Cs) {
        return Vec::new();
    }
    let Ok(insns) = gfx10::decode(&native.code) else {
        return Vec::new();
    };
    let mut lows: Vec<u32> = Vec::new();
    let mut out = Vec::new();
    for i in &insns {
        match *i.words.as_slice() {
            // s_mov_b32 s<d>, -23.0
            [w, MIN] if w & 0xff80_ffff == 0xbe80_03ff => lows.push((w >> 16) & 0x7f),
            // v_med3_f32, no abs, clamp or output modifiers
            [w0, w1, MAX] if w0 >> 8 == 0x00d5_5700 && w1 >> 27 == 0 => {
                let (low, high) = ((w1 >> 9) & 0x1ff, (w1 >> 18) & 0x1ff);
                if high == LITERAL && (low == ZERO || lows.contains(&low)) {
                    let mov = 0x7e00_0200 | ((w0 & 0xff) << 17) | ZERO;
                    out.extend([(i.offset, mov), (i.offset + 4, NOP), (i.offset + 8, NOP)]);
                }
            }
            _ => {}
        }
    }
    out
}

/// Heat haze (`BEER_HEAT_HAZE=0`) in `PS_EarlyComposite_HeatHaze_*`: the
/// four early-composite variants (`Simple`, `Double`, and their `Downsample`
/// counterparts) test the heat-haze intensity constants at CB offset `0x118`,
/// preload the undistorted `(uv.x, uv.y)` into the export VGPRs, and guard
/// the entire 8-sample spherical-noise UV distortion block with
/// `s_cbranch_vccnz +rel16`. Turning that conditional branch into an
/// unconditional `s_branch +rel16` takes the shader's own built-in no-haze
/// fast path, exporting clean undistorted UVs while leaving the rest of the
/// early composite intact.
fn early_composite_heat_haze_branch(native: &NativeProgram) -> Option<(usize, u32)> {
    if native.stage != HwStage::Ps {
        return None;
    }
    let insns = gfx10::decode(&native.code).ok()?;
    insns.windows(11).find_map(|w| {
        let [load, wait, or, cmp, csel, mov_f, vcmp, mov_y, mov_x, andn2, branch] = w else {
            return None;
        };
        if load.name() != Some("s_buffer_load_dwordx2")
            || wait.name() != Some("s_waitcnt")
            || or.name() != Some("s_or_b32")
            || cmp.name() != Some("s_cmp_lg_u32")
            || csel.name() != Some("s_cselect_b32")
            || mov_f.name() != Some("v_mov_b32")
            || vcmp.name() != Some("v_cmp_eq_u32")
            || mov_y.name() != Some("v_mov_b32")
            || mov_x.name() != Some("v_mov_b32")
            || andn2.name() != Some("s_andn2_b64")
            || branch.name() != Some("s_cbranch_vccnz")
        {
            return None;
        }
        let Fields::Smem {
            data: Some(Operand::Scalar { dwords: 2, .. }),
            offset: 0x118,
            ..
        } = load.fields(native.wave64)
        else {
            return None;
        };
        let &[word] = branch.words.as_slice() else {
            return None;
        };
        let rel = word & 0xffff;
        if word >> 16 != 0xbf87 || rel == 0 || rel >= 0x8000 {
            return None;
        }
        Some((branch.offset, 0xbf82_0000 | rel))
    })
}

/// Heat haze (`BEER_HEAT_HAZE=0`) in `CS_ApplyDiffusionInScattering_HeatHaze`
/// and `CS_IndirectApplyDiffusionInScattering_HeatHaze`: both compute shaders
/// split lanes into a "no heat haze" `if` branch (`v_mov_b32 v<h>, 0;
/// s_waitcnt vmcnt(0)`) and a heat-haze `else` branch (`s_andn2_b64 exec,
/// s[save], exec; s_cbranch_execz +rel`) containing the 6-sample spherical
/// noise distortion guarded by the `1e-5` (`0x3727c5ac`) amplitude threshold,
/// followed by the atmospheric sky/in-scattering pass. Making every active
/// lane take the `if` branch (`s_and_saveexec_b64 s[d:d+1], vcc` ->
/// `s_mov_b64 s[d:d+1], exec`, or `v_cmpx_eq_u32 exec, 0, v<m>` -> `s_nop`)
/// zeros the haze factor, skips the entire heat-haze distortion & motion
/// perturbation block, preserves `vcc`, and leaves sky/atmosphere scattering
/// untouched.
fn scattering_heat_haze_guard(native: &NativeProgram) -> Option<(usize, u32)> {
    const THRESHOLD: u32 = 0x3727_c5ac; // 1e-5f heat-haze amplitude threshold
    const NOP: u32 = 0xbf80_0000;
    if native.stage != HwStage::Cs {
        return None;
    }
    let insns = gfx10::decode(&native.code).ok()?;
    let has_threshold = insns.iter().any(|i| {
        i.name() == Some("v_cmpx_lt_f32") && matches!(i.words.as_slice(), [_, THRESHOLD])
    });
    if !has_threshold {
        return None;
    }
    insns.windows(6).find_map(|w| {
        let [guard, skip_if, zero, wait, flip, skip_else] = w else {
            return None;
        };
        if skip_if.name() != Some("s_cbranch_execz")
            || skip_if.words.first().copied() != Some(0xbf88_0002)
            || zero.name() != Some("v_mov_b32")
            || !matches!(zero.words.as_slice(), &[z] if z & 0xfe01_ffff == 0x7e00_0280)
            || wait.name() != Some("s_waitcnt")
            || flip.name() != Some("s_andn2_b64")
            || skip_else.name() != Some("s_cbranch_execz")
        {
            return None;
        }
        let &[else_w] = skip_else.words.as_slice() else {
            return None;
        };
        let rel = else_w & 0xffff;
        if else_w >> 16 != 0xbf88 || rel < 0x100 || rel >= 0x8000 {
            return None;
        }
        let &[gw] = guard.words.as_slice() else {
            return None;
        };
        if guard.name() == Some("s_and_saveexec_b64") && gw & 0xff80_ffff == 0xbe80_246a {
            let sdst = (gw >> 16) & 0x7f;
            // s_mov_b64 s[sdst:sdst+1], exec (preserves vcc and keeps all active lanes in `if`)
            return Some((guard.offset, 0xbe80_047e | (sdst << 16)));
        }
        if guard.name() == Some("v_cmpx_eq_u32") && gw & 0xfffe_00ff == 0x7da4_0080 {
            // exec already equals the saved mask (from the prior s_mov_b64 s[save], exec)
            return Some((guard.offset, NOP));
        }
        None
    })
}

/// Heat haze patch for either early-composite pixel shaders or atmospheric
/// scattering compute shaders.
fn heat_haze_patch(native: &NativeProgram) -> Option<(usize, u32)> {
    early_composite_heat_haze_branch(native).or_else(|| scattering_heat_haze_guard(native))
}

/// Every word `strips` changes in `native`: byte offset and replacement.
/// All are found in the program as it was.
fn patches(native: &NativeProgram, strips: Strips) -> Vec<(usize, u32)> {
    let mut out = Vec::new();
    if !strips.any() {
        return out;
    }
    if strips.vignette {
        out.extend(vignette_branch(native));
    }
    if strips.dof {
        out.extend(dof_clamps(native));
    }
    if strips.heat_haze {
        out.extend(heat_haze_patch(native));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The program changed as [`without`] changes it.
    fn put(p: &mut NativeProgram, strips: Strips) {
        let words = patches(p, strips);
        put_words(&mut p.code, &words);
    }

    // Hand-written programs of the shapes looked for.
    const ENDPGM: u32 = 0xbf81_0000;
    const NOP: u32 = 0xbf80_0000;
    const WAIT: u32 = 0xbf8c_0000;
    const SCC1: u32 = 0xbf85_0000;
    const VIGNETTE: Strips = Strips {
        vignette: true,
        dof: false,
        heat_haze: false,
    };
    const DOF: Strips = Strips {
        vignette: false,
        dof: true,
        heat_haze: false,
    };
    const HEAT_HAZE: Strips = Strips {
        vignette: false,
        dof: false,
        heat_haze: true,
    };
    const ALL: Strips = Strips {
        vignette: true,
        dof: true,
        heat_haze: true,
    };

    /// `s_mov_b32 s8, -23.0` ; `v_med3_f32 v1, v2, s8, 23.0` ;
    /// `v_med3_f32 v7, v7, 0, 23.0` ; one from s9, which holds no -23.0.
    fn clamps() -> NativeProgram {
        #[rustfmt::skip]
        let words = [
            0xbe88_03ff, 0xc1b8_0000,
            0xd557_0001, 0x03fc_1102, 0x41b8_0000,
            0xd557_0007, 0x03fd_0107, 0x41b8_0000,
            0xd557_0002, 0x03fc_1302, 0x41b8_0000,
            ENDPGM,
        ];
        program(HwStage::Ps, &words)
    }

    #[test]
    fn the_circle_of_confusion_clamps_become_zero() {
        let mut p = clamps();
        let found = patches(&p, DOF);
        assert_eq!(
            found,
            [
                (8, 0x7e02_0280),
                (12, NOP),
                (16, NOP),
                (20, 0x7e0e_0280),
                (24, NOP),
                (28, NOP)
            ]
        );
        assert!(patches(&p, VIGNETTE).is_empty());
        put(&mut p, DOF);
        assert_eq!(names(&p, &[found[0], found[3]]), ["v_mov_b32"; 2]);
    }

    fn program(stage: HwStage, words: &[u32]) -> NativeProgram {
        NativeProgram {
            stage,
            wave64: true,
            vgprs: 64,
            layout: Vec::new(),
            used: Vec::new(),
            io: Default::default(),
            code: words.iter().flat_map(|w| w.to_le_bytes()).collect(),
        }
    }

    /// `s_buffer_load_dwordx4` (op 10) or `x16` (op 12) into `s[sdata..]`.
    fn load(op: u32, sdata: u32, offset: u32) -> [u32; 2] {
        [0xf400_0000 | op << 18 | sdata << 6, 0xfa00_0000 | offset]
    }

    /// A guard: the load, the wait, `s_cmp_eq_u32 s11, 0`, a branch of
    /// `skip` dwords, and room for it to land in.
    fn guarded(offset: u32, skip: u32) -> NativeProgram {
        let mut words = load(10, 8, offset).to_vec();
        words.extend([WAIT, 0xbf06_800b, SCC1 | skip]);
        words.resize(words.len() + skip as usize, NOP);
        words.push(ENDPGM);
        program(HwStage::Ps, &words)
    }

    fn names(p: &NativeProgram, at: &[(usize, u32)]) -> Vec<&'static str> {
        let insns = gfx10::decode(&p.code).unwrap();
        at.iter()
            .map(|&(a, _)| {
                insns
                    .iter()
                    .find(|i| i.offset == a)
                    .unwrap()
                    .name()
                    .unwrap()
            })
            .collect()
    }

    #[test]
    fn the_vignette_guard_becomes_a_branch_only_when_asked() {
        let mut p = guarded(544, 83);
        let original = p.code.clone();
        put(&mut p, DOF);
        assert_eq!(p.code, original);
        put(&mut p, VIGNETTE);
        assert_eq!(p.code[16..20], ALWAYS.to_le_bytes());
        assert_eq!(p.code[..16], original[..16]);
        assert_eq!(p.code[20..], original[20..]);
        assert_eq!(gfx10::decode(&p.code).unwrap()[3].name(), Some("s_branch"));
        assert!(patches(&guarded(540, 83), VIGNETTE).is_empty());
    }

    #[test]
    fn nothing_is_stripped_from_what_is_no_container() {
        assert_eq!(without(b"Composite", ALL), None);
        assert_eq!(
            without(b"ComputeLuminanceBilateralGrid", ALL),
            None
        );
    }

    #[test]
    fn nothing_changes_without_a_strip() {
        for mut p in [guarded(544, 83), clamps()] {
            let original = p.code.clone();
            assert!(patches(&p, Strips::default()).is_empty());
            put(&mut p, Strips::default());
            assert_eq!(p.code, original);
        }
        assert!(!named(b"Composite CoC DOF ComputeLuminanceBilateralGrid", Strips::default()));
    }

    #[test]
    fn heat_haze_guards_skip_only_when_asked() {
        let padded = |stage: HwStage, head: &[u32], skip: usize| {
            let mut words = head.to_vec();
            words.resize(words.len() + skip, NOP);
            words.push(ENDPGM);
            program(stage, &words)
        };

        // EarlyComposite_HeatHaze guard: s_buffer_load_dwordx2 @ 0x118 -> s_cbranch_vccnz +0x12a.
        let mut ps = padded(
            HwStage::Ps,
            &[
                0xf424_0016,
                0xfa00_0118, // s_buffer_load_dwordx2 s[0:1], s[44:47], 0x118
                WAIT,
                0x8800_0100, // s_or_b32 s0, s0, s1
                0xbf07_8000, // s_cmp_lg_u32 s0, 0
                0x8500_80c1, // s_cselect_b32 s0, -1, 0
                0x7e0a_0200, // v_mov_b32 v5, s0
                0x7d84_0ac1, // v_cmp_eq_u32 vcc, -1, v5
                0x7e0a_0302, // v_mov_b32 v5, v2
                0x7e0e_0300, // v_mov_b32 v7, v0
                0x8aea_6a7e, // s_andn2_b64 vcc, exec, vcc
                0xbf87_012a, // s_cbranch_vccnz +0x12a
            ],
            0x12a,
        );
        assert!(patches(&ps, Strips { heat_haze: false, ..ALL }).is_empty());
        let found = patches(&ps, HEAT_HAZE);
        assert_eq!(found, [(44, 0xbf82_012a)]);
        put(&mut ps, HEAT_HAZE);
        assert_eq!(names(&ps, &found), ["s_branch"]);

        // CS_ApplyDiffusionInScattering_HeatHaze guard: s_and_saveexec_b64 s[74:75], vcc -> s_mov_b64 s[74:75], exec.
        let mut cs_direct = padded(
            HwStage::Cs,
            &[
                0xbeca_246a, // s_and_saveexec_b64 s[74:75], vcc
                0xbf88_0002, // s_cbranch_execz +2
                0x7e12_0280, // v_mov_b32 v9, 0
                0xbf8c_3f70, // s_waitcnt vmcnt(0)
                0x8afe_7e4a, // s_andn2_b64 exec, s[74:75], exec
                0xbf88_015e, // s_cbranch_execz +0x15e
                0x7c22_24ff,
                0x3727_c5ac, // v_cmpx_lt_f32 exec, 1e-5, v18
            ],
            0x15e,
        );
        assert!(patches(&cs_direct, Strips { heat_haze: false, ..ALL }).is_empty());
        let found = patches(&cs_direct, HEAT_HAZE);
        assert_eq!(found, [(0, 0xbeca_047e)]);
        put(&mut cs_direct, HEAT_HAZE);
        assert_eq!(names(&cs_direct, &found), ["s_mov_b64"]);

        // CS_IndirectApplyDiffusionInScattering_HeatHaze guard: v_cmpx_eq_u32 exec, 0, v8 -> s_nop.
        let mut cs_indirect = padded(
            HwStage::Cs,
            &[
                0x7da4_1080, // v_cmpx_eq_u32 exec, 0, v8
                0xbf88_0002, // s_cbranch_execz +2
                0x7e14_0280, // v_mov_b32 v10, 0
                0xbf8c_3f70, // s_waitcnt vmcnt(0)
                0x8afe_7e4a, // s_andn2_b64 exec, s[74:75], exec
                0xbf88_015d, // s_cbranch_execz +0x15d
                0x7c22_26ff,
                0x3727_c5ac, // v_cmpx_lt_f32 exec, 1e-5, v19
            ],
            0x15d,
        );
        assert!(patches(&cs_indirect, Strips { heat_haze: false, ..ALL }).is_empty());
        let found = patches(&cs_indirect, HEAT_HAZE);
        assert_eq!(found, [(0, NOP)]);
        put(&mut cs_indirect, HEAT_HAZE);
        assert_eq!(names(&cs_indirect, &found), ["s_nop"]);
    }

    #[test]
    fn stored_blocks_inflate_to_what_was_stored() {
        for len in [0usize, 1, 0xffff, 0x10000, 200_000] {
            let data: Vec<u8> = (0..len).map(|i| (i * 7 + i / 251) as u8).collect();
            let packed = zlib_stored(&data);
            let mut blob = b"XBCH".to_vec();
            blob.extend(3u32.to_le_bytes());
            blob.extend((packed.len() as u64).to_le_bytes());
            blob.extend((len as u64).to_le_bytes());
            blob.extend(packed);
            if len > 0 {
                assert_eq!(unpacked(&blob), Some(data));
            }
        }
    }

    /// Every program of a run's list, each effect left out on its own: what changes, whether it
    /// is written back whole, and whether the translator takes it.
    #[test]
    #[ignore = "LARP_TEST_SHADERS: a copy of a run's created-shaders.bin"]
    fn the_title_programs_change_and_translate() {
        let bytes = std::fs::read(std::env::var("LARP_TEST_SHADERS").expect("LARP_TEST_SHADERS")).expect("read");
        larp_shader::emit::set_host_max_wave(32);
        larp_shader::emit::set_host_nvidia(true);
        larp_shader::emit::set_host_nvidia_windows(true);
        let (mut at, mut seen) = (8, 0);
        let mut counts = [[0usize; 3]; 3];
        while let Some(len) = word(&bytes, at) {
            let Some(container) = bytes.get(at + 4..at + 4 + len as usize) else { break };
            at += 4 + len as usize;
            seen += 1;
            for (i, (name, strips)) in
                [("dof", DOF), ("vignette", VIGNETTE), ("heat haze", HEAT_HAZE)].into_iter().enumerate()
            {
                if !named(container, strips) {
                    continue;
                }
                let c = Container::parse(container).unwrap();
                let Some(part) = c.part(FourCC::DXIL) else { continue };
                let programs = larp_shader::native_programs(part.data).unwrap();
                if programs.iter().all(|p| patches(p, strips).is_empty()) {
                    continue;
                }
                counts[i][0] += 1;
                let hash = blake3::hash(container).to_hex();
                let Some(made) = without(container, strips) else {
                    println!("{name} {} kept", &hash[..16]);
                    continue;
                };
                counts[i][1] += 1;
                match (larp_shader::emit::translate(container), larp_shader::emit::translate(&made)) {
                    (Ok(a), Ok(b)) => {
                        counts[i][2] += 1;
                        assert_ne!(a.dxil, b.dxil);
                        println!("{name} {} {} -> {}", &hash[..16], a.dxil.len(), b.dxil.len());
                    }
                    (a, b) => println!("{name} {} translates {} -> {}", &hash[..16], a.is_ok(), b.is_ok()),
                }
            }
        }
        println!("{seen} programs; [matched, changed, translated]: dof, vignette, heat haze {counts:?}");
        assert!(counts.iter().all(|c| c[1] > 0 && c[1] == c[2]));
    }
}
