//! Hair in the sun's own hair shadows at the title's low local shadow quality
//! (`hair_tile_shadows`, `LARP_HAIR_TILE_SHADOWS`; LARPing Man Bad 0.8.1, `hair.rs`).
//!
//! The sun's tiled shadows send a tile to the hair programs only inside a box the strand-hair
//! submit adds around a character's hair, and it adds one only when bit 28 of the hair's draw
//! flags is set. That bit is composed at +0x3b10a5 from three bytes the title sets once, at boot,
//! when `rt_local_shadows` is above Low. At Low hair lit from behind or beside glows through. The
//! patch sets bit 28 whatever those bytes say; the bytes stay, so the local lights' shadows are
//! not touched. The list of boxes is bounded, so more of them cannot overrun it.

const BUILD: &str = "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93";
const AT: usize = 0x3b_10a5;
/// `cmp byte [..],0 ; je ; mov cl,[..] ; or cl,[..] ; mov eax,[rbp-10h] ; movzx ecx,cl ;
/// and ecx,1 ; shl ecx,1Ch ; jmp +5`.
const SHIPPED: [u8; 35] = [
    0x80, 0x3d, 0x34, 0x9a, 0x9c, 0x08, 0x00, 0x74, 0x1a, 0x8a, 0x0d, 0x75, 0x8b, 0x9a, 0x08, 0x0a, 0x0d, 0x6e, 0x8b, 0x9a, 0x08,
    0x8b, 0x45, 0xf0, 0x0f, 0xb6, 0xc9, 0x83, 0xe1, 0x01, 0xc1, 0xe1, 0x1c, 0xeb, 0x05,
];
/// `mov eax,[rbp-10h] ; mov ecx,10000000h ; jmp +3b10cd ; nop`: over the first three
/// instructions; the rest of the block is never reached.
const SET: [u8; 15] = [0x8b, 0x45, 0xf0, 0xb9, 0x00, 0x00, 0x00, 0x10, 0xeb, 0x1e, 0x0f, 0x1f, 0x44, 0x00, 0x00];

/// Applies the patch if the option asks and the title is the one we know.
///
/// # Safety
/// `base` is the title's mapped image with the hash `hash`; none of its threads runs yet.
pub(crate) unsafe fn install(hash: &str, base: usize) {
    if !larp_hle::settings::hair_tile_shadows() {
        return;
    }
    if hash != BUILD {
        tracing::warn!("hair sun shadows: not known for this game version");
        return;
    }
    // SAFETY: in the image, by contract.
    if unsafe { std::slice::from_raw_parts((base + AT) as *const u8, SHIPPED.len()) } != SHIPPED {
        tracing::warn!("hair sun shadows: unrecognized code, left as it is");
        return;
    }
    // SAFETY: whole instructions replaced by whole instructions, in a block the title enters only
    // at its first byte; no title code runs yet.
    match unsafe { larp_loader::patch(base + AT, &SHIPPED[..SET.len()], &SET) } {
        Ok(()) => tracing::info!("hair sun shadows: on whatever the local shadows are"),
        Err(e) => tracing::warn!("hair sun shadows: not set: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_jump_lands_where_the_block_ends() {
        let end = AT + SHIPPED.len() + SHIPPED[34] as usize;
        assert_eq!(SET[8], 0xeb);
        assert_eq!(AT + 10 + SET[9] as usize, end);
        assert_eq!(u32::from_le_bytes(SET[4..8].try_into().unwrap()), 1 << 28);
        assert_eq!(SET.len(), 7 + 2 + 6, "cmp, je, mov");
    }
}
