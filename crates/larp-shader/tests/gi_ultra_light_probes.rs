//! GI Ultra's light probes of the world (`gi_ultra_light_probes.rs`, `LARP_GI_ULTRA_LIGHT_PROBE_FIX`):
//! the words that stand in for the title's, read back as text, and the addresses they make run on the
//! host GPU: every texel of a 32 x 32 probe has a place of its own that a read finds again, and the
//! program's sums are left alone.
//!
//! The words are read from the text of the data file, as `reflection_cache.rs` does and for the reason
//! it gives. Offline only (`Cache: NONE`).

#![cfg(windows)]

#[path = "rdna2_oracle/mod.rs"]
mod rdna2_oracle;

use std::path::Path;

use larp_shader::native::{ComputeIo, NativeProgram, StageIo};
use rdna2_oracle::asm::{S_WAITCNT_0, assemble_compute_program, imm_u, v_lshlrev_b32, v_mov_b32, vgpr, vop2};
use rdna2_oracle::gpu::run_on_gpu;

/// The words of each rule, in table order.
fn rules() -> Vec<Vec<u32>> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/emit/by_hash/gi_ultra_light_probes.rs");
    let text = std::fs::read_to_string(path).unwrap();
    let words = |rule: &str| -> Vec<u32> {
        let list = rule.split("words: &[").nth(1).unwrap();
        list.lines()
            .map(|l| l.split("//").next().unwrap().trim())
            .take_while(|l| !l.starts_with(']'))
            .flat_map(|l| l.split(',').map(str::trim).filter(|w| !w.is_empty()))
            .map(|w| u32::from_str_radix(&w.trim_start_matches("0x").replace('_', ""), 16).unwrap())
            .collect()
    };
    text.split("Code {").skip(1).map(words).collect()
}

fn text(words: &[u32]) -> Vec<String> {
    let mut bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
    bytes.extend(0xBF81_0000u32.to_le_bytes()); // s_endpgm, so the decoder ends there
    let insts = larp_shader::gfx10::decode(&bytes).unwrap();
    insts[..insts.len() - 1].iter().map(|i| i.text(false)).collect()
}

#[test]
fn the_store_and_the_four_reads_name_the_same_places() {
    let rules = rules();
    let store: Vec<String> = rules[..3].iter().flat_map(|w| text(w)).collect();
    assert_eq!(
        store,
        ["v_lshl_add_u32 v39, v39, 5, v40", "v_mul_u32_u24 v39, 12, v39", "v_add_nc_u32 v39, lit(0x00001400), v39"]
    );
    let full = ["v_lshl_add_u32 v26, v27, 5, v26", "v_mad_u32_u24 v28, v26, 12, lit(0x00001400)"];
    let quarter = ["v_lshl_add_u32 v25, v26, 5, v25", "v_mad_u32_u24 v27, v25, 12, lit(0x00001400)"];
    assert_eq!(rules.len(), 7);
    for (rule, want) in rules[3..].iter().zip([full, full, quarter, quarter]) {
        assert_eq!(text(rule), want);
    }
}

fn ds(op: u32, addr: u8, data: [u8; 2], dst: u8) -> [u32; 2] {
    [op, u32::from(addr) | u32::from(data[0]) << 8 | u32::from(data[1]) << 16 | u32::from(dst) << 24]
}

/// Each lane writes a sum as the title does (0xc00 + 8 * lane, and the last at 0x12f8), stores its own
/// texel, and reads the sum and the texel of the lane `v3` names, at `v4` = that texel's x and y.
fn program(read: &[u32]) -> NativeProgram {
    let rules = rules();
    // own texel (v1 = x | y << 16) to v39, v40
    let mut body = vec![v_mov_b32(30, 255), 0xFFFF];
    body.push(vop2(0x1B, 39, vgpr(1), 30)); // v_and_b32 v39, v1, v30
    body.push(vop2(0x16, 40, imm_u(16), 1)); // v_lshrrev_b32 v40, 16, v1
    // the sum: 0xc00 + 8 * lane = value v3
    body.push(v_lshlrev_b32(31, imm_u(3), 23));
    body.extend([vop2(0x25, 31, 255, 31), 0xC00]);
    body.extend(ds(0xD834_0000, 31, [3, 0], 0));
    for w in &rules[..3] {
        body.extend(w);
    }
    // the texel's three dwords, all different
    body.push(v_mov_b32(36, vgpr(1)));
    body.push(vop2(0x25, 37, imm_u(1), 1));
    body.push(vop2(0x25, 38, imm_u(2), 1));
    body.extend(ds(0xD838_0100, 39, [36, 37], 0));
    body.extend(ds(0xD834_0008, 39, [38, 0], 0));
    body.push(S_WAITCNT_0);
    // the other's x and y in v27, v26 (or v26, v25)
    let (x, y, at) = if read[0] & 0xff == 26 { (27, 26, 28) } else { (26, 25, 27) };
    body.push(vop2(0x1B, x, vgpr(2), 30));
    body.push(vop2(0x16, y, imm_u(16), 2));
    body.extend(read);
    body.extend(ds(0xD8DC_0100, at, [0, 0], 8));
    body.extend(ds(0xD8D8_0008, at, [0, 0], 10));
    body.extend(ds(0xD8D8_0000, 31, [0, 0], 11));
    body.push(S_WAITCNT_0);
    let program = assemble_compute_program(&body, false, 32, 4);
    let StageIo::Cs(cs) = program.io else { unreachable!() };
    let io = StageIo::Cs(ComputeIo { rsrc2: cs.rsrc2 | (17408 / 512) << 15, ..cs });
    NativeProgram { vgprs: 48, io, ..program }
}

#[test]
fn every_texel_is_found_again_and_no_sum_is_lost() {
    let mut places = 0;
    for read in [&rules()[3], &rules()[5]] {
        let program = program(read);
        // 32 lanes at a time, all 1,024 texels; each lane reads another lane's.
        for round in 0..32u32 {
            let texel = |lane: u32| lane | ((lane + round) % 32) << 16;
            let inputs: Vec<[u32; 4]> =
                (0..32).map(|l| [texel(l), texel((l * 5 + round) % 32), 0x5000_0000 + l * 77 + round, 0]).collect();
            let run = run_on_gpu(&program, 32, 4, [0; 4], &inputs).unwrap_or_else(|e| panic!("{e}"));
            if round == 0 {
                eprintln!("{}, waves of {:?}", run.adapter_name, run.emitted_wave_size);
            }
            let Some(out) = run.outputs else {
                assert!(run.is_warp, "only WARP may go without a dispatch");
                return;
            };
            for (lane, (i, o)) in inputs.iter().zip(&out).enumerate() {
                assert_eq!(*o, [i[1], i[1] + 1, i[1] + 2, i[2]], "round {round}, lane {lane}");
                places += 1;
            }
        }
    }
    assert_eq!(places, 2048);
}
