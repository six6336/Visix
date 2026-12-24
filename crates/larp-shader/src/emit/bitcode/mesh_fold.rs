//! A mesh program of 64, 96 or 128 threads as a group of 32 that runs its body once for each
//! 32 threads it stood for (after larp-more-better, GPL-3.0-or-later: `mesh_fold.rs` and
//! `mesh_fold_v2.rs`).
//!
//! On a host with waves of 32 lanes such a group is two to four waves, launched and retired
//! together, and most of them run past the counts of a small meshlet with nothing to write.
//! Where the threads of the group never meet, one wave does the same work:
//!
//! ```text
//! prologue:  what no thread's number decides, once; setMeshOutputCounts(v, p)
//!            passes = (umin(umax(v, p), threads) + 31) / 32, none: the end
//! loop:      thread = flattenedThreadIdInGroup + pass * 32
//!            the program's body; its returns go on with the next pass
//! ```
//!
//! What makes the two the same program, each checked before anything is changed:
//!
//! - Threads do not meet: no group memory, barrier or quad operation, no wave operation but
//!   `waveReadLaneFirst` (a pass is the 32 threads of one host wave of the unfolded group),
//!   and no store, atomic or other effect but the mesh outputs, so no thread sees another's.
//! - The counts are set once, in every run, from values no thread's number reaches.
//! - The prologue is entered at the program's start alone and branches on nothing that
//!   depends on the thread's number: all threads of the unfolded group run it alike.
//! - Passes are left out only where every output is written at the thread's own number: a
//!   thread at or past both counts has no vertex or primitive to write.

use super::opt::{Effect, Tree};
use super::*;

/// Why a program keeps its threads.
pub(crate) type Why = &'static str;

const SHAPE: Why = "mesh fold: not 64, 96 or 128 threads, or no entry of its own";
const SHARED: Why = "mesh fold: group memory";
const EFFECT: Why = "mesh fold: an effect that is no mesh output";
const LANES: Why = "mesh fold: a wave operation";
const QUADS: Why = "mesh fold: a quad operation or an implicit derivative";
const THREAD_ID: Why = "mesh fold: a thread number of the dispatch";
const COUNTS: Why = "mesh fold: not one call that sets the counts";
const NO_THREAD: Why = "mesh fold: a program that reads no thread number";
const NO_CUT: Why = "mesh fold: the threads part in several places before the counts";
const REENTERED: Why = "mesh fold: the prologue is part of a loop or entered from the body";
const LANE_PROLOGUE: Why = "mesh fold: a thread's own value inside the prologue";
const SKIPPED: Why = "mesh fold: a way round the call that sets the counts";
const LANE_COUNTS: Why = "mesh fold: counts from a thread's own value";
const LATE_COUNTS: Why = "mesh fold: counts from a value that cannot move to the prologue";
const MALFORMED: Why = "mesh fold: the folded module is not well formed";

/// The most scalars of reads kept across the passes ([`Module::hoist_steady_reads`]).
const STEADY_SCALARS: usize = 24;

/// Reads whose result no store of the program can change, and the handles they go through.
const STEADY_READS: [&str; 7] = [
    "rawBufferLoad",
    "bufferLoad",
    "cbufferLoadLegacy",
    "createHandleFromHeap",
    "createHandleFromBinding",
    "annotateHandle",
    "waveReadLaneFirst",
];

/// The loop of a folded program.
#[derive(Debug, Clone, Copy)]
struct MeshFold {
    /// The block before the loop, run where there is at least one pass.
    preheader: usize,
    header: usize,
    latch: usize,
}

/// What the program is made of, as the rewrite needs it.
struct Plan {
    /// Per block: reached from the entry.
    reached: Vec<bool>,
    /// Per block: part of the prologue ([`Plan::cut`] included).
    prologue: Vec<bool>,
    /// The prologue's last block: its values are split between prologue and body.
    cut: usize,
    /// Per instruction: the flattened thread number.
    thread: Vec<bool>,
    /// Per instruction: a value that depends on the thread's number.
    own: Vec<bool>,
    /// Per instruction: a vertex, primitive or index write.
    write: Vec<bool>,
    /// The call that sets the counts, and its arguments.
    counts: u32,
    vertices: V,
    primitives: V,
    /// What the counts are made of outside the prologue, operands first.
    lifted: Vec<u32>,
    /// Every output is written at the thread's own number.
    at_thread: bool,
}

impl Module {
    /// Makes this mesh program's `32 * passes` threads `passes` runs of a group of 32, with the
    /// reads they share made once (see the module notes). An error: the program is unchanged.
    pub(crate) fn fold_mesh_threads(&mut self, passes: u32) -> Result<(), Why> {
        let plan = self.plan_mesh_fold(passes)?;
        let (blocks, insts) = (self.blocks.clone(), self.insts.clone());
        let fold = self.apply_mesh_fold(passes, plan);
        self.hoist_steady_reads(fold);
        if self.well_formed().is_err() {
            debug_assert!(false, "{MALFORMED}");
            (self.blocks, self.insts) = (blocks, insts);
            return Err(MALFORMED);
        }
        #[cfg(test)]
        tests::compared(self, blocks, insts, passes);
        Ok(())
    }

    fn plan_mesh_fold(&self, passes: u32) -> Result<Plan, Why> {
        if !(2..=4).contains(&passes) || self.blocks.is_empty() || !self.blocks[0].phis.is_empty() {
            return Err(SHAPE);
        }
        if self.globals.iter().any(|g| g.init.is_none()) {
            return Err(SHARED);
        }
        let reached = self.reached();
        let blocks: Vec<usize> = (0..self.blocks.len()).filter(|&b| reached[b]).collect();
        if blocks.iter().any(|&b| successors(self.blocks[b].term).contains(&0)) {
            return Err(SHAPE);
        }

        let effects = self.effects();
        let none = || vec![false; self.insts.len()];
        let (mut thread, mut write) = (none(), none());
        let mut owner = vec![usize::MAX; self.insts.len()];
        let mut counts = None;
        let mut written_at = Vec::new();
        for &b in &blocks {
            for &i in self.blocks[b].phis.iter().chain(&self.blocks[b].body) {
                owner[i as usize] = b;
                if matches!(self.insts[i as usize].op, Op::Store(..) | Op::AtomicRmw(..) | Op::CmpXchg(..)) {
                    return Err(EFFECT);
                }
                let Op::Call(_, args) = &self.insts[i as usize].op else { continue };
                let code = self.dx_code(i);
                match code {
                    // threadId, threadIdInGroup (x alone is the flattened number), and the
                    // flattened number itself
                    Some(93) => return Err(THREAD_ID),
                    Some(95) if args.get(1).and_then(|&a| self.int_value(a)) != Some(0) => return Err(THREAD_ID),
                    Some(95 | 96) => thread[i as usize] = true,
                    // Sample, SampleBias, SampleCmp, CalculateLOD and the derivatives read the
                    // quad's other lanes
                    Some(60 | 61 | 64 | 81 | 83..=86) => return Err(QUADS),
                    Some(168) => {
                        let &[_, v, p] = args.as_slice() else { return Err(COUNTS) };
                        if counts.replace((b, i, v, p)).is_some() {
                            return Err(COUNTS);
                        }
                    }
                    _ if self.call_named(i, &["quad"]) => return Err(QUADS),
                    _ if self.call_named(i, &["wave"]) && code != Some(118) => return Err(LANES),
                    _ if self.class(&effects, i) != Effect::Writes => {}
                    // emitIndices (the primitive), storeVertexOutput and storePrimitiveOutput
                    // (the vertex or primitive)
                    Some(169 | 171 | 172) => {
                        written_at.push(*args.get(if code == Some(169) { 1 } else { 5 }).ok_or(EFFECT)?);
                        write[i as usize] = true;
                    }
                    _ => return Err(EFFECT),
                }
            }
        }
        let (counts_in, counts, vertices, primitives) = counts.ok_or(COUNTS)?;
        if !thread.contains(&true) {
            return Err(NO_THREAD);
        }
        let own = self.reached_by(&thread, &blocks);
        let own_value = |v: V| matches!(v, V::Inst(i) if own[i as usize]);

        // The prologue: from the entry over branches no thread's number decides, up to the one
        // block that sets the counts, writes, returns, or parts the threads.
        let mut prologue = vec![false; self.blocks.len()];
        let mut cuts = Vec::new();
        let mut work = vec![0];
        while let Some(b) = work.pop() {
            if std::mem::replace(&mut prologue[b], true) {
                continue;
            }
            let ends = b == counts_in
                || self.blocks[b].body.iter().any(|&i| write[i as usize])
                || match self.blocks[b].term {
                    Some(Term::Br(_)) => false,
                    Some(Term::CondBr(c, ..)) => own_value(c),
                    _ => true,
                };
            if ends {
                cuts.push(b);
            } else {
                work.extend(successors(self.blocks[b].term).iter());
            }
        }
        let &[cut] = cuts.as_slice() else { return Err(NO_CUT) };
        // (every edge of its other blocks stays inside it)
        let enters = |b: usize| successors(self.blocks[b].term).iter().any(|&s| prologue[s]);
        if blocks.iter().any(|&b| (b == cut || !prologue[b]) && enters(b)) || self.turns_within(&prologue, cut) {
            return Err(REENTERED);
        }
        for &b in blocks.iter().filter(|&&b| prologue[b]) {
            let whole = b != 0 && b != cut;
            let mut here = self.blocks[b].phis.iter().chain(self.blocks[b].body.iter().filter(|_| whole));
            if here.any(|&i| own[i as usize]) {
                return Err(LANE_PROLOGUE);
            }
        }
        if counts_in != cut && prologue[counts_in] {
            return Err(LANE_PROLOGUE);
        }

        // Every run past the cut sets the counts, so they can be set there.
        let tree = self.dominator_tree();
        if !tree.dominates(cut, counts_in) || self.returns_without(cut, counts_in) {
            return Err(SKIPPED);
        }
        // What they are made of: the prologue's values, and arithmetic that moves there.
        let mut lifted = Vec::new();
        let mut seen = none();
        let mut work = vec![(vertices, false), (primitives, false)];
        while let Some((v, done)) = work.pop() {
            let V::Inst(i) = v else { continue };
            if done {
                lifted.push(i);
                continue;
            }
            if std::mem::replace(&mut seen[i as usize], true) {
                continue;
            }
            if own[i as usize] {
                return Err(LANE_COUNTS);
            }
            let b = owner[i as usize];
            if b == usize::MAX {
                return Err(LATE_COUNTS);
            }
            if prologue[b] {
                if !tree.dominates(b, cut) {
                    return Err(LATE_COUNTS);
                }
                continue;
            }
            let op = &self.insts[i as usize].op;
            if matches!(op, Op::Phi(_)) || self.class(&effects, i) != Effect::Pure {
                return Err(LATE_COUNTS);
            }
            work.push((v, true));
            for_each_operand(op, |x| work.push((x, false)));
        }
        let at_thread = !written_at.is_empty()
            && written_at.iter().all(|&v| matches!(v, V::Inst(i) if thread[i as usize]));
        Ok(Plan { reached, prologue, cut, thread, own, write, counts, vertices, primitives, lifted, at_thread })
    }

    /// Per instruction of `blocks`: one of `from`, or a value made from one.
    fn reached_by(&self, from: &[bool], blocks: &[usize]) -> Vec<bool> {
        let mut own = from.to_vec();
        loop {
            let mut changed = false;
            for &b in blocks {
                for &i in self.blocks[b].phis.iter().chain(&self.blocks[b].body) {
                    if own[i as usize] {
                        continue;
                    }
                    let mut reads = false;
                    for_each_operand(&self.insts[i as usize].op, |v| {
                        reads |= matches!(v, V::Inst(d) if own[d as usize]);
                    });
                    own[i as usize] = reads;
                    changed |= reads;
                }
            }
            if !changed {
                return own;
            }
        }
    }

    /// Whether a loop runs inside the blocks `within`, whose ways out all leave from `end`.
    fn turns_within(&self, within: &[bool], end: usize) -> bool {
        let inside = |b: usize| within[b] && b != end;
        (0..within.len()).filter(|&b| inside(b)).any(|b| self.cycles_back(b, end))
    }

    /// Whether `from` is reached again from itself without passing `avoid`.
    fn cycles_back(&self, from: usize, avoid: usize) -> bool {
        let mut seen = vec![false; self.blocks.len()];
        let mut work = successors(self.blocks[from].term).to_vec();
        while let Some(b) = work.pop() {
            if b == from {
                return true;
            }
            if b != avoid && !std::mem::replace(&mut seen[b], true) {
                work.extend(successors(self.blocks[b].term).iter());
            }
        }
        false
    }

    /// Whether the program can return after `from` without passing `by`.
    fn returns_without(&self, from: usize, by: usize) -> bool {
        let mut seen = vec![false; self.blocks.len()];
        let mut work = vec![from];
        while let Some(b) = work.pop() {
            if b == by || std::mem::replace(&mut seen[b], true) {
                continue;
            }
            let next = successors(self.blocks[b].term);
            if next.is_empty() {
                return true;
            }
            work.extend(next.iter());
        }
        false
    }

    fn apply_mesh_fold(&mut self, passes: u32, plan: Plan) -> MeshFold {
        let Plan { reached, prologue, cut, thread, own, write, counts, vertices, primitives, lifted, at_thread } = plan;
        let old = self.blocks.len();
        let in_body = |b: usize| reached[b] && !prologue[b];

        // The entry's and the cut's instructions: a thread's own go to the body (what reads
        // them is a thread's own too), the rest stays.
        let mut moved = Vec::new();
        for b in if cut == 0 { vec![0] } else { vec![0, cut] } {
            let all = std::mem::take(&mut self.blocks[b].body);
            for i in all {
                if i == counts || thread[i as usize] {
                    continue;
                }
                if own[i as usize] || write[i as usize] {
                    moved.push(i);
                } else {
                    self.blocks[b].body.push(i);
                }
            }
        }
        for b in (0..old).filter(|&b| in_body(b)) {
            self.blocks[b].body.retain(|i| *i != counts && !thread[*i as usize] && !lifted.contains(i));
        }
        self.blocks[cut].body.extend(lifted);
        self.blocks[cut].body.push(counts);

        let entry = self.new_block();
        let header = self.new_block();
        let latch = self.new_block();
        let exit = self.new_block();
        for b in (0..old).filter(|&b| in_body(b)) {
            for &p in &self.blocks[b].phis {
                if let Op::Phi(incoming) = &mut self.insts[p as usize].op {
                    incoming.iter_mut().filter(|x| x.1 == cut).for_each(|x| x.1 = entry);
                }
            }
        }
        self.blocks[entry].body = moved;
        self.blocks[entry].term = self.blocks[cut].term.take();

        let i32t = self.int(32);
        let ty = self.func_ty(i32t, vec![i32t]);
        self.ptr(ty);
        let flat = self.function("dx.op.flattenedThreadIdInGroup.i32", ty, Some(Attr::ReadNone), false);
        let code = self.i32(96);
        let lane = self.call(cut, flat, vec![code]);

        // How often the body runs, and the block before the loop.
        let threads = passes * 32;
        let known = |m: &Self, v: V| m.int_value(v).map(|k| k as u32);
        let mut preheader = cut;
        let runs = match (at_thread, known(self, vertices), known(self, primitives)) {
            (false, ..) => {
                self.terminate(cut, Term::Br(header));
                self.i32(passes)
            }
            (true, Some(v), Some(p)) => {
                let runs = v.max(p).min(threads).div_ceil(32);
                self.terminate(cut, Term::Br(if runs == 0 { exit } else { header }));
                self.i32(runs)
            }
            _ => {
                let more = self.cmp(cut, pred::IUGT, vertices, primitives);
                let most = self.select(cut, more, vertices, primitives);
                let limit = self.i32(threads);
                let fits = self.cmp(cut, pred::IULT, most, limit);
                let most = self.select(cut, fits, most, limit);
                let (k31, five, zero) = (self.i32(31), self.i32(5), self.i32(0));
                let up = self.bin(cut, Bin::Add, most, k31);
                let runs = self.bin(cut, Bin::LShr, up, five);
                let any = self.cmp(cut, pred::NE, runs, zero);
                // (a block of its own: a culled meshlet makes none of the reads moved there)
                preheader = self.new_block();
                self.terminate(cut, Term::CondBr(any, preheader, exit));
                self.terminate(preheader, Term::Br(header));
                runs
            }
        };

        let pass = self.phi(header, i32t);
        let (zero, one, five) = (self.i32(0), self.i32(1), self.i32(5));
        let base = self.bin(header, Bin::Shl, pass, five);
        let flat = self.bin(header, Bin::Add, lane, base);
        self.terminate(header, Term::Br(entry));
        let next = self.bin(latch, Bin::Add, pass, one);
        let again = self.cmp(latch, pred::IULT, next, runs);
        self.terminate(latch, Term::CondBr(again, header, exit));
        self.terminate(exit, Term::Ret);
        self.set_phi(pass, vec![(zero, preheader), (next, latch)]);

        // The body: every thread number the pass's, every return the next pass.
        let number = |v: &mut V| {
            if matches!(*v, V::Inst(i) if thread.get(i as usize) == Some(&true)) {
                *v = flat;
            }
        };
        for b in (0..old).filter(|&b| in_body(b)).chain([entry]) {
            match &mut self.blocks[b].term {
                Some(Term::CondBr(c, ..)) => number(c),
                Some(Term::Br(_)) => {}
                ret => *ret = Some(Term::Br(latch)),
            }
            for &i in self.blocks[b].phis.iter().chain(&self.blocks[b].body) {
                map_operands(&mut self.insts[i as usize].op, number);
            }
        }
        for b in (0..old).filter(|&b| !reached[b]) {
            self.blocks[b] = Block { term: Some(Term::Ret), ..Block::default() };
        }
        MeshFold { preheader, header, latch }
    }

    /// Moves reads that every pass of a folded program makes at a place no pass or thread
    /// decides before the loop, in the order of the program, while the values kept across the
    /// passes stay within [`STEADY_SCALARS`]. Returns how many reads moved.
    fn hoist_steady_reads(&mut self, fold: MeshFold) -> usize {
        let MeshFold { preheader, header, latch } = fold;
        let tree = self.dominator_tree();
        let chain = self.run_in_every_pass(&tree, header, latch);
        // The values made before the loop: none a thread's own but what the calls say.
        let mut steady = vec![false; self.insts.len()];
        let mut uses = vec![0u32; self.insts.len()];
        for &b in &tree.order {
            let blk = &self.blocks[b];
            if tree.dominates(b, preheader) {
                blk.phis.iter().for_each(|&p| steady[p as usize] = true);
                for &i in &blk.body {
                    steady[i as usize] = !self.lane_call(i) && self.reads_only(i, |d| steady[d as usize]);
                }
                continue;
            }
            for &i in blk.phis.iter().chain(&blk.body) {
                for_each_operand(&self.insts[i as usize].op, |v| {
                    if let V::Inst(d) = v {
                        uses[d as usize] += 1;
                    }
                });
            }
            if let Some(Term::CondBr(V::Inst(d), ..)) = blk.term {
                uses[d as usize] += 1;
            }
        }
        let effects = self.effects();
        // Arithmetic of steady values, by its place in the program: moved with a read of it.
        let mut sums: Vec<Option<(usize, usize)>> = vec![None; self.insts.len()];
        let mut moves: Vec<(Vec<(usize, u32)>, usize)> = Vec::new();
        let body = chain.iter().flat_map(|&b| self.blocks[b].body.iter().map(move |&i| (b, i)));
        for (rank, (b, i)) in body.enumerate() {
            if self.lane_call(i) || !self.reads_only(i, |d| steady[d as usize] || sums[d as usize].is_some()) {
                continue;
            }
            if !self.call_named(i, &STEADY_READS) {
                if self.class(&effects, i) == Effect::Pure {
                    sums[i as usize] = Some((rank, b));
                }
                continue;
            }
            let mut needed = vec![(rank, b, i)];
            let mut k = 0;
            while let Some(&(_, _, i)) = needed.get(k) {
                k += 1;
                for_each_operand(&self.insts[i as usize].op, |v| {
                    if let V::Inst(d) = v
                        && let Some((rank, b)) = sums[d as usize].take()
                    {
                        needed.push((rank, b, d));
                    }
                });
            }
            needed.sort_unstable();
            // What the loop keeps: the read, and what it reads where the loop reads that too.
            let mut inner = vec![];
            for &(_, _, d) in &needed {
                for_each_operand(&self.insts[d as usize].op, |v| inner.push(v));
                steady[d as usize] = true;
            }
            let kept = |&&(_, _, d): &&(usize, usize, u32)| {
                d == i || uses[d as usize] as usize > inner.iter().filter(|&&v| v == V::Inst(d)).count()
            };
            let cost = needed.iter().filter(kept).map(|&(_, _, d)| self.scalars(d)).sum();
            moves.push((needed.into_iter().map(|(_, b, d)| (b, d)).collect(), cost));
        }
        let mut room = STEADY_SCALARS;
        let mut moved = 0;
        for (insts, cost) in moves {
            // (a later read may need what this one moves)
            let Some(left) = room.checked_sub(cost) else { break };
            room = left;
            for (b, i) in insts {
                self.blocks[b].body.retain(|&x| x != i);
                self.blocks[preheader].body.push(i);
            }
            moved += 1;
        }
        moved
    }

    /// The blocks strictly between `header` and `latch` that every pass runs, once each, in
    /// their order.
    fn run_in_every_pass(&self, tree: &Tree, header: usize, latch: usize) -> Vec<usize> {
        let mut chain = Vec::new();
        let mut b = latch;
        loop {
            b = tree.idom[b];
            if b == header {
                break;
            }
            if b == usize::MAX || b == 0 {
                return Vec::new();
            }
            chain.push(b);
        }
        chain.retain(|&b| !self.cycles_back(b, latch));
        chain.reverse();
        chain
    }

    /// Scalars instruction `i` keeps in registers, at most.
    fn scalars(&self, i: u32) -> usize {
        match &self.types[self.insts[i as usize].ty.0 as usize] {
            TypeDef::Struct(_, fields) => fields.len().clamp(1, 4),
            TypeDef::Int(64) | TypeDef::Double => 2,
            _ => 1,
        }
    }

    /// Whether every instruction `i` reads is one `known` names.
    fn reads_only(&self, i: u32, known: impl Fn(u32) -> bool) -> bool {
        let mut only = true;
        for_each_operand(&self.insts[i as usize].op, |v| only &= !matches!(v, V::Inst(d) if !known(d)));
        only
    }

    /// Whether `i` is a call of a `dx.op` whose name begins with one of `names`.
    fn call_named(&self, i: u32, names: &[&str]) -> bool {
        let Op::Call(f, _) = &self.insts[i as usize].op else { return false };
        let name = self.funcs[*f as usize].name.as_str();
        let name = name.strip_prefix("dx.op.").unwrap_or(name);
        names.iter().any(|n| name.starts_with(n))
    }

    /// Whether the result of `i` may differ between lanes whose operands are the same.
    fn lane_call(&self, i: u32) -> bool {
        self.call_named(i, &["wave", "quad", "threadId", "flattenedThreadId"])
            && !self.call_named(i, &["waveReadLaneFirst"])
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::collections::BTreeMap;

    use super::super::opt::{DEAD, FOLD, LOADS};
    use super::*;
    use crate::emit::container::SigElement;
    use crate::emit::lower::TEST_HOST_WAVE32;
    use crate::emit::shader::{Mesh, Shader, SLOT_SHIFTS};
    use crate::emit::{TEST_MESH_FOLD, validator};

    /// Runs `f` with the fold on or off and the host's waves of 32 lanes or 64, on this thread.
    fn on_host<R>(fold: bool, wave32: bool, f: impl FnOnce() -> R) -> R {
        struct Was(Option<bool>, Option<bool>);
        impl Drop for Was {
            fn drop(&mut self) {
                TEST_MESH_FOLD.set(self.0);
                TEST_HOST_WAVE32.set(self.1);
            }
        }
        let _was = Was(TEST_MESH_FOLD.replace(Some(fold)), TEST_HOST_WAVE32.replace(Some(wave32)));
        f()
    }

    fn folds(s: &mut Shader) -> Result<(), Why> {
        on_host(true, true, || s.fold_mesh_threads(FOLD))
    }

    fn mesh_of(threads: u32) -> Shader {
        let mut s = Shader::new(false);
        s.threads = Some([threads, 1, 1]);
        s.mesh = Some(Mesh { max_vertices: threads, max_primitives: threads, topology: 2 });
        s.outputs = vec![element("SV_Position", 0, 3, 9, 4, 0), element("TEXCOORD", 0, 0, 5, 1, 1), element("TEXCOORD", 1, 0, 9, 2, 2)];
        s.prims = vec![element("PRIM", 0, 0, 5, 1, 0)];
        s
    }

    /// Four components of a position, one of anything else.
    fn element(name: &str, index: u32, kind: u8, comp: u8, interp: u8, row: u32) -> SigElement {
        let cols = if kind == 3 || kind == 16 { 4 } else { 1 };
        SigElement { name: name.into(), index, kind, comp, interp, row: Some(row), col: 0, cols, usage: (1 << cols) - 1, half: false }
    }

    fn thread(s: &mut Shader) -> V {
        let (b, i32t) = (s.entry, s.t.i32);
        s.op(b, "flattenedThreadIdInGroup.i32", Attr::ReadNone, i32t, 96, &[])
    }

    fn set_counts(s: &mut Shader, b: usize, v: V, p: V) {
        let void = s.t.void;
        s.op(b, "setMeshOutputCounts", Attr::NoUnwind, void, 168, &[v, p]);
    }

    /// Primitive `at`: its corners `x`, `x + 1` and `x + 2` among the first `v` vertices (one, if
    /// that is none), `x` its attribute.
    fn emit(s: &mut Shader, b: usize, at: V, x: V, v: V) {
        let (void, z, c) = (s.t.void, s.m.i32(0), s.m.i8(0));
        let [one, two] = [1, 2].map(|k| s.m.i32(k));
        let none = s.m.cmp(b, pred::EQ, v, z);
        let v = s.m.select(b, none, one, v);
        let corners = [z, one, two].map(|k| {
            let mask = s.m.i32(0xFFFF);
            let i = s.m.bin(b, Bin::And, x, mask);
            let i = s.m.bin(b, Bin::Add, i, k);
            s.m.bin(b, Bin::URem, i, v)
        });
        s.op(b, "emitIndices", Attr::NoUnwind, void, 169, &[at, corners[0], corners[1], corners[2]]);
        s.op(b, "storePrimitiveOutput.i32", Attr::NoUnwind, void, 172, &[z, z, c, x, at]);
    }

    /// Vertex `at`: its place on the target by `at` and the group, its attributes by `x`.
    fn vertex(s: &mut Shader, b: usize, at: V, x: V) {
        let (void, i32t, f32t) = (s.t.void, s.t.i32, s.t.f32);
        let z = s.m.i32(0);
        let group = s.op(b, "groupId.i32", Attr::ReadNone, i32t, 94, &[z]);
        let scaled = |s: &mut Shader, of: [(V, u32); 2], bits: u32, scale: f32, less: f32| {
            let [p, q] = of.map(|(v, k)| {
                let k = s.m.i32(k);
                s.m.bin(b, Bin::Mul, v, k)
            });
            let (sum, mask) = (s.m.bin(b, Bin::Add, p, q), s.m.i32((1 << bits) - 1));
            let low = s.m.bin(b, Bin::And, sum, mask);
            let f = s.m.cast(b, Cast::UiToFp, low, f32t);
            let (scale, less) = (s.m.f32(scale.to_bits()), s.m.f32(less.to_bits()));
            let f = s.m.bin(b, Bin::Mul, f, scale);
            s.m.bin(b, Bin::Add, f, less)
        };
        let place = [
            scaled(s, [(at, 73), (group, 151)], 8, 1.0 / 128.0, -1.0),
            scaled(s, [(at, 181), (group, 59)], 8, 1.0 / 128.0, -1.0),
            scaled(s, [(at, 7), (group, 3)], 8, 1.0 / 256.0, 0.0),
            s.m.f32(1f32.to_bits()),
        ];
        for (col, f) in place.into_iter().enumerate() {
            let c = s.m.i8(col as u8);
            s.op(b, "storeVertexOutput.f32", Attr::NoUnwind, void, 171, &[z, z, c, f, at]);
        }
        let smooth = scaled(s, [(x, 1), (z, 0)], 16, 1.0, 0.0);
        let (one, two, c) = (s.m.i32(1), s.m.i32(2), s.m.i8(0));
        s.op(b, "storeVertexOutput.i32", Attr::NoUnwind, void, 171, &[one, z, c, x, at]);
        s.op(b, "storeVertexOutput.f32", Attr::NoUnwind, void, 171, &[two, z, c, smooth, at]);
    }

    /// The dword at byte `at` of a raw buffer: the read, and its value.
    fn row(s: &mut Shader, b: usize, at: V) -> (u32, V) {
        let handle = s.root_srv_handle(SLOT_SHIFTS);
        let (none, mask, align) = (s.m.undef(s.t.i32), s.m.i8(1), s.m.i32(4));
        let (ty, i32t) = (s.t.res_ret, s.t.i32);
        let read = s.op(b, "rawBufferLoad.f32", Attr::ReadOnly, ty, 139, &[handle, at, none, mask, align]);
        let x = s.m.extract(b, read, 0);
        (id(read), s.m.cast(b, Cast::Bitcast, x, i32t))
    }

    fn id(v: V) -> u32 {
        match v {
            V::Inst(i) => i,
            _ => panic!("not an instruction"),
        }
    }

    /// A mesh program of `threads` whose threads each write their own vertex and primitive,
    /// with what `also` adds before the writes.
    fn plain(threads: u32, also: impl FnOnce(&mut Shader, usize, V)) -> Shader {
        let mut s = mesh_of(threads);
        let (b, k) = (s.entry, s.m.i32(threads));
        let tid = thread(&mut s);
        set_counts(&mut s, b, k, k);
        also(&mut s, b, tid);
        vertex(&mut s, b, tid, tid);
        emit(&mut s, b, tid, tid, k);
        s.m.terminate(b, Term::Ret);
        s
    }

    /// The calls of `code` in the blocks reached, and the block of each.
    fn calls(m: &Module, code: i64) -> Vec<(usize, u32)> {
        let reached = m.reached();
        (0..m.blocks.len())
            .filter(|&b| reached[b])
            .flat_map(|b| m.blocks[b].body.iter().map(move |&i| (b, i)))
            .filter(|&(_, i)| m.dx_code(i) == Some(code))
            .collect()
    }

    /// Validated where `dxil.dll` is.
    fn valid(s: Shader, what: &str) {
        assert_eq!(refusal(s.finish()), None, "{what}");
    }

    /// What the validator, where `dxil.dll` is, says against a program.
    fn refusal(mut dxil: Vec<u8>) -> Option<String> {
        let mut v = validator::Validator::load(validator::Validator::default_path().as_deref()).ok()?;
        v.validate(&mut dxil).err().map(|e| e.to_string())
    }

    #[test]
    fn groups_of_two_to_four_waves_fold_into_one() {
        for threads in [64, 96, 128] {
            let mut s = plain(threads, |_, _, _| {});
            assert_eq!(folds(&mut s), Ok(()), "{threads}");
            assert_eq!(s.threads, Some([32, 1, 1]));
            s.m.well_formed().expect("well formed");
            assert_eq!(calls(&s.m, 168).iter().map(|c| c.0).collect::<Vec<_>>(), [0]);
            assert_eq!(calls(&s.m, 96).len(), 1);
            valid(s, "folded");
        }
    }

    #[test]
    fn the_switch_the_passes_and_the_host_decide_first() {
        for (fold, wave32, passes) in [(false, true, FOLD), (true, false, FOLD), (true, true, 0)] {
            let mut s = plain(128, |_, _, _| {});
            assert!(on_host(fold, wave32, || s.fold_mesh_threads(passes)).is_err());
            assert_eq!(s.threads, Some([128, 1, 1]));
        }
    }

    #[test]
    fn threads_that_may_meet_and_other_shapes_are_left_alone() {
        let i32_op = |name: &'static str, code: u32, args: usize| {
            plain(128, move |s, b, tid| {
                let i32t = s.t.i32;
                s.op(b, name, Attr::NoUnwind, i32t, code, &vec![tid; args]);
            })
        };
        let lds = plain(128, |s, _, _| {
            s.lds_dwords = 16;
            let _ = s.lds();
        });
        let barrier = plain(128, |s, b, _| {
            let (void, mode) = (s.t.void, s.m.i32(9));
            s.op(b, "barrier", Attr::NoDuplicate, void, 80, &[mode]);
        });
        let store = plain(128, |s, b, tid| {
            let uav = s.root_uav_handle(0);
            let (void, none) = (s.t.void, s.m.undef(s.t.i32));
            let (zero, mask, align) = (s.m.i32(0), s.m.i8(1), s.m.i32(4));
            let args = [uav, zero, none, tid, none, none, none, mask, align];
            s.op(b, "rawBufferStore.i32", Attr::NoUnwind, void, 140, &args);
        });
        let derivative = plain(128, |s, b, tid| {
            let f32t = s.t.f32;
            let x = s.m.cast(b, Cast::UiToFp, tid, f32t);
            s.op(b, "unary.f32", Attr::ReadNone, f32t, 83, &[x]);
        });
        let two_counts = plain(128, |s, b, _| {
            let k = s.m.i32(1);
            set_counts(s, b, k, k);
        });
        let mut wave64 = plain(128, |_, _, _| {});
        wave64.wave_size = Some(64);
        let mut lines = plain(128, |_, _, _| {});
        lines.mesh.as_mut().unwrap().topology = 1;
        let mut wide = plain(128, |_, _, _| {});
        wide.threads = Some([64, 2, 1]);
        for (what, mut s) in [
            ("group memory", lds),
            ("a barrier", barrier),
            ("a store", store),
            ("a derivative", derivative),
            ("counts set twice", two_counts),
            ("waves of 64", wave64),
            ("lines", lines),
            ("two dimensions", wide),
            ("one wave", plain(32, |_, _, _| {})),
            ("quadReadLaneAt", i32_op("quadReadLaneAt.i32", 122, 2)),
            ("quadOp", i32_op("quadOp.i32", 123, 2)),
            ("waveGetLaneIndex", i32_op("waveGetLaneIndex", 111, 0)),
            ("waveReadLaneAt", i32_op("waveReadLaneAt.i32", 117, 2)),
            ("waveActiveOp", i32_op("waveActiveOp.i32", 119, 3)),
            ("wavePrefixOp", i32_op("wavePrefixOp.i32", 121, 3)),
            ("threadId", i32_op("threadId.i32", 93, 1)),
            ("allocateRayQuery", i32_op("allocateRayQuery", 178, 1)),
        ] {
            let threads = s.threads;
            let before = (format!("{:?}", s.m.blocks), format!("{:?}", s.m.insts));
            assert!(folds(&mut s).is_err(), "{what}");
            assert_eq!(s.threads, threads, "{what}");
            assert!(before == (format!("{:?}", s.m.blocks), format!("{:?}", s.m.insts)), "{what}: changed");
        }
    }

    /// Counts a thread's number decides, and counts not every run sets.
    #[test]
    fn counts_must_be_the_groups_own_and_always_set() {
        let mut s = mesh_of(128);
        let (b, tid) = (s.entry, thread(&mut s));
        set_counts(&mut s, b, tid, tid);
        emit(&mut s, b, tid, tid, tid);
        s.m.terminate(b, Term::Ret);
        assert_eq!(folds(&mut s), Err(LANE_COUNTS));

        let mut s = mesh_of(128);
        let (b, tid, k) = (s.entry, thread(&mut s), s.m.i32(100));
        let near = s.m.cmp(b, pred::IULT, tid, k);
        let (set, end) = (s.m.new_block(), s.m.new_block());
        s.m.terminate(b, Term::CondBr(near, set, end));
        set_counts(&mut s, set, k, k);
        emit(&mut s, set, tid, tid, k);
        s.m.terminate(set, Term::Br(end));
        s.m.terminate(end, Term::Ret);
        assert_eq!(folds(&mut s), Err(SKIPPED));
    }

    /// A program of exact counts: branches on the group's number, then one on the thread's,
    /// and only then the counts, from arithmetic there.
    fn exact(threads: u32) -> Shader {
        let mut s = mesh_of(threads);
        let (b0, i32t) = (s.entry, s.t.i32);
        let tid = thread(&mut s);
        let z = s.m.i32(0);
        let group = s.op(b0, "groupId.i32", Attr::ReadNone, i32t, 94, &[z]);
        let first = s.m.cmp(b0, pred::EQ, group, z);
        let [b1, b2, cut, work, late, inside, end] = [(); 7].map(|()| s.m.new_block());
        s.m.terminate(b0, Term::CondBr(first, b1, b2));
        let v1 = z;
        s.m.terminate(b1, Term::Br(cut));
        let k40 = s.m.i32(40);
        let v2 = s.m.bin(b2, Bin::Mul, group, k40);
        s.m.terminate(b2, Term::Br(cut));
        let raw = s.m.phi(cut, i32t);
        s.m.set_phi(raw, vec![(v1, b1), (v2, b2)]);
        let near = s.m.cmp(cut, pred::IULT, tid, raw);
        s.m.terminate(cut, Term::CondBr(near, work, late));
        let one = s.m.i32(1);
        let more = s.m.bin(work, Bin::Add, tid, one);
        s.m.terminate(work, Term::Br(late));
        let x = s.m.phi(late, i32t);
        s.m.set_phi(x, vec![(z, cut), (more, work)]);
        let most = s.m.i32(threads);
        let fits = s.m.cmp(late, pred::IULT, raw, most);
        let count = s.m.select(late, fits, raw, most);
        set_counts(&mut s, late, count, count);
        let own = s.m.cmp(late, pred::IULT, tid, count);
        s.m.terminate(late, Term::CondBr(own, inside, end));
        vertex(&mut s, inside, tid, x);
        emit(&mut s, inside, tid, x, count);
        s.m.terminate(inside, Term::Br(end));
        s.m.terminate(end, Term::Ret);
        s
    }

    #[test]
    fn late_counts_move_before_the_loop_and_decide_its_passes() {
        let mut s = exact(128);
        assert_eq!(folds(&mut s), Ok(()));
        s.m.well_formed().expect("well formed");
        let tree = s.m.dominator_tree();
        let (counts, writes) = (calls(&s.m, 168), calls(&s.m, 169));
        assert!(counts.len() == 1 && writes.iter().all(|w| w.0 != counts[0].0 && tree.dominates(counts[0].0, w.0)));
        for (group, count) in [(0, 0), (1, 40), (2, 80), (3, 120), (4, 128), (900, 128u64)] {
            let whole = run(&exact(128).m, 128, group).unwrap();
            assert_eq!((whole.vertices, whole.primitives), (count, count));
            assert_eq!(whole.writes.len() as u64, 8 * count);
            assert_eq!(run(&s.m, 32, group).unwrap(), whole, "group {group}");
        }
        valid(s, "exact counts");
    }

    /// The program of the reads: one that every run makes at a constant place, one behind a
    /// thread's branch, one at a thread's place, and a first-lane read of a constant.
    #[test]
    fn reads_every_pass_makes_alike_move_before_the_loop() {
        let mut s = mesh_of(128);
        let (b, tid, k) = (s.entry, thread(&mut s), s.m.i32(128));
        set_counts(&mut s, b, k, k);
        let (five, i32t) = (s.m.i32(5), s.t.i32);
        let near = s.m.cmp(b, pred::IULT, tid, five);
        let (side, join) = (s.m.new_block(), s.m.new_block());
        s.m.terminate(b, Term::CondBr(near, side, join));
        let at = s.m.i32(32);
        let (guarded, x) = row(&mut s, side, at);
        s.m.terminate(side, Term::Br(join));
        let joined = s.m.phi(join, i32t);
        s.m.set_phi(joined, vec![(five, b), (x, side)]);
        let (sixteen, four) = (s.m.i32(16), s.m.i32(4));
        let at = s.m.bin(join, Bin::Shl, sixteen, four);
        let (shared, x) = row(&mut s, join, at);
        let at = s.m.bin(join, Bin::Shl, tid, four);
        let (own, y) = row(&mut s, join, at);
        let first = s.op(join, "waveReadLaneFirst.i32", Attr::NoUnwind, i32t, 118, &[k]);
        let sum = [x, y, first].into_iter().fold(joined, |sum, v| s.m.bin(join, Bin::Add, sum, v));
        vertex(&mut s, join, tid, sum);
        emit(&mut s, join, tid, sum, k);
        s.m.terminate(join, Term::Ret);
        assert_eq!(folds(&mut s), Ok(()));
        s.m.well_formed().expect("well formed");
        let entry = |i: u32| s.m.blocks[0].body.contains(&i);
        assert!(entry(shared) && entry(id(first)), "the shared reads move");
        assert!(!entry(guarded), "a read behind a thread's branch stays");
        assert!(!entry(own), "a thread's own read stays");
        valid(s, "shared reads");
    }

    #[test]
    fn a_read_below_a_way_out_stays_in_the_loop() {
        let mut s = mesh_of(128);
        let (b, tid, k) = (s.entry, thread(&mut s), s.m.i32(128));
        set_counts(&mut s, b, k, k);
        let limit = s.m.i32(100);
        let inside = s.m.cmp(b, pred::IULT, tid, limit);
        let (on, out) = (s.m.new_block(), s.m.new_block());
        s.m.terminate(b, Term::CondBr(inside, on, out));
        s.m.terminate(out, Term::Ret);
        let at = s.m.i32(256);
        let (shared, x) = row(&mut s, on, at);
        vertex(&mut s, on, tid, x);
        emit(&mut s, on, tid, x, k);
        s.m.terminate(on, Term::Ret);
        assert_eq!(folds(&mut s), Ok(()));
        s.m.well_formed().expect("well formed");
        assert!(!s.m.blocks[0].body.contains(&shared));
    }

    /// Ten reads at places known before the loop, of four scalars each at most: as many move
    /// as [`STEADY_SCALARS`] has room for, the first ones.
    #[test]
    fn the_reads_moved_stay_within_their_room() {
        let mut s = mesh_of(128);
        let (b, tid, k) = (s.entry, thread(&mut s), s.m.i32(128));
        set_counts(&mut s, b, k, k);
        let five = s.m.i32(5);
        let near = s.m.cmp(b, pred::IULT, tid, five);
        let (side, join) = (s.m.new_block(), s.m.new_block());
        s.m.terminate(b, Term::CondBr(near, side, join));
        s.m.terminate(side, Term::Br(join));
        let mut sum = s.m.phi(join, s.t.i32);
        s.m.set_phi(sum, vec![(five, b), (tid, side)]);
        let mut reads = Vec::new();
        for n in 0..10 {
            let at = s.m.i32(16 * n);
            let (read, x) = row(&mut s, join, at);
            reads.push(read);
            sum = s.m.bin(join, Bin::Add, sum, x);
        }
        vertex(&mut s, join, tid, sum);
        emit(&mut s, join, tid, sum, k);
        s.m.terminate(join, Term::Ret);
        assert_eq!(folds(&mut s), Ok(()));
        s.m.well_formed().expect("well formed");
        let moved: Vec<bool> = reads.iter().map(|i| s.m.blocks[0].body.contains(i)).collect();
        assert_eq!(moved, (0..10).map(|n| n < STEADY_SCALARS / 4).collect::<Vec<_>>());
    }

    // ---- folded and unfolded programs against an interpreter, on random programs ----

    #[derive(Debug, Default, PartialEq)]
    struct Drawn {
        vertices: u64,
        primitives: u64,
        /// By operation, place, element, row and column: the last value written.
        writes: BTreeMap<Vec<u64>, Vec<u64>>,
    }

    fn mix(x: u64, y: u64) -> u64 {
        let z = (x ^ y.rotate_left(17)).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        z ^ (z >> 29)
    }

    /// A value of `m`'s type `ty` for the mixed bits `x`: half of the integers small, as counts
    /// and flags are.
    fn made_up(m: &Module, ty: Ty, x: u64) -> u64 {
        let small = x & 1 != 0;
        match m.int_bits(ty) {
            Some(bits) => (x >> 1) & (u64::MAX >> (64 - bits)) & if small { 0x7F } else { u64::MAX },
            None => x,
        }
    }

    /// Runs group `group` of `m`'s program: its waves of 32 threads one after the other, the
    /// lanes of a wave together (those at the block that comes first go on). Integer and float
    /// arithmetic, comparisons, casts, the thread's number, first-lane reads, unsigned bounds and
    /// the outputs do what they do; any other call gives a value made from its operands. `None`:
    /// not at its end after many steps.
    fn run(m: &Module, threads: usize, group: u64) -> Option<Drawn> {
        let order = m.dominator_tree().order;
        let mut rank = vec![usize::MAX; m.blocks.len()];
        order.iter().enumerate().for_each(|(k, &b)| rank[b] = k);
        let value = |vals: &[Vec<Option<u64>>], l: usize, v: V| match v {
            V::Inst(i) => vals[l][i as usize].expect("a value defined before its use"),
            V::Const(c) => match (&m.consts[c as usize].1, m.int_bits(m.consts[c as usize].0)) {
                (Const::Int(x), Some(bits)) => *x as u64 & (u64::MAX >> (64 - bits)),
                (Const::Float(bits), _) => u64::from(*bits),
                _ => 0,
            },
            V::Global(g) => u64::from(g),
            V::Func(_) => panic!("a function as a value"),
        };
        let mut drawn = Drawn::default();
        let mut set = false;
        for wave in 0..threads / 32 {
            let mut vals = vec![vec![None::<u64>; m.insts.len()]; 32];
            let mut at: Vec<Option<(usize, usize)>> = vec![Some((0, usize::MAX)); 32];
            let mut steps = 0;
            while let Some(b) = at.iter().flatten().map(|x| x.0).min_by_key(|&b| rank[b]) {
                steps += 1;
                if steps > 60_000 {
                    return None;
                }
                let lanes: Vec<usize> = (0..32).filter(|&l| at[l].is_some_and(|x| x.0 == b)).collect();
                for &l in &lanes {
                    let from = at[l].unwrap().1;
                    let joined: Vec<(u32, u64)> = m.blocks[b]
                        .phis
                        .iter()
                        .map(|&p| {
                            let Op::Phi(incoming) = &m.insts[p as usize].op else { panic!("a join") };
                            let v = incoming.iter().find(|x| x.1 == from).expect("a value for the edge taken").0;
                            (p, value(&vals, l, v))
                        })
                        .collect();
                    joined.into_iter().for_each(|(p, x)| vals[l][p as usize] = Some(x));
                }
                for &i in &m.blocks[b].body {
                    let inst = &m.insts[i as usize];
                    let bits = m.int_bits(inst.ty);
                    let cut = |x: u64| bits.map_or(x, |bits| x & (u64::MAX >> (64 - bits)));
                    // (all lanes read before any writes: a first-lane read of a value)
                    let made: Vec<u64> = lanes
                        .iter()
                        .map(|&l| {
                            let get = |v: V| value(&vals, l, v);
                            let odd = |op: u64, x: u64, y: u64| made_up(m, inst.ty, mix(mix(op, x), y));
                            match &inst.op {
                                Op::Bin(op, x, y, _) => {
                                    let single = m.insts[i as usize].ty == m.type_of(*x) && bits.is_none();
                                    let (x, y) = (get(*x), get(*y));
                                    let float = |x: u64| f32::from_bits(x as u32);
                                    match (op, bits) {
                                        (Bin::Add, None) if single => (float(x) + float(y)).to_bits().into(),
                                        (Bin::Sub, None) if single => (float(x) - float(y)).to_bits().into(),
                                        (Bin::Mul, None) if single => (float(x) * float(y)).to_bits().into(),
                                        (Bin::Add, Some(_)) => cut(x.wrapping_add(y)),
                                        (Bin::Sub, Some(_)) => cut(x.wrapping_sub(y)),
                                        (Bin::Mul, Some(_)) => cut(x.wrapping_mul(y)),
                                        (Bin::And, _) => x & y,
                                        (Bin::Or, _) => x | y,
                                        (Bin::Xor, _) => x ^ y,
                                        (Bin::Shl, Some(bits)) => cut(x << (y & u64::from(bits - 1))),
                                        (Bin::LShr, Some(bits)) => x >> (y & u64::from(bits - 1)),
                                        (Bin::URem, Some(_)) if y != 0 => x % y,
                                        _ => odd(*op as u64, x, y),
                                    }
                                }
                                Op::Cmp(p, x, y) => {
                                    let wide = m.int_bits(m.type_of(*x));
                                    let (x, y) = (get(*x), get(*y));
                                    let sign = |x: u64| wide.map_or(0, |w| ((x << (64 - w)) as i64) >> (64 - w));
                                    let (sx, sy) = (sign(x), sign(y));
                                    u64::from(match *p {
                                        pred::EQ => x == y,
                                        pred::NE => x != y,
                                        pred::IULT => x < y,
                                        pred::IULE => x <= y,
                                        pred::IUGT => x > y,
                                        pred::IUGE => x >= y,
                                        pred::SLT => sx < sy,
                                        pred::SLE => sx <= sy,
                                        pred::SGT => sx > sy,
                                        pred::SGE => sx >= sy,
                                        p => mix(mix(p.into(), x), y) & 2 != 0,
                                    })
                                }
                                Op::Select(c, t, f) => get(if get(*c) != 0 { *t } else { *f }),
                                Op::Cast(Cast::Bitcast | Cast::ZExt | Cast::Trunc, x) => cut(get(*x)),
                                Op::Cast(Cast::UiToFp, x) if m.int_bits(m.type_of(*x)) == Some(32) => {
                                    (get(*x) as u32 as f32).to_bits().into()
                                }
                                Op::Cast(op, x) => odd(100 + *op as u64, get(*x), 0),
                                Op::Extract(x, k) => odd(200, get(*x), u64::from(*k)),
                                Op::Call(_, args) => match m.dx_code(i).expect("a dx.op") {
                                    95 | 96 => (wave * 32 + l) as u64,
                                    94 if get(args[1]) == 0 => group,
                                    118 => value(&vals, lanes[0], args[1]),
                                    39 => get(args[1]).max(get(args[2])),
                                    40 => get(args[1]).min(get(args[2])),
                                    168 => {
                                        let c = (get(args[1]), get(args[2]));
                                        assert!(!set || c == (drawn.vertices, drawn.primitives), "counts that differ");
                                        set = true;
                                        (drawn.vertices, drawn.primitives) = c;
                                        0
                                    }
                                    code @ (169 | 171 | 172) => {
                                        let a: Vec<u64> = args.iter().map(|&v| get(v)).collect();
                                        let place = if code == 169 { a[1] } else { a[5] };
                                        let end = if code == 171 { drawn.vertices } else { drawn.primitives };
                                        assert!(set, "a write before the counts");
                                        // (a write past the count draws nothing)
                                        if place < end {
                                            let (key, value) = if code == 169 {
                                                (vec![169, place], a[2..].to_vec())
                                            } else {
                                                (vec![code as u64, place, a[1], a[2], a[3]], vec![a[4]])
                                            };
                                            drawn.writes.insert(key, value);
                                        }
                                        0
                                    }
                                    _ => made_up(m, inst.ty, args.iter().fold(7, |x, &v| mix(x, get(v)))),
                                },
                                Op::Gep(_, p, idx) => idx.iter().fold(mix(300, get(*p)), |x, &v| mix(x, get(v))),
                                Op::Load(p) => odd(400, get(*p), 0),
                                _ => panic!("a store in a folded program"),
                            }
                        })
                        .collect();
                    for (&l, x) in lanes.iter().zip(made) {
                        vals[l][i as usize] = Some(x);
                    }
                }
                for &l in &lanes {
                    at[l] = match m.blocks[b].term.expect("a terminator") {
                        Term::Ret => None,
                        Term::Br(t) => Some((t, b)),
                        Term::CondBr(c, t, f) => Some((if value(&vals, l, c) != 0 { t } else { f }, b)),
                    };
                }
            }
        }
        Some(drawn)
    }

    /// What [`compared`] found: folds whose groups drew the same, folds with a group that did
    /// not come to its end, and folds that drew something else.
    #[derive(Debug, Clone, Copy, Default, PartialEq)]
    pub(crate) struct Compared {
        pub alike: usize,
        pub endless: usize,
        pub other: usize,
        /// Groups that drew something.
        pub drew: usize,
        /// Folds with a first-lane read of a thread's own value: all, and those with one that not
        /// every thread runs once.
        pub first_lanes: [usize; 2],
    }

    /// Whether `m` reads the first lane of a thread's own value at all, and where not every
    /// thread runs once.
    fn first_lanes(m: &Module) -> [bool; 2] {
        let reached = m.reached();
        let blocks: Vec<usize> = (0..m.blocks.len()).filter(|&b| reached[b]).collect();
        let mut thread = vec![false; m.insts.len()];
        calls(m, 96).iter().chain(&calls(m, 95)).for_each(|c| thread[c.1 as usize] = true);
        let own = m.reached_by(&thread, &blocks);
        let reads: Vec<usize> = calls(m, 118).iter().filter(|c| own[c.1 as usize]).map(|c| c.0).collect();
        [!reads.is_empty(), reads.iter().any(|&b| m.returns_without(0, b) || m.cycles_back(b, usize::MAX))]
    }

    thread_local! {
        /// Set: every fold on this thread is run against its program as it was.
        pub(crate) static COMPARED: std::cell::Cell<Option<Compared>> = const { std::cell::Cell::new(None) };
    }

    /// The program of `m`, just folded into `passes`, against `blocks` and `insts` it was.
    pub(super) fn compared(m: &mut Module, blocks: Vec<Block>, insts: Vec<Inst>, passes: u32) {
        let Some(mut all) = COMPARED.get() else { return };
        const GROUPS: [u64; 6] = [0, 1, 5, 31, 77, 130];
        let folded = GROUPS.map(|group| run(m, 32, group));
        let kept = (std::mem::replace(&mut m.blocks, blocks), std::mem::replace(&mut m.insts, insts));
        let whole = GROUPS.map(|group| run(m, 32 * passes as usize, group));
        for (n, yes) in all.first_lanes.iter_mut().zip(first_lanes(m)) {
            *n += usize::from(yes);
        }
        (m.blocks, m.insts) = kept;
        all.drew += whole.iter().flatten().filter(|d| !d.writes.is_empty()).count();
        if whole.iter().zip(&folded).any(|(w, f)| w.is_some() && f.is_some() && w != f) {
            all.other += 1;
        } else if whole.iter().chain(&folded).any(Option::is_none) {
            all.endless += 1;
        } else {
            all.alike += 1;
        }
        COMPARED.set(Some(all));
    }

    /// Random structured mesh programs, as the lowering makes them.
    struct Gen {
        s: Shader,
        seed: u64,
        cur: usize,
        /// Values defined where the program is now: the group's, and any.
        shared: Vec<V>,
        any: Vec<V>,
        depth: u32,
        returns: bool,
        /// First-lane reads among the values.
        waves: bool,
    }

    impl Gen {
        fn roll(&mut self, n: u64) -> u64 {
            self.seed ^= self.seed << 13;
            self.seed ^= self.seed >> 7;
            self.seed ^= self.seed << 17;
            (self.seed >> 11) % n
        }

        fn pick(&mut self, shared: bool) -> V {
            if self.roll(5) == 0 {
                let k = self.roll(200) as u32;
                return self.s.m.i32(k);
            }
            let from = if shared || self.roll(3) == 0 { self.shared.len() } else { self.any.len() };
            let k = self.roll(from as u64) as usize;
            if shared || from == self.shared.len() { self.shared[k] } else { self.any[k] }
        }

        fn made(&mut self, v: V, shared: bool) {
            self.any.push(v);
            if shared {
                self.shared.push(v);
            }
        }

        fn value(&mut self, shared: bool) {
            let (x, y, b) = (self.pick(shared), self.pick(shared), self.cur);
            let i32t = self.s.t.i32;
            let v = match self.roll(8) {
                0 => {
                    let (mask, four) = (self.s.m.i32(0xFFF), self.s.m.i32(4));
                    let at = self.s.m.bin(b, Bin::And, x, mask);
                    let at = self.s.m.bin(b, Bin::Shl, at, four);
                    row(&mut self.s, b, at).1
                }
                1 if self.waves => self.s.op(b, "waveReadLaneFirst.i32", Attr::NoUnwind, i32t, 118, &[x]),
                2 => {
                    let c = self.s.m.cmp(b, pred::IULT, x, y);
                    self.s.m.select(b, c, y, x)
                }
                n => {
                    let op = [Bin::Add, Bin::Sub, Bin::Mul, Bin::Xor, Bin::And][n as usize % 5];
                    self.s.m.bin(b, op, x, y)
                }
            };
            self.made(v, shared);
        }

        /// A branch on a thread's own value or the group's, with a join; or a loop of a few turns.
        fn region(&mut self, shared: bool) {
            let i32t = self.s.t.i32;
            let (x, y, z, k3) = (self.pick(shared), self.pick(shared), self.s.m.i32(0), self.s.m.i32(3));
            let (outer, outer_shared) = (self.any.clone(), self.shared.clone());
            self.depth += 1;
            if !shared && self.roll(3) == 0 {
                let (from, head, end) = (self.cur, self.s.m.new_block(), self.s.m.new_block());
                let turns = self.s.m.bin(from, Bin::And, x, k3);
                self.s.m.terminate(from, Term::Br(head));
                let n = self.s.m.phi(head, i32t);
                let sum = self.s.m.phi(head, i32t);
                self.cur = head;
                self.any.extend([n, sum]);
                self.block(false);
                let last = self.pick(false);
                let one = self.s.m.i32(1);
                let next = self.s.m.bin(self.cur, Bin::Add, n, one);
                let more = self.s.m.cmp(self.cur, pred::IULE, next, turns);
                self.s.m.set_phi(n, vec![(z, from), (next, self.cur)]);
                self.s.m.set_phi(sum, vec![(y, from), (last, self.cur)]);
                self.s.m.terminate(self.cur, Term::CondBr(more, head, end));
                self.cur = end;
                (self.any, self.shared) = (outer, outer_shared);
                self.any.push(last);
            } else {
                let c = self.s.m.cmp(self.cur, pred::IULT, x, y);
                let [a, b, end] = [(); 3].map(|()| self.s.m.new_block());
                self.s.m.terminate(self.cur, Term::CondBr(c, a, b));
                let mut joined = Vec::new();
                for side in [a, b] {
                    self.cur = side;
                    (self.any, self.shared) = (outer.clone(), outer_shared.clone());
                    self.block(shared);
                    if self.returns && side == b && self.roll(6) == 0 {
                        self.s.m.terminate(self.cur, Term::Ret);
                        continue;
                    }
                    joined.push((self.pick(shared), self.cur));
                    self.s.m.terminate(self.cur, Term::Br(end));
                }
                self.cur = end;
                (self.any, self.shared) = (outer, outer_shared);
                let v = self.s.m.phi(end, i32t);
                self.s.m.set_phi(v, joined);
                self.made(v, shared);
            }
            self.depth -= 1;
        }

        fn block(&mut self, shared: bool) {
            for _ in 0..1 + self.roll(4) {
                if self.depth < 3 && self.roll(4) == 0 {
                    self.region(shared);
                } else {
                    self.value(shared);
                }
            }
        }

        /// The thread's vertex and primitive, under its number below the counts (or `free`:
        /// written wherever they fall); `at`, not the thread's number itself.
        fn writes(&mut self, tid: V, v: V, p: V, at: Option<V>, free: bool) {
            for (limit, primitive) in [(p, true), (v, false)] {
                let x = self.pick(false);
                let place = at.unwrap_or(tid);
                let (on, end) = (self.s.m.new_block(), self.s.m.new_block());
                if free {
                    self.s.m.terminate(self.cur, Term::Br(on));
                } else {
                    let inside = self.s.m.cmp(self.cur, pred::IULT, place, limit);
                    self.s.m.terminate(self.cur, Term::CondBr(inside, on, end));
                }
                if primitive {
                    emit(&mut self.s, on, place, x, v);
                } else {
                    vertex(&mut self.s, on, place, x);
                }
                self.s.m.terminate(on, Term::Br(end));
                self.cur = end;
            }
        }
    }

    /// The program of `seed`, of `threads` threads; `waves`, one with first-lane reads; `drawn`,
    /// one a device may run: it writes nothing past its counts and leaves nothing below them
    /// unwritten (no thread returns before its first writes).
    fn random(seed: u64, threads: u32, drawn: bool, waves: bool) -> Shader {
        let mut s = mesh_of(threads);
        let (e, i32t) = (s.entry, s.t.i32);
        let tid = thread(&mut s);
        let z = s.m.i32(0);
        let group = s.op(e, "groupId.i32", Attr::ReadNone, i32t, 94, &[z]);
        let _ = s.root_srv_handle(SLOT_SHIFTS);
        let mut g = Gen {
            s,
            seed: seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1,
            cur: e,
            shared: vec![group],
            any: vec![group, tid],
            depth: 0,
            returns: false,
            waves,
        };
        g.block(true);
        if g.roll(3) == 0 {
            // (a thread's own branch before the counts)
            g.region(false);
        }
        let b = g.cur;
        let (x, y, most) = (g.pick(true), g.pick(true), g.s.m.i32(threads));
        let mut counts = [x, y];
        for c in &mut counts {
            let mask = g.s.m.i32(255);
            let low = g.s.m.bin(b, Bin::And, *c, mask);
            let fits = g.s.m.cmp(b, pred::IULT, low, most);
            *c = g.s.m.select(b, fits, low, most);
        }
        let [v, p] = counts;
        // (no primitive without a vertex)
        let none = g.s.m.cmp(b, pred::EQ, v, z);
        let p = g.s.m.select(b, none, z, p);
        set_counts(&mut g.s, b, v, p);
        let free = g.roll(4) == 0 && !drawn;
        let at = (g.roll(4) == 0).then(|| {
            let last = g.s.m.i32(threads - 1);
            g.s.m.bin(b, Bin::Sub, last, tid)
        });
        let first = g.roll(3) == 0;
        if first {
            // (every primitive written first, as the lowering culls them)
            g.writes(tid, v, p, at, free);
        }
        g.returns = first || !drawn;
        for _ in 0..1 + g.roll(3) {
            g.block(false);
            if g.roll(3) == 0 {
                g.region(false);
            }
        }
        g.writes(tid, v, p, at, free);
        let end = g.cur;
        g.s.m.terminate(end, Term::Ret);
        g.s
    }

    #[test]
    fn folded_random_programs_draw_what_they_drew() {
        let mut why: BTreeMap<Why, usize> = BTreeMap::new();
        let mut folded = 0;
        for seed in 1..=1500u64 {
            let threads = [64, 96, 128][seed as usize % 3];
            let whole = random(seed, threads, false, true);
            whole.m.well_formed().unwrap_or_else(|e| panic!("seed {seed}: {e}"));
            let mut s = random(seed, threads, false, true);
            if let Err(e) = on_host(true, true, || s.fold_mesh_threads(FOLD | DEAD | LOADS)) {
                *why.entry(e).or_default() += 1;
                assert_eq!(s.threads, Some([threads, 1, 1]));
                continue;
            }
            folded += 1;
            s.m.well_formed().unwrap_or_else(|e| panic!("seed {seed}, folded: {e}"));
            for group in [0, 1, 5, 31, 77, 130] {
                let drawn = run(&whole.m, threads as usize, group);
                assert!(drawn.is_some() && run(&s.m, 32, group) == drawn, "seed {seed}, group {group}");
            }
            if seed % 10 == 0 {
                // (a program whose counts are known to be none writes no position: refused as it was)
                let of = |fold| refusal(on_host(fold, true, || random(seed, threads, false, true).finish()));
                assert!(of(true).is_none_or(|e| of(false) == Some(e)), "seed {seed}: {:?}", of(true));
            }
        }
        eprintln!("{folded} folded; kept: {why:?}");
        assert!(folded > 1000, "{folded} folded; kept: {why:?}");
    }

    /// The mesh programs' containers in `bytes`, a run's list of the shaders it made, once each.
    fn mesh_containers(bytes: &[u8]) -> Vec<&[u8]> {
        let mut containers = Vec::new();
        let mut at = 8;
        while let Some(len) = bytes.get(at..at + 4) {
            let len = u32::from_le_bytes(len.try_into().unwrap()) as usize;
            let Some(c) = bytes.get(at + 4..at + 4 + len) else { break };
            at += 4 + len;
            let mesh = crate::dxbc::Container::parse(c)
                .ok()
                .and_then(|c| crate::native_programs(c.part(crate::dxbc::FourCC::DXIL)?.data).ok())
                .is_some_and(|p| p.iter().any(|p| p.stage == crate::native::HwStage::Ms));
            if mesh {
                containers.push(c);
            }
        }
        containers.sort_unstable();
        containers.dedup();
        containers
    }

    /// The host the title's programs are translated for in these tests: NVIDIA's, on Windows.
    fn title_host() -> Vec<u8> {
        crate::emit::set_host_max_wave(32);
        crate::emit::set_host_nvidia(true);
        crate::emit::set_host_nvidia_windows(true);
        std::fs::read(std::env::var("LARP_TEST_SHADERS").expect("LARP_TEST_SHADERS")).expect("read")
    }

    /// The title's own mesh programs: how many fold, what keeps the others as they are, and each
    /// folded one validated and run against its program as it was by the interpreter.
    #[test]
    #[ignore = "LARP_TEST_SHADERS: a copy of a run's created-shaders.bin"]
    fn the_title_mesh_programs_draw_what_they_drew() {
        use crate::emit::{shader::MESH_FOLD, translate};
        let bytes = title_host();
        let containers = mesh_containers(&bytes);
        #[derive(Default)]
        struct Tally {
            compared: Compared,
            why: BTreeMap<String, usize>,
            wrong: Vec<String>,
            /// Folded programs the validator refuses for what it says of them as they were.
            refused: usize,
            bytes: [usize; 2],
        }
        let next = std::sync::atomic::AtomicUsize::new(0);
        let total = std::sync::Mutex::new(Tally::default());
        std::thread::scope(|scope| {
            for _ in 0..6 {
                scope.spawn(|| {
                    let mut v = validator::Validator::load(validator::Validator::default_path().as_deref()).expect("dxil.dll");
                    let mut t = Tally::default();
                    COMPARED.set(Some(Compared::default()));
                    while let Some(c) = containers.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
                        let hash = blake3::hash(c).to_hex()[..16].to_owned();
                        MESH_FOLD.set(None);
                        TEST_MESH_FOLD.set(Some(true));
                        let shader = translate(c);
                        let why = match (&shader, MESH_FOLD.get()) {
                            (Err(e), _) => format!("not translated: {e}"),
                            (_, Some(Ok(()))) => "folded".to_owned(),
                            (_, Some(Err(e))) => e.to_owned(),
                            (_, None) => "not finished".to_owned(),
                        };
                        *t.why.entry(why.clone()).or_default() += 1;
                        let Ok(mut shader) = shader else { continue };
                        if why != "folded" {
                            continue;
                        }
                        TEST_MESH_FOLD.set(Some(false));
                        let mut whole = translate(c).expect("translated as it was");
                        t.bytes[0] += whole.dxil.len();
                        t.bytes[1] += shader.dxil.len();
                        if let Err(e) = v.validate(&mut shader.dxil) {
                            let e = e.to_string();
                            if v.validate(&mut whole.dxil).err().map(|e| e.to_string()).as_ref() == Some(&e) {
                                t.refused += 1;
                            } else {
                                t.wrong.push(format!("{hash}: {e}"));
                            }
                        }
                    }
                    t.compared = COMPARED.take().unwrap();
                    let mut all = total.lock().unwrap();
                    t.why.into_iter().for_each(|(k, n)| *all.why.entry(k).or_default() += n);
                    all.wrong.extend(t.wrong);
                    all.refused += t.refused;
                    for k in 0..2 {
                        all.bytes[k] += t.bytes[k];
                    }
                    all.compared.alike += t.compared.alike;
                    all.compared.endless += t.compared.endless;
                    all.compared.other += t.compared.other;
                    all.compared.drew += t.compared.drew;
                    for k in 0..2 {
                        all.compared.first_lanes[k] += t.compared.first_lanes[k];
                    }
                });
            }
        });
        let all = total.into_inner().unwrap();
        println!("{} mesh programs; {:?}", containers.len(), all.compared);
        println!("DXIL bytes of the folded ones: {} -> {}", all.bytes[0], all.bytes[1]);
        println!("refused by the validator folded, with the same words as they were: {}", all.refused);
        for (why, n) in &all.why {
            println!("{n:6} {why}");
        }
        assert!(all.wrong.is_empty(), "{:#?}", all.wrong);
        assert_eq!(all.compared.other, 0);
        assert!(all.compared.alike > 0);
    }

    /// The random programs on the host GPU and on WARP, folded and as they were: the targets
    /// compared bit for bit.
    #[cfg(windows)]
    mod gpu {
        use windows::Win32::Graphics::Direct3D::{D3D_FEATURE_LEVEL_12_0, D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST};
        use windows::Win32::Graphics::Direct3D12::*;
        use windows::Win32::Graphics::Dxgi::Common::*;
        use windows::Win32::Graphics::Dxgi::*;
        use windows::core::Interface;

        use super::*;
        use crate::emit::buffer_tests::gpu::{ONE_AT_A_TIME, buffer, transition};
        use crate::emit::HostShader;
        use crate::emit::host::{Host, bare};
        use crate::native::HwStage;

        const SIDE: u32 = 256;
        const GROUPS: u32 = 40;

        /// The pixel program: the flat attribute, the primitive's, the smooth one's bits, and 1.
        fn pixel() -> HostShader {
            let mut s = Shader::new(true);
            let b = s.entry;
            s.inputs = vec![
                element("SV_Position", 0, 3, 9, 4, 0),
                element("TEXCOORD", 0, 0, 5, 1, 1),
                element("TEXCOORD", 1, 0, 9, 2, 2),
                element("PRIM", 0, 0, 5, 1, 3),
            ];
            s.inputs[0].usage = 0;
            s.outputs = vec![element("SV_Target", 0, 16, 5, 0, 0)];
            let (i32t, f32t, void) = (s.t.i32, s.t.f32, s.t.void);
            let (z, c, none) = (s.m.i32(0), s.m.i8(0), s.m.undef(i32t));
            let read = |s: &mut Shader, id: u32, smooth: bool| {
                let id = s.m.i32(id);
                let args = [id, z, c, none];
                if smooth {
                    let f = s.op(b, "loadInput.f32", Attr::ReadNone, f32t, 4, &args);
                    s.m.cast(b, Cast::Bitcast, f, i32t)
                } else {
                    s.op(b, "loadInput.i32", Attr::ReadNone, i32t, 4, &args)
                }
            };
            let values = [read(&mut s, 1, false), read(&mut s, 3, false), read(&mut s, 2, true), s.m.i32(1)];
            for (col, v) in values.into_iter().enumerate() {
                let col = s.m.i8(col as u8);
                s.op(b, "storeOutput.i32", Attr::NoUnwind, void, 5, &[z, z, col, v]);
            }
            s.m.terminate(b, Term::Ret);
            bare(HwStage::Ps, s.finish(), Vec::new())
        }

        /// The target after `GROUPS` groups of each of `programs`, every one on a cleared target.
        fn draw(host: &Host, programs: &[HostShader], ps: &HostShader) -> Result<Vec<Vec<u32>>, String> {
            let err = |e: windows::core::Error| e.message().to_string();
            let device = &host.device;
            // SAFETY: D3D12 calls on live objects with valid descriptions; the lists' resources
            // outlive their execution (waited for below).
            unsafe {
                let queue: ID3D12CommandQueue = device
                    .CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC { Type: D3D12_COMMAND_LIST_TYPE_DIRECT, ..Default::default() })
                    .map_err(err)?;
                let alloc: ID3D12CommandAllocator = device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT).map_err(err)?;
                let list: ID3D12GraphicsCommandList =
                    device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &alloc, None).map_err(err)?;
                let list6: ID3D12GraphicsCommandList6 = list.cast().map_err(err)?;
                let fence: ID3D12Fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE).map_err(err)?;
                let bytes = u64::from(SIDE * SIDE * 16);
                let back = buffer(device, bytes, D3D12_HEAP_TYPE_READBACK, D3D12_RESOURCE_STATE_COPY_DEST);
                let rows = buffer(device, 1 << 17, D3D12_HEAP_TYPE_UPLOAD, D3D12_RESOURCE_STATE_GENERIC_READ);
                let mut p = std::ptr::null_mut();
                rows.Map(0, None, Some(&mut p)).map_err(err)?;
                let mut x = 0x1234_5678u32;
                for k in 0..1 << 15 {
                    x ^= x << 13;
                    x ^= x >> 17;
                    x ^= x << 5;
                    p.cast::<u32>().add(k).write(if x & 1 != 0 { x >> 24 } else { x });
                }
                rows.Unmap(0, None);
                let mut target: Option<ID3D12Resource> = None;
                device
                    .CreateCommittedResource(
                        &D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() },
                        D3D12_HEAP_FLAG_NONE,
                        &D3D12_RESOURCE_DESC {
                            Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
                            Width: SIDE.into(),
                            Height: SIDE,
                            DepthOrArraySize: 1,
                            MipLevels: 1,
                            Format: DXGI_FORMAT_R32G32B32A32_UINT,
                            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                            Flags: D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET,
                            ..Default::default()
                        },
                        D3D12_RESOURCE_STATE_COPY_SOURCE,
                        None,
                        &mut target,
                    )
                    .map_err(err)?;
                let target = target.ok_or("no target")?;
                let heap = |kind, flags| {
                    let desc = D3D12_DESCRIPTOR_HEAP_DESC { Type: kind, NumDescriptors: 1, Flags: flags, NodeMask: 0 };
                    device.CreateDescriptorHeap::<ID3D12DescriptorHeap>(&desc).map_err(err)
                };
                let seen = D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE;
                let views = heap(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV, seen)?;
                let samplers = heap(D3D12_DESCRIPTOR_HEAP_TYPE_SAMPLER, seen)?;
                let targets = heap(D3D12_DESCRIPTOR_HEAP_TYPE_RTV, D3D12_DESCRIPTOR_HEAP_FLAG_NONE)?;
                let rtv = targets.GetCPUDescriptorHandleForHeapStart();
                device.CreateRenderTargetView(&target, None, rtv);
                let mut out = Vec::new();
                for (n, ms) in programs.iter().enumerate() {
                    let (root, pso) = host.mesh_pipeline(ms, ps)?;
                    if n > 0 {
                        alloc.Reset().map_err(err)?;
                        list.Reset(&alloc, None).map_err(err)?;
                    }
                    list.SetDescriptorHeaps(&[Some(views.clone()), Some(samplers.clone())]);
                    list.SetGraphicsRootSignature(&root);
                    list.SetPipelineState(&pso);
                    list.ResourceBarrier(&[transition(&target, D3D12_RESOURCE_STATE_COPY_SOURCE, D3D12_RESOURCE_STATE_RENDER_TARGET)]);
                    list.ClearRenderTargetView(rtv, &[0.0; 4], None);
                    list.OMSetRenderTargets(1, Some(&rtv), false, None);
                    let side = SIDE as f32;
                    list.RSSetViewports(&[D3D12_VIEWPORT { TopLeftX: 0.0, TopLeftY: 0.0, Width: side, Height: side, MinDepth: 0.0, MaxDepth: 1.0 }]);
                    list.RSSetScissorRects(&[windows::Win32::Foundation::RECT { left: 0, top: 0, right: SIDE as i32, bottom: SIDE as i32 }]);
                    list.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
                    if !ms.root_srvs.is_empty() {
                        list.SetGraphicsRootShaderResourceView(2, rows.GetGPUVirtualAddress());
                    }
                    list6.DispatchMesh(GROUPS, 1, 1);
                    list.ResourceBarrier(&[transition(&target, D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATE_COPY_SOURCE)]);
                    let from = D3D12_TEXTURE_COPY_LOCATION {
                        pResource: std::mem::transmute_copy(&target),
                        Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                        Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: 0 },
                    };
                    let footprint = D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
                        Offset: 0,
                        Footprint: D3D12_SUBRESOURCE_FOOTPRINT {
                            Format: DXGI_FORMAT_R32G32B32A32_UINT,
                            Width: SIDE,
                            Height: SIDE,
                            Depth: 1,
                            RowPitch: SIDE * 16,
                        },
                    };
                    let to = D3D12_TEXTURE_COPY_LOCATION {
                        pResource: std::mem::transmute_copy(&back),
                        Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                        Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { PlacedFootprint: footprint },
                    };
                    list.CopyTextureRegion(&to, 0, 0, 0, &from, None);
                    list.Close().map_err(err)?;
                    queue.ExecuteCommandLists(&[Some(list.cast().map_err(err)?)]);
                    let done = n as u64 + 1;
                    queue.Signal(&fence, done).map_err(err)?;
                    let start = std::time::Instant::now();
                    while fence.GetCompletedValue() < done {
                        device.GetDeviceRemovedReason().map_err(|e| format!("device removed: {e}"))?;
                        if start.elapsed().as_secs() > 60 {
                            return Err("the draw did not complete".to_owned());
                        }
                        std::thread::yield_now();
                    }
                    device.GetDeviceRemovedReason().map_err(|e| format!("device removed: {e}"))?;
                    let mut p = std::ptr::null_mut();
                    back.Map(0, None, Some(&mut p)).map_err(err)?;
                    out.push(std::slice::from_raw_parts(p.cast::<u32>(), bytes as usize / 4).to_vec());
                    back.Unmap(0, None);
                }
                Ok(out)
            }
        }

        fn finished(s: Shader, fold: bool) -> (HostShader, bool) {
            let srvs: Vec<u8> = s.root_srvs.iter().map(|r| r.0).collect();
            let dxil = on_host(fold, true, || s.finish());
            let folded = crate::emit::shader::MESH_FOLD.take() == Some(Ok(()));
            (bare(HwStage::Ms, dxil, srvs), folded)
        }

        /// The host's driver takes the title's folded mesh programs: a pipeline of each of up to
        /// 200, with the pixel stage that reads nothing; and the time it took, folded and not.
        #[test]
        #[ignore = "LARP_TEST_SHADERS: a copy of a run's created-shaders.bin"]
        fn the_title_mesh_programs_make_pipelines() {
            use crate::emit::{host::stub_ps, shader::MESH_FOLD, translate};
            let bytes = title_host();
            let all = mesh_containers(&bytes);
            let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
            let (host, name) = mesh_device(false).expect("a device");
            let ps = stub_ps();
            let (mut made, mut spent, mut wrong) = (0, [0.0f64; 2], Vec::new());
            for c in all.iter().step_by(all.len().div_ceil(300).max(1)) {
                let of = |fold: bool| {
                    MESH_FOLD.set(None);
                    let shader = on_host(fold, true, || translate(c));
                    (shader, MESH_FOLD.get() == Some(Ok(())))
                };
                let ((Ok(fold), true), (Ok(whole), _)) = (of(true), of(false)) else { continue };
                if made == 200 {
                    break;
                }
                made += 1;
                for (k, ms) in [whole, fold].iter().enumerate() {
                    let start = std::time::Instant::now();
                    if let Err(e) = host.mesh_pipeline(ms, &ps) {
                        wrong.push(format!("{} {}: {e}", &blake3::hash(c).to_hex()[..16], ["whole", "folded"][k]));
                    }
                    spent[k] += start.elapsed().as_secs_f64();
                }
            }
            println!("{name}: {made} folded programs; pipelines in {:.1} s as they were, {:.1} s folded", spent[0], spent[1]);
            assert!(made > 0 && wrong.is_empty(), "{made} made; {wrong:#?}");
        }

        /// The first adapter with mesh shaders, the fastest first (a laptop's default adapter can
        /// be the processor's own, without them), or WARP; and its name.
        fn mesh_device(warp: bool) -> Result<(Host, String), String> {
            let err = |e: windows::core::Error| e.message().to_string();
            // SAFETY: plain D3D12 and DXGI calls with valid out pointers.
            unsafe {
                let factory: IDXGIFactory6 = CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0)).map_err(err)?;
                for n in 0.. {
                    let adapter: IDXGIAdapter1 = if warp && n == 0 {
                        factory.EnumWarpAdapter().map_err(err)?
                    } else if warp {
                        break;
                    } else {
                        match factory.EnumAdapterByGpuPreference(n, DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE) {
                            Ok(a) => a,
                            Err(_) => break,
                        }
                    };
                    let desc = adapter.GetDesc1().map_err(err)?;
                    if desc.Flags & 2 != 0 && !warp {
                        continue;
                    }
                    let mut device: Option<ID3D12Device> = None;
                    if D3D12CreateDevice(&adapter, D3D_FEATURE_LEVEL_12_0, &mut device).is_err() {
                        continue;
                    }
                    let Some(device) = device else { continue };
                    let mut options = D3D12_FEATURE_DATA_D3D12_OPTIONS7::default();
                    let size = size_of_val(&options) as u32;
                    let asked = device.CheckFeatureSupport(D3D12_FEATURE_D3D12_OPTIONS7, (&raw mut options).cast(), size);
                    if asked.is_ok() && options.MeshShaderTier.0 >= D3D12_MESH_SHADER_TIER_1.0 {
                        let name = String::from_utf16_lossy(&desc.Description);
                        return Ok((Host { device }, name.trim_end_matches('\0').to_owned()));
                    }
                }
            }
            Err("no adapter with mesh shaders".to_owned())
        }

        /// The first `programs` random programs on `host`, folded and as they were: the target
        /// is the same in every bit, and most of them draw. Where it is not, `judge` draws the
        /// program as it was: a driver may be wrong about that one (NVIDIA's 621.47 is about two
        /// of the 300, which write everything twice), and the folded one must then have the
        /// judge's places and flat values. (No judge where a program reads the first lane of a
        /// thread's own value: its waves are of other widths.)
        fn compare(host: &Host, name: &str, programs: u64, waves: bool, judge: Option<&Host>) {
            let ps = pixel();
            let (mut folded, mut drew, mut lanes) = (0, 0, [0; 2]);
            let (mut wrong, mut judged) = (Vec::new(), Vec::new());
            for seed in 1..=programs {
                let threads = [64, 96, 128][seed as usize % 3];
                let program = || random(seed, threads, true, waves);
                let ((whole, _), (fold, yes)) = (finished(program(), false), finished(program(), true));
                if !yes {
                    continue;
                }
                folded += 1;
                let m = program().m;
                for group in 0..4 {
                    // (what no thread writes is undefined: nothing to compare)
                    let d = run(&m, threads as usize, group).expect("an end");
                    assert_eq!(d.writes.len() as u64, 6 * d.vertices + 2 * d.primitives, "seed {seed}: unwritten");
                }
                // (the reads that are left once what nothing uses is gone)
                let mut left = program().m;
                left.optimise_cleanup(FOLD | DEAD | LOADS);
                let reads = first_lanes(&left);
                lanes.iter_mut().zip(reads).for_each(|(n, yes)| *n += usize::from(yes));
                let targets = draw(host, &[whole, fold], &ps).unwrap_or_else(|e| panic!("{name}, seed {seed}: {e}"));
                let differ = |a: &[u32], b: &[u32]| {
                    let flat = |p: &[u32]| [p[0], p[1], p[3]];
                    let pixels = a.chunks(4).zip(b.chunks(4));
                    pixels.fold((0, 0), |n, (p, q)| (n.0 + usize::from(p != q), n.1 + usize::from(flat(p) != flat(q))))
                };
                let covered = targets[0].chunks(4).filter(|p| p[3] != 0).count();
                drew += usize::from(covered > 0);
                let (pixels, _) = differ(&targets[0], &targets[1]);
                if pixels == 0 {
                    continue;
                }
                let truth = judge.filter(|_| !reads[0]).map(|j| draw(j, &[finished(program(), false).0], &ps).expect("a judge's target"));
                let sides = truth.map(|t| [&targets[0], &targets[1]].map(|target| differ(target, &t[0]).1));
                let line = format!(
                    "seed {seed}, {threads} threads: {pixels} of {covered} pixels differ; \
                     from the judge's, as it was and folded: {sides:?}"
                );
                match sides {
                    Some([whole, 0]) if whole > 0 => judged.push(line),
                    _ => wrong.push(line),
                }
            }
            eprintln!(
                "{name}: {folded} of {programs} programs folded, {drew} of them drew pixels, {} differ; \
                 {} read the first lane of a thread's own value, {} of them where not every thread does once\n\
                 drawn wrong as they were, right folded: {judged:#?}",
                wrong.len(),
                lanes[0],
                lanes[1]
            );
            assert!(wrong.is_empty(), "{name}:\n{}", wrong.join("\n"));
            assert!(drew > folded / 2, "{name}: {drew} of {folded} drew anything");
        }

        #[test]
        fn folded_random_programs_draw_what_they_drew_on_the_device() {
            let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
            match mesh_device(false) {
                Ok((host, name)) => {
                    let warp = mesh_device(true).ok();
                    for waves in [false, true] {
                        compare(&host, &name, 300, waves, warp.as_ref().map(|w| &w.0));
                    }
                }
                Err(e) => eprintln!("not run: {e}"),
            }
        }

        /// (No first-lane reads: WARP's waves are not of 32 lanes.)
        #[test]
        fn folded_random_programs_draw_what_they_drew_on_warp() {
            let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
            match mesh_device(true) {
                Ok((host, name)) => compare(&host, &name, 40, false, None),
                Err(e) => eprintln!("not run: {e}"),
            }
        }
    }
}
