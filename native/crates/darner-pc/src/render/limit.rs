//! How much of the card's memory the game may take, and what goes beside it when that is not enough (`docs/PC_RENDER.md`, "A limit for the card's
//! memory").
//!
//! Windows says what it gives us of the card. The player may want the game to stay under less ([`set_most`]). And with [`set_beside`] the textures of the
//! files go into ordinary memory where the card would come nearer than a tenth to that: the card reads them there over the bus, which is slow, but
//! what it draws into and its structures for rays keep their places. (Without it Windows chooses what goes, and brings it back late.)
//!
//! VisixNative: without being asked they go there too, but only where the game has more than Windows gives it, when something has to go in any case
//! ([`Beside::Over`]). On a card of 8 GB a player's session stood at 8,000 to 8,400 of 7,122 MiB for a quarter of an hour, at 8 to 11 frames a second.
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU8, AtomicU64, Ordering::Relaxed};

use windows::Win32::Graphics::Direct3D12::{D3D12_CPU_PAGE_PROPERTY_NOT_AVAILABLE, D3D12_HEAP_PROPERTIES, D3D12_HEAP_TYPE_CUSTOM, D3D12_MEMORY_POOL_L0};
use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};

/// Bytes the player lets the game have (0: what Windows gives).
static MOST: AtomicU64 = AtomicU64::new(0);
static BESIDE: AtomicU8 = AtomicU8::new(Beside::Over as u8);
/// So much stays free under the limit at the least.
const FREE: u64 = 512 << 20;
/// So much of the PC's memory, and of what Windows can promise of it, is left to others.
const OTHERS: u64 = 2 << 30;

/// When textures of the files go into ordinary memory.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
enum Beside {
    /// Never (`DARNER_RRB_OVER=0`, and the row is off).
    Never,
    /// When the game has more of the card than Windows gives it.
    Over,
    /// Before that: when it comes near ([`FREE`], or a tenth). The menu's row.
    Near,
}

impl Beside {
    fn now() -> Beside {
        match BESIDE.load(Relaxed) {
            0 => Beside::Never,
            1 => Beside::Over,
            _ => Beside::Near,
        }
    }
}

/// Whether what is too much for the card goes beside it though nobody asked for that.
fn over_by_itself() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("DARNER_RRB_OVER").map_or(true, |v| v.trim() != "0"))
}

/// The game is to stay under so many MiB of the card's memory; none: under what Windows gives it. Counts at once.
pub(crate) fn set_most(mib: Option<u64>) {
    let bytes = mib.unwrap_or(0) << 20;
    if MOST.swap(bytes, Relaxed) != bytes {
        tracing::info!("PC renderer: the card's memory: {}", mib.map_or("as much as Windows gives".into(), |mib| format!("{mib} MiB at the most")));
    }
}

/// Textures of the files go into ordinary memory when the card's comes near its limit. Counts at once.
pub(crate) fn set_beside(on: bool) {
    let when = if on { Beside::Near } else if over_by_itself() { Beside::Over } else { Beside::Never };
    if BESIDE.swap(when as u8, Relaxed) != when as u8 {
        let when = match when {
            Beside::Near => "when its memory comes near the limit",
            Beside::Over => "only when the game has more than Windows gives it",
            Beside::Never => "never",
        };
        tracing::info!("PC renderer: textures go beside the card: {when}");
    }
}

pub(crate) fn beside() -> bool {
    Beside::now() != Beside::Never
}

/// Of so many bytes that there are, those the game may have.
pub(crate) fn of(bytes: u64) -> u64 {
    match MOST.load(Relaxed) {
        0 => bytes,
        most => bytes.min(most),
    }
}

/// What is left until textures go beside the card (below nought: what is over), with `used` bytes of a limit of `room`.
pub(super) fn left(of: [u64; 2]) -> i64 {
    left_when(Beside::now(), of)
}

fn left_when(when: Beside, [used, room]: [u64; 2]) -> i64 {
    let line = if when == Beside::Over { room } else { room.saturating_sub((room / 10).max(FREE)) };
    line as i64 - used as i64
}

/// Memory of the PC's own that only the card uses.
pub(super) fn ordinary() -> D3D12_HEAP_PROPERTIES {
    D3D12_HEAP_PROPERTIES {
        Type: D3D12_HEAP_TYPE_CUSTOM,
        CPUPageProperty: D3D12_CPU_PAGE_PROPERTY_NOT_AVAILABLE,
        MemoryPoolPreference: D3D12_MEMORY_POOL_L0,
        ..Default::default()
    }
}

/// Whether the PC has so many bytes of its memory for the card, with enough left for everybody else.
pub(super) fn ordinary_has(bytes: u64) -> bool {
    // SAFETY: a plain question with a structure that says how large it is.
    let said = unsafe {
        let mut all: MEMORYSTATUSEX = std::mem::zeroed();
        all.dwLength = size_of::<MEMORYSTATUSEX>() as u32;
        (GlobalMemoryStatusEx(&mut all) != 0).then_some(all)
    };
    said.is_some_and(|all| all.ullAvailPhys.min(all.ullAvailPageFile) >= bytes + OTHERS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tenth_stays_free_and_half_a_gigabyte_at_the_least() {
        const GIB: u64 = 1 << 30;
        let left = |of| left_when(Beside::Near, of);
        assert_eq!(left([4 * GIB, 10 * GIB]), 5 * GIB as i64);
        assert_eq!(left([4 * GIB, 4 * GIB]), -(FREE as i64));
        assert_eq!(left([GIB, 0]), -(GIB as i64));
    }

    /// (The numbers of an 8 GB card at play: 6,600 of 7,122 MiB are no reason to move anything, 8,200 are.)
    #[test]
    fn unasked_only_what_windows_does_not_give_goes_beside() {
        const MIB: u64 = 1 << 20;
        assert_eq!(left_when(Beside::Over, [6600 * MIB, 7122 * MIB]), 522 * MIB as i64);
        assert_eq!(left_when(Beside::Over, [8200 * MIB, 7122 * MIB]), -(1078 * MIB as i64));
        assert!(left_when(Beside::Near, [6600 * MIB, 7122 * MIB]) < 0);
    }
}
