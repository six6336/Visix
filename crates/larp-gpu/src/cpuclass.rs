//! Processor classes on hybrid CPUs (Intel P- and E-cores): background work
//! nobody waits for prefers the efficient class, so the performance cores
//! stay free for the title's frame-critical threads.
//!
//! The idea is bandaid's (`LARP_XLATE_PLACE=slow-first`, GPL-3.0-or-later),
//! written anew for this tree: only throughput threads whose results are not
//! waited on within a frame (pipeline blob writes, the decoded-texture store,
//! memory trims) call [`prefer_efficiency`]. It is a preference through CPU
//! sets (`SetThreadSelectedCpuSets`), not a hard affinity: Windows still runs
//! the thread elsewhere when the efficient cores are busy.
//!
//! On a host with one class (every AMD desktop part, older Intel) nothing
//! happens. `LARP_XLATE_PLACE=0` turns it off.

use std::sync::OnceLock;

use windows_sys::Win32::System::SystemInformation::GetSystemCpuSetInformation;
use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetCurrentThread, SetThreadSelectedCpuSets};

/// One CPU set record as `GetSystemCpuSetInformation` writes it (32 bytes):
/// size, type, id, group, logical index, core, last-level cache, NUMA node,
/// efficiency class, flags, scheduling class, allocation tag.
const RECORD_ID: usize = 8;
const RECORD_CLASS: usize = 18;

/// The CPU set ids of the efficient cores,
/// where the host has more than one class.
fn efficient_sets() -> &'static [u32] {
    static SETS: OnceLock<Vec<u32>> = OnceLock::new();
    SETS.get_or_init(|| {
        let off = std::env::var("LARP_XLATE_PLACE").is_ok_and(|v| matches!(v.trim(), "0" | "off"));
        if off {
            return Vec::new();
        }
        let records = read_records();
        let classes = records.iter().map(|&(_, c)| c);
        let (Some(low), Some(high)) = (classes.clone().min(), classes.max()) else {
            return Vec::new();
        };
        if low == high {
            return Vec::new();
        }
        let sets: Vec<u32> = records.iter().filter(|&&(_, c)| c == low).map(|&(id, _)| id).collect();
        tracing::info!(
            "cpu classes: {} of {} logical processors are the efficient class ({low}); background work prefers them (LARP_XLATE_PLACE=0 turns it off)",
            sets.len(),
            records.len()
        );
        sets
    })
}

/// (CPU set id, efficiency class) of every logical processor.
fn read_records() -> Vec<(u32, u8)> {
    let mut len = 0u32;
    // SAFETY: a size query with no buffer.
    unsafe { GetSystemCpuSetInformation(std::ptr::null_mut(), 0, &mut len, GetCurrentProcess(), 0) };
    if len == 0 {
        return Vec::new();
    }
    let mut buf = vec![0u8; len as usize];
    // SAFETY: `buf` holds `len` bytes, as asked.
    let ok = unsafe { GetSystemCpuSetInformation(buf.as_mut_ptr().cast(), len, &mut len, GetCurrentProcess(), 0) };
    if ok == 0 {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut at = 0usize;
    while at + 8 <= len as usize {
        let size = u32::from_le_bytes(buf[at..at + 4].try_into().unwrap()) as usize;
        let kind = u32::from_le_bytes(buf[at + 4..at + 8].try_into().unwrap());
        if size == 0 || at + size > len as usize {
            break;
        }
        // Type 0: CpuSetInformation.
        if kind == 0 && size > RECORD_CLASS {
            let id = u32::from_le_bytes(buf[at + RECORD_ID..at + RECORD_ID + 4].try_into().unwrap());
            out.push((id, buf[at + RECORD_CLASS]));
        }
        at += size;
    }
    out
}

/// The calling thread prefers the efficient cores (a hybrid host only).
pub fn prefer_efficiency() {
    let sets = efficient_sets();
    if sets.is_empty() {
        return;
    }
    // SAFETY: the current thread's pseudo handle and a list of valid ids.
    unsafe { SetThreadSelectedCpuSets(GetCurrentThread(), sets.as_ptr(), sets.len() as u32) };
}
