//! Frame pacing: the title sets a frame interval and waits for each frame
//! to begin. Ours is a clock started by the first interval set, ticking
//! once per interval; the token is the frame number. Each event kind
//! (origin, vblank, flip) happens once per tick, so two waits for the same
//! kind never end on the same tick: the title polls the origin
//! with "token on time-out" (starting its next frame at once) and is paced
//! by a blocking wait for the flip before each present.
//!
//! The title's game clock steps by at least one interval of its frame-rate cap, however short
//! the frame was: frames that come sooner than that make the game run fast. So the interval
//! follows the cap itself, not only what the title asks for ([`Rate`]), and after a late frame
//! the next one is not let go before that step is over ([`Spacing`]).
//!
//! shortcut: event offsets are ignored (every event is at the tick); tie
//! the clock to presentation if a title paces by them.
#![allow(clippy::not_unsafe_ptr_arg_deref)]

use std::cell::RefCell;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU8, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use crate::object::{HRESULT, S_FALSE, S_OK, This};

/// Spin tail after a high-resolution waitable timer wakes: Windows high-res
/// waitable timers still exhibit ~0.3–0.6 ms wake jitter, so waking ~1.2 ms
/// early and spinning to the exact `Instant` achieves sub-50 us frame pacing
/// while sleeping ~93% of a 16.67 ms interval.
const SPIN_TAIL: Duration = Duration::from_micros(1_200);

/// Thread-local high-resolution waitable timer handle (`CreateWaitableTimerExW`
/// with `CREATE_WAITABLE_TIMER_HIGH_RESOLUTION`, Windows 10 1803+). Falls back
/// to `None` on environments that refuse it so `sleep_precise` degrades cleanly
/// to `std::thread::sleep`.
struct HighResTimer(windows_sys::Win32::Foundation::HANDLE);

impl HighResTimer {
    fn open() -> Option<Self> {
        use windows_sys::Win32::System::Threading::{
            CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, CreateWaitableTimerExW, TIMER_ALL_ACCESS,
        };
        // SAFETY: creating an unnamed, auto-reset high-resolution waitable timer.
        let handle = unsafe {
            CreateWaitableTimerExW(
                std::ptr::null(),
                std::ptr::null(),
                CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
                TIMER_ALL_ACCESS,
            )
        };
        if handle.is_null() { None } else { Some(Self(handle)) }
    }

    fn wait(&self, dur: Duration) -> bool {
        use windows_sys::Win32::System::Threading::{INFINITE, SetWaitableTimer, WaitForSingleObject};
        // Relative waitable timer due time is negative in 100-nanosecond units.
        let ticks_100ns = dur.as_nanos() / 100;
        let Ok(ticks) = i64::try_from(ticks_100ns) else {
            return false;
        };
        if ticks <= 0 {
            return true;
        }
        let due = -ticks;
        // SAFETY: `self.0` is a valid waitable timer handle owned by this thread.
        unsafe {
            if SetWaitableTimer(self.0, &due, 0, None, std::ptr::null(), 0) == 0 {
                return false;
            }
            WaitForSingleObject(self.0, INFINITE) == 0
        }
    }
}

impl Drop for HighResTimer {
    fn drop(&mut self) {
        // SAFETY: `self.0` was returned by `CreateWaitableTimerExW` and is non-null.
        unsafe {
            windows_sys::Win32::Foundation::CloseHandle(self.0);
        }
    }
}

thread_local! {
    static WAIT_TIMER: RefCell<Option<Option<HighResTimer>>> = const { RefCell::new(None) };
}

/// Sleeps for `dur` with sub-50 us precision on Windows 10 1803+ using a
/// cached thread-local high-resolution waitable timer plus a short spin tail.
/// Returns immediately without yielding on `Duration::ZERO` (zero-timeout
/// origin polls and already-late frames).
fn sleep_precise(dur: Duration) {
    if dur.is_zero() {
        return;
    }
    let deadline = Instant::now() + dur;
    if dur > SPIN_TAIL {
        let coarse = dur - SPIN_TAIL;
        let waited = WAIT_TIMER.with(|cell| {
            let mut slot = cell.borrow_mut();
            let timer = slot.get_or_insert_with(HighResTimer::open);
            timer.as_ref().is_some_and(|t| t.wait(coarse))
        });
        if !waited {
            // Fallback for environments without high-resolution waitable timers:
            // coarse `std::thread::sleep` only when there is enough slack to avoid
            // overshooting the spin tail on a 1 ms tick.
            if coarse > Duration::from_millis(2) {
                std::thread::sleep(coarse - Duration::from_millis(1));
            } else {
                std::thread::sleep(dur);
                return;
            }
        }
    }
    // Cap the spin loop to `2 * SPIN_TAIL` in case a fallback sleep returned
    // unexpectedly early, so we never burn CPU indefinitely.
    let mut now = Instant::now();
    if deadline.saturating_duration_since(now) <= SPIN_TAIL * 2 {
        while now < deadline {
            std::hint::spin_loop();
            now = Instant::now();
        }
    } else if now < deadline {
        std::thread::sleep(deadline - now);
    }
}

/// What a wait returns when its time is up first.
const TIMEOUT: HRESULT = S_FALSE;
/// The frame-origin event: the one that starts frames and makes tokens.
const ORIGIN: u32 = 0;
/// Make the frame's token even if the wait times out (the title starts the
/// frame early).
const TOKEN_ON_TIMEOUT: u32 = 2;
const SIXTIETH: Duration = Duration::from_micros(16_667);

struct Clock {
    start: Instant,
    interval: Duration,
    /// The tick number at `start` (ticks go on across interval changes).
    first: u64,
}

static CLOCK: Mutex<Option<Clock>> = Mutex::new(None);
static FRAME: AtomicU64 = AtomicU64::new(0);
/// When the last frame began, for even pacing ([`even_pacing`]).
static LAST_BEGIN: Mutex<Option<Instant>> = Mutex::new(None);

/// How the title's frames are spaced (`LARP_FRAME_PACING`, the menu's `frame_pacing`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum PacingMode {
    /// On the clock's grid: a late frame is followed by one begun at once. (The title's game
    /// clock moves on by a whole step for that one too: the game runs fast for as long.)
    Cap = 0,
    /// The interval follows the last frames' times, slowly (LARPing Man Bad).
    Smooth = 1,
    /// One interval after the last deadline, moved on when a frame is late (LARPing Man Bad).
    Static = 2,
    /// A frame begins at least one interval after the last, never sooner to catch up
    /// (Zelbrad/VIda-LARP 6426a77), and is presented at least one step of the title's game
    /// clock after the last ([`Spacing`]). The default.
    Even = 3,
}

impl PacingMode {
    /// By its name; the default for any other text.
    pub fn of(name: &str) -> Self {
        match name.trim().to_ascii_lowercase().as_str() {
            "cap" => Self::Cap,
            "smooth" => Self::Smooth,
            "static" => Self::Static,
            _ => Self::Even,
        }
    }
}

/// The mode, or `UNREAD` until the environment is read.
static PACING: AtomicU8 = AtomicU8::new(UNREAD);
const UNREAD: u8 = u8::MAX;

/// `LARP_FRAME_PACING`; without it `LARP_EVEN_PACING=0` is `cap`.
fn pacing() -> PacingMode {
    match PACING.load(Ordering::Relaxed) {
        0 => PacingMode::Cap,
        1 => PacingMode::Smooth,
        2 => PacingMode::Static,
        3 => PacingMode::Even,
        _ => {
            let mode = match std::env::var("LARP_FRAME_PACING") {
                Ok(v) => PacingMode::of(&v),
                Err(_) if std::env::var("LARP_EVEN_PACING").is_ok_and(|v| v.trim() == "0") => PacingMode::Cap,
                Err(_) => PacingMode::Even,
            };
            tracing::info!(?mode, "frame pacing");
            PACING.store(mode as u8, Ordering::Relaxed);
            mode
        }
    }
}

/// The mode changed while the title runs.
pub fn set_pacing(mode: PacingMode) {
    PACING.store(mode as u8, Ordering::Relaxed);
    *PACER.lock().unwrap_or_else(|e| e.into_inner()) = Pacer::NEW;
    *LAST_BEGIN.lock().unwrap_or_else(|e| e.into_inner()) = None;
    tracing::info!(?mode, "frame pacing: changed");
}

/// The state of [`PacingMode::Smooth`] and [`PacingMode::Static`], which space the title's
/// blocking wait before each present. (LARPing Man Bad 0.8.1, `frame.rs`.)
struct Pacer {
    deadline: Option<Instant>,
    last: Option<Instant>,
    target_us: f64,
}

static PACER: Mutex<Pacer> = Mutex::new(Pacer::NEW);

impl Pacer {
    const NEW: Self = Self { deadline: None, last: None, target_us: 0.0 };

    /// How long to wait at `now`, at most `limit`.
    fn pace(&mut self, mode: PacingMode, now: Instant, cap: Duration, limit: Duration) -> Duration {
        let cap = cap.max(Duration::from_millis(1));
        if mode == PacingMode::Smooth {
            let wait = self.smooth(now, cap).min(limit);
            self.last = Some(now + wait);
            wait
        } else {
            // A late frame moves the deadlines on: no frames begun at once after it.
            let wait = self.deadline.map_or(Duration::ZERO, |d| d.saturating_duration_since(now)).min(limit);
            self.deadline = Some(now + wait + cap);
            wait
        }
    }

    /// The interval rises faster than it falls, both by a bounded step; a halt of over a quarter
    /// of a second (a loading screen) is left out.
    fn smooth(&mut self, now: Instant, cap: Duration) -> Duration {
        let min = cap.as_nanos() as f64 / 1_000.0;
        let max = min.max(100_000.0);
        self.target_us = self.target_us.clamp(min, max);
        let Some(work) = self.last.map(|l| now.saturating_duration_since(l)) else {
            return Duration::ZERO;
        };
        if work > Duration::from_millis(250) {
            return Duration::ZERO;
        }
        let work = work.as_nanos() as f64 / 1_000.0;
        let off = work.clamp(min, max) - self.target_us;
        self.target_us += if off > 0.0 { (off * 0.25).min(2_000.0) } else { (off * 0.08).max(-500.0) };
        Duration::from_nanos(((self.target_us - work).max(0.0) * 1_000.0) as u64)
    }
}

/// The least time between frames while no window of ours is in front, in microseconds (0: as
/// in front); `u64::MAX` until the environment is read.
static UNFOCUSED_US: AtomicU64 = AtomicU64::new(u64::MAX);
/// The last frame let go in the background: its number and when.
static UNFOCUSED_LAST: Mutex<Option<(u64, Instant)>> = Mutex::new(None);

/// The frame rate in the background (`LARP_UNFOCUSED_FPS`, the menu's `background_fps`); 0: as
/// in front.
pub fn set_unfocused_fps(fps: u32) {
    UNFOCUSED_US.store(1_000_000u64.checked_div(u64::from(fps.min(1_000))).unwrap_or(0), Ordering::Relaxed);
}

fn unfocused_interval() -> Option<Duration> {
    if UNFOCUSED_US.load(Ordering::Relaxed) == u64::MAX {
        set_unfocused_fps(std::env::var("LARP_UNFOCUSED_FPS").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(0));
    }
    match UNFOCUSED_US.load(Ordering::Relaxed) {
        0 => None,
        us => Some(Duration::from_micros(us)),
    }
}

fn in_front() -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};
    let mut of = 0;
    // SAFETY: a window handle asked for just now (or null, answered with 0) and our own out value.
    unsafe { GetWindowThreadProcessId(GetForegroundWindow(), &mut of) };
    of == std::process::id()
}

/// What is left of the background's interval for frame `frame` at `now`: once a frame.
fn unfocused_rest(last: &mut Option<(u64, Instant)>, frame: u64, now: Instant, interval: Duration) -> Duration {
    let rest = match *last {
        Some((of, _)) if of == frame => return Duration::ZERO,
        Some((_, at)) => (at + interval).saturating_duration_since(now),
        None => Duration::ZERO,
    };
    *last = Some((frame, now + rest));
    rest
}

/// In the background, holds the frame about to be presented until the rate chosen for it.
fn hold_in_background() {
    let Some(interval) = unfocused_interval() else { return };
    if in_front() {
        return;
    }
    let rest = {
        let mut last = UNFOCUSED_LAST.lock().unwrap_or_else(|e| e.into_inner());
        unfocused_rest(&mut last, current(), Instant::now(), interval)
    };
    // No spinning: nobody watches the evenness, and the processor is to rest.
    std::thread::sleep(rest);
}

/// What the clock's interval is made from: the title's frame-rate cap and the interval it asks
/// for.
///
/// The two do not agree (build 1.0.2.1). The title asks for whole ticks of a 60 Hz display only,
/// so for a sixtieth of a second at a cap of 40, while its game clock steps by a fortieth: the
/// game ran 1.5 times as fast. And its settings' apply sets the display before it stores the new
/// interval, so a cap changed in play is asked for one change late (#219). (Found by LarpCity
/// (`set_cap`), Fidelity 3106fa0 and Darner cd43d633.)
struct Rate {
    /// The cap in the title's settings, in frames a second (0: none seen).
    cap: u32,
    asked: Duration,
    /// An interval asked for on account of an earlier cap: it does not count.
    stale: Option<Duration>,
    /// Up to this frame the title may still ask for the cap before.
    stale_until: Option<u64>,
}

/// How many frames after a change of the cap the title's asking is still about the one before.
const LATE_FRAMES: u64 = 4;

static RATE: Mutex<Rate> = Mutex::new(Rate::NEW);

fn rate() -> std::sync::MutexGuard<'static, Rate> {
    RATE.lock().unwrap_or_else(|e| e.into_inner())
}

impl Rate {
    const NEW: Self = Self { cap: 0, asked: SIXTIETH, stale: None, stale_until: None };

    /// The least step of the title's game clock (zero while no cap was seen).
    fn least(&self) -> Duration {
        Duration::from_nanos(1_000_000_000u64.checked_div(u64::from(self.cap)).unwrap_or(0))
    }

    /// The clock's interval: never shorter than the cap's. A longer one is the title's own wish
    /// (a cutscene's, or the display's under a cap above 60) unless it is stale.
    fn interval(&self) -> Duration {
        /// (the title asks in whole microseconds)
        const ROUNDING: Duration = Duration::from_micros(2);
        let least = self.least();
        if self.cap == 0 || (self.asked > least + ROUNDING && self.stale != Some(self.asked)) {
            self.asked
        } else {
            least
        }
    }

    /// The title asks for an interval at frame `frame`.
    fn ask(&mut self, asked: Duration, frame: u64) {
        self.asked = asked;
        if self.stale_until.is_some_and(|until| frame <= until) {
            self.stale = Some(asked);
        } else {
            self.stale_until = None;
            if self.stale != Some(asked) {
                self.stale = None;
            }
        }
    }

    /// The title's settings are applied with this cap at frame `frame`; whether it is a new one.
    fn cap(&mut self, fps: u32, frame: u64) -> bool {
        let before = std::mem::replace(&mut self.cap, fps);
        if before == fps {
            return false;
        }
        // The first one seen is no change: what the title asks for is about it.
        if before != 0 {
            self.stale = Some(self.asked);
            self.stale_until = Some(frame + LATE_FRAMES);
        }
        true
    }
}

/// The title's settings are about to be applied with this frame-rate cap.
pub fn set_cap(fps: u32) {
    let mut rate = rate();
    if !rate.cap(fps, current()) {
        return;
    }
    let interval = rate.interval();
    tracing::info!(cap = fps, ?interval, "frame interval: the title's new frame-rate cap");
    // Before the title's first interval there is no clock yet.
    if clock().is_some() {
        set_clock_interval(interval);
    }
}

/// The blocking waits before the presents under [`PacingMode::Even`]: none ends sooner than one
/// step of the title's game clock after the last, so that a frame after a late one takes no less
/// time than the game moves on by.
struct Spacing {
    /// The soonest the next one may end.
    next: Option<Instant>,
}

/// One per event kind, as [`LAST`]: waits for two kinds in a frame do not hold each other.
static SPACING: [Mutex<Spacing>; 3] = [const { Mutex::new(Spacing { next: None }) }; 3];

impl Spacing {
    /// How long to wait at `now`: `wait`, or longer; at most `limit`.
    fn hold(&mut self, now: Instant, wait: Duration, least: Duration, limit: Duration) -> Duration {
        let rest = self.next.map_or(Duration::ZERO, |n| n.saturating_duration_since(now)).min(least);
        let wait = wait.max(rest.min(limit));
        // From when this one is to end, not when the sleep did: its lateness does not add up.
        self.next = Some(now + wait + least);
        wait
    }
}

fn set_clock_interval(interval: Duration) {
    // A new interval starts from now, after the last tick handed out.
    let first = LAST
        .iter()
        .map(|t| t.load(Ordering::Relaxed))
        .max()
        .unwrap_or(0);
    *clock() = Some(Clock {
        start: Instant::now(),
        interval,
        first,
    });
}

fn clock() -> std::sync::MutexGuard<'static, Option<Clock>> {
    CLOCK.lock().unwrap_or_else(|e| e.into_inner())
}

/// Device method: a frame every `length` microseconds. The period is how
/// many intervals a frame may take to reach the display (pipeline depth),
/// not part of the rate.
pub(crate) extern "system" fn set_interval(
    _: This,
    _output: This,
    length: u32,
    _period: u32,
    _flags: u32,
) -> HRESULT {
    let mut rate = rate();
    rate.ask(if length == 0 { SIXTIETH } else { Duration::from_micros(u64::from(length)) }, current());
    let interval = rate.interval();
    tracing::info!(?interval, asked_us = length, cap = rate.cap, "frame interval: asked by the title");
    set_clock_interval(interval);
    S_OK
}

/// The clock's interval now (a sixtieth before the title set one).
fn clock_interval() -> Duration {
    clock().as_ref().map_or(SIXTIETH, |c| c.interval)
}

/// Device method: events are scheduled at every tick.
pub(crate) extern "system" fn schedule(
    _: This,
    _kind: u32,
    _offset: u32,
    _list: *const u8,
    _flags: u32,
) -> HRESULT {
    S_OK
}

/// Frames begun so far (frame waits that ended).
pub fn current() -> u64 {
    FRAME.load(Ordering::Relaxed)
}

/// Per event kind (origin, vblank, flip and later kinds): the last tick a
/// wait for it ended on.
static LAST: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];

fn last(kind: u32) -> &'static AtomicU64 {
    &LAST[(kind as usize).min(LAST.len() - 1)]
}

/// The next tick after now and after the last one a wait for `kind` ended
/// on (an event happens once per tick: a wait woken a little early must not
/// let the next one end on the same tick), and how long until it.
fn next_tick(kind: u32) -> (u64, Duration) {
    let mut clock = clock();
    let c = clock.get_or_insert_with(|| Clock {
        start: Instant::now(),
        interval: SIXTIETH,
        first: 0,
    });
    let elapsed = c.start.elapsed().as_nanos();
    let interval = c.interval.as_nanos().max(1);
    let tick =
        (c.first + (elapsed / interval + 1) as u64).max(last(kind).load(Ordering::Relaxed) + 1);
    let at = u128::from(tick - c.first) * interval;
    (
        tick,
        Duration::from_nanos(at.saturating_sub(elapsed) as u64),
    )
}

/// Device method: blocks until the next tick (or the time-out); an origin
/// wait then hands out the new frame's token. Other events keep the token
/// the title passes. Ticks are absolute (start plus whole intervals), so
/// lateness never accumulates.
pub(crate) extern "system" fn wait(
    _: This,
    kind: u32,
    timeout_ms: u32,
    _list: *const u8,
    flags: u32,
    token: *mut u64,
) -> HRESULT {
    larp_tracy::title_thread_name("title: waits for frame events");
    let _zones = crate::submitzones::enter(crate::submitzones::Place::FrameWait);
    let origin = kind == ORIGIN;
    let (mut tick, mut wait) = next_tick(kind);
    let limit = Duration::from_millis(u64::from(timeout_ms));
    // A poll: its time is up before the clock's next tick can come.
    let _timed = crate::framewaits::call(if limit < clock_interval() {
        crate::framewaits::Call::EventPoll
    } else {
        crate::framewaits::Call::EventWait
    });
    // A blocking wait for an event that has happened since the last wait
    // for it ended (a frame took longer than a tick) ends at once, on the
    // tick that passed: sleeping on to the next one cost 17 ms of every
    // 730 ms frame (one run: "2.0 frame waits sleeping 16.8 ms"). Polls (a
    // time-out shorter than a tick) answer as before.
    let blocking = limit >= clock_interval();
    let mode = pacing();
    let even = origin && mode == PacingMode::Even && blocking;
    if even {
        // Even pacing: a frame begins one interval after the last one
        // began, or at once if it is late, but never sooner. On the grid a late frame is
        // followed by one begun at once to catch up (presents 14 ms apart after 45 ms ones at a
        // 33 ms cap), which frame generation shows as a judder.
        let begun = *LAST_BEGIN.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        wait = begun.map_or(Duration::ZERO, |b| (b + clock_interval()).saturating_duration_since(now));
    } else if !origin && blocking && matches!(mode, PacingMode::Smooth | PacingMode::Static) {
        wait = PACER.lock().unwrap_or_else(|e| e.into_inner()).pace(mode, Instant::now(), clock_interval(), limit);
    } else if limit >= wait
        && tick > last(kind).load(Ordering::Relaxed) + 1
    {
        tick -= 1;
        wait = Duration::ZERO;
    }
    if !origin && blocking && mode == PacingMode::Even {
        let least = rate().least();
        let spacing = &SPACING[(kind as usize).min(SPACING.len() - 1)];
        wait = spacing.lock().unwrap_or_else(|e| e.into_inner()).hold(Instant::now(), wait, least, limit);
    }
    crate::framewaits::slept(wait.min(limit).as_micros() as u64);
    let hr = if wait > limit {
        sleep_precise(limit);
        TIMEOUT
    } else {
        sleep_precise(wait);
        last(kind).fetch_max(tick, Ordering::Relaxed);
        if even {
            // The begin kept on the even schedule when on time (the sleep's few hundred
            // microseconds over do not add up), moved to now when late.
            let now = Instant::now();
            let mut begun = LAST_BEGIN.lock().unwrap_or_else(|e| e.into_inner());
            let target = begun.map_or(now, |b| b + clock_interval());
            *begun = Some(if now.saturating_duration_since(target) < Duration::from_millis(2) { target } else { now });
        }
        S_OK
    };
    if !origin && blocking {
        hold_in_background();
    }
    #[cfg(feature = "diagnostics")]
    {
        use crate::copystat::{C, add};
        add(C::PaceWaits, 1);
        add(C::PaceUs, wait.min(limit).as_micros() as u64);
    }
    // A frame begun on a time-out takes no tick: its flip still does.
    if origin && (hr == S_OK || flags & TOKEN_ON_TIMEOUT != 0) {
        // Tokens count frames (consecutive), not ticks.
        let frame = FRAME.fetch_add(1, Ordering::Relaxed) + 1;
        // The title's frame as it begins one: the origin event's new token.
        larp_tracy::frame_mark_named!("title frame (origin event)");
        crate::host::tick();
        crate::stall::start();
        crate::reflex::submit_begin();
        if !token.is_null() {
            // SAFETY: checked non-null; the title passes its token.
            unsafe { token.write(frame) };
        }
    }
    #[cfg(feature = "diagnostics")]
    tracing::trace!(
        kind,
        timeout_ms,
        flags,
        hr,
        tick,
        wait_us = wait.as_micros() as u64,
        frame = current(),
        "frame wait: returned"
    );
    hr
}

/// Device method: no statistics are kept, so none are returned.
pub(crate) extern "system" fn statistics(
    _: This,
    _token: u64,
    _kinds: u32,
    count: *mut u32,
    _out: *mut u8,
) -> HRESULT {
    if !count.is_null() {
        // SAFETY: checked non-null.
        unsafe { count.write(0) };
    }
    S_OK
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sleep_precise_zero_returns_immediately() {
        let t = Instant::now();
        for _ in 0..1000 {
            sleep_precise(Duration::ZERO);
        }
        assert!(t.elapsed() < Duration::from_millis(50));
    }

    #[test]
    fn sleep_precise_reaches_deadline() {
        let target = Duration::from_millis(5);
        let t = Instant::now();
        sleep_precise(target);
        let elapsed = t.elapsed();
        assert!(elapsed >= target, "woke early: {elapsed:?} < {target:?}");
    }

    #[test]
    fn a_late_frame_is_not_caught_up_and_a_loading_screen_is_left_out() {
        let ms = Duration::from_millis;
        let (cap, limit, start) = (ms(10), ms(1000), Instant::now());
        let mut p = Pacer::NEW;
        assert_eq!(p.pace(PacingMode::Static, start, cap, limit), ms(0));
        assert_eq!(p.pace(PacingMode::Static, start + ms(4), cap, limit), ms(6));
        assert_eq!(p.pace(PacingMode::Static, start + ms(45), cap, limit), ms(0));
        assert_eq!(p.pace(PacingMode::Static, start + ms(47), cap, limit), ms(8), "a whole interval after the late one");
        assert_eq!(p.pace(PacingMode::Static, start + ms(56), cap, ms(3)), ms(3), "never over the title's own limit");
        let mut p = Pacer::NEW;
        let mut now = start;
        assert_eq!(p.pace(PacingMode::Smooth, now, cap, limit), ms(0));
        for _ in 0..200 {
            now += ms(20);
            now += p.pace(PacingMode::Smooth, now, cap, limit);
        }
        assert!((p.target_us - 20_000.0).abs() < 200.0, "{}", p.target_us);
        now += ms(12);
        let wait = p.pace(PacingMode::Smooth, now, cap, limit);
        assert!(wait > ms(6) && wait < ms(8), "a quick frame is held near the others: {wait:?}");
        assert_eq!(p.pace(PacingMode::Smooth, now + ms(900), cap, limit), ms(0));
        assert!(p.target_us > 15_000.0);
    }

    #[test]
    fn the_background_rate_holds_each_frame_once() {
        let ms = Duration::from_millis;
        let (every, start) = (ms(50), Instant::now());
        let mut last = None;
        assert_eq!(unfocused_rest(&mut last, 1, start, every), ms(0));
        assert_eq!(unfocused_rest(&mut last, 1, start + ms(5), every), ms(0), "its second wait");
        assert_eq!(unfocused_rest(&mut last, 2, start + ms(10), every), ms(40));
        assert_eq!(unfocused_rest(&mut last, 3, start + ms(60), every), ms(40));
        assert_eq!(unfocused_rest(&mut last, 4, start + ms(500), every), ms(0));
        assert_eq!(PacingMode::of("static"), PacingMode::Static);
        assert_eq!(PacingMode::of(""), PacingMode::Even);
    }

    const THIRTIETH: Duration = Duration::from_nanos(33_333_333);

    #[test]
    fn the_cap_paces_whatever_shorter_interval_the_title_asks_for() {
        let us = Duration::from_micros;
        // (cap, what the title asks for, the clock's interval)
        for (cap, asked, interval) in [
            (0, 16_667, us(16_667)),
            (25, 33_333, us(40_000)),
            (30, 33_333, THIRTIETH),
            (40, 16_667, us(25_000)),
            (60, 16_667, Duration::from_nanos(16_666_666)),
            // A cutscene's 30, and the display's 60 without a cap: the title's own wish.
            (60, 33_333, us(33_333)),
            (1000, 16_667, us(16_667)),
        ] {
            let mut r = Rate::NEW;
            assert_eq!(r.cap(cap, 0), cap != 0);
            r.ask(us(asked), 0);
            assert_eq!(r.interval(), interval, "cap {cap}, asked {asked}");
            assert!(!r.cap(cap, 9), "the same cap again is no change");
            assert_eq!(r.interval(), interval);
        }
    }

    /// The title asks one change late (#219).
    #[test]
    fn a_cap_changed_in_play_paces_at_once() {
        let us = Duration::from_micros;
        let mut r = Rate::NEW;
        r.cap(30, 0);
        r.ask(us(33_333), 0);
        let (mut late, mut frame) = (33_333, 100);
        for (cap, own) in [(60, 16_667), (30, 33_333), (60, 16_667), (40, 16_667), (30, 33_333)] {
            let least = Duration::from_nanos(1_000_000_000 / u64::from(cap));
            assert!(r.cap(cap, frame));
            assert_eq!(r.interval(), least, "cap {cap} before the title asks");
            r.ask(us(late), frame + 1);
            assert_eq!(r.interval(), least, "cap {cap}, asked for the one before");
            (late, frame) = (own, frame + 100);
        }
        // Long after a change a longer interval is the title's own wish.
        r.cap(60, 1000);
        r.ask(us(33_333), 1001);
        r.ask(us(16_667), 2000);
        r.ask(us(33_333), 3000);
        assert_eq!(r.interval(), us(33_333));
    }

    /// Frames of `work` one after the other on the clock's grid, each ended by a blocking wait as
    /// `wait` has it: how far the title's game clock goes and how long they took.
    fn play(work: &[u64], interval: Duration, least: Duration, held: bool) -> (Duration, Duration) {
        let start = Instant::now();
        let mut spacing = Spacing { next: None };
        let (mut now, mut last, mut game) = (start, 0u128, Duration::ZERO);
        for &w in work {
            let begun = now;
            now += Duration::from_millis(w);
            let elapsed = (now - start).as_nanos();
            let mut tick = (elapsed / interval.as_nanos() + 1).max(last + 1);
            let mut wait = Duration::from_nanos((tick * interval.as_nanos()).saturating_sub(elapsed) as u64);
            if tick > last + 1 {
                tick -= 1;
                wait = Duration::ZERO;
            }
            last = tick;
            now += if held { spacing.hold(now, wait, least, Duration::from_secs(1)) } else { wait };
            game += (now - begun).max(least);
        }
        (game, now - start)
    }

    const WORK: [&[u64]; 5] =
        [&[45, 10, 45, 10, 20, 90, 5, 5, 5], &[34, 32, 34, 32, 34, 32], &[5; 20], &[60; 20], &[17, 15, 40, 2, 2, 2, 2]];

    #[test]
    fn the_game_never_runs_faster_than_the_time_that_passes() {
        for interval in [THIRTIETH, Duration::from_millis(25), SIXTIETH] {
            for work in WORK {
                // The first frame has none before it to be measured from.
                let (game, real) = play(work, interval, interval, true);
                assert!(game <= real + Duration::from_nanos(work.len() as u64), "{work:?} at {interval:?}: {game:?} in {real:?}");
            }
        }
        let (game, real) = play(WORK[0], THIRTIETH, THIRTIETH, false);
        assert!(game > real, "the frames after a late one came early");
    }

    /// Without a cap the title's step is a millisecond: frames come as they did.
    #[test]
    fn without_a_cap_nothing_is_held() {
        for work in WORK {
            let least = Duration::from_millis(1);
            assert_eq!(play(work, SIXTIETH, least, true), play(work, SIXTIETH, least, false), "{work:?}");
        }
    }

    #[test]
    fn a_late_sleep_does_not_add_up_and_the_limit_holds() {
        let ms = Duration::from_millis;
        let (least, start) = (ms(20), Instant::now());
        let mut s = Spacing { next: None };
        assert_eq!(s.hold(start, ms(0), least, ms(1000)), ms(0));
        assert_eq!(s.hold(start + ms(5), ms(3), least, ms(1000)), ms(15));
        // That sleep ended a millisecond late.
        assert_eq!(s.hold(start + ms(26), ms(0), least, ms(1000)), ms(14));
        assert_eq!(s.hold(start + ms(41), ms(0), least, ms(4)), ms(4));
    }
}
