//! The title's masks for its upscaler (from Vilocity 1d92b50c, GPL-3.0-or-later).
//!
//! The title can draw where glass, rain, lights and particles are and hand it to
//! the upscaler, which then keeps less of the old picture there. One byte of its
//! upscaler object (+0x98) asks for that, and nothing sets it, so DLSS, FSR and
//! XeSS never got the masks. The three tests of the byte, where the masks are
//! made, filled and handed over, now hold for the byte as it is; all three or
//! none. `LARP_UPSCALER_MASKS=0` leaves them out.

use anyhow::Result;

const BUILD: &str = "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93";

struct Patch {
    rva: usize,
    old: &'static [u8],
    new: &'static [u8],
}

/// `cmp byte ptr [rsi+0x98], 1`, then the same of `rdi` twice: the byte is always 0.
const MASKS: [Patch; 3] = [
    // Made.
    Patch { rva: 0x028F_094E, old: &[0x80, 0xBE, 0x98, 0, 0, 0, 1], new: &[0x80, 0xBE, 0x98, 0, 0, 0, 0] },
    // Filled.
    Patch { rva: 0x028E_F77F, old: &[0x80, 0xBF, 0x98, 0, 0, 0, 1], new: &[0x80, 0xBF, 0x98, 0, 0, 0, 0] },
    // Handed over.
    Patch { rva: 0x028F_003C, old: &[0x80, 0xBF, 0x98, 0, 0, 0, 1], new: &[0x80, 0xBF, 0x98, 0, 0, 0, 0] },
];

/// Writes all of `patches` at `base`, or none: masks handed over but never made
/// would be a wild pointer.
///
/// # Safety
/// As [`larp_loader::callhook::patch_bytes`], for each of them.
unsafe fn all_or_none(base: usize, patches: &[Patch]) -> Result<()> {
    for (i, p) in patches.iter().enumerate() {
        // SAFETY: the caller's word.
        if let Err(e) = unsafe { larp_loader::callhook::patch_bytes(base + p.rva, p.old, p.new) } {
            for done in &patches[..i] {
                // SAFETY: as above: the bytes just written, put back.
                let _ = unsafe { larp_loader::callhook::patch_bytes(base + done.rva, done.new, done.old) };
            }
            return Err(e);
        }
    }
    Ok(())
}

pub fn install(blake3_hex: &str, base: usize) {
    if !blake3_hex.eq_ignore_ascii_case(BUILD) {
        return;
    }
    if std::env::var("LARP_UPSCALER_MASKS").is_ok_and(|v| v.trim() == "0") {
        tracing::info!("upscaler masks: left out (LARP_UPSCALER_MASKS=0)");
        return;
    }
    // SAFETY: the known build's mapped image; no title code runs yet. Each patch
    // changes the number a comparison is made with, not its length.
    match unsafe { all_or_none(base, &MASKS) } {
        Ok(()) => tracing::info!("upscaler masks: the title draws its masks for the upscaler (title+{:#x})", MASKS[0].rva),
        Err(e) => tracing::warn!("upscaler masks: left out: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_patches_change_one_byte_each_and_keep_the_length() {
        for p in &MASKS {
            assert_eq!(p.old.len(), p.new.len());
            assert_eq!(p.old.iter().zip(p.new).filter(|(a, b)| a != b).count(), 1);
        }
    }

    #[test]
    fn patches_that_belong_together_are_placed_together_or_not_at_all() {
        let of = |rva, old: &'static [u8]| Patch { rva, old, new: &[9, 9] };
        let page = Box::leak(vec![0u8; 0x3000].into_boxed_slice());
        let at = (page.as_ptr() as usize).next_multiple_of(0x1000);
        // SAFETY: within the leaked pages above, which nothing runs.
        unsafe { std::ptr::copy_nonoverlapping([1u8, 2, 3, 4, 5, 6].as_ptr(), at as *mut u8, 6) };
        // SAFETY: as above.
        let now = || unsafe { std::slice::from_raw_parts(at as *const u8, 6) }.to_vec();
        // SAFETY: as above.
        assert!(unsafe { all_or_none(at, &[of(0, &[1, 2]), of(2, &[3, 4]), of(4, &[5, 7])]) }.is_err());
        assert_eq!(now(), [1, 2, 3, 4, 5, 6]);
        // SAFETY: as above.
        assert!(unsafe { all_or_none(at, &[of(0, &[1, 2]), of(4, &[5, 6])]) }.is_ok());
        assert_eq!(now(), [9, 9, 3, 4, 9, 9]);
    }
}
