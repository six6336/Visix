//! Windows, windshields and other glass seen with the camera under water, build 1.0.2.1 only.
//!
//! The title draws glass over a copy of the scene behind it. The function that sets a glass pass
//! up (`0x204CB0`) gives the plain glass pass (`0x0B`) and the mirrored one (`0x2B`) black in
//! place of that copy. With the camera under water the glass is drawn once more after the water,
//! by the caller that passes 1 as the fourth argument (`0x1F8D6B0`), and by then the scene is
//! there to be seen: black behind it is what makes the glass black. The test at `0x205046` asks
//! only which pass it is:
//!
//! ```text
//! 89 F0        mov  eax, esi      ; the pass
//! 83 C8 20     or   eax, 0x20
//! 83 F8 2B     cmp  eax, 0x2B     ; 0x0B or 0x2B
//! 0F 84 ..     je   <black>
//! ```
//!
//! In its place, in the same eight bytes, one that also asks for the fourth argument to be 0:
//!
//! ```text
//! 8D 46 F5     lea  eax, [rsi - 0x0B]
//! 24 DF        and  al, 0xDF      ; 0 for 0x0B and 0x2B
//! 40 08 F8     or   al, dil       ; the fourth argument
//! ```
//!
//! `LARP_WATER_GLASS=0` leaves the title's test.
//!
//! From Coroq (`hooks/water_glass.rs`) by way of Victory Fidelity (b3f64ff), GPL-3.0-or-later. Nothing is written unless the title is that build and the
//! code around the test is as expected.

/// BLAKE3 of build 1.0.2.1's image, the only build the offsets below describe.
const RETAIL_BUILD: &str = "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93";

/// The test, and what it is replaced with.
const TEST: usize = 0x20_5046;
const BLACK_BEHIND: [u8; 8] = [0x89, 0xF0, 0x83, 0xC8, 0x20, 0x83, 0xF8, 0x2B];
const SCENE_BEHIND: [u8; 8] = [0x8D, 0x46, 0xF5, 0x24, 0xDF, 0x40, 0x08, 0xF8];
/// The code the new test relies on: the pass kept in `esi`, the fourth argument in `edi`, and the
/// branch behind the test with the instructions after it, which do not read `eax`.
const AROUND: [(usize, &[u8]); 3] = [
    (0x20_4CC0, &[0x89, 0xD6]),
    (0x20_4CD8, &[0x44, 0x89, 0xCF, 0x44, 0x89, 0xC5]),
    (0x20_504E, &[0x0F, 0x84, 0xEA, 0x02, 0x00, 0x00, 0x89, 0xE9, 0x89, 0xFA, 0x41, 0x89, 0xD8]),
];

/// Writes the new test if the code around the old one is as expected; else the code is as it was.
///
/// # Safety
/// The title's image, or what stands in for it from [`AROUND`]'s first byte to its last, is
/// mapped at `base`; no thread is executing it.
unsafe fn keep_the_scene(base: usize) -> Result<(), String> {
    for (rva, bytes) in AROUND {
        // SAFETY: inside the caller's image.
        if unsafe { std::slice::from_raw_parts((base + rva) as *const u8, bytes.len()) } != bytes {
            return Err(format!("title+{rva:#x} is not the code expected"));
        }
    }
    // SAFETY: whole instructions for whole instructions (compared by `patch`), entered only at
    // the first; the caller's promise for the rest.
    unsafe { larp_loader::patch(base + TEST, &BLACK_BEHIND, &SCENE_BEHIND) }.map_err(|e| e.to_string())
}

/// Has the glass drawn again after the water show the scene behind it, in the image (BLAKE3
/// `blake3_hex`) mapped at `base`. One line in the log either way.
///
/// # Safety
/// `base` is the mapped title image; no title thread runs yet.
pub unsafe fn install(blake3_hex: &str, base: usize) {
    const WITHOUT: &str = "glass seen from under water stays black";
    if !larp_core::switch::on_by_default("LARP_WATER_GLASS") {
        tracing::info!("water glass: off (LARP_WATER_GLASS=0): {WITHOUT}");
        return;
    }
    if !blake3_hex.eq_ignore_ascii_case(RETAIL_BUILD) {
        tracing::info!("water glass: not for this game build (1.0.2.1 only): {WITHOUT}");
        return;
    }
    // SAFETY: the caller's image, of the build the offsets describe.
    match unsafe { keep_the_scene(base) } {
        Ok(()) => tracing::info!("water glass: glass seen from under water shows what is behind it (title+{TEST:#x})"),
        Err(why) => tracing::warn!("water glass: {why}: {WITHOUT}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::System::Memory::{
        MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_EXECUTE_READWRITE, VirtualAlloc, VirtualFree,
    };

    /// Whether `test`, run on the processor, takes the branch to black for `pass`.
    fn black(test: &[u8; 8], pass: u32, after_the_water: bool) -> bool {
        // push rsi; push rdi; mov esi, ecx; mov edi, edx; <test>; sete al; movzx eax, al; pop rdi; pop rsi; ret
        let mut code = vec![0x56, 0x57, 0x89, 0xCE, 0x89, 0xD7];
        code.extend(test);
        code.extend([0x0F, 0x94, 0xC0, 0x0F, 0xB6, 0xC0, 0x5F, 0x5E, 0xC3]);
        // SAFETY: a page of our own holding whole instructions, run, then freed.
        unsafe {
            let page = VirtualAlloc(std::ptr::null(), 4096, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE);
            assert!(!page.is_null());
            std::ptr::copy_nonoverlapping(code.as_ptr(), page.cast::<u8>(), code.len());
            let run: extern "system" fn(u32, u32) -> u32 = std::mem::transmute(page);
            // The title's callers set one byte of the argument.
            let taken = run(pass, 0xA5A5_A500 | u32::from(after_the_water));
            VirtualFree(page, 0, MEM_RELEASE);
            taken != 0
        }
    }

    #[test]
    fn only_glass_drawn_again_after_the_water_keeps_the_scene() {
        for pass in 0..=0xFF {
            let glass = pass == 0x0B || pass == 0x2B;
            for after in [false, true] {
                assert_eq!(black(&BLACK_BEHIND, pass, after), glass, "the title's test, pass {pass:#x}");
                assert_eq!(black(&SCENE_BEHIND, pass, after), glass && !after, "ours, pass {pass:#x} after {after}");
            }
        }
    }

    /// The bytes [`AROUND`] and [`TEST`] name, at their distances, from the first of them on.
    fn window() -> Vec<u8> {
        let mut code = vec![0xCC; 0x400];
        for (rva, bytes) in AROUND.into_iter().chain([(TEST, &BLACK_BEHIND[..])]) {
            code[rva - AROUND[0].0..][..bytes.len()].copy_from_slice(bytes);
        }
        code
    }

    #[test]
    fn nothing_but_the_test_is_written_and_only_in_the_code_expected() {
        let first = AROUND[0].0;
        let mut code = window();
        // SAFETY: a buffer of ours with every byte looked at.
        unsafe { keep_the_scene(code.as_mut_ptr() as usize - first) }.unwrap();
        let mut expected = window();
        expected[TEST - first..][..8].copy_from_slice(&SCENE_BEHIND);
        assert_eq!(code, expected);
        for rva in [first, AROUND[1].0 + 2, TEST + 7, AROUND[2].0 + 5] {
            let mut other = window();
            other[rva - first] ^= 1;
            let before = other.clone();
            // SAFETY: as above.
            assert!(unsafe { keep_the_scene(other.as_mut_ptr() as usize - first) }.is_err(), "title+{rva:#x}");
            assert_eq!(other, before, "title+{rva:#x}");
        }
    }
}
