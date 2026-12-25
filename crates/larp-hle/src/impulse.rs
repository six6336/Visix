//! The trigger motors of Xbox pads (`LARP_IMPULSE_TRIGGERS`, F10 and the launcher's "Xbox
//! trigger vibration"; build 1.0.2.1 only, Windows only). Xbox One and Series pads have a
//! motor in each trigger, which XInput cannot turn. Here they give feedback made from the
//! player's vehicle (the title itself asks for nothing: by Darner's account this build sets
//! its two trigger levels to zero before it hands them on):
//!
//! - left trigger: a light hum while braking, and 15 Hz ABS pulses where the wheels slip
//!   under the brakes;
//! - right trigger: wheelspin, sliding sideways, a pulse at each upshift (estimated from the
//!   speed), and a shake from a damaged engine;
//! - both: a short pulse on impacts and landings.
//!
//! Wheelspin, slip under the brakes and the slide are the wheels' own ([`wheels`]); for a
//! vehicle whose wheels cannot be read they are guessed from the body's speed.
//!
//! The vehicle is read after a script update, on the thread of the title that ran it
//! (`crate::scripthook`; several a frame, on whichever worker takes one, so the model's state
//! is one for the process and updates closer than [`APART_MS`] are one). Six of the title's
//! script functions are called, each found by its RVA and checked by the hash its
//! argument-count guard names. Gas and brake are the pad's trigger pulls as the input poll
//! read them: no XInput call here, which can take long once a pad is gone.
//!
//! The four motors go out through Windows.Gaming.Input, every 12 ms, while exactly one Xbox
//! pad is connected (one gamepad there and only the first XInput slot taken); otherwise
//! nothing changes and the grips stay on XInput. Levels no script update has renewed for
//! [`STALE_MS`] rest: the title loads or stands still. Bluetooth pads may not expose their trigger motors to
//! Windows; USB and the Xbox wireless adapter do.
//!
//! `LARP_IMPULSE_TRIGGERS=<0..2>` is the strength of both trigger motors (1; 0 turns all of
//! this off); `LARP_IMPULSE_TEST=1` cycles the motors every 12 s (left trigger, right
//! trigger, both, grips, all four, silence); `LARP_IMPULSE_LOG=1` writes the vehicle readings
//! and trigger levels once a second.
//!
//! Darner's (`darner-hle/src/impulse.rs`, with the state, the end and the stale levels of its
//! native build's `darner-input/src/impulse`, GPL-3.0-or-later); the feedback model and its
//! defaults, the script functions it reads, the call context's layout and the way handlers
//! are recognised come from ImpulseTriggersVI by okone1995 (CREDITS.md).

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use crate::scripthook::{self, Native};

use scripthook::BUILD_1_0_2_1;

mod wheels;

const PLAYER_PED_ID: Native = Native { rva: 0x450_4480, hash: 0x6471_f11f_f69d_8a77 };
const GET_VEHICLE_PED_IS_IN: Native = Native { rva: 0x4bf_5050, hash: 0xe5d1_5782_9f6b_52fe };
const GET_ENTITY_SPEED: Native = Native { rva: 0x3c0_a900, hash: 0x5acc_207e_0494_5aef };
const GET_ENTITY_SPEED_VECTOR: Native = Native { rva: 0x3c0_a880, hash: 0x95be_623a_0d24_f67e };
const IS_ENTITY_IN_AIR: Native = Native { rva: 0x3c0_ded0, hash: 0xb68d_ff49_7791_c813 };
const GET_VEHICLE_ENGINE_HEALTH: Native = Native { rva: 0x4a8_65d0, hash: 0xbc4d_df7e_6f24_0053 };

const NATIVES: [Native; 6] = [
    PLAYER_PED_ID,
    GET_VEHICLE_PED_IS_IN,
    GET_ENTITY_SPEED,
    GET_ENTITY_SPEED_VECTOR,
    IS_ENTITY_IN_AIR,
    GET_VEHICLE_ENGINE_HEALTH,
];

/// The output period (about 80 Hz) and how often the pad is looked for.
const OUTPUT: Duration = Duration::from_millis(12);
const LOOK_FOR_PAD: Duration = Duration::from_secs(2);
/// The vehicle's levels end when none came for so long: the title's scripts stand still.
const STALE_MS: u64 = 250;
/// Script updates closer than this are one reading.
const APART_MS: u64 = 8;

/// The script update is hooked and the six functions were found.
static HOOKED: AtomicBool = AtomicBool::new(false);
/// An Xbox pad's four motors are ours (slot 0); see [`takes_slot`].
static DRIVING: AtomicBool = AtomicBool::new(false);
/// The process ends: the output thread says the last word and leaves.
static OVER: AtomicBool = AtomicBool::new(false);
/// The vehicle feedback's trigger levels, f32 bits, and when (ms) they came.
static VEHICLE_LT: AtomicU32 = AtomicU32::new(0);
static VEHICLE_RT: AtomicU32 = AtomicU32::new(0);
static VEHICLE_AT: AtomicU64 = AtomicU64::new(0);
/// When (ms) a script update was last taken for a reading.
static READ_AT: AtomicU64 = AtomicU64::new(0);
/// The grip motor speeds the title asked for on slot 0, two u16s.
static GRIP: AtomicU32 = AtomicU32::new(0);
/// Slot 0's trigger pulls (brake, gas) as the input poll read them, f32 bits.
static BRAKE: AtomicU32 = AtomicU32::new(0);
static GAS: AtomicU32 = AtomicU32::new(0);
/// Last time (ms since start) the readings were logged.
static LOGGED: AtomicU64 = AtomicU64::new(0);

/// The model's state and the wheels'.
static MODEL: LazyLock<Mutex<(Engine, wheels::Detector)>> = LazyLock::new(Mutex::default);

fn env(name: &str) -> Option<String> {
    std::env::var(name).ok().map(|v| v.trim().to_owned()).filter(|v| !v.is_empty())
}

/// The strength of the trigger motors a `LARP_IMPULSE_TRIGGERS` asks for: 1 unless it is a
/// number from 0 to 2.
fn strength_of(asked: Option<&str>) -> f32 {
    asked.and_then(|v| v.parse::<f32>().ok()).filter(|g| g.is_finite()).map_or(1.0, |g| g.clamp(0.0, 2.0))
}

fn strength() -> f32 {
    static STRENGTH: std::sync::LazyLock<f32> =
        std::sync::LazyLock::new(|| strength_of(env("LARP_IMPULSE_TRIGGERS").as_deref()));
    *STRENGTH
}

/// Whether the trigger motors are wanted (`LARP_IMPULSE_TRIGGERS`, on unless `0`).
pub fn enabled() -> bool {
    cfg!(windows) && strength() > 0.0
}

fn test_mode() -> bool {
    static ON: std::sync::LazyLock<bool> =
        std::sync::LazyLock::new(|| env("LARP_IMPULSE_TEST").is_some_and(|v| v == "1"));
    *ON
}

fn log_wanted() -> bool {
    static ON: std::sync::LazyLock<bool> =
        std::sync::LazyLock::new(|| env("LARP_IMPULSE_LOG").is_some_and(|v| v == "1"));
    *ON
}

fn start() -> Instant {
    static START: std::sync::LazyLock<Instant> = std::sync::LazyLock::new(Instant::now);
    *START
}

fn now_ms() -> u64 {
    start().elapsed().as_millis() as u64
}

fn load(a: &AtomicU32) -> f32 {
    f32::from_bits(a.load(Ordering::Relaxed))
}

/// The pad slot whose motors the impulse output sets (all four, grips
/// included): the rumble thread leaves it alone and hands its grip speeds
/// over with [`grip`].
pub(crate) fn takes_slot(slot: usize) -> bool {
    slot == 0 && DRIVING.load(Ordering::Acquire)
}

/// The grip motor speeds the title asked for on slot 0.
pub(crate) fn grip(low: u16, high: u16) {
    GRIP.store(u32::from(low) << 16 | u32::from(high), Ordering::Relaxed);
}

/// The input poll's reading of slot 0: how far its triggers are pulled (0 to 1; no pad: 0).
pub(crate) fn pulls(brake: f32, gas: f32) {
    BRAKE.store(brake.to_bits(), Ordering::Relaxed);
    GAS.store(gas.to_bits(), Ordering::Relaxed);
}

/// Looks the script functions up and starts the output thread.
///
/// # Safety
/// `base` is the mapped title image and no title thread runs yet.
pub unsafe fn install(blake3_hex: &str, _base: usize) {
    if !enabled() {
        tracing::info!("impulse triggers: off (LARP_IMPULSE_TRIGGERS=0)");
        return;
    }
    if !cfg!(windows) {
        return;
    }
    let _ = start();
    if !blake3_hex.to_ascii_lowercase().starts_with(BUILD_1_0_2_1) {
        tracing::info!("impulse triggers: off (the vehicle feedback is for build 1.0.2.1)");
        return;
    }
    if !scripthook::check(&NATIVES) {
        tracing::warn!("impulse triggers: the script update is not hooked or a script function is not where 1.0.2.1 has it; vehicle feedback off");
        return;
    }
    if let Err(why) = std::thread::Builder::new().name("impulse triggers".into()).spawn(output_loop) {
        tracing::warn!(%why, "impulse triggers: off");
        return;
    }
    HOOKED.store(true, Ordering::Release);
    tracing::info!("impulse triggers: vehicle feedback on the script update");
}

/// Calls `native` (see [`scripthook::call`]).
///
/// # Safety
/// On the script thread, after its update; functions checked in [`install`].
unsafe fn call(native: Native, args: &[u64]) -> [u64; 4] {
    // SAFETY: the caller's promise.
    unsafe { scripthook::call(native, args) }
}

fn f32_low(word: u64) -> f32 {
    f32::from_bits(word as u32)
}

/// Whether the script update at `now` is a reading of its own; `last` then becomes it.
fn is_own_reading(last: &AtomicU64, now: u64) -> bool {
    let before = last.load(Ordering::Relaxed);
    now >= before + APART_MS && last.compare_exchange(before, now, Ordering::Relaxed, Ordering::Relaxed).is_ok()
}

/// After each script update: reads the player's vehicle and updates the
/// trigger levels the output sends.
pub(crate) fn tick() {
    if !HOOKED.load(Ordering::Acquire) || !DRIVING.load(Ordering::Acquire) || test_mode() {
        return;
    }
    if !is_own_reading(&READ_AT, now_ms()) {
        return;
    }
    // Another worker has it: its reading does.
    let Ok(mut model) = MODEL.try_lock() else { return };
    let (engine, wheels) = &mut *model;
    let now = now_ms();
    if now.saturating_sub(VEHICLE_AT.load(Ordering::Relaxed)) > STALE_MS {
        // The scripts stood still: what was then says nothing of now (no crash, no landing).
        engine.reset();
    }
    // SAFETY: on the title's script thread, after its update; functions checked.
    let sample = unsafe {
        let ped = call(PLAYER_PED_ID, &[]);
        let vehicle = if ped[0] == 0 && ped[1] == 0 { [0; 4] } else { call(GET_VEHICLE_PED_IS_IN, &[ped[0], ped[1], 0]) };
        if vehicle[0] == 0 && vehicle[1] == 0 {
            Sample::default()
        } else {
            let v = [vehicle[0], vehicle[1]];
            let health = f32_low(call(GET_VEHICLE_ENGINE_HEALTH, &v)[0]);
            let local = call(GET_ENTITY_SPEED_VECTOR, &[v[0], v[1], 1]);
            let (brake, throttle) = (load(&BRAKE), load(&GAS));
            Sample {
                valid: true,
                airborne: call(IS_ENTITY_IN_AIR, &v)[0] & 0xff != 0,
                speed: f32_low(call(GET_ENTITY_SPEED, &v)[0]),
                local: [f32_low(local[0]), f32_low(local[0] >> 32), f32_low(local[1])],
                // The title's scale is 0 to 1000; 1 or below is taken as 0 to 1.
                engine_health: if health > 1.0 { health / 1000.0 } else { health },
                throttle,
                brake,
                now_ms: now,
                slip: wheels.read(scripthook::base(), throttle, brake, now),
            }
        }
    };
    let (lt, rt) = engine.update(&sample, &Config::with_gain(strength()));
    VEHICLE_LT.store(lt.to_bits(), Ordering::Relaxed);
    VEHICLE_RT.store(rt.to_bits(), Ordering::Relaxed);
    VEHICLE_AT.store(now, Ordering::Relaxed);
    drop(model);
    if log_wanted() && now >= LOGGED.load(Ordering::Relaxed) + 1000 {
        LOGGED.store(now, Ordering::Relaxed);
        tracing::info!(
            in_vehicle = sample.valid,
            speed = sample.speed,
            air = sample.airborne,
            health = sample.engine_health,
            throttle = sample.throttle,
            brake = sample.brake,
            local = ?sample.local,
            wheels = ?sample.slip,
            triggers = ?(lt, rt),
            "impulse triggers: readings"
        );
    }
}

/// The vehicle's trigger levels at `now`: none once they are stale.
fn vehicle_levels(now: u64) -> (f32, f32) {
    if now.saturating_sub(VEHICLE_AT.load(Ordering::Relaxed)) < STALE_MS {
        (load(&VEHICLE_LT), load(&VEHICLE_RT))
    } else {
        (0.0, 0.0)
    }
}

/// One Xbox pad connected: only the first XInput slot taken and one Windows.Gaming.Input
/// gamepad (the same pad, then).
#[cfg(windows)]
fn find_pad() -> Option<windows::Gaming::Input::Gamepad> {
    if !crate::modules::gameinput::only_the_first_xinput_pad() {
        return None;
    }
    let pads = windows::Gaming::Input::Gamepad::Gamepads().ok()?;
    if pads.Size().ok()? != 1 {
        return None;
    }
    pads.GetAt(0).ok()
}

#[cfg(windows)]
fn output_loop() {
    use windows::Gaming::Input::{Gamepad, GamepadVibration};
    let mut pad: Option<Gamepad> = None;
    let mut looked: Option<Instant> = None;
    while !OVER.load(Ordering::Acquire) {
        std::thread::sleep(if pad.is_some() { OUTPUT } else { LOOK_FOR_PAD / 4 });
        if looked.is_none_or(|at| at.elapsed() >= LOOK_FOR_PAD) {
            looked = Some(Instant::now());
            let found = find_pad();
            match (&pad, &found) {
                (None, Some(_)) => {
                    tracing::info!("impulse triggers: an Xbox pad's trigger motors are driven (Windows.Gaming.Input)");
                }
                (Some(old), None) => {
                    let _ = old.SetVibration(GamepadVibration::default());
                    tracing::info!("impulse triggers: no single Xbox pad any more; grips back on XInput");
                }
                _ => {}
            }
            pad = found;
            DRIVING.store(pad.is_some(), Ordering::Release);
        }
        let Some(p) = &pad else { continue };
        let now = now_ms();
        let (low, high, lt, rt) = if test_mode() {
            test_levels(now)
        } else {
            let grip = GRIP.load(Ordering::Relaxed);
            let (lt, rt) = vehicle_levels(now);
            (f32::from((grip >> 16) as u16) / 65535.0, f32::from(grip as u16) / 65535.0, lt, rt)
        };
        let [low, high, lt, rt] = [low, high, lt, rt].map(|level| f64::from(level.clamp(0.0, 1.0)));
        let sent = p.SetVibration(GamepadVibration { LeftMotor: low, RightMotor: high, LeftTrigger: lt, RightTrigger: rt });
        if let Err(why) = sent {
            tracing::info!(%why, "impulse triggers: the pad does not take them; grips back on XInput");
            pad = None;
            DRIVING.store(false, Ordering::Release);
        }
    }
    // The end: this thread told the pad last, so it says the last word.
    if let Some(p) = pad {
        let _ = p.SetVibration(GamepadVibration::default());
    }
    DRIVING.store(false, Ordering::Release);
}

#[cfg(not(windows))]
fn output_loop() {}

/// Stops the pad's four motors for good (on exit); waits a quarter of a second at most.
pub fn stop() {
    OVER.store(true, Ordering::Release);
    let until = Instant::now() + Duration::from_millis(250);
    while DRIVING.load(Ordering::Acquire) && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// `LARP_IMPULSE_TEST=1`: grips low/high and triggers left/right over a
/// 12 s cycle.
fn test_levels(now: u64) -> (f32, f32, f32, f32) {
    match now % 12_000 {
        0..2_000 => (0.0, 0.0, 1.0, 0.0),
        2_000..4_000 => (0.0, 0.0, 0.0, 1.0),
        4_000..6_000 => (0.0, 0.0, 1.0, 1.0),
        6_000..8_000 => (0.5, 0.5, 0.0, 0.0),
        8_000..10_000 => (1.0, 1.0, 1.0, 1.0),
        _ => (0.0, 0.0, 0.0, 0.0),
    }
}

/// One reading of the player's vehicle.
#[derive(Clone, Copy, Debug, Default)]
struct Sample {
    /// The player is in a vehicle.
    valid: bool,
    airborne: bool,
    /// m/s.
    speed: f32,
    /// Speed in the vehicle's frame: right, forward, up (m/s).
    local: [f32; 3],
    /// 0 to 1.
    engine_health: f32,
    throttle: f32,
    brake: f32,
    now_ms: u64,
    /// The wheels' own slip; none: go by the body.
    slip: Option<wheels::Slip>,
}

/// The feedback's tuning (the defaults of the model this is ported from).
#[derive(Clone, Copy, Debug)]
struct Config {
    gain: f32,
    brake_gain: f32,
    abs_freq_hz: f32,
    abs_min_brake: f32,
    abs_gain: f32,
    abs_min_decel: f32,
    abs_min_slip_deg: f32,
    launch_min_throttle: f32,
    launch_gain: f32,
    launch_min_speed: f32,
    launch_max_speed: f32,
    drift_min_angle: f32,
    drift_gain: f32,
    drift_min_speed: f32,
    wheel_drive_gain: f32,
    wheel_side_gain: f32,
    wheel_abs_gain: f32,
    shift_gain: f32,
    damage_gain: f32,
    impact_gain: f32,
    landing_gain: f32,
    motor_floor: f32,
    max_trigger: f32,
}

impl Config {
    fn with_gain(gain: f32) -> Self {
        Self {
            gain,
            brake_gain: 0.14,
            abs_freq_hz: 15.0,
            abs_min_brake: 0.55,
            abs_gain: 0.25,
            abs_min_decel: 3.0,
            abs_min_slip_deg: 6.0,
            launch_min_throttle: 0.75,
            launch_gain: 0.45,
            launch_min_speed: 1.0,
            launch_max_speed: 22.0,
            drift_min_angle: 8.0,
            drift_gain: 0.55,
            // About 29 km/h: below it a slow vehicle that steers by its rear
            // wheels (a forklift) slides sideways at its centre in every turn.
            drift_min_speed: 8.0,
            wheel_drive_gain: 0.55,
            wheel_side_gain: 0.35,
            wheel_abs_gain: 0.35,
            shift_gain: 0.28,
            damage_gain: 0.22,
            impact_gain: 0.60,
            landing_gain: 0.55,
            motor_floor: 0.08,
            max_trigger: 1.0,
        }
    }
}

/// A pulse that fades linearly from `strength` to 0 over `[start, end)`.
#[derive(Clone, Copy, Debug, Default)]
struct Pulse {
    start: u64,
    end: u64,
    strength: f32,
}

impl Pulse {
    fn at(&self, now: u64) -> f32 {
        if self.end <= self.start || now >= self.end {
            return 0.0;
        }
        let t = (now.saturating_sub(self.start)) as f32 / (self.end - self.start) as f32;
        self.strength * (1.0 - t.clamp(0.0, 1.0))
    }

    fn start(now: u64, ms: u64, strength: f32) -> Self {
        Self { start: now, end: now + ms, strength }
    }
}

/// The vehicle feedback model: trigger levels from successive readings.
#[derive(Clone, Copy, Debug, Default)]
struct Engine {
    have_prev: bool,
    prev_ms: u64,
    prev_speed: f32,
    prev_forward: f32,
    prev_vertical: f32,
    a_long: f32,
    was_air: bool,
    prev_gear: u32,
    abs_phase: f32,
    damage_phase: f32,
    /// The wheels' part of each trigger, eased in and out.
    wheel_lt: f32,
    wheel_rt: f32,
    shift: Pulse,
    impact: Pulse,
    landing: Pulse,
}

/// A gear guessed from the speed (m/s), for upshift pulses.
fn gear_for_speed(speed: f32) -> u32 {
    match speed {
        s if s < 5.0 => 1,
        s if s < 12.0 => 2,
        s if s < 22.0 => 3,
        s if s < 35.0 => 4,
        _ => 5,
    }
}

const TAU: f32 = std::f32::consts::TAU;

/// How far `v` is from `onset` to `full`, 0 to 1, eased at both ends.
fn eased(v: f32, onset: f32, full: f32) -> f32 {
    let t = ((v - onset) / (full - onset)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// `now` moved towards `to` over `dt` seconds, with one time constant up and one down.
fn follow(now: f32, to: f32, dt: f32, up: f32, down: f32) -> f32 {
    now + (to - now) * (1.0 - (-dt / if to > now { up } else { down }).exp())
}

impl Engine {
    fn reset(&mut self) {
        *self = Self::default();
    }

    /// The left and right trigger levels for this reading.
    fn update(&mut self, s: &Sample, c: &Config) -> (f32, f32) {
        if !s.valid {
            self.reset();
            return (0.0, 0.0);
        }
        let [lateral, forward, vertical] = s.local;
        if !self.have_prev {
            *self = Self {
                have_prev: true,
                prev_ms: s.now_ms,
                prev_speed: s.speed,
                prev_forward: forward,
                prev_vertical: vertical,
                was_air: s.airborne,
                prev_gear: gear_for_speed(s.speed),
                ..Self::default()
            };
            return (0.0, 0.0);
        }
        let mut dt = s.now_ms.saturating_sub(self.prev_ms) as f32 / 1000.0;
        if dt <= 0.0001 || dt > 0.15 {
            dt = 1.0 / 60.0;
        }
        self.prev_ms = s.now_ms;

        let speed = s.speed.max(0.0);
        let slip = lateral.abs().atan2(forward.abs().max(2.5)).to_degrees();
        let raw_long = (forward - self.prev_forward) / dt;
        self.a_long += (raw_long.clamp(-60.0, 60.0) - self.a_long) * 0.25;

        let drop = self.prev_speed - speed;
        if !s.airborne && drop > 5.0 {
            self.impact = Pulse::start(s.now_ms, 250, c.impact_gain * (drop / 20.0).clamp(0.3, 1.0));
        }
        if self.was_air && !s.airborne {
            self.landing = Pulse::start(
                s.now_ms,
                180,
                c.landing_gain * (self.prev_vertical.abs() / 15.0).clamp(0.2, 1.0),
            );
        }
        let gear = gear_for_speed(speed);
        if gear > self.prev_gear && s.throttle > 0.25 {
            self.shift = Pulse::start(s.now_ms, 120, c.shift_gain * s.throttle);
        }
        self.prev_gear = gear;

        let throttle = s.throttle.clamp(0.0, 1.0);
        let brake = s.brake.clamp(0.0, 1.0);

        // Left: a light hum while braking, and ABS pulses.
        let mut lt = 0.0f32;
        if !s.airborne && brake > 0.18 && speed > 3.0 {
            lt = c.brake_gain * brake;
        }
        // The strength of the ABS pulses: by the wheels' slip, or by how the body slows.
        let abs = if let Some(w) = &s.slip {
            let to = if !s.airborne && brake > 0.1 && speed > 3.0 { eased(w.brake, 0.08, 0.55) } else { 0.0 };
            self.wheel_lt = follow(self.wheel_lt, to, dt, 0.06, 0.12);
            if self.wheel_lt > 0.002 { c.wheel_abs_gain * self.wheel_lt } else { 0.0 }
        } else if !s.airborne
            && brake > c.abs_min_brake
            && speed > 3.0
            && (self.a_long < -c.abs_min_decel || slip > c.abs_min_slip_deg)
        {
            c.abs_gain * brake
        } else {
            0.0
        };
        if abs > 0.0 {
            self.abs_phase += TAU * c.abs_freq_hz.max(1.0) * dt;
            if self.abs_phase > TAU {
                self.abs_phase -= TAU;
            }
            lt = lt.max(abs * (0.5 + 0.5 * self.abs_phase.sin()));
        }

        // Right: launch slip, drift, upshifts and engine damage.
        let mut rt = 0.0f32;
        if let Some(w) = &s.slip {
            let mut to = 0.0f32;
            if !s.airborne && throttle > 0.1 && w.drive > 0.0 {
                let even = ((w.drive - 0.10) / 0.75).clamp(0.0, 1.0);
                // Half as strong from 25 m/s on.
                let fast = 1.0 - 0.5 * eased(speed, 5.0, 25.0);
                to = c.wheel_drive_gain * (0.55 * even + 0.45 * eased(w.drive, 0.10, 0.85)) * fast;
            }
            if !s.airborne && speed > c.drift_min_speed {
                to = to.max(c.wheel_side_gain * eased(w.side, 0.25, 0.75) * (speed / 15.0).clamp(0.0, 1.0));
            }
            self.wheel_rt = follow(self.wheel_rt, to, dt, 0.16, 0.26);
            rt = self.wheel_rt;
        } else {
            (self.wheel_lt, self.wheel_rt) = (0.0, 0.0);
        }
        if s.slip.is_none()
            && !s.airborne
            && throttle > c.launch_min_throttle
            && speed >= c.launch_min_speed
            && speed < c.launch_max_speed
            && self.a_long > 1.0
        {
            rt = rt.max(c.launch_gain * throttle * ((self.a_long - 1.0) / 5.0).clamp(0.0, 1.0));
        }
        if s.slip.is_none() && !s.airborne && speed > c.drift_min_speed && slip > c.drift_min_angle {
            let angle = ((slip - c.drift_min_angle) / (35.0 - c.drift_min_angle).max(1.0)).clamp(0.0, 1.0);
            rt = rt.max(c.drift_gain * angle * (speed / 15.0).clamp(0.0, 1.0));
        }
        if s.engine_health < 0.4 && throttle > 0.1 {
            self.damage_phase += TAU * 9.0 * dt;
            if self.damage_phase > TAU {
                self.damage_phase -= TAU;
            }
            rt = rt.max(
                c.damage_gain * ((0.4 - s.engine_health) / 0.4) * throttle * (0.5 + 0.5 * self.damage_phase.sin()),
            );
        }
        rt = rt.max(self.shift.at(s.now_ms));
        let both = self.impact.at(s.now_ms).max(self.landing.at(s.now_ms));
        lt = lt.max(both);
        rt = rt.max(both);

        self.prev_speed = speed;
        self.prev_forward = forward;
        self.prev_vertical = vertical;
        self.was_air = s.airborne;
        (shape(lt, c), shape(rt, c))
    }
}

/// Gain, a cut-off below 0.02, a floor the motors can be felt at, and the cap.
fn shape(v: f32, c: &Config) -> f32 {
    if v.is_nan() || v <= 0.0 || c.gain <= 0.0 {
        return 0.0;
    }
    let v = v * c.gain;
    if v < 0.02 {
        return 0.0;
    }
    v.max(c.motor_floor).clamp(0.0, c.max_trigger)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn car(ms: u64, speed: f32, forward: f32, lateral: f32, throttle: f32, brake: f32) -> Sample {
        Sample {
            valid: true,
            airborne: false,
            speed,
            local: [lateral, forward, 0.0],
            engine_health: 1.0,
            throttle,
            brake,
            now_ms: ms,
            slip: None,
        }
    }

    fn run(samples: &[Sample]) -> Vec<(f32, f32)> {
        let mut e = Engine::default();
        let c = Config::with_gain(1.0);
        samples.iter().map(|s| e.update(s, &c)).collect()
    }

    #[test]
    fn on_foot_and_the_first_reading_are_silent() {
        assert_eq!(run(&[Sample::default()]), [(0.0, 0.0)]);
        assert_eq!(run(&[car(0, 20.0, 20.0, 0.0, 1.0, 0.0)]), [(0.0, 0.0)]);
    }

    #[test]
    fn steady_cruise_is_silent() {
        let s: Vec<_> = (0..60).map(|i| car(i * 16, 20.0, 20.0, 0.0, 0.3, 0.0)).collect();
        assert!(run(&s).iter().all(|&m| m == (0.0, 0.0)));
    }

    #[test]
    fn light_braking_hums_the_left_trigger_only() {
        let s: Vec<_> = (0..10).map(|i| car(i * 16, 20.0, 20.0, 0.0, 0.0, 0.4)).collect();
        let last = *run(&s).last().unwrap();
        // 0.14 x 0.4 is below the floor the motor is felt at, so the floor.
        assert_eq!(last, (0.08, 0.0));
    }

    #[test]
    fn hard_braking_that_slows_the_car_pulses() {
        // 1 m/s lost per 16 ms reading: about 60 m/s² of deceleration.
        let s: Vec<_> =
            (0..40).map(|i| car(i * 16, 30.0 - i as f32, 30.0 - i as f32, 0.0, 0.0, 1.0)).collect();
        let left: Vec<f32> = run(&s).iter().skip(5).map(|m| m.0).collect();
        let (lo, hi) = left.iter().fold((f32::MAX, 0.0f32), |(a, b), &v| (a.min(v), b.max(v)));
        assert!(hi > 0.2 && hi - lo > 0.05, "ABS should pulse: {left:?}");
    }

    #[test]
    fn a_drift_rumbles_the_right_trigger() {
        let s: Vec<_> = (0..10).map(|i| car(i * 16, 15.0, 10.0, 8.0, 0.5, 0.0)).collect();
        let last = *run(&s).last().unwrap();
        assert!(last.1 > 0.2, "{last:?}");
        assert_eq!(last.0, 0.0);
    }

    #[test]
    fn a_slow_turn_sliding_at_the_centre_is_no_drift() {
        // A rear-steered forklift turning at 6 m/s: its centre slides sideways
        // well past the drift angle, with no throttle (the game drives it).
        let s: Vec<_> = (0..30).map(|i| car(i * 16, 6.0, 4.5, 4.0, 0.0, 0.0)).collect();
        assert!(run(&s).iter().all(|&m| m == (0.0, 0.0)), "{:?}", run(&s));
    }

    #[test]
    fn an_impact_pulses_both_and_fades() {
        let mut s: Vec<_> = (0..5).map(|i| car(i * 16, 25.0, 25.0, 0.0, 0.0, 0.0)).collect();
        s.push(car(80, 5.0, 5.0, 0.0, 0.0, 0.0));
        s.push(car(400, 5.0, 5.0, 0.0, 0.0, 0.0));
        let out = run(&s);
        let hit = out[5];
        assert!(hit.0 > 0.5 && hit.1 > 0.5, "{hit:?}");
        assert_eq!(out[6], (0.0, 0.0), "faded after 250 ms");
    }

    #[test]
    fn gain_zero_silences_and_weak_levels_are_cut() {
        let c = Config { gain: 0.0, ..Config::with_gain(1.0) };
        assert_eq!(shape(0.5, &c), 0.0);
        let c = Config::with_gain(1.0);
        assert_eq!(shape(0.01, &c), 0.0);
        assert_eq!(shape(0.03, &c), 0.08, "raised to the floor");
        assert_eq!(shape(2.0, &c), 1.0);
    }

    fn car_in_air(ms: u64, speed: f32, vertical: f32) -> Sample {
        Sample { airborne: true, local: [0.0, speed, vertical], ..car(ms, speed, speed, 0.0, 0.0, 0.0) }
    }

    /// The peak of each trigger over `samples`.
    fn peak(samples: &[Sample]) -> (f32, f32) {
        run(samples).into_iter().fold((0.0f32, 0.0f32), |(l, r), (a, b)| (l.max(a), r.max(b)))
    }

    #[test]
    fn each_case_works_its_own_trigger() {
        // Full gas from 1.2 m/s, gaining 0.1 m/s per 16 ms reading (in the first gear): wheel spin.
        let launch: Vec<_> =
            (0..30).map(|i| car(i * 16, 1.2 + i as f32 * 0.1, 1.2 + i as f32 * 0.1, 0.0, 1.0, 0.0)).collect();
        // Gear 2 to 3 at 12 m/s, on light gas (below the launch's).
        let shift: Vec<_> = (0..6).map(|i| car(i * 16, 11.0 + i as f32 * 0.4, 11.0 + i as f32 * 0.4, 0.0, 0.5, 0.0)).collect();
        let damage: Vec<_> =
            (0..30).map(|i| Sample { engine_health: 0.1, ..car(i * 16, 10.0, 10.0, 0.0, 0.5, 0.0) }).collect();
        let mut landing: Vec<_> = (0..5).map(|i| car_in_air(i * 16, 20.0, -12.0)).collect();
        landing.push(car(80, 20.0, 20.0, 0.0, 0.0, 0.0));
        for (what, samples, left, right) in [
            ("launch", &launch, false, true),
            ("shift", &shift, false, true),
            ("damage", &damage, false, true),
            ("landing", &landing, true, true),
        ] {
            let on = peak(samples);
            assert_eq!((on.0 > 0.0, on.1 > 0.0), (left, right), "{what}: {on:?}");
        }
    }

    /// The title runs its scripts several times a frame, on more than one thread.
    #[test]
    fn script_updates_of_one_moment_are_one_reading() {
        let last = AtomicU64::new(0);
        assert!(is_own_reading(&last, 100));
        assert!(!is_own_reading(&last, 100) && !is_own_reading(&last, 100 + APART_MS - 1));
        assert!(is_own_reading(&last, 100 + APART_MS));
        assert!(!is_own_reading(&last, 50), "a thread that looked at the clock earlier");
    }

    #[test]
    fn levels_rest_once_no_reading_renews_them() {
        VEHICLE_LT.store(0.5f32.to_bits(), Ordering::Relaxed);
        VEHICLE_RT.store(0.25f32.to_bits(), Ordering::Relaxed);
        VEHICLE_AT.store(1000, Ordering::Relaxed);
        assert_eq!(vehicle_levels(1000 + STALE_MS - 1), (0.5, 0.25));
        assert_eq!(vehicle_levels(1000 + STALE_MS), (0.0, 0.0));
    }

    #[test]
    fn the_strength_is_one_unless_a_number_says_otherwise() {
        assert_eq!([None, Some("1"), Some("on")].map(strength_of), [1.0; 3]);
        assert_eq!([Some("0"), Some("0.5"), Some("9"), Some("NaN")].map(strength_of), [0.0, 0.5, 2.0, 1.0]);
    }

    /// With the wheels read, their slip decides and the body's speed does not.
    #[test]
    fn the_wheels_slip_goes_before_the_bodys_speed() {
        let with = |slip: wheels::Slip, throttle: f32, brake: f32| -> Vec<Sample> {
            (0..60)
                .map(|i| Sample {
                    slip: Some(slip),
                    // Gains speed as a launch does and slides as a drift does, to the body.
                    ..car(i * 16, 10.0 + i as f32 * 0.03, 10.0 + i as f32 * 0.03, 8.0, throttle, brake)
                })
                .collect()
        };
        let grip = wheels::Slip::default();
        assert_eq!(peak(&with(grip, 1.0, 0.0)), (0.0, 0.0));
        let spin = with(wheels::Slip { drive: 0.8, ..grip }, 1.0, 0.0);
        let slide = with(wheels::Slip { side: 0.8, ..grip }, 0.3, 0.0);
        let lock = with(wheels::Slip { brake: 1.0, ..grip }, 0.0, 1.0);
        for (samples, right) in [(&spin, true), (&slide, true), (&lock, false)] {
            let (l, r) = peak(samples);
            assert!(if right { r > 0.15 && l == 0.0 } else { l > 0.25 && r == 0.0 }, "{l} {r}");
        }
    }

    #[test]
    fn the_test_cycle_covers_every_motor() {
        assert_eq!(test_levels(0), (0.0, 0.0, 1.0, 0.0));
        assert_eq!(test_levels(2_500), (0.0, 0.0, 0.0, 1.0));
        assert_eq!(test_levels(9_000), (1.0, 1.0, 1.0, 1.0));
        assert_eq!(test_levels(11_000), (0.0, 0.0, 0.0, 0.0));
    }
}
