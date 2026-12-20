//! `LARP_FRAME_WARP` (ours, off by default; BUILD-FRAME-WARP-12DEC.md, plan
//! RESEARCH-REFLEX2-FRAME-WARP-12DEC.md section 4): our own late,
//! rotation-only re-projection of the shown picture to the newest mouse
//! look (NVIDIA's Frame Warp runtime is not on this PC; nothing of it is
//! used). This module is the switch, the per-present aim from the mouse
//! ledger (`larp-hle` `mouselook`, keyed by `crate::reflex::tick`), the
//! figures and the lines; the warp pass itself is `crate::host::warp`.
//!
//! - Unset / `0` / `off`: nothing. One cached load at the present, one at
//!   each run of the title's look; no ledger, no source registered, no
//!   object made.
//! - `report`: at every present the title's frame goes through the host's
//!   composition, the turn a warp would apply (the looks of the ticks after
//!   the frame's, plus the counts still pending) is worked out: warp angle
//!   in pixels at 2560x1440, the age of the frame's own look (what a warp at
//!   the present would save), the share of the picture's edge a warp would
//!   leave uncovered. No card work, no picture change. 5 s line, exit line.
//! - `verify`: report, plus the warp pass run into a target of ours that is
//!   never shown (its own list, card time under "layer: frame warp (verify,
//!   never shown)" with `LARP_CARD_TIMES`), aimed again late through the
//!   gate (`LARP_FRAME_WARP_GATE=0`: aimed at recording only). Must-be-zero
//!   counters below. Runs with frame generation on too (nothing is shown).
//! - `1`: live, PICTURE-CHANGING (the owner turns it on): the warped picture
//!   is what the present's copy puts in the back buffer; the HUD planes and
//!   the layer's panel go over it un-warped. Refused (old picture, counted,
//!   one WARN) while frame generation is on: see `crate::host::warp`.
//! - `ngx` (live, PICTURE-CHANGING, Route B) and `ngx-verify` (never shown):
//!   as `1` / `verify`, but the warp is NVIDIA's runtime (NGX feature 15,
//!   `nvngx_latewarp.dll`, owner-supplied) through the NGX core the layer
//!   already initialised for DLSS (`crate::dlss`), with the frame's depth
//!   copy and the drawn and the newest camera. The DLL is looked for only in
//!   the layer's own NGX model folders (`LARP_DLSS_PATH`, Streamline's
//!   folder), its file version checked (310.7 or newer) before NGX is asked
//!   to make the feature; never loaded or copied by us. Absent, too old, or
//!   refused: one WARN and the mode falls back to our own warp's rules
//!   (`ngx` acts as `1`, `ngx-verify` as `verify`). A frame without depth or
//!   camera is warped by our own pass (counted).
//!
//! Mouse only: a pad's look is not in the ledger and gets no turn.
//!
//! With frame generation (BUILD-FRAME-WARP-FG-13DEC.md, ported from larp
//! frontier, which took it from VODKA v0.6.3; GPL, see the port section):
//! - `LARP_FRAME_WARP_WITH_FG=1` (off by default; unset: the refusal above,
//!   exactly): in `1` / `ngx` the RENDERED frame is warped at the present
//!   with DLSS frame generation on, and the warped picture is also written
//!   over the HUD-less colour Streamline was tagged with (that tag is then
//!   kept until the present), so DLSS-G finds the HUD where it is shown.
//!   The generated frames are not warped one by one. The HUD planes go over
//!   the warped picture un-warped; a present without a separate HUD plane is
//!   not warped live (its HUD would move).
//! - In every mode the ledger's turn now goes through frontier's limits
//!   (`PoseTracker::predict`): a trust gate (the camera must be seen to
//!   follow the look), a scale on foot in third person
//!   (`LARP_FRAME_WARP_THIRD`, 0.35) and in a vehicle
//!   (`LARP_FRAME_WARP_VEHICLE`, 0: no warp while driving), a radial clamp
//!   (`LARP_FRAME_WARP_MAX_DEG`, 1.9 degrees, times frontier's profile,
//!   frame-time budget and zoom), smoothing, and no warp under
//!   `LARP_FRAME_WARP_MIN_DEG` (0.02 degrees). Skip reasons are counted.

use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

/// The switch's modes.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    Off,
    Report,
    Verify,
    Live,
    /// NVIDIA's runtime, never shown / live.
    NgxVerify,
    Ngx,
}

/// The warped picture is shown (`1`, `ngx`).
pub(crate) fn live() -> bool {
    matches!(mode(), Mode::Live | Mode::Ngx)
}

/// NVIDIA's runtime is asked for (`ngx`, `ngx-verify`).
pub(crate) fn ngx_asked() -> bool {
    matches!(mode(), Mode::Ngx | Mode::NgxVerify)
}

/// The frame's depth copy is wanted at the present (`crate::dlssfg`
/// copies it at the upscaler dispatch with frame generation off too).
pub(crate) fn wants_depth() -> bool {
    ngx_asked()
}

static MODE: OnceLock<Mode> = OnceLock::new();

/// The mode (`LARP_FRAME_WARP`), read once.
#[inline]
pub fn mode() -> Mode {
    *MODE.get_or_init(read_switch)
}

/// Any mode is set (the ledger runs).
#[inline]
pub fn on() -> bool {
    mode() != Mode::Off
}

/// Visix: the `reflex2` setting at start (settings file, F10, launcher). Read once, at the first look at the
/// mode; a later change takes effect at the next start.
static ASKED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The `reflex2` setting's value (`larp-hle` settings).
pub fn ask(on: bool) {
    ASKED.store(on, std::sync::atomic::Ordering::Relaxed);
}

#[cold]
fn read_switch() -> Mode {
    let mut text = std::env::var("LARP_FRAME_WARP").unwrap_or_default().trim().to_ascii_lowercase();
    // Visix: the `reflex2` setting (`LARP_REFLEX2=on`) asks for NVIDIA's warp, live (`ngx`), when
    // `LARP_FRAME_WARP` itself is not set.
    if text.is_empty()
        && (ASKED.load(std::sync::atomic::Ordering::Relaxed)
            || std::env::var("LARP_REFLEX2").is_ok_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "on")))
    {
        text = "ngx".to_owned();
    }
    let mode = match text.as_str() {
        "" | "0" | "off" => return Mode::Off,
        "report" => Mode::Report,
        "verify" => Mode::Verify,
        "1" | "on" | "live" => Mode::Live,
        "ngx" => Mode::Ngx,
        "ngx-verify" => Mode::NgxVerify,
        other => {
            tracing::warn!(value = other, "LARP_FRAME_WARP: not a mode (report, verify, 1, ngx-verify, ngx); off");
            return Mode::Off;
        }
    };
    let _ = at_exit as fn();
    tracing::info!(
        mode = ?mode,
        gate = gate_on(),
        "LARP_FRAME_WARP: our own rotation-only late warp to the newest mouse look ({}); mouse only",
        match mode {
            Mode::Report => "report: the mouse ledger and the warp each present would get; no card work, no picture change",
            Mode::Verify => "verify: the warp runs into a target that is never shown; picture unchanged",
            Mode::NgxVerify => "ngx-verify: NVIDIA's runtime (NGX feature 15) warps into a target that is never shown; picture unchanged",
            Mode::Ngx => "LIVE with NVIDIA's runtime (NGX feature 15): the warped picture is shown; refused while frame generation is on unless LARP_FRAME_WARP_WITH_FG=1",
            _ => "LIVE: the warped picture is shown (picture changes at the edges on fast turns); refused while frame generation is on unless LARP_FRAME_WARP_WITH_FG=1",
        }
    );
    tracing::info!(
        vehicle = vehicle_scale(),
        third = third_scale(),
        max_deg = max_deg(),
        min_deg = min_deg(),
        with_fg = with_fg(),
        "LARP_FRAME_WARP: frontier's limits (LARP_FRAME_WARP_VEHICLE / _THIRD / _MAX_DEG / _MIN_DEG); a vehicle scale \
         of 0 means no warp while driving"
    );
    mode
}

/// `LARP_FRAME_WARP_WITH_FG=1` (off by default): in the live modes the
/// rendered frame is warped with DLSS frame generation on (frontier's
/// form, `crate::host::warp`); unset, live is refused while frame
/// generation is on, as before.
pub(crate) fn with_fg() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("LARP_FRAME_WARP_WITH_FG").is_ok_and(|v| matches!(v.trim(), "1" | "on")))
}

/// Live, and live with frame generation too (`crate::dlssfg` keeps the
/// HUD-less tag for the warp). Unset: one cached load (`live` false).
#[inline]
pub(crate) fn with_fg_live() -> bool {
    live() && with_fg()
}

/// A switch of 0 to 1 (else `default`).
fn unit_switch(name: &str, default: f64) -> f64 {
    std::env::var(name).ok().and_then(|v| v.trim().parse::<f64>().ok()).filter(|v| (0.0..=1.0).contains(v)).unwrap_or(default)
}

/// `LARP_FRAME_WARP_VEHICLE` (0 to 1, default 0; frontier: "0.4 still
/// juddered driving"): how much of the warp is kept in a vehicle. 0: none.
pub(crate) fn vehicle_scale() -> f64 {
    static S: OnceLock<f64> = OnceLock::new();
    *S.get_or_init(|| unit_switch("LARP_FRAME_WARP_VEHICLE", 0.0))
}

/// `LARP_FRAME_WARP_THIRD` (0 to 1, default 0.35; frontier: the full warp
/// "opened gaps along his outline"): how much is kept on foot in third
/// person (this build has no first-person mode: on foot is third person).
pub(crate) fn third_scale() -> f64 {
    static S: OnceLock<f64> = OnceLock::new();
    *S.get_or_init(|| unit_switch("LARP_FRAME_WARP_THIRD", 0.35))
}

/// `LARP_FRAME_WARP_MAX_DEG` (0.5 to 15, default 1.9: under the NVIDIA
/// runtime's 2.0 degree single-pass kernel): the radial clamp before
/// frontier's profile, frame-time budget and zoom factors.
pub(crate) fn max_deg() -> f64 {
    static S: OnceLock<f64> = OnceLock::new();
    *S.get_or_init(|| {
        std::env::var("LARP_FRAME_WARP_MAX_DEG")
            .ok()
            .and_then(|v| v.trim().parse::<f64>().ok())
            .filter(|v| v.is_finite())
            .map_or(1.9, |v| v.clamp(0.5, 15.0))
    })
}

/// `LARP_FRAME_WARP_MIN_DEG` (0 to 1, default 0.02): a shaped turn under it
/// is not warped (frontier's fixed 0.02).
pub(crate) fn min_deg() -> f64 {
    static S: OnceLock<f64> = OnceLock::new();
    *S.get_or_init(|| {
        std::env::var("LARP_FRAME_WARP_MIN_DEG")
            .ok()
            .and_then(|v| v.trim().parse::<f64>().ok())
            .filter(|v| v.is_finite())
            .map_or(0.02, |v| v.clamp(0.0, 1.0))
    })
}

/// `LARP_FRAME_WARP_GATE` (unset: on): in verify and live the warp's aim is
/// written again when the card has run the title's frame (`0`: aimed when
/// the warp is recorded only).
pub(crate) fn gate_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("LARP_FRAME_WARP_GATE").map_or(true, |v| v.trim() != "0"))
}

// ------------------------------------------------------------- the mouse

/// What the mouse ledger says at a present.
#[derive(Clone, Copy, Debug, Default)]
pub struct Sample {
    /// Why the mouse is not the look's now (no turn): `None` when it is.
    pub idle: Option<&'static str>,
    /// The ledger holds the look of the frame's tick and every tick after.
    pub keyed: bool,
    /// The turn since the frame's look, radians as the title's look adds
    /// them (heading counterclockwise seen from above, pitch up): the looks
    /// of the later ticks plus the counts still pending.
    pub heading: f32,
    pub pitch: f32,
    /// What the frame's own tick's look took (heading, radians).
    pub own_heading: f32,
    /// And its pitch (radians, up).
    pub own_pitch: f32,
    /// The local player sits in a vehicle (`mouselook::in_vehicle`, ported
    /// from frontier's `vehicle::seat`): frontier's vehicle scale applies.
    pub vehicle: bool,
    /// Microseconds from the frame's look to now (0 unkeyed).
    pub age_us: u64,
    /// Later ticks the ledger holds (how far the simulation ran ahead).
    pub ahead: u32,
}

static SOURCE: OnceLock<fn(u64) -> Sample> = OnceLock::new();

/// Sets the mouse ledger (`larp-hle` `mouselook`, the first time its look
/// runs with the switch set): for a frame (its Reflex tick), the turn since.
pub fn set_mouse_source(source: fn(u64) -> Sample) {
    let _ = SOURCE.set(source);
}

// ------------------------------------------------------------- the camera

/// The camera of the newest upscaler dispatch (`crate::dlssfg::dispatched`).
#[derive(Clone, Copy)]
struct Lens {
    /// Vertical field of view, radians.
    fov: f32,
    /// The world's up (Z) in the camera's axes (x right, y up, z forward).
    up: [f32; 3],
    /// The camera's heading (its forward's angle in the world's XY plane)
    /// now and at the dispatch before, for the camera-to-ledger gain.
    heading: Option<f32>,
    before: Option<f32>,
    /// A new dispatch since the last present.
    fresh: bool,
    /// The dispatch's camera (frontier's limits: the camera seen to follow
    /// the look, the orbit) and the looks consumed by then.
    pose: Option<Pose>,
    consumed: ConsumedInput,
}

static LENS: Mutex<Option<Lens>> = Mutex::new(None);

/// The title's upscaler dispatch (`crate::dlssfg::dispatched`, whatever
/// frame generation does): its vertical field of view (radians) and the
/// camera of the viewport record, where the build has the hook.
pub(crate) fn dispatched(fov: f32, camera: Option<crate::dlssfg::Camera>) {
    if !(fov.is_finite() && fov > 0.05 && fov < 3.0) {
        return;
    }
    let mut up = [0.0, 1.0, 0.0];
    let mut heading = None;
    if let Some(c) = camera {
        let [right, upr, back] = [c.matrix[0], c.matrix[1], c.matrix[2]];
        let a = [right[2], upr[2], -back[2]];
        let len = (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt();
        if len.is_finite() && len > 0.5 {
            up = [a[0] / len, a[1] / len, a[2] / len];
        }
        let (fx, fy) = (-back[0], -back[1]);
        if (fx * fx + fy * fy).sqrt() > 1e-3 {
            heading = Some(fy.atan2(fx));
        }
    }
    let pose = camera.as_ref().and_then(pose_of);
    let consumed = snapshot_consumed();
    let mut lens = LENS.lock().unwrap_or_else(|e| e.into_inner());
    let before = lens.as_ref().and_then(|l| l.heading);
    *lens = Some(Lens { fov, up, heading, before, fresh: true, pose, consumed });
}

// ------------------------------------------------------------- the aim

/// The most a warp turns: a larger turn is cut (no warp that frame).
const CUT_RAD: f32 = 10.0 * std::f32::consts::PI / 180.0;
/// The field of view used for the figures when no dispatch gave one.
const FOV_GUESS: f32 = 50.0 * std::f32::consts::PI / 180.0;
/// The picture size the pixel figures are given at.
const FIG_SIZE: [f32; 2] = [2560.0, 1440.0];

/// The warp pass's constants (`crate::host::warp`'s shader, 64 bytes):
/// the columns of the 3x3 that turns a direction of the warped camera into
/// the camera the picture was drawn with, then the lens (tan of half the
/// horizontal and vertical field of view).
pub(crate) type Constants = [[f32; 4]; 4];

/// What a present's warp would be.
pub(crate) struct Planned {
    pub constants: Constants,
    /// The field of view came from a dispatch (else guessed: no live warp).
    pub fov_known: bool,
    /// The checked and shaped turn (radians; 0 where held or skipped), for
    /// NVIDIA's matrices.
    pub heading: f32,
    pub pitch: f32,
    /// The orbit radius inferred from the cameras (frontier's `Orbit`; 0
    /// unknown), for NVIDIA's target camera (our own pass turns only).
    pub radius: f64,
    /// No turn to warp this present (held, skipped or still): live sends
    /// no pass (the picture is the same), verify still runs the copy.
    pub still: bool,
}

/// The rotation by `angle` about the unit axis `a`, in the camera's axes
/// (x right, y up, z forward): Rodrigues' form, columns.
fn rotation(a: [f32; 3], angle: f32) -> [[f32; 3]; 3] {
    let (s, c) = angle.sin_cos();
    let t = 1.0 - c;
    let [x, y, z] = a;
    // Row-major m[r][c] of c I + s [a]x + t a a^T.
    [
        [c + t * x * x, t * x * y - s * z, t * x * z + s * y],
        [t * x * y + s * z, c + t * y * y, t * y * z - s * x],
        [t * x * z - s * y, t * y * z + s * x, c + t * z * z],
    ]
}

fn mul(a: [[f32; 3]; 3], b: [[f32; 3]; 3]) -> [[f32; 3]; 3] {
    let mut m = [[0.0; 3]; 3];
    for r in 0..3 {
        for c in 0..3 {
            m[r][c] = a[r][0] * b[0][c] + a[r][1] * b[1][c] + a[r][2] * b[2][c];
        }
    }
    m
}

/// The constants for a turn of `heading`, `pitch` (radians, as the title's
/// look adds them) on a picture of `size`: the warped camera is the drawn
/// one pitched about its own right, then turned about the world's up.
/// (The axes are left-handed, so a turn to the left, heading up, is the
/// negative angle in Rodrigues' form, and so is a pitch up.)
fn constants(heading: f32, pitch: f32, lens: &Lens, size: [u32; 2]) -> Constants {
    let q = mul(rotation(lens.up, -heading), rotation([1.0, 0.0, 0.0], -pitch));
    let aspect = size[0].max(1) as f32 / size[1].max(1) as f32;
    let ty = (lens.fov * 0.5).tan();
    [
        [q[0][0], q[1][0], q[2][0], 0.0],
        [q[0][1], q[1][1], q[2][1], 0.0],
        [q[0][2], q[1][2], q[2][2], 0.0],
        [ty * aspect, ty, 0.0, 0.0],
    ]
}

/// The identity warp (a copy, exact at pixel centres).
fn still(lens: &Lens, size: [u32; 2]) -> Constants {
    constants(0.0, 0.0, lens, size)
}

/// Where the warp samples for the output point `uv` (0..1), as the shader
/// works it out; `None` behind the drawn camera.
fn source_uv(k: &Constants, uv: [f32; 2]) -> Option<[f32; 2]> {
    let (tx, ty) = (k[3][0], k[3][1]);
    let d = [(uv[0] * 2.0 - 1.0) * tx, (1.0 - uv[1] * 2.0) * ty, 1.0];
    let s = [0, 1, 2].map(|r| k[0][r] * d[0] + k[1][r] * d[1] + k[2][r] * d[2]);
    if s[2] <= 1e-4 {
        return None;
    }
    let (x, y) = (s[0] / (s[2] * tx), s[1] / (s[2] * ty));
    Some([x * 0.5 + 0.5, 0.5 - y * 0.5])
}

/// The share of the output (0..1) that samples outside the drawn picture:
/// the strips the edge fill (clamp to the nearest edge pixel) makes up.
fn uncovered(k: &Constants) -> f32 {
    const W: usize = 32;
    const H: usize = 18;
    let mut out = 0;
    for j in 0..H {
        for i in 0..W {
            let uv = [(i as f32 + 0.5) / W as f32, (j as f32 + 0.5) / H as f32];
            match source_uv(k, uv) {
                Some([u, v]) if (0.0..=1.0).contains(&u) && (0.0..=1.0).contains(&v) => {}
                _ => out += 1,
            }
        }
    }
    out as f32 / (W * H) as f32
}

/// The warp's size in pixels of a 2560x1440 picture at the centre.
fn pixels(heading: f32, pitch: f32, fov: f32) -> f32 {
    let ty = (fov * 0.5).tan();
    let tx = ty * FIG_SIZE[0] / FIG_SIZE[1];
    let px = heading.abs().min(1.5).tan() * (FIG_SIZE[0] * 0.5) / tx;
    let py = pitch.abs().min(1.5).tan() * (FIG_SIZE[1] * 0.5) / ty;
    (px * px + py * py).sqrt()
}

/// The checked turn for `frame` and how it stands.
struct Turn {
    heading: f32,
    pitch: f32,
    sample: Sample,
    /// 0 a warp, else the counter it was not: `C_IDLE`, `C_NO_KEY`,
    /// `Z_STALE`, `Z_NAN`, `Z_CUT`, `C_NO_SOURCE`.
    held: usize,
    /// A made-up turn (`LARP_FRAME_WARP_SELFTEST`): not shaped.
    selftest: bool,
}

fn turn(frame: u64) -> Turn {
    let Some(source) = SOURCE.get() else {
        return Turn { heading: 0.0, pitch: 0.0, sample: Sample::default(), held: C_NO_SOURCE, selftest: false };
    };
    let sample = source(frame);
    let held = if sample.idle.is_some() {
        C_IDLE
    } else if frame == 0 {
        C_NO_KEY
    } else if !sample.keyed {
        Z_STALE
    } else if !(sample.heading.is_finite() && sample.pitch.is_finite()) {
        Z_NAN
    } else if sample.heading.abs() > CUT_RAD || sample.pitch.abs() > CUT_RAD {
        Z_CUT
    } else {
        0
    };
    // `LARP_FRAME_WARP_SELFTEST=<degrees>` (verify modes only; never shown):
    // where the mouse gives no turn, a made-up one swinging +-degrees every
    // 2 s, so a flight without the mouse still has warps that move.
    if matches!(held, C_IDLE | C_NO_KEY | C_NO_SOURCE)
        && let Some(degrees) = selftest()
    {
        static START: OnceLock<Instant> = OnceLock::new();
        let phase = START.get_or_init(Instant::now).elapsed().as_secs_f32() * std::f32::consts::PI;
        count(C_SELFTEST);
        return Turn { heading: degrees.to_radians() * phase.sin(), pitch: 0.0, sample, held: 0, selftest: true };
    }
    if held != 0 {
        return Turn { heading: 0.0, pitch: 0.0, sample, held, selftest: false };
    }
    Turn { heading: sample.heading, pitch: sample.pitch, sample, held, selftest: false }
}

fn selftest() -> Option<f32> {
    static DEG: OnceLock<Option<f32>> = OnceLock::new();
    *DEG.get_or_init(|| {
        let degrees = std::env::var("LARP_FRAME_WARP_SELFTEST").ok()?.trim().parse::<f32>().ok()?;
        if live() {
            tracing::warn!("LARP_FRAME_WARP_SELFTEST is for verify / ngx-verify only (nothing shown); ignored in live");
            return None;
        }
        (degrees.is_finite() && degrees > 0.0).then_some(degrees.min(5.0))
    })
}

fn lens_now() -> (Lens, bool) {
    let mut lens = LENS.lock().unwrap_or_else(|e| e.into_inner());
    match lens.as_mut() {
        Some(l) => {
            let now = *l;
            l.fresh = false;
            (now, true)
        }
        None => (guessed_lens(), false),
    }
}

fn guessed_lens() -> Lens {
    Lens {
        fov: FOV_GUESS,
        up: [0.0, 1.0, 0.0],
        heading: None,
        before: None,
        fresh: false,
        pose: None,
        consumed: ConsumedInput::default(),
    }
}

/// The ledger's turn through frontier's limits (`PoseTracker::predict`):
/// heading, pitch (radians as the look adds them), the orbit radius and
/// the skip counter (0: a warp, or still).
struct Shape {
    heading: f32,
    pitch: f32,
    radius: f64,
    skip: usize,
}

fn shape(t: &Turn, lens: &Lens) -> Shape {
    let none = |skip| Shape { heading: 0.0, pitch: 0.0, radius: 0.0, skip };
    if t.held != 0 {
        // The look is not the mouse's (or no key): pairs across it start anew.
        if t.sample.idle.is_some() {
            GENERATION.fetch_add(1, Relaxed);
        }
        return none(0);
    }
    if t.selftest {
        return Shape { heading: t.heading, pitch: t.pitch, radius: 0.0, skip: 0 };
    }
    let fresh = if lens.fresh { lens.pose.map(|p| (p, lens.consumed)) } else { None };
    let mut tracker = pose();
    let pred = tracker.predict(fresh, [-f64::from(t.heading), f64::from(t.pitch)], t.sample.vehicle, now_ns());
    drop(tracker);
    if pred.trusted {
        count(C_TRUSTED);
    }
    let still = t.heading == 0.0 && t.pitch == 0.0;
    let deg = pred.turn[0].hypot(pred.turn[1]).to_degrees();
    let skip = if pred.reset {
        C_SKIP_RESET
    } else if still {
        0
    } else if t.sample.vehicle && vehicle_scale() == 0.0 {
        C_SKIP_VEHICLE
    } else if pred.no_camera || !pred.trusted {
        C_SKIP_UNTRUSTED
    } else if !(deg >= min_deg()) {
        C_SKIP_SMALL
    } else {
        0
    };
    if skip != 0 || still {
        pose().last.active = false;
        return none(skip);
    }
    Shape { heading: -pred.turn[0] as f32, pitch: pred.turn[1] as f32, radius: pred.radius, skip: 0 }
}

/// At the present of `frame` (its Reflex tick) of a picture of `size`, in
/// every mode: the ledger's turn, the figures, the 5 s line; what the warp
/// would be.
pub(crate) fn present(frame: u64, size: [u32; 2]) -> Planned {
    let t = turn(frame);
    let (lens, fov_known) = lens_now();
    let shaped = shape(&t, &lens);
    let (heading, pitch) = (shaped.heading, shaped.pitch);
    let k = constants(heading, pitch, &lens, size);
    let k = if k.iter().flatten().all(|v| v.is_finite()) {
        k
    } else {
        count(Z_NAN);
        still(&lens, size)
    };
    let mut guard = stats();
    let s = &mut *guard;
    s.add(C_PRESENTS, 1);
    if !fov_known {
        s.add(C_FOV_GUESSED, 1);
    }
    if t.sample.keyed {
        s.add(C_KEYED, 1);
    }
    if t.sample.vehicle {
        s.add(C_VEHICLE, 1);
    }
    if t.held != 0 {
        s.add(t.held, 1);
    }
    if shaped.skip != 0 {
        s.add(shaped.skip, 1);
    }
    if t.held == 0 && !t.selftest && (t.heading != 0.0 || t.pitch != 0.0) {
        let raw = (t.heading * t.heading + t.pitch * t.pitch).sqrt().to_degrees();
        for w in [&mut s.window, &mut s.run] {
            w.raw_n += 1;
            w.raw_sum += f64::from(raw);
            w.raw_max = w.raw_max.max(raw);
        }
    }
    let moving = t.held == 0 && shaped.skip == 0 && (heading != 0.0 || pitch != 0.0);
    if moving {
        s.add(C_MOVING, 1);
        let px = pixels(heading, pitch, lens.fov);
        let deg = (heading * heading + pitch * pitch).sqrt().to_degrees();
        let saved = t.sample.age_us as f32 / 1000.0;
        let edge = uncovered(&k) * 100.0;
        for w in [&mut s.window, &mut s.run] {
            w.px.add(px);
            w.saved.add(saved);
            w.edge.add(edge);
            w.deg_sum += f64::from(deg);
            w.deg_max = w.deg_max.max(deg);
            w.ahead_sum += u64::from(t.sample.ahead);
        }
    }
    // The camera-to-ledger gain (as the vodka add-on checks degrees per
    // count against the title's cameras): the camera's heading change at
    // the newest dispatch against what the frame's own look took. A car's
    // own turning is in the camera's change too: information only.
    if lens.fresh
        && t.sample.keyed
        && t.sample.own_heading.abs() > 5e-4
        && let (Some(now), Some(before)) = (lens.heading, lens.before)
    {
        let mut d = now - before;
        while d > std::f32::consts::PI {
            d -= std::f32::consts::TAU;
        }
        while d < -std::f32::consts::PI {
            d += std::f32::consts::TAU;
        }
        let p = f64::from(t.sample.own_heading);
        s.gain.0 += f64::from(d) * p;
        s.gain.1 += p * p;
        s.gain.2 += 1;
    }
    s.line_due();
    Planned { constants: k, fov_known, heading, pitch, radius: shaped.radius, still: !moving }
}

// ------------------------------------------------------------- NVIDIA's runtime

/// The frame's drawn camera for NVIDIA's runtime (`ngx`): the title's
/// viewport record of its dispatch and whether its depth is inverted.
#[derive(Clone, Copy)]
pub(crate) struct Drawn {
    pub camera: crate::dlssfg::Camera,
    pub depth_inverted: bool,
}

type M4 = [[f64; 4]; 4];

fn mul4(a: &M4, b: &M4) -> M4 {
    let mut out = [[0.0; 4]; 4];
    for (i, row) in out.iter_mut().enumerate() {
        for (j, v) in row.iter_mut().enumerate() {
            *v = (0..4).map(|k| a[i][k] * b[k][j]).sum();
        }
    }
    out
}

/// What NVIDIA's runtime is given (row vectors, `clip = world * W2V * V2C`,
/// left-handed: the camera looks down +Z): the newest camera's two
/// matrices, the drawn camera's two, and the 32 floats of
/// `Latewarp.MatrixBuffer` (newest clip to drawn clip, and its inverse).
pub(crate) struct NgxMatrices {
    pub target_w2v: [[f32; 4]; 4],
    pub target_v2c: [[f32; 4]; 4],
    pub drawn_w2v: [[f32; 4]; 4],
    pub drawn_v2c: [[f32; 4]; 4],
    pub buffer: [f32; 32],
}

/// NVIDIA's matrices for the drawn camera `d` turned by `heading`, `pitch`
/// (radians as the title's look adds them; the same rotation as our
/// pass's) about a pivot `radius` behind it (frontier's `orbit_view`; 0: in
/// place); `None` if the record is not a camera (axes not of length one
/// and square, planes or field of view out of range).
pub(crate) fn ngx_matrices(d: &Drawn, heading: f32, pitch: f32, radius: f64) -> Option<NgxMatrices> {
    let m = d.camera.matrix;
    let axis = |i: usize| [f64::from(m[i][0]), f64::from(m[i][1]), f64::from(m[i][2])];
    let (right, up, back, at) = (axis(0), axis(1), axis(2), axis(3));
    let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    if ![right, up, back, at].iter().flatten().all(|v| v.is_finite()) {
        return None;
    }
    let unit = |a: [f64; 3]| (dot(a, a) - 1.0).abs() < 0.02;
    if !(unit(right) && unit(up) && unit(back) && dot(right, up).abs() < 0.02 && dot(up, back).abs() < 0.02) {
        return None;
    }
    let c = &d.camera;
    let (near, far) = (f64::from(c.near.min(c.far)), f64::from(c.near.max(c.far)));
    let fov = f64::from(c.fov_degrees).to_radians();
    let aspect = f64::from(c.aspect);
    if !(near > 0.0 && far > near && far.is_finite() && fov > 0.01 && fov < 3.1 && aspect > 0.1 && aspect < 10.0) {
        return None;
    }
    // The newest camera: frontier's `orbit_view` (turned about the world's
    // up, Z, then pitched about its own right, the pivot `radius` behind it
    // kept where it is, the move at most 5 cm). Yaw to the right is the
    // negative of the look's heading.
    let drawn_pose = Pose::of_axes(right, up, back, at, fov);
    let t = orbit_view(&drawn_pose, -f64::from(heading), f64::from(pitch), radius.max(0.0));
    let row = |i: usize| [t.to_world[i][0], t.to_world[i][1], t.to_world[i][2]];
    let (t_right, t_up, t_back, t_at) = (row(0), row(1), row(2), row(3));
    // Right-handed (looks down -Z) camera to world and back, as the record has it.
    let to_world = |r: [f64; 3], u: [f64; 3], b: [f64; 3], at: [f64; 3]| -> M4 {
        [[r[0], r[1], r[2], 0.0], [u[0], u[1], u[2], 0.0], [b[0], b[1], b[2], 0.0], [at[0], at[1], at[2], 1.0]]
    };
    let from_world = |r: [f64; 3], u: [f64; 3], b: [f64; 3], at: [f64; 3]| -> M4 {
        [
            [r[0], u[0], b[0], 0.0],
            [r[1], u[1], b[1], 0.0],
            [r[2], u[2], b[2], 0.0],
            [-dot(at, r), -dot(at, u), -dot(at, b), 1.0],
        ]
    };
    let (sx, sy) = (1.0 / ((fov / 2.0).tan() * aspect), 1.0 / (fov / 2.0).tan());
    let (pa, pb) = if d.depth_inverted {
        (near / (far - near), near * far / (far - near))
    } else {
        (far / (near - far), near * far / (near - far))
    };
    let to_clip: M4 = [[sx, 0.0, 0.0, 0.0], [0.0, sy, 0.0, 0.0], [0.0, 0.0, pa, -1.0], [0.0, 0.0, pb, 0.0]];
    let from_clip: M4 = [[1.0 / sx, 0.0, 0.0, 0.0], [0.0, 1.0 / sy, 0.0, 0.0], [0.0, 0.0, 0.0, 1.0 / pb], [0.0, 0.0, -1.0, pa / pb]];
    let (r_to, r_from) = (to_world(right, up, back, at), from_world(right, up, back, at));
    let (t_to, t_from) = (to_world(t_right, t_up, t_back, t_at), from_world(t_right, t_up, t_back, t_at));
    // Newest clip to drawn clip, and back.
    let m = mul4(&mul4(&mul4(&from_clip, &t_to), &r_from), &to_clip);
    let inv = mul4(&mul4(&mul4(&from_clip, &r_to), &t_from), &to_clip);
    // Left-handed: the view's third column and the projection's third row
    // negated (their product, and so every clip position, is unchanged).
    let lh_view = |v: &M4| -> [[f32; 4]; 4] {
        let mut o = v.map(|row| row.map(|x| x as f32));
        for row in &mut o {
            row[2] = -row[2];
        }
        o
    };
    let mut lh_clip = to_clip.map(|row| row.map(|x| x as f32));
    lh_clip[2] = lh_clip[2].map(|x| -x);
    let mut buffer = [0.0f32; 32];
    for r in 0..4 {
        for c in 0..4 {
            buffer[r * 4 + c] = m[r][c] as f32;
            buffer[16 + r * 4 + c] = inv[r][c] as f32;
        }
    }
    if !buffer.iter().all(|v| v.is_finite()) {
        return None;
    }
    Some(NgxMatrices { target_w2v: lh_view(&t_from), target_v2c: lh_clip, drawn_w2v: lh_view(&r_from), drawn_v2c: lh_clip, buffer })
}

/// The gate's late aim for NVIDIA's runtime: the matrix buffer from a
/// fresh ledger read; `None` if the turn is not a warp now.
pub(crate) fn late_ngx(frame: u64, d: &Drawn) -> Option<[f32; 32]> {
    let t = turn(frame);
    let (heading, pitch, radius) = late_turn(&t)?;
    let m = ngx_matrices(d, heading, pitch, radius)?;
    count(C_LATE_AIMS);
    Some(m.buffer)
}

/// The late aim's turn (heading, pitch, radius) for a fresh ledger read
/// `t`: the turn shaped at the present plus the later mouse turn found
/// since, at the same gains, clamped to the same limit (the shaper's state
/// is not stepped by a late aim). `None`: no warp now, or the present's
/// turn was skipped or still (its constants stay).
fn late_turn(t: &Turn) -> Option<(f32, f32, f64)> {
    if t.held != 0 {
        return None;
    }
    if t.selftest {
        return Some((t.heading, t.pitch, 0.0));
    }
    let s = pose().last;
    if !s.active {
        return None;
    }
    let units = [-f64::from(t.heading), f64::from(t.pitch)];
    let turn = if s.mouse { [0, 1].map(|i| s.turn[i] + (units[i] - s.units[i]) * s.scale[i]) } else { s.turn };
    let turn = radial_clamp(turn, s.limit);
    turn.iter().all(|v| v.is_finite()).then(|| (-turn[0] as f32, turn[1] as f32, s.radius))
}

/// The aim again for `frame`, from a fresh ledger read (the gate's late
/// aim, `crate::host::warp`): `None` if the turn is not a warp now (the
/// constants written at recording stay). Counts how much later turning
/// the late read found.
pub(crate) fn late(frame: u64, size: [u32; 2], recorded: &Constants) -> Option<Constants> {
    let t = turn(frame);
    let (heading, pitch, _) = late_turn(&t)?;
    let lens = {
        let lens = LENS.lock().unwrap_or_else(|e| e.into_inner());
        (*lens).unwrap_or_else(guessed_lens)
    };
    let k = constants(heading, pitch, &lens, size);
    if !k.iter().flatten().all(|v| v.is_finite()) {
        count(Z_NAN);
        return None;
    }
    // The extra turn the late read found, in pixels at the centre: the
    // centre's source point moved by the late aim.
    let before = source_uv(recorded, [0.5, 0.5]).unwrap_or([0.5, 0.5]);
    let after = source_uv(&k, [0.5, 0.5]).unwrap_or([0.5, 0.5]);
    let extra = (((after[0] - before[0]) * FIG_SIZE[0]).powi(2) + ((after[1] - before[1]) * FIG_SIZE[1]).powi(2)).sqrt();
    let mut s = stats();
    s.add(C_LATE_AIMS, 1);
    s.window.late_px.add(extra);
    s.run.late_px.add(extra);
    Some(k)
}

/// The gate's figures (`crate::host::warp`'s aimer): how long after the
/// warp was recorded it was aimed (µs), and the aimer's own work from the
/// card reaching the title's frame to the gate's signal (µs).
pub(crate) fn gated(after_record_us: u64, work_us: u64) {
    let mut guard = stats();
    let s = &mut *guard;
    for w in [&mut s.window, &mut s.run] {
        w.aimed_ms.add(after_record_us as f32 / 1000.0);
        w.gate_us.add(work_us as f32);
    }
}

/// The edge share of a warp recorded (verify / live), percent.
pub(crate) fn recorded(k: &Constants) {
    let edge = uncovered(k) * 100.0;
    let mut s = stats();
    s.window.warp_edge.add(edge);
    s.run.warp_edge.add(edge);
}

// ------------------------------------------------------------- figures

pub(crate) const C_PRESENTS: usize = 0;
pub(crate) const C_KEYED: usize = 1;
/// No Reflex tick on the present (Reflex off): no key, no warp.
pub(crate) const C_NO_KEY: usize = 2;
/// The mouse is not the look's (not captured, a menu, the map, the wheel).
pub(crate) const C_IDLE: usize = 3;
pub(crate) const C_MOVING: usize = 4;
pub(crate) const C_FOV_GUESSED: usize = 5;
/// No ledger yet (the title's look has not run with the switch set).
pub(crate) const C_NO_SOURCE: usize = 6;
/// Warp passes recorded and sent (verify, live).
pub(crate) const C_WARPS: usize = 7;
/// Live: warped pictures handed to the present's copy.
pub(crate) const C_SHOWN: usize = 8;
/// Live: refused while frame generation is on (old picture).
pub(crate) const C_REFUSED_FG: usize = 9;
/// Live: refused without a field of view from a dispatch.
pub(crate) const C_REFUSED_NO_FOV: usize = 10;
/// Not warped: the frame is read back at once (a saved or listed frame).
pub(crate) const C_SKIP_READ_NOW: usize = 11;
/// Not warped: presents are not sent ahead (`LARP_GPU_TIMING`).
pub(crate) const C_SKIP_NOT_AHEAD: usize = 12;
pub(crate) const C_LATE_AIMS: usize = 13;
/// Gated warps, and gates not used (no aimer, or the queue refused the wait).
pub(crate) const C_GATED: usize = 14;
pub(crate) const C_UNGATED: usize = 15;
/// Must be zero (verify): a keyed frame missing from the ledger while the
/// mouse is the look's (a cut-scene may raise it: read the run), a NaN turn
/// or matrix, a turn over 10 degrees (cut), a warp recorded for a frame
/// read back at once, a pass not made / not sent, a gate's wait for the
/// title's frame over 20 ms, a live warped picture handed while frame
/// generation was on, a constants slot reused while its last list may run.
pub(crate) const Z_STALE: usize = 16;
pub(crate) const Z_NAN: usize = 17;
pub(crate) const Z_CUT: usize = 18;
pub(crate) const Z_READ_NOW: usize = 19;
pub(crate) const Z_FAILED: usize = 20;
pub(crate) const Z_GATE_TIMEOUT: usize = 21;
pub(crate) const Z_FG_LIVE: usize = 22;
pub(crate) const Z_SLOT_BUSY: usize = 23;
/// `ngx` / `ngx-verify`: NVIDIA's warps recorded; frames our own pass warped
/// instead (no depth copy or no camera for the frame, or the runtime is
/// not there); must be zero: an evaluate NGX refused after the feature was
/// made.
pub(crate) const C_NGX_WARPS: usize = 24;
pub(crate) const C_NGX_FALLBACK: usize = 25;
pub(crate) const Z_NGX_EVAL: usize = 26;
/// Made-up turns (`LARP_FRAME_WARP_SELFTEST`, verify modes).
pub(crate) const C_SELFTEST: usize = 27;
/// Frontier's skip reasons (BUILD-FRAME-WARP-FG-13DEC), a present each:
/// the shaped turn is under `LARP_FRAME_WARP_MIN_DEG`; in a vehicle with
/// `LARP_FRAME_WARP_VEHICLE=0`; the camera is not (yet) seen to follow the
/// look (trust gate; also no camera yet); the shaper started anew (a cut,
/// a jump, a change of field of view or of vehicle, the first camera).
pub(crate) const C_SKIP_SMALL: usize = 28;
pub(crate) const C_SKIP_VEHICLE: usize = 29;
pub(crate) const C_SKIP_UNTRUSTED: usize = 30;
pub(crate) const C_SKIP_RESET: usize = 31;
/// Live: the present has no separate HUD plane (the HUD is in the picture
/// and would move): not warped.
pub(crate) const C_SKIP_NO_PLANES: usize = 32;
/// Live with frame generation: no HUD-less tag of this frame to write the
/// warped picture over (DLSS-G off for the frame, no inputs), or it could
/// not be written; and presents on another queue than the tags' (the tag
/// cannot be kept until the present): not warped.
pub(crate) const C_SKIP_NO_HUDLESS: usize = 33;
pub(crate) const C_SKIP_PRESENT_QUEUE: usize = 34;
/// Live with frame generation: warped presents shown; HUD-less tags
/// written over with the warped picture.
pub(crate) const C_FG_WARPED: usize = 35;
pub(crate) const C_HUDLESS_WRITTEN: usize = 36;
/// Live: no turn to warp (held, skipped or still): no pass sent.
pub(crate) const C_SKIP_STILL: usize = 37;
/// Presents with the player in a vehicle; with the trust gate open.
pub(crate) const C_VEHICLE: usize = 38;
pub(crate) const C_TRUSTED: usize = 39;
/// Must be zero: a warped picture shown with frame generation on whose
/// HUD-less tag was not written over (DLSS-G would see two scenes).
pub(crate) const Z_HUDLESS_MISMATCH: usize = 40;
const COUNTERS: usize = 41;

/// A histogram of fixed steps.
struct Hist {
    step: f32,
    bins: Vec<u32>,
    n: u64,
    max: f32,
}

impl Hist {
    fn new(step: f32, count: usize) -> Hist {
        Hist { step, bins: vec![0; count], n: 0, max: 0.0 }
    }

    fn add(&mut self, v: f32) {
        if !v.is_finite() {
            return;
        }
        let v = v.max(0.0);
        let i = ((v / self.step) as usize).min(self.bins.len() - 1);
        self.bins[i] += 1;
        self.n += 1;
        self.max = self.max.max(v);
    }

    /// The value at quantile `q` (the bin's upper edge); 0 if empty.
    fn q(&self, q: f64) -> f32 {
        if self.n == 0 {
            return 0.0;
        }
        let want = ((self.n as f64) * q).ceil().max(1.0) as u64;
        let mut seen = 0;
        for (i, b) in self.bins.iter().enumerate() {
            seen += u64::from(*b);
            if seen >= want {
                return ((i + 1) as f32 * self.step).min(self.max.max(self.step));
            }
        }
        self.max
    }

    fn clear(&mut self) {
        self.bins.iter_mut().for_each(|b| *b = 0);
        self.n = 0;
        self.max = 0.0;
    }
}

/// One stretch's figures (the 5 s window, the run).
struct Figures {
    counts: [u64; COUNTERS],
    /// Moving presents: warp size in pixels at 2560x1440, the age of the
    /// frame's own look (ms saved by a warp at the present), the share of
    /// the picture's edge uncovered (percent).
    px: Hist,
    saved: Hist,
    edge: Hist,
    deg_sum: f64,
    deg_max: f32,
    ahead_sum: u64,
    /// Recorded warps' uncovered share (percent), the gate: ms from the
    /// recording to the late aim, the aimer's µs from the card reaching
    /// the frame to the signal; the late aim's extra turn (pixels).
    warp_edge: Hist,
    aimed_ms: Hist,
    gate_us: Hist,
    late_px: Hist,
    /// The ledger's turn before frontier's limits (presents with a mouse
    /// turn): count, degrees sum and most.
    raw_n: u64,
    raw_sum: f64,
    raw_max: f32,
    /// The warp's card time, µs, timed every 8th warp (`crate::host::warp`).
    card_us: Hist,
}

impl Figures {
    fn new() -> Figures {
        Figures {
            raw_n: 0,
            raw_sum: 0.0,
            raw_max: 0.0,
            card_us: Hist::new(5.0, 2000),
            counts: [0; COUNTERS],
            px: Hist::new(0.25, 2048),
            saved: Hist::new(0.25, 1024),
            edge: Hist::new(0.1, 1001),
            deg_sum: 0.0,
            deg_max: 0.0,
            ahead_sum: 0,
            warp_edge: Hist::new(0.1, 1001),
            aimed_ms: Hist::new(0.1, 1000),
            gate_us: Hist::new(10.0, 3000),
            late_px: Hist::new(0.25, 2048),
        }
    }

    fn clear(&mut self) {
        self.counts = [0; COUNTERS];
        for h in [
            &mut self.px,
            &mut self.saved,
            &mut self.edge,
            &mut self.warp_edge,
            &mut self.aimed_ms,
            &mut self.gate_us,
            &mut self.late_px,
            &mut self.card_us,
        ] {
            h.clear();
        }
        self.raw_n = 0;
        self.raw_sum = 0.0;
        self.raw_max = 0.0;
        self.deg_sum = 0.0;
        self.deg_max = 0.0;
        self.ahead_sum = 0;
    }

    fn text(&self) -> String {
        let c = &self.counts;
        let presents = c[C_PRESENTS].max(1) as f64;
        let moving = c[C_MOVING];
        let mut t = format!(
            "presents {}, keyed {}, idle {} (mouse not the look's), no_key {} (no Reflex tick), no_source {}, fov_guessed {}, selftest turns {}; \
             moving {} ({:.1} % of presents); on moving presents: warp px at 2560x1440 median {:.2} p90 {:.2} max {:.1}, \
             degrees mean {:.3} max {:.2}, would_save_ms (age of the frame's look at the present) median {:.2} p90 {:.2}, \
             edge uncovered % median {:.2} p90 {:.2} max {:.2}, later ticks in the ledger mean {:.2}",
            c[C_PRESENTS],
            c[C_KEYED],
            c[C_IDLE],
            c[C_NO_KEY],
            c[C_NO_SOURCE],
            c[C_FOV_GUESSED],
            c[C_SELFTEST],
            moving,
            moving as f64 * 100.0 / presents,
            self.px.q(0.5),
            self.px.q(0.9),
            self.px.max,
            self.deg_sum / moving.max(1) as f64,
            self.deg_max,
            self.saved.q(0.5),
            self.saved.q(0.9),
            self.edge.q(0.5),
            self.edge.q(0.9),
            self.edge.max,
            self.ahead_sum as f64 / moving.max(1) as f64,
        );
        // Frontier's limits and skip reasons (every mode).
        t.push_str(&format!(
            "; limits (vehicle {:.2}, third {:.2}, max_deg {:.2}, min_deg {:.3}): ledger turn before them degrees mean {:.3} \
             max {:.2} over {} presents; skipped: small {}, vehicle {}, untrusted {}, reset {}; presents in a vehicle {}, \
             trust gate open {}",
            vehicle_scale(),
            third_scale(),
            max_deg(),
            min_deg(),
            self.raw_sum / self.raw_n.max(1) as f64,
            self.raw_max,
            self.raw_n,
            c[C_SKIP_SMALL],
            c[C_SKIP_VEHICLE],
            c[C_SKIP_UNTRUSTED],
            c[C_SKIP_RESET],
            c[C_VEHICLE],
            c[C_TRUSTED],
        ));
        if mode() != Mode::Report {
            t.push_str(&format!(
                "; with frame generation (LARP_FRAME_WARP_WITH_FG={}): warped and shown {}, HUD-less written over {}; \
                 live not warped: still {}, no_planes {}, no_hudless {}, present_queue {}; warp card us (every 8th warp) \
                 median {:.0} p90 {:.0} max {:.0} over {} timings; MUST BE ZERO hudless_mismatch {}",
                if with_fg() { "1" } else { "unset" },
                c[C_FG_WARPED],
                c[C_HUDLESS_WRITTEN],
                c[C_SKIP_STILL],
                c[C_SKIP_NO_PLANES],
                c[C_SKIP_NO_HUDLESS],
                c[C_SKIP_PRESENT_QUEUE],
                self.card_us.q(0.5),
                self.card_us.q(0.9),
                self.card_us.max,
                self.card_us.n,
                c[Z_HUDLESS_MISMATCH],
            ));
        }
        if mode() != Mode::Report {
            t.push_str(&format!(
                "; warps {} (live shown {}, refused_fg {}, refused_no_fov {}, skipped read_now {}, not_sent_ahead {}), \
                 recorded warps' edge uncovered % median {:.2} p90 {:.2}, gated {} ungated {}, late aims {}, \
                 aimed ms after recording median {:.2} p90 {:.2}, aimer work us median {:.0} p90 {:.0}, \
                 late aim extra px median {:.2} p90 {:.2}; MUST BE ZERO: stale_key {}, nan {}, cut_over_10deg {}, \
                 read_now_warped {}, failed {}, gate_timeout {}, fg_live {}, slot_busy {}",
                c[C_WARPS],
                c[C_SHOWN],
                c[C_REFUSED_FG],
                c[C_REFUSED_NO_FOV],
                c[C_SKIP_READ_NOW],
                c[C_SKIP_NOT_AHEAD],
                self.warp_edge.q(0.5),
                self.warp_edge.q(0.9),
                c[C_GATED],
                c[C_UNGATED],
                c[C_LATE_AIMS],
                self.aimed_ms.q(0.5),
                self.aimed_ms.q(0.9),
                self.gate_us.q(0.5),
                self.gate_us.q(0.9),
                self.late_px.q(0.5),
                self.late_px.q(0.9),
                c[Z_STALE],
                c[Z_NAN],
                c[Z_CUT],
                c[Z_READ_NOW],
                c[Z_FAILED],
                c[Z_GATE_TIMEOUT],
                c[Z_FG_LIVE],
                c[Z_SLOT_BUSY],
            ));
            if ngx_asked() {
                t.push_str(&format!(
                    "; NVIDIA runtime warps {}, frames our own pass warped instead {}, MUST BE ZERO ngx_evaluate_refused {}",
                    c[C_NGX_WARPS], c[C_NGX_FALLBACK], c[Z_NGX_EVAL]
                ));
            }
        } else {
            t.push_str(&format!(
                "; MUST BE ZERO in a mouse-look stretch: stale_key {}, nan {}, cut_over_10deg {}",
                c[Z_STALE], c[Z_NAN], c[Z_CUT]
            ));
        }
        t
    }
}

struct Stats {
    window: Figures,
    run: Figures,
    /// Camera-to-ledger gain sums: (camera change x look), look², samples.
    gain: (f64, f64, u64),
    last_line: Instant,
}

impl Stats {
    fn add(&mut self, c: usize, n: u64) {
        self.window.counts[c] += n;
        self.run.counts[c] += n;
    }

    fn line_due(&mut self) {
        if self.last_line.elapsed().as_secs() < 5 {
            return;
        }
        self.last_line = Instant::now();
        tracing::info!(
            "frame warp (LARP_FRAME_WARP={}) last 5 s: {}; camera/ledger heading gain {} (1.00 = the camera follows the look 1:1)",
            mode_name(),
            self.window.text(),
            gain_text(self.gain),
        );
        self.window.clear();
    }
}

fn mode_name() -> &'static str {
    match mode() {
        Mode::Off => "off",
        Mode::Report => "report",
        Mode::Verify => "verify",
        Mode::Live => "1",
        Mode::NgxVerify => "ngx-verify",
        Mode::Ngx => "ngx",
    }
}

fn gain_text(g: (f64, f64, u64)) -> String {
    if g.2 == 0 || g.1 <= 0.0 { "n/a (no keyed turning frame with a fresh camera)".to_owned() } else { format!("{:.2} over {} frames", g.0 / g.1, g.2) }
}

fn stats() -> std::sync::MutexGuard<'static, Stats> {
    static STATS: OnceLock<Mutex<Stats>> = OnceLock::new();
    STATS
        .get_or_init(|| Mutex::new(Stats { window: Figures::new(), run: Figures::new(), gain: (0.0, 0.0, 0), last_line: Instant::now() }))
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}

/// Counts one of the `C_` / `Z_` counters (window and run).
pub(crate) fn count(c: usize) {
    stats().add(c, 1);
}

/// One timing of the warp's card time (µs; `crate::host::warp`'s timer,
/// every 8th warp; frontier's `GpuTimer`).
pub(crate) fn card_time(us: f32) {
    let mut s = stats();
    s.window.card_us.add(us);
    s.run.card_us.add(us);
}

/// Warps recorded so far in the run (for the WARN said once).
static WARPS: AtomicU64 = AtomicU64::new(0);

pub(crate) fn warped() -> u64 {
    WARPS.fetch_add(1, Relaxed)
}

fn at_exit() {
    let s = stats();
    tracing::info!(
        "frame warp (LARP_FRAME_WARP={}) summary at exit: {}; camera/ledger heading gain {}",
        mode_name(),
        s.run.text(),
        gain_text(s.gain),
    );
}

// ============================================================================
// Frontier's limits and input tracking (BUILD-FRAME-WARP-FG-13DEC.md).
//
// PORTED, GPL: from larp frontier RC12-Hotfix.2.0 (4f9ca4c)
// `crates/larp-gpu/src/framewarp.rs` (GPL-3.0-or-later), itself "Ported from
// VODKA v0.6.3 (skuza-oss/vodka b419376, GPL-3.0)"; the calibrator from
// chasmlol/reflex2-framewarp-reshade as VODKA credits it. Parts and source
// lines: ConsumedInput / snapshot_consumed :327-357, record_stick :411-423,
// stick_curve :425-438, AxisCalibrator :440-560, PoseTracker (integrate_stick
// :632-660, predict :662-764), ConsumedInput::compatible :767-771,
// radial_clamp :790-794, axis :796-798, Orbit :800-835, dot3 / cross3 / norm3
// / rotate_axis :857-891, soft_clamp :893-909, observed_camera_delta
// :911-923, orbit_view :931-979, the limits' switches :81-105 / :146-151, the
// 0.02 degree floor :1571, tests :1739-1853. Our changes: the mouse half of
// ConsumedInput is the radians our ledger's looks took (cumulative), not raw
// counts, so the mouse calibrators start at a known 1.0 per radian (frontier
// starts them at the known sensitivity); no "newer viewport" residual (our
// ledger already holds the later ticks); no first-person mode in this build
// (on foot is third person); the late aim reuses the present's gains. Flag
// before anything is shared.
// ============================================================================

/// Fixed-point scale for integrated stick units (`sx * dt`, 1e-6).
const STICK_SCALE: f64 = 1_000_000.0;
/// This build has no first-person camera mode (frontier's is a mod's).
const FIRST_PERSON: bool = false;

/// Bumped when the look stops being the mouse's (frontier: look locks):
/// camera pairs across it start the shaper anew.
static GENERATION: AtomicU64 = AtomicU64::new(1);
/// The player sits in a vehicle (`set_vehicle`, from `larp-hle` `mouselook`).
static VEHICLE: AtomicBool = AtomicBool::new(false);
/// Cumulative shaped right-stick integral (`sx * dt`, `sy * dt`, x 1e6).
static LIVE_STICK_X: AtomicI64 = AtomicI64::new(0);
static LIVE_STICK_Y: AtomicI64 = AtomicI64::new(0);

fn now_ns() -> u64 {
    static EPOCH: OnceLock<Instant> = OnceLock::new();
    EPOCH.get_or_init(Instant::now).elapsed().as_nanos() as u64
}

/// The input a frame's camera took, snapshot at its upscaler dispatch.
/// (`look_ts` / `stick_ts`: kept as frontier has them, for the figures.)
#[allow(dead_code)]
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct ConsumedInput {
    look_ts: u64,
    stick_ts: u64,
    generation: u64,
    first: bool,
    vehicle: bool,
    frame_ns: u64,
    /// Radians the title's looks took so far (yaw right, pitch up).
    look: [f64; 2],
    stick: [i64; 2],
}

impl ConsumedInput {
    fn compatible(self, other: Self) -> bool {
        self.generation == other.generation && self.first == other.first && self.vehicle == other.vehicle
    }
}

/// At a dispatch (`dispatched`): what the looks and the stick took so far.
fn snapshot_consumed() -> ConsumedInput {
    let tracker = pose();
    ConsumedInput {
        generation: GENERATION.load(Relaxed),
        first: FIRST_PERSON,
        vehicle: VEHICLE.load(Relaxed),
        frame_ns: now_ns(),
        ..tracker.consumed
    }
}

/// A look of the title took `heading` / `pitch` radians (as it adds them:
/// heading counterclockwise seen from above, pitch up): from `larp-hle`
/// `mouselook` with the switch set (frontier: `record_mouse_counts` and
/// `mark_input_consumed`).
pub fn record_look(heading: f32, pitch: f32) {
    if !on() || (heading == 0.0 && pitch == 0.0) || !(heading.is_finite() && pitch.is_finite()) {
        return;
    }
    let mut tracker = pose();
    tracker.consumed.look[0] -= f64::from(heading);
    tracker.consumed.look[1] += f64::from(pitch);
    tracker.consumed.look_ts = now_ns();
}

/// The player sits in a vehicle or not (`larp-hle` `mouselook`, each look
/// with the switch set).
pub fn set_vehicle(on: bool) {
    VEHICLE.store(on, Relaxed);
}

/// A pad's right stick was polled (`rx`, `ry` in -1..=1, up positive).
/// Frontier calls it from its `gameinput` poll; no caller in this tree yet
/// (the line is in BUILD-FRAME-WARP-FG-13DEC), so the stick half is idle.
pub fn record_stick(rx: f32, ry: f32) {
    if !on() {
        return;
    }
    let ts = now_ns();
    let mut tracker = pose();
    let (sx, sy) = tracker.integrate_stick(ts, rx, ry);
    tracker.consumed.stick = [sx, sy];
    tracker.consumed.stick_ts = ts;
}

/// Radial deadzone and a gentle quadratic curve for the stick.
fn stick_curve(rx: f32, ry: f32) -> (f64, f64) {
    const DEADZONE: f64 = 0.12;
    let x = f64::from(rx);
    let y = f64::from(ry);
    let mag = (x * x + y * y).sqrt();
    if mag <= DEADZONE || !mag.is_finite() {
        return (0.0, 0.0);
    }
    let norm = ((mag - DEADZONE) / (1.0 - DEADZONE)).min(1.0);
    let shaped = norm * (0.45 + 0.55 * norm);
    let scale = shaped / mag;
    (x * scale, y * scale)
}

/// Median-window online axis calibrator with a trust gate.
const CAL_WINDOW: usize = 15;
const CAL_MIN_SAMPLES: usize = 8;
const TRUST_MOST: i32 = 24;
const TRUST_ON: i32 = 10;
const TRUST_CUT: i32 = 3;

#[derive(Clone, Debug)]
struct AxisCalibrator {
    /// Learned radians of camera turn per input unit (signed).
    per_unit: f64,
    known: bool,
    window: [f64; CAL_WINDOW],
    count: usize,
    next: usize,
    trust: i32,
    min_delta: f64,
    max_delta: f64,
    min_abs_per_unit: f64,
}

impl AxisCalibrator {
    fn new(min_delta: f64, max_delta: f64, min_abs_per_unit: f64) -> Self {
        Self { per_unit: 0.0, known: false, window: [0.0; CAL_WINDOW], count: 0, next: 0, trust: 0, min_delta, max_delta, min_abs_per_unit }
    }

    #[cfg(test)]
    fn is_trusted(&self) -> bool {
        self.known && self.trust >= TRUST_ON
    }

    #[cfg(test)]
    fn per_unit(&self) -> f64 {
        if self.is_trusted() { self.per_unit } else { 0.0 }
    }

    fn reset(&mut self) {
        *self = Self::new(self.min_delta, self.max_delta, self.min_abs_per_unit);
    }

    fn observe_mouse(&mut self, delta: f64, angle: f64, scale: f64, old: f64) {
        if (delta != 0.0 || self.known)
            && scale.is_finite()
            && scale.abs() >= self.min_abs_per_unit
            && (!self.known || (scale - old).abs() > 0.04 * old.abs())
        {
            self.reset();
            self.per_unit = scale;
            self.known = true;
            self.trust = 5;
        }
        self.measure(delta, angle);
    }

    fn weighted_scale(&self) -> f64 {
        if !self.known {
            return 0.0;
        }
        let weight = (f64::from(self.trust) / f64::from(TRUST_ON)).clamp(0.0, 1.0);
        self.per_unit * weight * weight * (3.0 - 2.0 * weight)
    }

    /// One observed frame step: `delta` input units gave `angle` radians.
    fn measure(&mut self, delta: f64, angle: f64) {
        if delta.abs() < 1e-9 {
            // The camera turned on its own (cut-scene, auto-centre, vehicle).
            if angle.abs() > 0.01 {
                self.trust = (self.trust - TRUST_CUT).max(0);
            }
            return;
        }
        if self.known {
            let told = self.per_unit * delta;
            let off = (angle - told).abs();
            let tol = (1.5 * self.per_unit.abs()).min(0.0025) + 0.20 * told.abs();
            if off <= tol {
                self.trust = (self.trust + 1).min(TRUST_MOST);
            } else {
                self.trust = (self.trust - TRUST_CUT).max(0);
            }
        }
        if delta.abs() < self.min_delta || delta.abs() > self.max_delta {
            return;
        }
        self.window[self.next] = angle / delta;
        self.next = (self.next + 1) % CAL_WINDOW;
        self.count = (self.count + 1).min(CAL_WINDOW);
        if self.count < CAL_MIN_SAMPLES {
            return;
        }
        let mut sorted = [0.0f64; CAL_WINDOW];
        sorted[..self.count].copy_from_slice(&self.window[..self.count]);
        sorted[..self.count].sort_by(f64::total_cmp);
        let middle = sorted[self.count / 2];
        let agree = sorted[..self.count].iter().filter(|&&v| (v - middle).abs() <= 0.15 * middle.abs()).count();
        if middle.abs() >= self.min_abs_per_unit && agree * 10 >= self.count * 6 {
            if self.known && self.min_delta >= 1.0 && !(0.15..=3.0).contains(&(middle / self.per_unit)) {
                return;
            }
            self.per_unit = middle;
            self.known = true;
        }
    }
}

/// A camera: rows right, up, back, position (a point of the camera's space
/// times `to_world` is the point in the world), the inverse, and the
/// vertical field of view (radians). Frontier's `View` without the clip.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Pose {
    to_world: [[f64; 4]; 4],
    /// (Read by the tests; kept as frontier's `View` has it.)
    #[allow(dead_code)]
    from_world: [[f64; 4]; 4],
    fov: f64,
}

impl Pose {
    fn of_axes(right: [f64; 3], up: [f64; 3], back: [f64; 3], at: [f64; 3], fov: f64) -> Pose {
        Pose {
            to_world: [
                [right[0], right[1], right[2], 0.0],
                [up[0], up[1], up[2], 0.0],
                [back[0], back[1], back[2], 0.0],
                [at[0], at[1], at[2], 1.0],
            ],
            from_world: [
                [right[0], up[0], back[0], 0.0],
                [right[1], up[1], back[1], 0.0],
                [right[2], up[2], back[2], 0.0],
                [-dot3(at, right), -dot3(at, up), -dot3(at, back), 1.0],
            ],
            fov,
        }
    }
}

/// The title's viewport record as a camera, if it is one (finite, axes of
/// length one and at right angles, a field of view in range).
fn pose_of(c: &crate::dlssfg::Camera) -> Option<Pose> {
    let m = c.matrix;
    let row = |i: usize| [f64::from(m[i][0]), f64::from(m[i][1]), f64::from(m[i][2])];
    let (right, up, back, at) = (row(0), row(1), row(2), row(3));
    if ![right, up, back, at].iter().flatten().all(|v| v.is_finite()) {
        return None;
    }
    let unit = |a: [f64; 3]| (dot3(a, a) - 1.0).abs() < 0.02;
    if !(unit(right) && unit(up) && unit(back) && dot3(right, up).abs() < 0.02 && dot3(up, back).abs() < 0.02) {
        return None;
    }
    let fov = f64::from(c.fov_degrees).to_radians();
    (fov > 0.01 && fov < 3.1).then(|| Pose::of_axes(right, up, back, at, fov))
}

/// What the last present's shaping left, for the late aims.
#[derive(Clone, Copy, Debug, Default)]
struct Shaped {
    /// A warp was planned (not skipped, not still).
    active: bool,
    /// The turn applied (yaw right, pitch up), the input units it came from
    /// and the gain per unit (calibrated scale x profile gain), the limit,
    /// the orbit radius; the units were the mouse's (not the stick's).
    turn: [f64; 2],
    units: [f64; 2],
    scale: [f64; 2],
    limit: f64,
    radius: f64,
    mouse: bool,
}

#[derive(Default, Debug)]
struct Prediction {
    turn: [f64; 2],
    radius: f64,
    trusted: bool,
    #[allow(dead_code)]
    raw: [f64; 2],
    limit: f64,
    /// Started anew this present (no warp).
    reset: bool,
    /// No camera seen yet.
    no_camera: bool,
}

struct PoseTracker {
    /// The live watermark: looks and stick so far.
    consumed: ConsumedInput,
    correction: [f64; 2],
    orbit: Orbit,
    budget: f64,
    /// The last native frame interval (s) and vertical field of view.
    seconds: f64,
    fov: f64,
    stick_last_ts_ns: u64,
    stick_rx: f32,
    stick_ry: f32,
    /// The camera's turn per radian of look (expected 1.0) and per stick unit.
    look_yaw: AxisCalibrator,
    look_pitch: AxisCalibrator,
    stick_yaw: AxisCalibrator,
    stick_pitch: AxisCalibrator,
    /// The previous dispatch's camera and its input snapshot.
    prev: Option<(Pose, ConsumedInput)>,
    last: Shaped,
}

fn pose() -> std::sync::MutexGuard<'static, PoseTracker> {
    static POSE: OnceLock<Mutex<PoseTracker>> = OnceLock::new();
    POSE.get_or_init(|| Mutex::new(PoseTracker::new())).lock().unwrap_or_else(|e| e.into_inner())
}

impl PoseTracker {
    fn new() -> Self {
        Self {
            consumed: ConsumedInput::default(),
            correction: [0.0; 2],
            orbit: Orbit::default(),
            budget: 0.7,
            seconds: 0.0,
            fov: 0.95,
            stick_last_ts_ns: 0,
            stick_rx: 0.0,
            stick_ry: 0.0,
            // Our units are radians of look: at least 0.002 rad (0.11 deg)
            // a frame to learn from, at most 0.6; a scale under 0.25 is not
            // the mouse's.
            look_yaw: AxisCalibrator::new(0.002, 0.6, 0.25),
            look_pitch: AxisCalibrator::new(0.002, 0.6, 0.25),
            stick_yaw: AxisCalibrator::new(0.004, 1.0, 0.25),
            stick_pitch: AxisCalibrator::new(0.004, 1.0, 0.25),
            prev: None,
            last: Shaped::default(),
        }
    }

    fn reset(&mut self) {
        self.orbit = Orbit::default();
        self.correction = [0.0; 2];
        for a in [&mut self.look_yaw, &mut self.look_pitch, &mut self.stick_yaw, &mut self.stick_pitch] {
            a.reset();
        }
        self.last.active = false;
    }

    fn integrate_stick(&mut self, ts_ns: u64, rx: f32, ry: f32) -> (i64, i64) {
        let prev_ts = self.stick_last_ts_ns;
        self.stick_last_ts_ns = ts_ns;
        let (prev_rx, prev_ry) = (self.stick_rx, self.stick_ry);
        self.stick_rx = rx;
        self.stick_ry = ry;
        if prev_ts == 0 || ts_ns <= prev_ts {
            return (LIVE_STICK_X.load(Relaxed), LIVE_STICK_Y.load(Relaxed));
        }
        let dt = ((ts_ns - prev_ts) as f64 * 1e-9).min(0.05);
        let (sx, sy) = stick_curve(prev_rx, prev_ry);
        let dx = (sx * dt * STICK_SCALE).round() as i64;
        let dy = (sy * dt * STICK_SCALE).round() as i64;
        let nx = if dx != 0 { LIVE_STICK_X.fetch_add(dx, Relaxed) + dx } else { LIVE_STICK_X.load(Relaxed) };
        let ny = if dy != 0 { LIVE_STICK_Y.fetch_add(dy, Relaxed) + dy } else { LIVE_STICK_Y.load(Relaxed) };
        (nx, ny)
    }

    /// Frontier's `predict`, at a present: `fresh` the newest dispatch's
    /// camera and input snapshot when there is a new one; `remaining` the
    /// ledger's turn since the frame's look (yaw right, pitch up, radians);
    /// `vehicle` the player sits in one; `now` ns.
    fn predict(&mut self, fresh: Option<(Pose, ConsumedInput)>, remaining: [f64; 2], vehicle: bool, now: u64) -> Prediction {
        if let Some((view, c)) = fresh {
            let prev = self.prev.replace((view, c));
            let Some((v, p)) = prev else {
                self.reset();
                return Prediction { reset: true, ..Prediction::default() };
            };
            let (yaw, pitch, jump) = observed_camera_delta(&v, &view);
            let dt = c.frame_ns.saturating_sub(p.frame_ns);
            if !c.compatible(p)
                || dt == 0
                || dt > 120_000_000
                || yaw.hypot(pitch) > 0.61
                || jump > 6.0
                || (v.fov - view.fov).abs() > 0.12
                || dot3(axis(&v, 1), axis(&view, 1)) < 0.9
            {
                self.reset();
                return Prediction { reset: true, ..Prediction::default() };
            }
            let look = [c.look[0] - p.look[0], c.look[1] - p.look[1]];
            let stick = [(c.stick[0] - p.stick[0]) as f64 / STICK_SCALE, (c.stick[1] - p.stick[1]) as f64 / STICK_SCALE];
            if stick == [0.0; 2] {
                // The look's radians are what the camera should turn: the scale is known, 1.
                self.look_yaw.observe_mouse(look[0], yaw, 1.0, 1.0);
                self.look_pitch.observe_mouse(look[1], pitch, 1.0, 1.0);
            }
            if look == [0.0; 2] {
                self.stick_yaw.measure(stick[0], yaw);
                self.stick_pitch.measure(stick[1], pitch);
            }
            let input_turn = look != [0.0; 2] || stick != [0.0; 2];
            if !c.first && !c.vehicle {
                self.orbit.observe(&v, &view, input_turn);
            }
            self.seconds = dt as f64 * 1e-9;
            self.fov = view.fov;
        } else if self.prev.is_none() {
            return Prediction { no_camera: true, ..Prediction::default() };
        }
        let base = self.prev.map(|(_, c)| c).unwrap_or_default();
        // The stick since the frame's camera, carried on to now.
        let mut pad = [
            (self.consumed.stick[0] - base.stick[0]) as f64 / STICK_SCALE,
            (self.consumed.stick[1] - base.stick[1]) as f64 / STICK_SCALE,
        ];
        let elapsed = now.saturating_sub(self.stick_last_ts_ns);
        if self.stick_last_ts_ns != 0 && elapsed < 50_000_000 {
            let (sx, sy) = stick_curve(self.stick_rx, self.stick_ry);
            let seconds = elapsed.min(35_000_000) as f64 * 1e-9;
            pad[0] += sx * seconds;
            pad[1] += sy * seconds;
        }
        let use_mouse = remaining != [0.0; 2] || pad == [0.0; 2];
        let (axes, units, ts) = if use_mouse {
            // The ledger's turn is live: as fresh as now.
            ([&self.look_yaw, &self.look_pitch], remaining, now)
        } else {
            ([&self.stick_yaw, &self.stick_pitch], pad, self.stick_last_ts_ns)
        };
        let first = FIRST_PERSON;
        let gain = if vehicle {
            vehicle_scale()
        } else if !first {
            third_scale()
        } else {
            1.0
        };
        let scale = [axes[0].weighted_scale() * gain, axes[1].weighted_scale() * gain];
        let mut raw = [0.0; 2];
        if ts > 0 && now.saturating_sub(ts) < 100_000_000 {
            for i in 0..2 {
                raw[i] += scale[i] * units[i];
            }
        }
        // A smaller budget at longer frame intervals; smoothed corrections.
        let seconds = if self.seconds > 0.0 { self.seconds } else { 1.0 / 30.0 };
        let response = if first {
            0.006
        } else if vehicle {
            0.045
        } else {
            0.013
        };
        let alpha = 1.0 - (-seconds / response).exp();
        let time_gain = (0.0167 / seconds).clamp(0.45, 1.0);
        self.budget += (time_gain - self.budget) * 0.2;
        let profile = if first {
            1.0
        } else if vehicle {
            0.36 * vehicle_scale()
        } else {
            0.68 * third_scale()
        };
        let zoom = (self.fov / 0.95).clamp(0.45, 1.0);
        let limit = max_deg().to_radians() * profile * self.budget * zoom;
        let goal = radial_clamp(raw, limit);
        for i in 0..2 {
            let old = self.correction[i];
            let weight = if old * goal[i] < 0.0 || goal[i] == 0.0 { alpha.max(0.88) } else { alpha };
            self.correction[i] += (goal[i] - old) * weight;
        }
        let mag = self.correction[0].hypot(self.correction[1]);
        if mag > limit {
            self.correction = self.correction.map(|x| if limit > 0.0 { x * limit / mag } else { 0.0 });
        }
        if !self.correction.iter().all(|v| v.is_finite()) {
            self.correction = [0.0; 2];
        }
        let trusted =
            [&self.look_yaw, &self.look_pitch, &self.stick_yaw, &self.stick_pitch].iter().any(|a| a.weighted_scale() != 0.0);
        let radius = self.orbit.effective();
        self.last = Shaped { active: true, turn: self.correction, units, scale, limit, radius, mouse: use_mouse };
        Prediction { turn: self.correction, radius, trusted, raw, limit, reset: false, no_camera: false }
    }
}

fn radial_clamp(turn: [f64; 2], limit: f64) -> [f64; 2] {
    let mag = turn[0].hypot(turn[1]);
    if !mag.is_finite() || mag < 1e-10 {
        return [0.0; 2];
    }
    turn.map(|x| x * soft_clamp(mag, limit) / mag)
}

fn axis(v: &Pose, row: usize) -> [f64; 3] {
    std::array::from_fn(|i| v.to_world[row][i])
}

/// For an orbit about a fixed pivot, position = pivot + radius x back;
/// poorly explained moves and inconsistent radii are rejected.
#[derive(Default, Debug)]
struct Orbit {
    radius: f64,
    confidence: f64,
}

impl Orbit {
    fn observe(&mut self, prev: &Pose, cur: &Pose, driven: bool) {
        let back: [f64; 3] = std::array::from_fn(|i| cur.to_world[2][i] - prev.to_world[2][i]);
        let moved: [f64; 3] = std::array::from_fn(|i| cur.to_world[3][i] - prev.to_world[3][i]);
        let angle_sq = dot3(back, back);
        if !driven || angle_sq < 0.003_f64.powi(2) {
            if dot3(moved, moved) > 0.0004 {
                self.confidence *= 0.65;
            }
            return;
        }
        let r = dot3(moved, back) / angle_sq;
        let residual: [f64; 3] = std::array::from_fn(|i| moved[i] - r * back[i]);
        if !(0.45..=6.0).contains(&r) || dot3(residual, residual) > 0.12 * dot3(moved, moved) {
            self.confidence *= 0.55;
        } else if self.confidence < 0.05 {
            self.radius = r;
            self.confidence = 0.1;
        } else if (r - self.radius).abs() > 0.35 * self.radius {
            self.confidence *= 0.5;
        } else {
            self.radius += (r - self.radius) * 0.18;
            self.confidence = (self.confidence + 0.14).min(1.0);
        }
    }

    fn effective(&self) -> f64 {
        self.radius * ((self.confidence - 0.25) / 0.75).clamp(0.0, 1.0)
    }
}

#[inline]
fn dot3(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

#[inline]
fn cross3(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

#[inline]
fn norm3(v: [f64; 3]) -> [f64; 3] {
    let l = dot3(v, v).sqrt();
    if l > 1e-12 { [v[0] / l, v[1] / l, v[2] / l] } else { [0.0, 0.0, 0.0] }
}

/// Rodrigues rotation of `v` about the unit axis `k` by `angle` radians.
fn rotate_axis(v: [f64; 3], k: [f64; 3], angle: f64) -> [f64; 3] {
    let (s, c) = angle.sin_cos();
    let kxv = cross3(k, v);
    let kdv = dot3(k, v);
    [
        v[0] * c + kxv[0] * s + k[0] * kdv * (1.0 - c),
        v[1] * c + kxv[1] * s + k[1] * kdv * (1.0 - c),
        v[2] * c + kxv[2] * s + k[2] * kdv * (1.0 - c),
    ]
}

/// A soft-knee clamp: fast flicks saturate smoothly below `limit`.
#[inline]
fn soft_clamp(x: f64, limit: f64) -> f64 {
    if limit <= 0.0 {
        return 0.0;
    }
    let knee = limit * 0.75;
    let a = x.abs();
    if a <= knee {
        x
    } else {
        let excess = a - knee;
        let span = limit - knee;
        let out = knee + span * (excess / (excess + span));
        out.copysign(x)
    }
}

/// Yaw to the right about the world's Z, pitch from the elevation, and the
/// distance moved, from camera `prev` to `cur` (as `orbit_view` turns).
fn observed_camera_delta(prev: &Pose, cur: &Pose) -> (f64, f64, f64) {
    let f_prev = [-prev.to_world[2][0], -prev.to_world[2][1], -prev.to_world[2][2]];
    let f_cur = axis(cur, 2).map(|x| -x);
    let dyaw = (f_prev[1] * f_cur[0] - f_prev[0] * f_cur[1]).atan2(f_prev[0] * f_cur[0] + f_prev[1] * f_cur[1]);
    let elevation = |f: [f64; 3]| f[2].atan2(f[0].hypot(f[1]));
    let dpitch = elevation(f_cur) - elevation(f_prev);
    let dx = cur.to_world[3][0] - prev.to_world[3][0];
    let dy = cur.to_world[3][1] - prev.to_world[3][1];
    let dz = cur.to_world[3][2] - prev.to_world[3][2];
    (dyaw, dpitch, (dx * dx + dy * dy + dz * dz).sqrt())
}

/// Camera `rendered` turned by `yaw_right_rad` about the world's Z and
/// pitched up by `pitch_up_rad` about its own right, the pivot `radius`
/// behind it kept still (the move bounded at 5 cm).
fn orbit_view(rendered: &Pose, yaw_right_rad: f64, pitch_up_rad: f64, radius: f64) -> Pose {
    let right0 = [rendered.to_world[0][0], rendered.to_world[0][1], rendered.to_world[0][2]];
    let back0 = [rendered.to_world[2][0], rendered.to_world[2][1], rendered.to_world[2][2]];
    let fwd0 = [-back0[0], -back0[1], -back0[2]];
    let pos0 = [rendered.to_world[3][0], rendered.to_world[3][1], rendered.to_world[3][2]];
    let w_up = [0.0, 0.0, 1.0];
    let yaw_angle = -yaw_right_rad;
    let right1 = norm3(rotate_axis(right0, w_up, yaw_angle));
    let fwd1 = norm3(rotate_axis(fwd0, w_up, yaw_angle));
    let cur_pitch = dot3(fwd1, w_up).clamp(-1.0, 1.0).asin();
    const MAX_PITCH: f64 = 1.48;
    let bound = MAX_PITCH.max(cur_pitch.abs());
    let clamped_dp = (cur_pitch + pitch_up_rad).clamp(-bound, bound) - cur_pitch;
    let fwd2 = norm3(rotate_axis(fwd1, right1, clamped_dp));
    let up2 = norm3(cross3(right1, fwd2));
    let right2 = norm3(cross3(fwd2, up2));
    let back2 = [-fwd2[0], -fwd2[1], -fwd2[2]];
    let shift: [f64; 3] = std::array::from_fn(|i| radius * (back2[i] - back0[i]));
    let gain = 0.05 / dot3(shift, shift).sqrt().max(0.05);
    let pos: [f64; 3] = std::array::from_fn(|i| pos0[i] + gain * shift[i]);
    Pose::of_axes(right2, up2, back2, pos, rendered.fov)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A camera at `pos` looking along +Y (world Z up), turned by
    /// `yaw_right`, `pitch_up`.
    fn test_view(pos: [f64; 3], yaw_right: f64, pitch_up: f64) -> Pose {
        let base = Pose::of_axes([1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, -1.0, 0.0], pos, 1.0);
        if yaw_right == 0.0 && pitch_up == 0.0 { base } else { orbit_view(&base, yaw_right, pitch_up, 0.0) }
    }

    #[test]
    fn axis_calibrator_learns_scale_and_gates_trust() {
        let mut cal = AxisCalibrator::new(6.0, 4000.0, 2e-5);
        assert!(!cal.is_trusted());
        let true_scale = 0.0018_f64;
        for _ in 0..20 {
            cal.measure(20.0, 20.0 * true_scale);
        }
        assert!(cal.is_trusted());
        assert!((cal.per_unit() - true_scale).abs() < 1e-6);
        for _ in 0..5 {
            cal.measure(20.0, 20.0 * true_scale * 2.5);
        }
        assert!(!cal.is_trusted());
    }

    #[test]
    fn look_calibrator_in_radians_opens_when_the_camera_follows() {
        // Our units: radians of look; the camera turns 1:1.
        let mut cal = AxisCalibrator::new(0.002, 0.6, 0.25);
        assert_eq!(cal.weighted_scale(), 0.0);
        for _ in 0..12 {
            cal.observe_mouse(0.01, 0.01, 1.0, 1.0);
        }
        assert!(cal.is_trusted() && (cal.weighted_scale() - 1.0).abs() < 1e-9);
        // The camera turns without the look (a cut-scene, a car's own swing): closes.
        for _ in 0..8 {
            cal.observe_mouse(0.0, 0.05, 1.0, 1.0);
        }
        assert!(!cal.is_trusted());
    }

    #[test]
    fn target_view_rotation_matches_observed_delta() {
        let v0 = test_view([10.0, 20.0, 1.8], 0.0, 0.0);
        let v1 = orbit_view(&v0, 0.03, 0.015, 0.0);
        let (dyaw, dpitch, jump) = observed_camera_delta(&v0, &v1);
        assert!((dyaw - 0.03).abs() < 1e-5, "dyaw={dyaw}");
        assert!((dpitch - 0.015).abs() < 1e-5, "dpitch={dpitch}");
        assert!(jump < 1e-9);
    }

    #[test]
    fn steep_pitch_and_yaw_wrap_use_world_z() {
        let v = test_view([0.0; 3], 3.13, -1.16);
        let next = orbit_view(&v, 0.04, -0.01, 0.0);
        let (yaw, pitch, _) = observed_camera_delta(&v, &next);
        assert!((yaw - 0.04).abs() < 1e-8 && (pitch + 0.01).abs() < 1e-8);
    }

    #[test]
    fn orbit_preserves_pivot_and_rejects_unrelated_translation() {
        let mut v = test_view([15.0, 10.0, 2.0], 0.0, 0.0);
        let mut orbit = Orbit::default();
        for _ in 0..12 {
            let next = orbit_view(&v, 0.01, 0.003, 3.0);
            for i in 0..3 {
                let pivot = |v: &Pose| v.to_world[3][i] - 3.0 * v.to_world[2][i];
                assert!((pivot(&v) - pivot(&next)).abs() < 1e-9);
                assert!((dot3(axis(&next, 3), axis(&next, i)) + next.from_world[3][i]).abs() < 1e-9);
            }
            orbit.observe(&v, &next, true);
            v = next;
        }
        assert!((orbit.effective() - 3.0).abs() < 1e-8);
        let mut bad = orbit_view(&v, 0.01, 0.0, 0.0);
        bad.to_world[3][2] += 0.5;
        for _ in 0..3 {
            orbit.observe(&v, &bad, true);
        }
        assert_eq!(orbit.effective(), 0.0);
        let far = orbit_view(&v, 0.2, 0.1, 5.5);
        assert!(observed_camera_delta(&v, &far).2 <= 0.050001);
    }

    #[test]
    fn diagonal_turn_respects_radial_limit() {
        let limit = 1.9_f64.to_radians();
        let [x, y] = radial_clamp([0.2, -0.1], limit);
        assert!(x.hypot(y) < limit && x.hypot(y) > 0.95 * limit);
        assert!((x + 2.0 * y).abs() < 1e-10);
        assert_eq!(radial_clamp([f64::NAN, 0.0], limit), [0.0; 2]);
    }

    #[test]
    fn soft_clamp_stays_below_gather_threshold() {
        let lim = 1.9_f64.to_radians();
        assert!((soft_clamp(0.01, lim) - 0.01).abs() < 1e-9);
        assert!(soft_clamp(0.5, lim) < lim);
        assert!(soft_clamp(-0.5, lim) > -lim);
        assert_eq!(soft_clamp(0.3, 0.0), 0.0);
    }

    /// `frames` frames 33 ms apart, the camera turning `step` rad right each
    /// frame and the looks taking the same.
    fn feed(t: &mut PoseTracker, from: usize, frames: usize, step: f64, vehicle: bool) -> Prediction {
        let mut out = Prediction::default();
        for f in from..from + frames {
            let view = test_view([0.0; 3], step * f as f64, 0.0);
            let c = ConsumedInput {
                frame_ns: 1_000_000 + f as u64 * 33_000_000,
                look: [step * f as f64, 0.0],
                vehicle,
                generation: 1,
                ..ConsumedInput::default()
            };
            out = t.predict(Some((view, c)), [step, 0.0], vehicle, c.frame_ns);
        }
        out
    }

    #[test]
    fn predict_opens_after_the_camera_follows_and_stays_under_the_limit() {
        let mut t = PoseTracker::new();
        // The first camera: started anew, no warp.
        assert!(feed(&mut t, 0, 1, 0.01, false).reset);
        let p = feed(&mut t, 1, 30, 0.01, false);
        assert!(p.trusted && !p.reset, "{p:?}");
        // Third person at 30 frames a second: 1.9 deg x 0.68 x 0.35 x budget (to 0.5) x zoom 1.
        let limit = 1.9_f64.to_radians() * 0.68 * third_scale() * t.budget;
        assert!((p.limit - limit).abs() < 1e-12, "{} {}", p.limit, limit);
        assert!(p.turn[0] > 0.0 && p.turn[0].hypot(p.turn[1]) <= limit + 1e-12, "{p:?}");
        assert!((t.budget - 0.5).abs() < 0.05, "budget {}", t.budget);
    }

    #[test]
    fn predict_gives_nothing_in_a_vehicle_by_default() {
        let mut t = PoseTracker::new();
        let p = feed(&mut t, 0, 30, 0.01, true);
        assert_eq!(p.turn, [0.0; 2]);
        assert_eq!(p.limit, 0.0);
    }

    #[test]
    fn predict_starts_anew_on_a_cut() {
        let mut t = PoseTracker::new();
        feed(&mut t, 0, 20, 0.01, false);
        // A swing of 0.7 rad between two frames: a cut.
        let view = test_view([0.0; 3], 0.9, 0.0);
        let c = ConsumedInput { frame_ns: 1_000_000 + 20 * 33_000_000, look: [0.2, 0.0], generation: 1, ..Default::default() };
        let p = t.predict(Some((view, c)), [0.01, 0.0], false, c.frame_ns);
        assert!(p.reset && p.turn == [0.0; 2] && t.correction == [0.0; 2]);
    }

    #[test]
    fn ngx_target_camera_turns_like_the_ledger() {
        // A record looking along +Y; a look of +0.02 rad heading (to the left).
        let cam = crate::dlssfg::Camera {
            matrix: [[1.0, 0.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, -1.0, 0.0, 0.0], [5.0, 6.0, 7.0, 1.0]],
            near: 0.1,
            far: 1000.0,
            fov_degrees: 50.0,
            aspect: 16.0 / 9.0,
        };
        let p = pose_of(&cam).unwrap();
        let t = orbit_view(&p, -0.02, 0.0, 0.0);
        let (yaw_right, _, jump) = observed_camera_delta(&p, &t);
        assert!((yaw_right + 0.02).abs() < 1e-9 && jump < 1e-12);
        // Our own pass turns the same way: the warped forward in the drawn
        // camera's axes (x right, y up, z forward) is column 2 of its 3x3.
        let mut lens = guessed_lens();
        lens.up = [0.0, 1.0, 0.0];
        let (h, pc) = (0.02f32, 0.01f32);
        let k = constants(h, pc, &lens, [2560, 1440]);
        let t = orbit_view(&p, -f64::from(h), f64::from(pc), 0.0);
        let fwd = axis(&t, 2).map(|x| -x);
        let (r, u, b) = (axis(&p, 0), axis(&p, 1), axis(&p, 2));
        let in_drawn = [dot3(fwd, r), dot3(fwd, u), -dot3(fwd, b)];
        for i in 0..3 {
            assert!((f64::from(k[2][i]) - in_drawn[i]).abs() < 1e-5, "{i}: {:?} vs {in_drawn:?}", k[2]);
        }
        let d = Drawn { camera: cam, depth_inverted: true };
        let m = ngx_matrices(&d, 0.02, 0.0, 0.0).unwrap();
        assert!(m.buffer.iter().all(|v| v.is_finite()));
        // No turn: newest clip to drawn clip is the identity.
        let still = ngx_matrices(&d, 0.0, 0.0, 0.0).unwrap();
        for r in 0..4 {
            for c in 0..4 {
                let want = if r == c { 1.0 } else { 0.0 };
                assert!((still.buffer[r * 4 + c] - want).abs() < 1e-4, "{r} {c} {}", still.buffer[r * 4 + c]);
            }
        }
    }
}
