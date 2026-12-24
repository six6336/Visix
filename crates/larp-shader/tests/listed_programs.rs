//! Every program of a run's list (`created-shaders.bin`, beside the
//! pipelines' blobs) as an NVIDIA card under Windows gets it, with and
//! without root constant buffers for table words and constants
//! (`larp_shader::emit::HostShader`'s `flat_tables`, `promo_cbvs`): the
//! validator takes both. With `--nocapture` a line for each program says
//! what its root signature holds and names its code, so that two
//! translators can be compared.
#![cfg(windows)]

use std::sync::atomic::{AtomicUsize, Ordering};

use larp_shader::emit::{self, HostShader, validator::Validator};
use larp_shader::native::HwStage;

/// The containers of the list `bytes`, each behind its length.
fn containers(bytes: &[u8]) -> Vec<&[u8]> {
    let mut at = 8;
    let mut all = Vec::new();
    while let Some(len) = bytes.get(at..at + 4) {
        let len = u32::from_le_bytes(len.try_into().unwrap()) as usize;
        let Some(container) = bytes.get(at + 4..at + 4 + len) else { break };
        all.push(container);
        at += 4 + len;
    }
    all
}

fn named(bytes: &[u8]) -> String {
    blake3::hash(bytes).to_hex()[..16].to_owned()
}

fn valid(validator: &mut Validator, shader: &HostShader) -> Result<(), String> {
    validator.validate(&mut shader.dxil.clone()).map(|_| ()).map_err(|e| e.to_string())
}

#[test]
#[ignore = "LARP_TEST_SHADERS: a copy of a run's created-shaders.bin"]
fn listed_programs_validate_with_root_constant_buffers() {
    let bytes = std::fs::read(std::env::var("LARP_TEST_SHADERS").expect("LARP_TEST_SHADERS")).expect("read");
    let all = containers(&bytes);
    emit::set_host_max_wave(32);
    emit::set_host_native_16bit(true);
    emit::set_host_nvidia(true);
    emit::set_host_nvidia_windows(true);
    let next = AtomicUsize::new(0);
    let [tables, constants, refused] = [const { AtomicUsize::new(0) }; 3];
    let wrong = std::sync::Mutex::new(Vec::new());
    std::thread::scope(|s| {
        for _ in 0..8 {
            std::thread::Builder::new()
                .stack_size(64 << 20)
                .spawn_scoped(s, || {
                    let mut validator = Validator::load(Validator::default_path().as_deref()).expect("dxil.dll");
                    while let Some(&container) = all.get(next.fetch_add(1, Ordering::Relaxed)) {
                        let name = named(container);
                        let (shader, plain) = match (emit::translate(container), emit::translate_plain(container)) {
                            (Ok(shader), Ok(plain)) => (shader, plain),
                            (Err(a), Err(b)) => {
                                assert_eq!(a.to_string(), b.to_string(), "{name}");
                                println!("{name} refused {a}");
                                refused.fetch_add(1, Ordering::Relaxed);
                                continue;
                            }
                            (a, b) => {
                                wrong.lock().unwrap().push(format!("{name}: {:?} {:?}", a.err(), b.err()));
                                continue;
                            }
                        };
                        let mut say = |what: &str, shader: &HostShader| {
                            if let Err(e) = valid(&mut validator, shader) {
                                wrong.lock().unwrap().push(format!("{name}: {what}: {e}"));
                            }
                        };
                        if plain.dxil != shader.dxil {
                            say("root constant buffers", &shader);
                        }
                        say("raw reads", &plain);
                        if shader.stage == HwStage::Ps {
                            match emit::translate_quad_masked(container) {
                                Ok(masked) => say("quad mask variant", &masked),
                                Err(e) => wrong.lock().unwrap().push(format!("{name}: quad mask variant: {e}")),
                            }
                        }
                        if !plain.flat_tables.is_empty() || !plain.promo_cbvs.is_empty() {
                            wrong.lock().unwrap().push(format!("{name}: buffers in the plain form"));
                        }
                        tables.fetch_add(usize::from(!shader.flat_tables.is_empty()), Ordering::Relaxed);
                        constants.fetch_add(usize::from(!shader.promo_cbvs.is_empty()), Ordering::Relaxed);
                        println!(
                            "{name} {:?} data {} cbv {:?} srv {:?} uav {:?} tables {:?} constants {:?} plain {} {} {:?} {:?}",
                            shader.stage,
                            shader.user_data_dwords(),
                            shader.root_cbvs,
                            shader.root_srvs,
                            shader.root_uavs,
                            shader.flat_tables,
                            shader.promo_cbvs.iter().map(|c| (c.slot, c.entry, c.reg, c.bytes)).collect::<Vec<_>>(),
                            named(&plain.dxil),
                            plain.user_data_dwords(),
                            plain.root_srvs,
                            plain.root_uavs,
                        );
                    }
                })
                .unwrap();
        }
    });
    println!(
        "{} programs: {} read table words and {} constants from root constant buffers, {} do not translate",
        all.len(),
        tables.into_inner(),
        constants.into_inner(),
        refused.into_inner(),
    );
    let wrong = wrong.into_inner().unwrap();
    assert!(wrong.is_empty(), "{} programs:\n{}", wrong.len(), wrong.join("\n"));
}
