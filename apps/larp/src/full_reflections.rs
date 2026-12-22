//! Full-detail reflections (`full_reflections`, `LARP_FULL_REFLECTIONS`), from the Vodka source,
//! v0.9.0 (`gi_ultra`): the title's quality table says at which levels its ray-traced reflections
//! are traced on half the grid. This takes that one choice of Ultra's for the levels below it: no
//! other cost of Ultra's and no shader changed. The half-size upscaler has to be off with it, which
//! the title does at no level: `larp_hle::q3_guard` does, so without that guard nothing is changed. The switches were found by
//! Beer and came by way of larp-more-better and @freyandere (Vodka #5090).

const BUILD: &str = "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93";
/// Offset in the image of the table: a row of [`ROW`] bytes for each level, low to ultra.
const TABLE: usize = 0x06b4_d760;
const ROW: usize = 0x100;
const SIZE: usize = ROW * 4;

/// A level's three switches for the half grid, one for each kind of surface.
const HALF_GRID: usize = 0x20;
const HALF: [u8; 12] = [1, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0];
const FULL: [u8; 12] = [0; 12];

/// The places in `table` to write [`FULL`] over [`HALF`]: every level below Ultra. None if a
/// level is not as shipped.
fn half_grids(table: &[u8]) -> Option<[usize; 3]> {
    let at = |row: usize| row * ROW + HALF_GRID;
    let is = |row: usize, grid: [u8; 12]| table.get(at(row)..at(row) + grid.len()) == Some(&grid[..]);
    ((0..3).all(|row| is(row, HALF)) && is(3, FULL)).then_some([at(0), at(1), at(2)])
}

/// Has reflections traced on the full grid at every level, if the option asks
/// (`full_reflections`, `LARP_FULL_REFLECTIONS`) and the title is the one we know.
///
/// # Safety
/// `base` is the title's mapped image with the hash `hash`; none of its threads runs yet. After
/// `hooks::q3_guard`.
pub(crate) unsafe fn install(hash: &str, base: usize) {
    if !larp_hle::settings::full_reflections() {
        return;
    }
    if hash != BUILD {
        tracing::warn!("reflections: full detail is not known for this game version");
        return;
    }
    if !larp_hle::q3_guard::armed() {
        tracing::warn!("reflections: full detail needs the Q3 guard (LARP_RT_Q3_NAN_GUARD), which is off; left as they are");
        return;
    }
    let start = base + TABLE;
    // SAFETY: the table is in the image, by contract; nothing writes it.
    let places = half_grids(unsafe { std::slice::from_raw_parts(start as *const u8, SIZE) });
    let Some(places) = places else {
        tracing::warn!("reflections: unrecognized quality table, left as it is");
        return;
    };
    // One level alone may change: each is whole by itself.
    // SAFETY: as above.
    match places.iter().try_for_each(|at| unsafe { larp_loader::callhook::patch_bytes(start + at, &HALF, &FULL) }) {
        Ok(()) => {
            larp_hle::q3_guard::full_size_at_every_tier();
            tracing::info!("reflections: full detail at every quality level");
        }
        Err(e) => tracing::warn!("reflections: full detail not set at every level: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_detail_changes_only_the_half_grids_below_ultra() {
        let mut table = [0xa5; SIZE];
        assert_eq!(half_grids(&table), None, "not as shipped");
        for row in 0..4 {
            let at = row * ROW + HALF_GRID;
            table[at..at + 12].copy_from_slice(if row < 3 { &HALF } else { &FULL });
        }
        assert_eq!(half_grids(&table), Some([0x20, 0x120, 0x220]));
        assert_eq!(half_grids(&table[..SIZE - ROW]), None);
        for row in 0..4 {
            let mut other = table;
            other[row * ROW + HALF_GRID + 4] ^= 1;
            assert_eq!(half_grids(&other), None, "level {row}");
        }
    }
}
