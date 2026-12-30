//! Hair strand width and distance-dependent blur transforms on DXIL SSA IR.
//!
//! Ported from CoinTosser's Hustler / MishuMocha's LarpSandwich_Native (`tools/pack/src/changes/strands.rs`
//! and `tools/pack/src/changes/hair.rs`, GPL-3.0-or-later) directly onto `darner-shader`'s SSA
//! [`Module`], keyed by [`super::super::shader::USER_STRANDS`]:
//! - [`apply_strands`] (`VS_HairStrandGeometry`, `0x1df91ec81a678fd0`): allows hair strands down to
//!   1 drawn pixel (`part = 0.5`) instead of the engine's 2-pixel minimum when DLSS is active,
//!   preserving coverage density so hair stays as thick as intended. When `part >= 1.0` (non-DLSS
//!   or `DARNER_HAIR=game`), falls back bit-for-bit to the engine's original width and coverage.
//! - [`apply_blur`] (`PS_SingleDrawBlurLowMaskUpscale2x`, `0x3c0e984537499224`, Pixel + Quad):
//!   when `0 < part < 1`, disables the post-upscale 5x5 hair blur close to the camera (leaving
//!   strands untouched to the last bit down to [`FROM`] px/m, ~4-5 m at 1440p) and smoothly ramps
//!   in a [`WIDTH`]-pixel Gaussian blur for distant hair cards ([`WHOLE`] px/m, ~6-8 m+) so
//!   dithered hair cards do not show diagonal line patterns.

use std::collections::HashSet;

use super::super::shader::Shader;
use super::{Attr, Bin, Cast, Const, Inst, Module, Op, Term, Ty, V, pred};

const OP_FABS: u32 = 6;
const OP_SATURATE: u32 = 7;
const OP_EXP2: u32 = 21;
const OP_FMAX: u32 = 35;
const OP_FMIN: u32 = 36;
const OP_FMAD: u32 = 46;
const OP_STORE_OUTPUT: u32 = 5;

/// Hair apparent size (drawn pixels per metre) above which the post-upscale blur is zero.
const FROM: f32 = 420.0;
/// Hair apparent size (drawn pixels per metre) at or below which the distant blur reaches [`WIDTH`].
const WHOLE: f32 = 240.0;
/// Distant Gaussian blur spread in drawn pixels.
const WIDTH: f32 = 0.5;

/// Inserts new instructions right after a cursor inside one basic block.
struct Inserter<'a> {
    s: &'a mut Shader,
    block: usize,
    pos: usize,
}

impl<'a> Inserter<'a> {
    fn after(s: &'a mut Shader, block: usize, after_id: u32) -> Result<Self, &'static str> {
        let pos = s.m.blocks[block]
            .body
            .iter()
            .position(|&id| id == after_id)
            .ok_or("anchor instruction not in block")?
            + 1;
        Ok(Self { s, block, pos })
    }

    fn emit(&mut self, ty: Ty, op: Op) -> V {
        let id = self.s.m.insts.len() as u32;
        self.s.m.insts.push(Inst { ty, op });
        self.s.m.blocks[self.block].body.insert(self.pos, id);
        self.pos += 1;
        V::Inst(id)
    }

    fn f32_const(&mut self, value: f32) -> V {
        self.s.m.f32(value.to_bits())
    }

    fn bin(&mut self, op: Bin, a: V, b: V) -> V {
        let ty = self.s.m.type_of(a);
        self.emit(ty, Op::Bin(op, a, b))
    }

    fn cast(&mut self, op: Cast, v: V, to: Ty) -> V {
        self.emit(to, Op::Cast(op, v))
    }

    fn cmp(&mut self, p: u8, a: V, b: V) -> V {
        let i1 = self.s.t.i1;
        self.emit(i1, Op::Cmp(p, a, b))
    }

    fn select(&mut self, cond: V, t: V, f: V) -> V {
        let ty = self.s.m.type_of(t);
        self.emit(ty, Op::Select(cond, t, f))
    }

    fn dx_op(&mut self, name: &str, ret: Ty, opcode: u32, args: &[V]) -> V {
        let mut params = Vec::with_capacity(args.len() + 1);
        params.push(self.s.t.i32);
        params.extend(args.iter().map(|&a| self.s.m.type_of(a)));
        let fty = self.s.m.func_ty(ret, params);
        self.s.m.ptr(fty);
        let V::Func(fid) = self.s.m.function(&format!("dx.op.{name}"), fty, Some(Attr::ReadNone), false) else {
            unreachable!()
        };
        let mut all = Vec::with_capacity(args.len() + 1);
        all.push(self.s.m.i32(opcode));
        all.extend_from_slice(args);
        self.emit(ret, Op::Call(fid, all))
    }

    fn sat(&mut self, x: V) -> V {
        let f32t = self.s.t.f32;
        self.dx_op("unary.f32", f32t, OP_SATURATE, &[x])
    }

    fn fmax(&mut self, a: V, b: V) -> V {
        let f32t = self.s.t.f32;
        self.dx_op("binary.f32", f32t, OP_FMAX, &[a, b])
    }

    fn fmad(&mut self, a: V, b: V, c: V) -> V {
        let f32t = self.s.t.f32;
        self.dx_op("tertiary.f32", f32t, OP_FMAD, &[a, b, c])
    }
}

fn f32_val(m: &Module, v: V) -> Option<f32> {
    let V::Const(i) = v else { return None };
    match m.consts[i as usize].1 {
        Const::Float(bits) => Some(f32::from_bits(bits)),
        _ => None,
    }
}

fn approx(m: &Module, v: V, target: f32, eps: f32) -> bool {
    f32_val(m, v).is_some_and(|x| (x - target).abs() <= eps)
}

fn call_opcode(m: &Module, v: V) -> Option<(u32, &[V])> {
    let V::Inst(id) = v else { return None };
    let Op::Call(_, args) = &m.insts[id as usize].op else { return None };
    let op = m.int_value(*args.first()?)? as u32;
    Some((op, args))
}

fn is_unary_op(m: &Module, v: V, opcode: u32) -> Option<V> {
    let (op, args) = call_opcode(m, v)?;
    (op == opcode && args.len() == 2).then(|| args[1])
}

fn is_binary_op(m: &Module, v: V, opcode: u32) -> Option<(V, V)> {
    let (op, args) = call_opcode(m, v)?;
    (op == opcode && args.len() == 3).then(|| (args[1], args[2]))
}

fn is_fmad(m: &Module, v: V) -> Option<(V, V, V)> {
    let (op, args) = call_opcode(m, v)?;
    (op == OP_FMAD && args.len() == 4).then(|| (args[1], args[2], args[3]))
}

fn is_fbin(m: &Module, v: V, kind: Bin) -> Option<(V, V)> {
    let V::Inst(id) = v else { return None };
    match m.insts[id as usize].op {
        Op::Bin(op, a, b) if op == kind => Some((a, b)),
        _ => None,
    }
}

fn is_cast(m: &Module, v: V, kind: Cast) -> Option<V> {
    let V::Inst(id) = v else { return None };
    match m.insts[id as usize].op {
        Op::Cast(op, x) if op == kind => Some(x),
        _ => None,
    }
}

fn is_zero_guard_select(m: &Module, v: V) -> bool {
    let V::Inst(id) = v else { return false };
    let Op::Select(cond, t, f) = m.insts[id as usize].op else { return false };
    if !(approx(m, t, 0.0, 0.0) || approx(m, f, 0.0, 0.0)) {
        return false;
    }
    has_fcmp_oeq_zero(m, cond, 3)
}

fn has_fcmp_oeq_zero(m: &Module, v: V, depth: u8) -> bool {
    if depth == 0 {
        return false;
    }
    let V::Inst(id) = v else { return false };
    match m.insts[id as usize].op {
        Op::Cmp(p, a, b) if p == pred::OEQ => approx(m, a, 0.0, 0.0) || approx(m, b, 0.0, 0.0),
        Op::Bin(Bin::Or, a, b) => has_fcmp_oeq_zero(m, a, depth - 1) || has_fcmp_oeq_zero(m, b, depth - 1),
        _ => false,
    }
}

fn is_least_clamp(m: &Module, v: V) -> bool {
    // min(0.01, max(1e-6, x)) in either argument order.
    let Some((a, b)) = is_binary_op(m, v, OP_FMIN) else { return false };
    let inner = if approx(m, a, 0.01, 1e-5) {
        b
    } else if approx(m, b, 0.01, 1e-5) {
        a
    } else {
        return false;
    };
    let Some((c, d)) = is_binary_op(m, inner, OP_FMAX) else { return false };
    approx(m, c, 1e-6, 1e-8) || approx(m, d, 1e-6, 1e-8)
}

fn inst_operands(op: &Op) -> Vec<V> {
    match op {
        Op::Bin(_, a, b) | Op::Cmp(_, a, b) => vec![*a, *b],
        Op::Cast(_, a) | Op::Extract(a, _) | Op::Load(a) => vec![*a],
        Op::Select(c, t, f) => vec![*c, *t, *f],
        Op::Call(_, args) => args.clone(),
        Op::Phi(edges) => edges.iter().map(|&(v, _)| v).collect(),
        Op::Gep(_, base, idx) => std::iter::once(*base).chain(idx.iter().copied()).collect(),
        Op::Store(a, b) | Op::AtomicRmw(_, a, b) => vec![*a, *b],
        Op::CmpXchg(a, b, c) => vec![*a, *b, *c],
    }
}

fn replace_in_inst(op: &mut Op, old: V, new: V) {
    let swap = |v: &mut V| {
        if *v == old {
            *v = new;
        }
    };
    match op {
        Op::Bin(_, a, b) | Op::Cmp(_, a, b) | Op::Store(a, b) | Op::AtomicRmw(_, a, b) => {
            swap(a);
            swap(b);
        }
        Op::Cast(_, a) | Op::Extract(a, _) | Op::Load(a) => swap(a),
        Op::Select(c, t, f) | Op::CmpXchg(c, t, f) => {
            swap(c);
            swap(t);
            swap(f);
        }
        Op::Call(_, args) => args.iter_mut().for_each(swap),
        Op::Phi(edges) => edges.iter_mut().for_each(|(v, _)| swap(v)),
        Op::Gep(_, base, idx) => {
            swap(base);
            idx.iter_mut().for_each(swap);
        }
    }
}

fn block_of(m: &Module, inst_id: u32) -> Option<usize> {
    m.blocks.iter().position(|b| b.body.contains(&inst_id) || b.phis.contains(&inst_id))
}

fn readers_of(m: &Module, target: V) -> Vec<u32> {
    let mut out = Vec::new();
    for (id, inst) in m.insts.iter().enumerate() {
        if inst_operands(&inst.op).contains(&target) {
            out.push(id as u32);
        }
    }
    out
}

fn is_pure_hoistable(m: &Module, id: u32) -> bool {
    match &m.insts[id as usize].op {
        Op::Bin(..) | Op::Cast(..) | Op::Cmp(..) | Op::Select(..) | Op::Extract(..) => true,
        Op::Call(fid, _) => matches!(m.funcs[*fid as usize].attr, Some(Attr::ReadNone | Attr::ReadOnly)),
        _ => false,
    }
}

/// Moves `root` and any instructions it depends on that appear AFTER `after_id` in the same
/// basic block to immediately after `after_id`, preserving their relative order.
fn hoist_after(m: &mut Module, block: usize, after_id: u32, root: u32) -> Result<(), &'static str> {
    let body = &m.blocks[block].body;
    let anchor_pos = body.iter().position(|&id| id == after_id).ok_or("anchor not in block")?;
    let Some(root_pos) = body.iter().position(|&id| id == root) else {
        // Defined in an earlier (dominating) block: already available.
        return Ok(());
    };
    if root_pos <= anchor_pos {
        return Ok(());
    }
    let after_set: HashSet<u32> = body[anchor_pos + 1..].iter().copied().collect();
    let mut need: HashSet<u32> = HashSet::new();
    let mut stack = vec![root];
    while let Some(cur) = stack.pop() {
        if !after_set.contains(&cur) || !need.insert(cur) {
            continue;
        }
        if !is_pure_hoistable(m, cur) {
            return Err("dependency of hair density factor is not hoistable");
        }
        for op in inst_operands(&m.insts[cur as usize].op) {
            if let V::Inst(dep) = op {
                stack.push(dep);
            }
        }
    }
    let moved: Vec<u32> = body[anchor_pos + 1..].iter().copied().filter(|id| need.contains(id)).collect();
    let kept_before = body[..=anchor_pos].to_vec();
    let kept_after: Vec<u32> = body[anchor_pos + 1..].iter().copied().filter(|id| !need.contains(id)).collect();
    let mut rebuilt = Vec::with_capacity(body.len());
    rebuilt.extend_from_slice(&kept_before);
    rebuilt.extend_from_slice(&moved);
    rebuilt.extend_from_slice(&kept_after);
    m.blocks[block].body = rebuilt;
    Ok(())
}

/// Loads `b0` dword `index` at the current insertion point, adding `user_zero` when live in `entry`.
fn load_user_word(ins: &mut Inserter<'_>, index: u32, h: V, user_zero: Option<V>) -> V {
    let row_c = ins.s.m.i32(index / 4);
    let row = match user_zero {
        Some(V::Inst(zid)) if ins.s.m.blocks[ins.s.entry].body.contains(&zid) => {
            ins.bin(Bin::Add, row_c, V::Inst(zid))
        }
        _ => row_c,
    };
    let cbuf_ret = ins.s.t.cbuf_ret;
    let params = vec![ins.s.t.i32, ins.s.t.handle, ins.s.t.i32];
    let fty = ins.s.m.func_ty(cbuf_ret, params);
    ins.s.m.ptr(fty);
    let V::Func(fid) = ins.s.m.function("dx.op.cbufferLoadLegacy.i32", fty, Some(Attr::ReadOnly), false) else {
        unreachable!()
    };
    let op59 = ins.s.m.i32(59);
    let loaded = ins.emit(cbuf_ret, Op::Call(fid, vec![op59, h, row]));
    let i32t = ins.s.t.i32;
    ins.emit(i32t, Op::Extract(loaded, index % 4))
}

/// Applies the 1-pixel hair strand transform to `VS_HairStrandGeometry` (`0x1df91ec81a678fd0`).
pub(crate) fn apply_strands(s: &mut Shader, word_index: u32, ud_handle: V, user_zero: Option<V>) -> Result<(), &'static str> {
    // 1. Find `$wide = FMax($own, $least)` where `$own` is a zero-guarded select and `$least = FMin(0.01, FMax(1e-6, _))`.
    let mut wide_match = None;
    for (id, _) in s.m.insts.iter().enumerate() {
        let v = V::Inst(id as u32);
        let Some((a, b)) = is_binary_op(&s.m, v, OP_FMAX) else { continue };
        let pair = if is_zero_guard_select(&s.m, a) && is_least_clamp(&s.m, b) {
            Some((a, b))
        } else if is_zero_guard_select(&s.m, b) && is_least_clamp(&s.m, a) {
            Some((b, a))
        } else {
            None
        };
        if let Some((own, least)) = pair {
            if wide_match.is_some() {
                return Err("more than one strand width clamp matched");
            }
            wide_match = Some((id as u32, own, least));
        }
    }
    let (wide_id, own, least) = wide_match.ok_or("strand width clamp not found")?;
    let wide_v = V::Inst(wide_id);

    // 2. Find `$there = Sat(fmul($more, Sat(select(fcmp.oeq, 0, _))))` where `$more = FMad(_, uitofp(_), 1.0)`.
    let mut there_match = None;
    for (id, _) in s.m.insts.iter().enumerate() {
        let v = V::Inst(id as u32);
        let Some(mul_v) = is_unary_op(&s.m, v, OP_SATURATE) else { continue };
        let Some((a, b)) = is_fbin(&s.m, mul_v, Bin::Mul) else { continue };
        let check = |cand_more: V, cand_sat: V| -> Option<u32> {
            let sat_in = is_unary_op(&s.m, cand_sat, OP_SATURATE)?;
            if !is_zero_guard_select(&s.m, sat_in) {
                return None;
            }
            let (ma, mb, mc) = is_fmad(&s.m, cand_more)?;
            if !approx(&s.m, mc, 1.0, 1e-6) {
                return None;
            }
            if is_cast(&s.m, ma, Cast::UiToFp).is_none() && is_cast(&s.m, mb, Cast::UiToFp).is_none() {
                return None;
            }
            let V::Inst(more_id) = cand_more else { return None };
            Some(more_id)
        };
        let more_id = check(a, b).or_else(|| check(b, a));
        if let Some(more_id) = more_id {
            if there_match.is_some() {
                return Err("more than one strand coverage expression matched");
            }
            there_match = Some((id as u32, more_id));
        }
    }
    let (there_id, more_id) = there_match.ok_or("strand coverage expression not found")?;
    let there_v = V::Inst(there_id);
    let more_v = V::Inst(more_id);

    // 3. Collect the 3 ribbon `fmul` readers of `$wide` and the single `storeOutput` reader of `$there`.
    let ribbon: Vec<u32> = readers_of(&s.m, wide_v)
        .into_iter()
        .filter(|&id| matches!(s.m.insts[id as usize].op, Op::Bin(Bin::Mul, ..)))
        .collect();
    if ribbon.len() != 3 {
        return Err("expected exactly three ribbon multiplies reading strand width");
    }
    let outputs: Vec<u32> = readers_of(&s.m, there_v)
        .into_iter()
        .filter(|&id| call_opcode(&s.m, V::Inst(id)).is_some_and(|(op, _)| op == OP_STORE_OUTPUT))
        .collect();
    if outputs.len() != 1 {
        return Err("expected exactly one storeOutput reading strand coverage");
    }
    let out_id = outputs[0];

    let wide_block = block_of(&s.m, wide_id).ok_or("wide block not found")?;
    let there_block = block_of(&s.m, there_id).ok_or("there block not found")?;

    // 4. Hoist `$more`'s intra-block dependencies right after `$wide` so `$more` dominates the 3 ribbon fmul instructions.
    hoist_after(&mut s.m, wide_block, wide_id, more_id)?;
    let anchor = if s.m.blocks[wide_block].body.contains(&more_id) {
        let wp = s.m.blocks[wide_block].body.iter().position(|&id| id == wide_id).unwrap();
        let mp = s.m.blocks[wide_block].body.iter().position(|&id| id == more_id).unwrap();
        if mp > wp { more_id } else { wide_id }
    } else {
        wide_id
    };

    // 5. Emit narrower width & preserved coverage share right after `anchor`.
    let (asked, width, share) = {
        let mut ins = Inserter::after(s, wide_block, anchor)?;
        let f32t = ins.s.t.f32;
        let zero = ins.f32_const(0.0);
        let one = ins.f32_const(1.0);
        let user_strands = load_user_word(&mut ins, word_index, ud_handle, user_zero);
        let part = ins.cast(Cast::Bitcast, user_strands, f32t);
        let lt1 = ins.cmp(pred::OLT, part, one);
        let gt0 = ins.cmp(pred::OGT, part, zero);
        let asked = ins.bin(Bin::And, lt1, gt0);
        let own_over_least = ins.bin(Bin::SDiv, own, least);
        let sat1 = ins.sat(own_over_least);
        let scaled = ins.bin(Bin::Mul, more_v, sat1);
        let sat2 = ins.sat(scaled);
        let covers = ins.bin(Bin::Mul, wide_v, sat2);
        let least_part = ins.bin(Bin::Mul, least, part);
        let narrow = ins.fmax(least_part, covers);
        let width = ins.select(asked, narrow, wide_v);
        let share = ins.bin(Bin::SDiv, covers, width);
        (asked, width, share)
    };

    for id in ribbon {
        replace_in_inst(&mut s.m.insts[id as usize].op, wide_v, width);
    }

    // 6. Emit `shown = select(asked, share, there)` right after `$there` and feed it to `storeOutput`.
    let shown = {
        let mut ins = Inserter::after(s, there_block, there_id)?;
        ins.select(asked, share, there_v)
    };
    replace_in_inst(&mut s.m.insts[out_id as usize].op, there_v, shown);
    Ok(())
}

/// Applies the distance-dependent hair blur transform to `PS_SingleDrawBlurLowMaskUpscale2x`
/// (`0x3c0e984537499224`, both Pixel and Quad stages).
pub(crate) fn apply_blur(s: &mut Shader, word_index: u32, ud_handle: V, user_zero: Option<V>) -> Result<(), &'static str> {
    // 1. Find `$much = Exp(_)` used by `fcmp.ole(_, $much)`.
    let mut much_match = None;
    for (id, inst) in s.m.insts.iter().enumerate() {
        let Op::Cmp(pred::OLE, _, rhs) = inst.op else { continue };
        if is_unary_op(&s.m, rhs, OP_EXP2).is_some() {
            let V::Inst(mid) = rhs else { continue };
            if much_match.is_some() {
                return Err("more than one hair blur blend threshold matched");
            }
            much_match = Some((id as u32, mid));
        }
    }
    let (_, much_id) = much_match.ok_or("hair blur blend threshold not found")?;
    let much_v = V::Inst(much_id);

    // 2. Find `sat(fmul(fmul(_, $tall=sitofp(_)), fdiv(1.0, FMax(_, $far=fmul(FAbs(_), _)))))`.
    let mut far_match = None;
    for (id, _) in s.m.insts.iter().enumerate() {
        let v = V::Inst(id as u32);
        let Some(sat_in) = is_unary_op(&s.m, v, OP_SATURATE) else { continue };
        let Some((a, b)) = is_fbin(&s.m, sat_in, Bin::Mul) else { continue };
        let check = |left: V, right: V| -> Option<(V, V)> {
            let (la, lb) = is_fbin(&s.m, left, Bin::Mul)?;
            let tall = if is_cast(&s.m, la, Cast::SiToFp).is_some() {
                la
            } else if is_cast(&s.m, lb, Cast::SiToFp).is_some() {
                lb
            } else {
                return None;
            };
            let (num, den) = is_fbin(&s.m, right, Bin::SDiv)?;
            if !approx(&s.m, num, 1.0, 1e-6) {
                return None;
            }
            let (ma, mb) = is_binary_op(&s.m, den, OP_FMAX)?;
            let is_far = |x: V| -> bool {
                is_fbin(&s.m, x, Bin::Mul)
                    .is_some_and(|(p, q)| is_unary_op(&s.m, p, OP_FABS).is_some() || is_unary_op(&s.m, q, OP_FABS).is_some())
            };
            let far = if is_far(ma) {
                ma
            } else if is_far(mb) {
                mb
            } else {
                return None;
            };
            Some((far, tall))
        };
        if let Some((far, tall)) = check(a, b).or_else(|| check(b, a)) {
            if far_match.is_some() {
                return Err("more than one hair blur distance expression matched");
            }
            far_match = Some((far, tall));
        }
    }
    let (far_v, tall_v) = far_match.ok_or("hair blur distance expression not found")?;

    // 3. Find `FMax(_, $square=fmul($wide=FMad(sat(_), _, _), $wide))`.
    let mut square_match = None;
    for (id, _) in s.m.insts.iter().enumerate() {
        let v = V::Inst(id as u32);
        let Some((a, b)) = is_binary_op(&s.m, v, OP_FMAX) else { continue };
        let check_sq = |cand: V| -> Option<u32> {
            let (x, y) = is_fbin(&s.m, cand, Bin::Mul)?;
            if x != y {
                return None;
            }
            let (sa, _, _) = is_fmad(&s.m, x)?;
            is_unary_op(&s.m, sa, OP_SATURATE)?;
            let V::Inst(sq_id) = cand else { return None };
            Some(sq_id)
        };
        if let Some(sq_id) = check_sq(a).or_else(|| check_sq(b)) {
            if square_match.is_some() {
                return Err("more than one hair blur spread square matched");
            }
            square_match = Some(sq_id);
        }
    }
    let square_id = square_match.ok_or("hair blur spread square not found")?;
    let square_v = V::Inst(square_id);

    let squared_readers = readers_of(&s.m, square_v);
    let much_readers = readers_of(&s.m, much_v);
    let square_block = block_of(&s.m, square_id).ok_or("square block not found")?;
    let much_block = block_of(&s.m, much_id).ok_or("much block not found")?;

    // 4. Insert distance-based spread calculation right after `$square`.
    let (narrower, near) = {
        let mut ins = Inserter::after(s, square_block, square_id)?;
        let f32t = ins.s.t.f32;
        let zero = ins.f32_const(0.0);
        let one = ins.f32_const(1.0);
        let half = ins.f32_const(0.5);
        let eps = ins.f32_const(0.001);
        let from = ins.f32_const(FROM);
        let inv_span = ins.f32_const(1.0 / (FROM - WHOLE));
        let neg2 = ins.f32_const(-2.0);
        let three = ins.f32_const(3.0);
        let width_c = ins.f32_const(WIDTH);

        let user_strands = load_user_word(&mut ins, word_index, ud_handle, user_zero);
        let part = ins.cast(Cast::Bitcast, user_strands, f32t);
        let lt1 = ins.cmp(pred::OLT, part, one);
        let gt0 = ins.cmp(pred::OGT, part, zero);
        let fine = ins.bin(Bin::And, lt1, gt0);
        let half_tall = ins.bin(Bin::Mul, tall_v, half);
        let safe_far = ins.fmax(far_v, eps);
        let large = ins.bin(Bin::SDiv, half_tall, safe_far);
        let diff = ins.bin(Bin::Sub, from, large);
        let scaled = ins.bin(Bin::Mul, diff, inv_span);
        let way = ins.sat(scaled);
        let way2 = ins.bin(Bin::Mul, way, way);
        let hermite = ins.fmad(way, neg2, three);
        let smooth = ins.bin(Bin::Mul, way2, hermite);
        let spread = ins.bin(Bin::Mul, smooth, width_c);
        let spread2 = ins.bin(Bin::Mul, spread, spread);
        let narrower = ins.select(fine, spread2, square_v);
        let is_zero = ins.cmp(pred::OLE, way, zero);
        let near = ins.bin(Bin::And, fine, is_zero);
        (narrower, near)
    };

    for id in squared_readers {
        replace_in_inst(&mut s.m.insts[id as usize].op, square_v, narrower);
    }

    // 5. Zero out `$much` when close by (`near`), so the shader skips the 5x5 blur branch completely.
    let now = {
        let mut ins = Inserter::after(s, much_block, much_id)?;
        let zero = ins.f32_const(0.0);
        ins.select(near, zero, much_v)
    };
    for id in much_readers {
        replace_in_inst(&mut s.m.insts[id as usize].op, much_v, now);
    }
    // Check block terminators in case `much` were ever referenced there (not expected, but safe).
    for b in &mut s.m.blocks {
        if let Some(Term::CondBr(c, _, _)) = &mut b.term
            && *c == much_v
        {
            *c = now;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn blur_width(large: f32) -> f32 {
        let way = ((FROM - large) / (FROM - WHOLE)).clamp(0.0, 1.0);
        way * way * (3.0 - 2.0 * way) * WIDTH
    }

    fn dither_left(spread: f32, turns: f32) -> f32 {
        let (mut sum, mut all) = (0.0, 0.0);
        for at in (-2..=2).map(|k| k as f32 * 2.0 / 3.0) {
            let weight = (-0.5 * (at / spread) * (at / spread)).exp();
            sum += weight * (std::f32::consts::TAU * turns * at).cos();
            all += weight;
        }
        sum / all
    }

    #[test]
    fn hair_close_by_is_left_alone_and_nowhere_is_a_step() {
        assert!([420.0, 600.0, 5000.0].iter().all(|&l| blur_width(l) == 0.0));
        assert!([240.0, 60.0, 0.0].iter().all(|&l| blur_width(l) == WIDTH));
        assert!((200..450).map(|l| l as f32).all(|l| (0.0..WIDTH / 100.0).contains(&(blur_width(l) - blur_width(l + 1.0)))));
    }

    #[test]
    fn distant_dither_lines_fade_while_locks_stay() {
        let (across, down) = (0.4443, 0.3093);
        let lines = dither_left(WIDTH, across) * dither_left(WIDTH, down);
        assert!((0.2..0.3).contains(&lines), "{lines}");
        assert!(dither_left(WIDTH, 0.15) > 0.88);
    }

    #[test]
    fn strands_math_preserves_coverage_and_passthrough() {
        let sim = |own: f32, least: f32, more: f32, part: f32| -> (f32, f32) {
            let wide = own.max(least);
            let there = (more * (own / least).clamp(0.0, 1.0)).clamp(0.0, 1.0);
            let asked = part > 0.0 && part < 1.0;
            let covers = wide * there;
            let narrow = (least * part).max(covers);
            let width = if asked { narrow } else { wide };
            let shown = if asked { covers / width } else { there };
            (width, shown)
        };
        // Non-DLSS / game mode (part = 1.0): exact passthrough.
        assert_eq!(sim(0.0005, 0.002, 1.5, 1.0), (0.002, 0.375));
        // DLSS mode (part = 0.5): half as wide, twice the opacity -> identical coverage product.
        let (w, a) = sim(0.0005, 0.002, 1.5, 0.5);
        assert!((w - 0.001).abs() < 1e-6);
        assert!((w * a - 0.002 * 0.375).abs() < 1e-6);
        // Thick strand (covers > least * 0.5): width stays equal to covers, alpha = 1.0.
        let (w2, a2) = sim(0.0015, 0.002, 1.0, 0.5);
        assert!((w2 - 0.0015).abs() < 1e-6);
        assert!((a2 - 1.0).abs() < 1e-6);
    }
}
