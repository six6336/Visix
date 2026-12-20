// The entries of by_hash::SUN_TILE_PACK, for 2f03a2df10503cef.
// s20 holds the OR reduction read at 0xbe8. Keep its low nibble before the load at 0x1334
// replaces s20. Nothing else uses s9 before the pack. s8 comes from s21 & 15 or 2 via
// readfirstlane, so shifting and adding cannot carry between fields. Neither SCC result is read
// before the next shift at 0x1390. s46 feeds v23..v26 for image_store at 0x13e4.
&[
    Code {
        len: 7424,
        fnv: 0x7c6d_ae8c_1b0c_607b,
        from: 0x1330,
        to: 0x1334,
        words: &[0x8709_8F14], // s_and_b32 s9, s20, 15
        every_host: true,
    },
    Code {
        len: 7424,
        fnv: 0x7c6d_ae8c_1b0c_607b,
        from: 0x1354,
        to: 0x1358,
        words: &[0x98AE_0809], // s_lshl4_add_u32 s46, s9, s8
        every_host: true,
    },
]
