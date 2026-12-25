//! Three small mistakes of the engine's, put right where they are made: a crash, black glass under water, and hair the sun shines through.
//!
//! All came here from Visix, where players had them (GPL-3.0-or-later). Each compares the code it changes, and that around it which it relies on; one that
//! does not fit is left out with a line in the log, for the game runs without any of them.
//!
//! **A child that is gone** (`DARNER_CHILD_GUARD=0`: as the engine has it). An entity made of others passes its state on to each of them by a virtual call,
//! and asks each what it is later. Where one was given back meanwhile its first eight bytes are nought, which the console never shows, and both calls
//! read an address near nought. Such a child is passed over. (Visix, `crashguard.rs`.)
//!
//! **Glass under water** (`DARNER_WATER_GLASS=0`). Glass is drawn over a copy of what is behind it. Two of its passes get black in place of that copy. With the
//! camera under water glass is drawn once more behind the water, and by then the copy is there: the test asks for the pass only, and black it stays. Now
//! it asks which of the two times it is as well. (Coroq's `hooks/water_glass.rs`, by way of Victory Fidelity and Visix.)
//!
//! **Hair in the sun's shadows** (`DARNER_HAIR_SUN_SHADOWS=0`). The sun's shadows of hair are only worked out in boxes around it, and those are only made
//! while the shadows of other lights are above the lowest quality. At the lowest, hair with the sun behind it glows. Now they are always made; the shadows of
//! the other lights are as they were. (LARPing Man Bad 0.8.1, `hair.rs`, by way of Visix.)

/// `mov rax, [r15]`, `call [rax+0x28]`: state is passed on.
const PASS_ON: usize = 0xDA_B0EE;
const PASS_ON_OLD: [u8; 6] = [0x49, 0x8B, 0x07, 0xFF, 0x50, 0x28];
/// `mov rax, [r15]; test rax, rax; jz skip; jmp [rax+0x28]; skip: add qword [rsp], 0x2C; ret`: past the copy of the state into the child.
const PASS_ON_STUB: [u8; 17] = [0x49, 0x8B, 0x07, 0x48, 0x85, 0xC0, 0x74, 0x03, 0xFF, 0x60, 0x28, 0x48, 0x83, 0x04, 0x24, 0x2C, 0xC3];
/// `mov edx, 0x1D458290`: the first of three questions.
const ASK: usize = 0xDA_B157;
const ASK_OLD: [u8; 5] = [0xBA, 0x90, 0x82, 0x45, 0x1D];
/// `cmp qword [rdi], 0; je skip; mov edx, 0x1D458290; ret; skip: add qword [rsp], 0x3A; ret`: to the next child.
const ASK_STUB: [u8; 18] = [0x48, 0x83, 0x3F, 0x00, 0x74, 0x06, 0xBA, 0x90, 0x82, 0x45, 0x1D, 0xC3, 0x48, 0x83, 0x04, 0x24, 0x3A, 0xC3];

/// `mov eax, esi; or eax, 0x20; cmp eax, 0x2B`, with a `je` to black behind it: pass 0x0B or 0x2B.
const GLASS: usize = 0x20_5046;
const GLASS_OLD: [u8; 8] = [0x89, 0xF0, 0x83, 0xC8, 0x20, 0x83, 0xF8, 0x2B];
/// `lea eax, [rsi-0x0B]; and al, 0xDF; or al, dil`: nought for these two passes, unless it is the second time.
const GLASS_NEW: [u8; 8] = [0x8D, 0x46, 0xF5, 0x24, 0xDF, 0x40, 0x08, 0xF8];
/// What the new test relies on: the pass in `esi`, the function's fourth argument in `edi`, and that nothing behind the test reads `eax`.
const GLASS_AROUND: [(usize, &[u8]); 3] = [
    (0x20_4CC0, &[0x89, 0xD6]),
    (0x20_4CD8, &[0x44, 0x89, 0xCF, 0x44, 0x89, 0xC5]),
    (0x20_504E, &[0x0F, 0x84, 0xEA, 0x02, 0x00, 0x00, 0x89, 0xE9, 0x89, 0xFA, 0x41, 0x89, 0xD8]),
];

/// The block that makes bit 28 of a hair's flags out of three bytes set once, at the start.
const HAIR: usize = 0x3B_10A5;
const HAIR_OLD: [u8; 35] = [
    0x80, 0x3D, 0x34, 0x9A, 0x9C, 0x08, 0x00, 0x74, 0x1A, 0x8A, 0x0D, 0x75, 0x8B, 0x9A, 0x08, 0x0A, 0x0D, 0x6E, 0x8B, 0x9A, 0x08, 0x8B, 0x45, 0xF0, 0x0F, 0xB6,
    0xC9, 0x83, 0xE1, 0x01, 0xC1, 0xE1, 0x1C, 0xEB, 0x05,
];
/// `mov eax, [rbp-0x10]; mov ecx, 0x10000000; jmp <behind the block>; nop`, over its first three instructions: the rest is not reached any more.
const HAIR_NEW: [u8; 15] = [0x8B, 0x45, 0xF0, 0xB9, 0x00, 0x00, 0x00, 0x10, 0xEB, 0x1E, 0x0F, 0x1F, 0x44, 0x00, 0x00];

/// Whether these bytes are there.
///
/// # Safety
/// They are in the program mapped at `base`.
unsafe fn is_there(base: usize, rva: usize, bytes: &[u8]) -> Result<(), String> {
    // SAFETY: the caller's.
    if unsafe { std::slice::from_raw_parts((base + rva) as *const u8, bytes.len()) } == bytes { Ok(()) } else { Err(format!("other code at +{rva:#x}")) }
}

/// # Safety
/// The program is mapped at `base` and nothing of it runs.
unsafe fn children(base: usize) -> Result<(), String> {
    // SAFETY: the caller's; whole instructions, entered at the first only.
    unsafe {
        is_there(base, ASK, &ASK_OLD)?;
        darner_loader::call_stub(base + PASS_ON, &PASS_ON_OLD, &PASS_ON_STUB).map_err(|e| e.to_string())?;
        darner_loader::call_stub(base + ASK, &ASK_OLD, &ASK_STUB).map_err(|e| e.to_string())
    }
}

/// # Safety
/// See [`children`]; of the program only what is looked at has to be there.
unsafe fn glass(base: usize) -> Result<(), String> {
    // SAFETY: the caller's; whole instructions for whole instructions, entered at the first only.
    unsafe {
        GLASS_AROUND.iter().try_for_each(|(rva, bytes)| is_there(base, *rva, bytes))?;
        darner_loader::patch(base + GLASS, &GLASS_OLD, &GLASS_NEW).map_err(|e| e.to_string())
    }
}

/// # Safety
/// See [`children`].
unsafe fn hair(base: usize) -> Result<(), String> {
    // SAFETY: as in [`glass`].
    unsafe {
        is_there(base, HAIR, &HAIR_OLD)?;
        darner_loader::patch(base + HAIR, &HAIR_OLD[..HAIR_NEW.len()], &HAIR_NEW).map_err(|e| e.to_string())
    }
}

fn wanted(said: Option<&str>) -> bool {
    said.is_none_or(|v| v.trim() != "0")
}

/// # Safety
/// See [`super::install`].
pub(super) unsafe fn install(base: usize) {
    let all: [(&str, &str, unsafe fn(usize) -> Result<(), String>); 3] = [
        ("DARNER_CHILD_GUARD", "a child entity that is gone is passed over", children),
        ("DARNER_WATER_GLASS", "glass seen from under water shows what is behind it", glass),
        ("DARNER_HAIR_SUN_SHADOWS", "hair is in the sun's own shadows whatever the other lights' are", hair),
    ];
    for (name, what, fix) in all {
        if !wanted(std::env::var(name).ok().as_deref()) {
            tracing::info!("the engine: {name}=0: not that {what}");
            continue;
        }
        // SAFETY: the caller's.
        match unsafe { fix(base) } {
            Ok(()) => tracing::info!("the engine: {what}"),
            Err(why) => tracing::warn!("the engine: not that {what}: {why}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Memory::{MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_EXECUTE_READWRITE, VirtualAlloc, VirtualFree};

    #[test]
    fn they_are_on_unless_turned_off() {
        assert_eq!([None, Some(""), Some("1"), Some("0"), Some(" 0 ")].map(wanted), [true, true, true, false, false]);
    }

    /// Runs code of ours with up to two arguments.
    fn run(code: &[u8], a: usize, b: usize) -> usize {
        // SAFETY: a page of our own with whole instructions, run, then freed.
        unsafe {
            let page = VirtualAlloc(None, 4096, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE);
            assert!(!page.is_null());
            std::ptr::copy_nonoverlapping(code.as_ptr(), page.cast::<u8>(), code.len());
            let answer = std::mem::transmute::<*mut core::ffi::c_void, extern "system" fn(usize, usize) -> usize>(page)(a, b);
            VirtualFree(page, 0, MEM_RELEASE).expect("freed");
            answer
        }
    }

    /// Whether the processor takes the branch to black with that test.
    fn black(test: &[u8; 8], pass: u32, second_time: bool) -> bool {
        // push rsi; push rdi; mov esi, ecx; mov edi, edx; <test>; sete al; movzx eax, al; pop rdi; pop rsi; ret
        let code = [&[0x56, 0x57, 0x89, 0xCE, 0x89, 0xD7][..], test, &[0x0F, 0x94, 0xC0, 0x0F, 0xB6, 0xC0, 0x5F, 0x5E, 0xC3]].concat();
        // (The engine's callers set one byte of the argument.)
        run(&code, pass as usize, 0xA5A5_A500 | usize::from(second_time)) != 0
    }

    #[test]
    fn only_glass_drawn_again_behind_the_water_keeps_the_scene() {
        for pass in 0..=0xFF {
            let plain = pass == 0x0B || pass == 0x2B;
            for second in [false, true] {
                assert_eq!(black(&GLASS_OLD, pass, second), plain, "the engine's, pass {pass:#x}");
                assert_eq!(black(&GLASS_NEW, pass, second), plain && !second, "ours, pass {pass:#x}, second time {second}");
            }
        }
    }

    #[test]
    fn glass_is_only_changed_in_the_code_expected() {
        let first = GLASS_AROUND[0].0;
        let mut code = vec![0xCC; 0x400];
        for (rva, bytes) in GLASS_AROUND.into_iter().chain([(GLASS, &GLASS_OLD[..])]) {
            code[rva - first..][..bytes.len()].copy_from_slice(bytes);
        }
        let as_shipped = code.clone();
        // SAFETY (both): a buffer of ours that has all that is looked at.
        unsafe { glass(code.as_mut_ptr() as usize - first) }.unwrap();
        let mut expected = as_shipped.clone();
        expected[GLASS - first..][..8].copy_from_slice(&GLASS_NEW);
        assert!(code == expected);
        for rva in [first, GLASS_AROUND[1].0 + 2, GLASS + 7, GLASS_AROUND[2].0 + 5] {
            let mut other = as_shipped.clone();
            other[rva - first] ^= 1;
            let before = other.clone();
            assert!(unsafe { glass(other.as_mut_ptr() as usize - first) }.is_err() && other == before, "+{rva:#x}");
        }
    }

    #[test]
    fn the_hairs_jump_ends_where_the_block_does() {
        let end = HAIR + HAIR_OLD.len() + HAIR_OLD[34] as usize;
        assert_eq!((HAIR_NEW[8], HAIR + 10 + HAIR_NEW[9] as usize), (0xEB, end));
        assert_eq!(u32::from_le_bytes(HAIR_NEW[4..8].try_into().unwrap()), 1 << 28);
        assert_eq!(HAIR_NEW.len(), 7 + 2 + 6, "cmp, je, mov");
    }

    /// Both stand-ins on the processor: with a child that is there they do what the engine's code did, and one that is gone is passed over.
    #[test]
    fn a_child_that_is_gone_is_passed_over() {
        // push r15; mov r15, rcx; xor eax, eax; call stub; <0x2C bytes that a call comes back to: mov eax, 1; jmp out>; out: pop r15; ret; stub.
        let around = |register: [u8; 3], pushed: &[u8], popped: &[u8], over: usize, stub: &[u8]| {
            let mut code = [pushed, &register[..], &[0x31, 0xC0, 0xE8, 0, 0, 0, 0]].concat();
            let back = code.len();
            // Here a child that is there comes back to: eax = 1 and out; behind `over` bytes one that is gone: eax = 2.
            code.extend([0xB8, 1, 0, 0, 0, 0xEB, 0]);
            let jump = code.len();
            code.resize(back + over, 0xCC);
            code.extend([0xB8, 2, 0, 0, 0]);
            code[jump - 1] = (code.len() - jump) as u8;
            code.extend([popped, &[0xC3]].concat());
            let to = (code.len() - back) as u32;
            code[back - 4..back].copy_from_slice(&to.to_le_bytes());
            code.extend(stub);
            code
        };
        extern "system" fn told() {}
        let table: [usize; 6] = [told as *const () as usize; 6];
        let (there, gone) = ([table.as_ptr() as usize, 7], [0usize, 7]);
        // (`mov r15, rcx` and `mov rdi, rcx`.) The callee needs the stack as the engine leaves it: aligned, with its 32 bytes.
        let pass_on = around([0x49, 0x89, 0xCF], &[0x41, 0x57, 0x48, 0x83, 0xEC, 0x20], &[0x48, 0x83, 0xC4, 0x20, 0x41, 0x5F], 0x2C, &PASS_ON_STUB);
        let ask = around([0x48, 0x89, 0xCF], &[0x57, 0x48, 0x83, 0xEC, 0x20], &[0x48, 0x83, 0xC4, 0x20, 0x5F], 0x3A, &ASK_STUB);
        for code in [&pass_on, &ask] {
            assert_eq!([&there, &gone].map(|child| run(code, child.as_ptr() as usize, 0)), [1, 2]);
        }
    }

    /// Where the engine's code goes on after a child, as read in its code.
    #[test]
    fn what_is_passed_over_ends_at_the_loops_ends() {
        assert_eq!((PASS_ON + 5 + PASS_ON_STUB[15] as usize, ASK + 5 + ASK_STUB[16] as usize), (0xDA_B11F, 0xDA_B196));
    }
}
