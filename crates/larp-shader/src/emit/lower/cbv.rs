//! The words of descriptor tables and the title's constants read from root constant buffers
//! ([`super::super::shader::FLAT_TABLE_SPACE`], [`super::super::shader::PROMO_CBV_SPACE`]).
//!
//! Only reads at a place fixed in the code: a table entry the program loads by its own offset,
//! constants at an offset of the instruction. Everything else keeps the raw reads. The answers
//! are the same: the host shows the same words and the same bytes through both, with zeros
//! where a constant view ends before what the program reads.
//!
//! After larp-more-better 0.8.1 (GPL-3.0-or-later): its `W11-FLAT-TABLE-ULDC` and
//! `W11-PROMO-CBV-ULDC`, with its budgets.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use super::{Attr, Bin, Lower, Why, host_nvidia};
use crate::gfx10::{Fields, NULL, Operand};
use crate::ir::{Inst, Reg};
use crate::native::{HwStage, ResourceType, RootType};
use crate::resource::{Site, Source};

use super::super::PromoCbv;
use super::super::bitcode::V;
use super::super::shader::{
    FLAT_TABLE_MAX_ENTRIES, MAX_FLAT_TABLES_COMPUTE, MAX_FLAT_TABLES_GRAPHICS, PROMO_CBV_MAX_BYTES, USER_PROMO_DELTAS,
    stage_max_promo,
};

thread_local! {
    /// See [`with_plain`].
    static PLAIN: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Runs `f` with programs lowered without either kind of root constant buffer
/// ([`super::super::translate_plain`]).
pub(in super::super) fn with_plain<R>(f: impl FnOnce() -> R) -> R {
    let was = PLAIN.replace(true);
    let r = f();
    PLAIN.set(was);
    r
}

/// The promoted constant views of a program, by root parameter and table entry, and what was
/// made for each in the entry block: its handle and the rows its first byte lies in.
#[derive(Default)]
pub(super) struct Promoted {
    views: BTreeMap<(u8, u32), PromoCbv>,
    made: HashMap<u8, (V, V)>,
}

/// What a stage's root signature holds beside its promoted views, for [`promotions`].
#[derive(Debug, Clone, Copy)]
struct Room {
    stage: HwStage,
    /// User-data dwords, a whole number of rows.
    user_data: u32,
    root_views: u32,
    /// View tables whose lists may be constant buffers ([`flat_tables_most`]).
    flat: u32,
    nvidia: bool,
}

/// How many constant views a program may read as root constant buffers: the stage's own limit
/// (`cap`), what is left of the root signature's 64 dwords (two each), and on an NVIDIA card
/// what is left of its uniform registers, of which a wave has 63 and each buffer takes about
/// four: past that they spill into vector registers and the wave count drops.
fn promotions(room: Room, cap: usize) -> usize {
    let budget: u32 = match room.stage {
        HwStage::Cs => 60,
        HwStage::Ps => 36,
        _ => 0,
    };
    let taken = room.user_data + 4 + room.root_views * 2 + room.flat * 2;
    let left = budget.saturating_sub(taken) / 2;
    let cap = cap.min(left as usize);
    if room.stage == HwStage::Cs && !room.nvidia {
        return cap;
    }
    let uniform = room.flat * 2 + (room.user_data / 2).min(16);
    cap.min((44u32.saturating_sub(uniform) / 4) as usize)
}

const fn flat_tables_most(stage: HwStage) -> usize {
    match stage {
        HwStage::Cs => MAX_FLAT_TABLES_COMPUTE,
        HwStage::Ps | HwStage::Vs | HwStage::Ms => MAX_FLAT_TABLES_GRAPHICS,
        _ => 0,
    }
}

/// The dwords the scalar buffer load `inst` reads at an offset of its own alone: the first
/// byte and how many. None for a load at an offset the code computes.
fn fixed_load(inst: &Inst) -> Option<(u32, u32)> {
    let Fields::Smem {
        data: Some(Operand::Scalar { .. }),
        offset,
        soffset: Operand::Scalar { code: NULL, .. },
        ..
    } = &inst.fields
    else {
        return None;
    };
    let count = match inst.name().strip_prefix("s_buffer_load_dword")? {
        "" => 1,
        "x2" => 2,
        "x4" => 4,
        "x8" => 8,
        "x16" => 16,
        _ => return None,
    };
    let first = *offset as u32;
    let end = first.checked_add(4 * count)?;
    (first & 3 == 0 && end <= PROMO_CBV_MAX_BYTES).then_some((first, count))
}

impl Lower<'_> {
    fn table_cbv(&self) -> bool {
        super::super::table_cbv() && !PLAIN.get()
    }

    /// The table entry (root parameter, entry) of the view descriptor at dword `first` of what
    /// the load at `load` reads, where the code fixes it and it is a whole entry of a view
    /// table's list.
    fn fixed_entry(&self, load: Site, first: u8) -> Option<(u8, u32)> {
        if self.x.res.waterfall.loads.contains(&load) {
            return None;
        }
        let a = self.scalar.get(&load)?;
        let rp = self.x.native.layout.get(a.param)?;
        if rp.root != RootType::Table || a.dynamic.is_some() {
            return None;
        }
        let byte = a.offset.checked_add(4 * u32::from(first))?;
        (byte % 32 == 0 && byte / 32 < FLAT_TABLE_MAX_ENTRIES).then_some((rp.slot, byte / 32))
    }

    /// The user-data dwords of the layout the shader may read, a whole number of rows.
    fn user_rows(&self) -> u32 {
        let first = self.user_first();
        (self.x.native.layout.iter())
            .filter_map(|p| match p.root {
                RootType::Constants => Some(u32::from(p.user_data) + p.sgprs),
                RootType::Table => Some(u32::from(p.user_data) + 1),
                _ => None,
            })
            .map(|end| end.saturating_sub(first))
            .max()
            .unwrap_or(0)
            .next_multiple_of(4)
    }

    /// Whether the list of root parameter `slot`'s table has a root constant buffer, or there is
    /// room for one.
    fn flat_table_fits(&self, slot: u8) -> bool {
        if self.s.flat_tables.iter().any(|t| t.0 == slot) {
            return true;
        }
        let stage = self.x.native.stage;
        if self.s.flat_tables.len() >= flat_tables_most(stage) {
            return false;
        }
        let views = self.s.root_cbvs.len() + self.s.root_srvs.len() + self.s.flat_tables.len() + 1;
        let dwords = self.user_rows() + 4 + 2 * views as u32 + self.s.root_uavs.len() as u32;
        dwords <= if stage == HwStage::Cs { 60 } else { 32 }
    }

    /// The word of the view descriptor at dword `first` of what the load at `load` reads, from
    /// its table's list as a constant buffer, in the current block. None where it is read raw.
    pub(super) fn flat_table_word(&mut self, load: Site, first: u8) -> Option<V> {
        if !self.table_cbv() {
            return None;
        }
        let (slot, entry) = self.fixed_entry(load, first)?;
        if !self.flat_table_fits(slot) {
            return None;
        }
        let h = self.s.flat_table_handle(slot, entry);
        let row = self.s.m.i32(entry / 4);
        let row = self.row_past_user_zero(row);
        let r = self.cbuffer_row(h, row);
        Some(self.s.m.extract(self.cur, r, entry % 4))
    }

    fn cbuffer_row(&mut self, h: V, row: V) -> V {
        let ty = self.s.t.cbuf_ret;
        self.s.op(self.cur, "cbufferLoadLegacy.i32", Attr::ReadOnly, ty, 59, &[h, row])
    }

    /// The constant views read as root constant buffers: those the program reads at the most
    /// places at fixed offsets, as many as there is room for. Not one whose table entry some
    /// instruction takes for something else than a constant view.
    fn promoted_views(&self) -> BTreeMap<(u8, u32), PromoCbv> {
        let stage = self.x.native.stage;
        let cap = match stage {
            _ if PLAIN.get() || !super::super::promo_cbv() || super::super::by_hash::current_lowering().unpromoted => 0,
            HwStage::Ps => stage_max_promo(stage).min(super::super::promo_pixel_cap()),
            _ => stage_max_promo(stage),
        };
        if cap == 0 {
            return BTreeMap::new();
        }
        let mut other = BTreeSet::new();
        // by entry: loads, dwords, end of the bytes
        let mut read: BTreeMap<(u8, u32), (u32, u32, u32)> = BTreeMap::new();
        for (b, block) in self.x.p.blocks.iter().enumerate() {
            for (i, inst) in block.insts.iter().enumerate() {
                let Some(&src) = self.descriptors.get(&((b, i), false)) else {
                    continue;
                };
                let Source::Loaded { load, first } = src else {
                    continue;
                };
                let Some(entry) = self.fixed_entry(*load, *first) else {
                    continue;
                };
                let constants = self.used_kind(src).is_some_and(|u| u.kind == ResourceType::Cbv);
                let written = matches!(inst.fields, Fields::Buffer { .. })
                    && (inst.name().contains("store") || inst.name().contains("atomic"));
                if !constants || written || matches!(inst.fields, Fields::Image { .. }) {
                    other.insert(entry);
                } else if let Some((first, count)) = fixed_load(inst) {
                    let e = read.entry(entry).or_default();
                    *e = (e.0 + 1, e.1 + count, e.2.max(first + 4 * count));
                }
            }
        }
        let mut read: Vec<_> = read.into_iter().filter(|(entry, _)| !other.contains(entry)).collect();
        read.sort_by_key(|&(entry, (loads, dwords, _))| (std::cmp::Reverse((loads, dwords)), entry));
        let tables: BTreeSet<u8> =
            (self.x.native.layout.iter()).filter(|p| p.root == RootType::Table).map(|p| p.slot).collect();
        let room = Room {
            stage,
            user_data: self.user_rows(),
            root_views: self.x.native.layout.iter().filter(|p| p.root == RootType::Descriptor).count() as u32,
            flat: if self.table_cbv() { tables.len().min(flat_tables_most(stage)) as u32 } else { 0 },
            nvidia: host_nvidia(),
        };
        (read.into_iter().take(promotions(room, cap)).zip(0u8..))
            .map(|(((slot, entry), (_, _, bytes)), reg)| {
                ((slot, entry), PromoCbv { slot, entry: entry as u16, reg, bytes })
            })
            .collect()
    }

    /// Writes what the scalar buffer load `inst` of the constant view `src` reads, from the
    /// view's root constant buffer; false where the load is lowered raw.
    pub(super) fn promoted_load(&mut self, inst: &Inst, src: &Source, code: u8) -> Result<bool, Why> {
        let (Source::Loaded { load, first }, Some((byte, count))) = (src, fixed_load(inst)) else {
            return Ok(false);
        };
        let Some(entry) = self.fixed_entry(*load, *first) else {
            return Ok(false);
        };
        if self.promoted.is_none() {
            let views = self.promoted_views();
            self.promoted = Some(Promoted { views, made: HashMap::new() });
        }
        let Some(&cbv) = self.promoted.as_ref().and_then(|p| p.views.get(&entry)) else {
            return Ok(false);
        };
        debug_assert!(byte + 4 * count <= cbv.bytes);
        self.note_constants(src, Some(byte + 4 * count));
        let (h, delta) = self.promoted_handle(cbv);
        let mut rows: HashMap<u32, V> = HashMap::new();
        for k in 0..count {
            let at = byte / 4 + k;
            let row = match rows.get(&(at / 4)) {
                Some(&r) => r,
                None => {
                    let row = self.s.m.i32(at / 4);
                    let row = self.s.m.bin(self.cur, Bin::Add, delta, row);
                    let r = self.cbuffer_row(h, row);
                    rows.insert(at / 4, r);
                    r
                }
            };
            let x = self.s.m.extract(self.cur, row, at % 4);
            self.write(inst, Reg::S(code + k as u8), x, None);
        }
        Ok(true)
    }

    /// The handle of the promoted view `cbv` and the row of its root constant buffer the view
    /// begins at, made in the entry block.
    fn promoted_handle(&mut self, cbv: PromoCbv) -> (V, V) {
        if let Some(&made) = self.promoted.as_ref().and_then(|p| p.made.get(&cbv.reg)) {
            return made;
        }
        let deltas = self.host_word(RootType::Other(USER_PROMO_DELTAS), 0, 0);
        let h = self.s.promo_cbv_handle(cbv);
        let entry = self.s.entry;
        let shift = self.s.m.i32(4 * u32::from(cbv.reg));
        let delta = self.s.m.bin(entry, Bin::LShr, deltas, shift);
        let fifteen = self.s.m.i32(15);
        let delta = self.s.m.bin(entry, Bin::And, delta, fifteen);
        if let Some(p) = &mut self.promoted {
            p.made.insert(cbv.reg, (h, delta));
        }
        (h, delta)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn room(stage: HwStage, user_data: u32, root_views: u32, flat: u32, nvidia: bool) -> Room {
        Room { stage, user_data, root_views, flat, nvidia }
    }

    /// The root signature's dwords bound the views on every card, the uniform registers on
    /// NVIDIA cards and in pixel programs.
    #[test]
    fn promoted_views_fit_the_root_signature_and_the_uniform_registers() {
        let cs = |user_data, views, flat, nvidia| promotions(room(HwStage::Cs, user_data, views, flat, nvidia), 8);
        assert_eq!(cs(8, 1, 1, false), 8);
        assert_eq!(cs(8, 1, 1, true), 8);
        // (44 - 2 * 4 - 16) / 4
        assert_eq!(cs(32, 0, 4, true), 5);
        assert_eq!(cs(32, 0, 4, false), 8);
        // 60 - (40 + 4 + 2 * 3 + 2) = 8 dwords
        assert_eq!(cs(40, 3, 1, false), 4);
        assert_eq!(cs(60, 0, 1, false), 0);
        let ps = |user_data, views, flat, cap| promotions(room(HwStage::Ps, user_data, views, flat, true), cap);
        assert_eq!(ps(8, 0, 2, 4), 4);
        assert_eq!(ps(8, 0, 2, 0), 0);
        // 36 - (24 + 4 + 2) = 6 dwords
        assert_eq!(ps(24, 0, 1, 4), 3);
        for stage in [HwStage::Vs, HwStage::Ms] {
            assert_eq!(promotions(room(stage, 0, 0, 0, true), stage_max_promo(stage)), 0);
        }
    }
}
