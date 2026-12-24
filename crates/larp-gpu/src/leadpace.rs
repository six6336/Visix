//! The wait before a game tick that keeps the card fed, in the driver's place (`crate::reflex`,
//! `LARP_REFLEX_SLEEP`).
//!
//! Reflex's sleep starts each tick as late as the card can take the frame, by the driver's own
//! estimate. A tick or a submission that takes a few milliseconds longer than the last finds the
//! card already standing: on a card that is the bound that is frame time lost, one to two
//! milliseconds a frame in a busy street. With the title's asynchronous compute, whose second
//! queue the driver's estimate does not see right, it slept 26 of 41 ms while the card stood 10.
//!
//! This wait aims at a lead: that a frame's first lists reach the card's queue a few milliseconds
//! ([`LEAD_US`]) before the card has run the frame before. It measures the lead of each frame (the
//! fence behind everything sent before the frame's first lists against when those were sent;
//! negative where the card stood idle) and spaces the ticks by the frames' own period, shifted by
//! a part of what the lead is off ([`Ticks::next`]). A processor that is the bound has no lead to
//! give: nothing is waited then. The pad's way to the screen is longer than with the driver's
//! sleep by the lead, and shorter than with none, where frames queue up to the title's own limit.
//!
//! A frame's first lists are small, and the title sends the heavy ones ten and more milliseconds
//! later. With the first ones early and the others late the card stood in the middle of every frame
//! (seven of 33 ms while running through a street), and since the ticks follow the period the card's
//! frames have, waits of 12 to 18 ms kept it so: neither a lead nor the driver's estimate shows it.
//! So what the card stood between a frame's lists is counted too ([`stood`]), and the lead aimed at
//! grows by a part of it each frame, up to [`MORE_US`], and shrinks again while the card is fed.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct3D12::ID3D12Fence;

/// The lead aimed at, in microseconds (`LARP_REFLEX_LEAD_US`).
const LEAD_US: f64 = 4_000.0;
/// The part of a lead's error a tick is shifted by. A lead is known one to two frames after the
/// tick it came from, which a larger part would answer twice.
const PART: f64 = 0.2;
/// The part of a new period taken into the mean.
const PERIOD_PART: f64 = 0.1;
/// The most the lead aimed at grows by while the card stands inside its frames.
const MORE_US: f64 = 20_000.0;
/// The part of a frame's standing it grows by, and what it shrinks by a frame, µs: about 0.2 ms of
/// standing a frame is where the two are even.
const MORE_PART: f64 = 0.25;
const LESS_US: f64 = 50.0;
/// Never more than this before one tick.
const MOST_US: f64 = 50_000.0;

/// What the ticks are spaced by.
#[derive(Debug, Clone, Copy, Default)]
struct Ticks {
    /// The mean time between the ends of the card's frames, µs; 0 before the first.
    period: f64,
    /// The last lead measured and not yet answered, µs.
    lead: Option<f64>,
    /// When the last tick began, µs of [`epoch`].
    last: Option<f64>,
    /// What the card stood between the lists of a frame since the last tick, µs ([`stood`]).
    stood: f64,
    /// What is aimed at past the lead asked for, µs.
    more: f64,
    /// The last tick was waited for.
    waited: bool,
}

impl Ticks {
    /// The card ended a frame `us` after the one before it.
    fn ended(&mut self, us: f64) {
        // A load, a pause or the first frames: begun anew.
        if !(1_000.0..250_000.0).contains(&us) {
            self.period = 0.0;
        } else if self.period == 0.0 {
            self.period = us;
        } else {
            // One long frame is no new period.
            self.period += (us.min(self.period * 1.5) - self.period) * PERIOD_PART;
        }
    }

    /// How long a tick that could begin at `now` waits (µs), for a lead of `aim`.
    fn next(&mut self, now: f64, aim: f64) -> f64 {
        let Some(last) = self.last.filter(|_| self.period > 0.0) else {
            self.last = Some(now);
            return 0.0;
        };
        // Only a wait can be shortened: with none, a larger lead would be owed for nothing.
        let stood = std::mem::take(&mut self.stood);
        if self.waited {
            self.more += stood * MORE_PART;
        }
        self.more = (self.more - LESS_US).clamp(0.0, MORE_US);
        let aim = aim + self.more;
        // More lead than aimed at: this tick later. A frame late by much is answered in steps.
        let shift = self.lead.take().map_or(0.0, |lead| ((lead - aim) * PART).clamp(-4_000.0, 2_000.0));
        let wait = (last + self.period + shift - now).clamp(0.0, MOST_US);
        self.last = Some(now + wait);
        self.waited = wait >= 100.0;
        wait
    }
}

static TICKS: Mutex<Ticks> = Mutex::new(Ticks { period: 0.0, lead: None, last: None, stood: 0.0, more: 0.0, waited: false });

fn epoch() -> Instant {
    static EPOCH: OnceLock<Instant> = OnceLock::new();
    *EPOCH.get_or_init(Instant::now)
}

fn us(at: Instant) -> f64 {
    at.saturating_duration_since(epoch()).as_nanos() as f64 / 1e3
}

fn ticks() -> std::sync::MutexGuard<'static, Ticks> {
    TICKS.lock().unwrap_or_else(|e| e.into_inner())
}

/// The lead aimed at: `LARP_REFLEX_LEAD_US`, else [`LEAD_US`].
fn aim() -> f64 {
    static AIM: OnceLock<f64> = OnceLock::new();
    *AIM.get_or_init(|| {
        let aim = std::env::var("LARP_REFLEX_LEAD_US").ok().and_then(|v| v.trim().parse::<f64>().ok()).filter(|v| (0.0..=30_000.0).contains(v));
        let aim = aim.unwrap_or(LEAD_US);
        tracing::info!(lead_us = aim, "Reflex: the ticks are spaced by the layer, for the card to have its next frame this much early");
        aim
    })
}

/// Ticks are spaced here: leads are measured while this is set.
static MEASURED: AtomicBool = AtomicBool::new(false);
/// The next lists to the graphics queue are a frame's first.
static FIRST: AtomicBool = AtomicBool::new(false);

/// For the log: leads measured, their sum (µs, offset by 100 ms each to stay positive), and those
/// below zero.
static LEADS: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];

/// For the log: what the card stood between the lists of a frame, µs.
static STOOD: AtomicU64 = AtomicU64::new(0);

/// The ticks are no longer spaced here (the driver's sleep, or none).
pub(crate) fn off() {
    if MEASURED.swap(false, Relaxed) {
        *ticks() = Ticks::default();
    }
}

/// Waits before a tick; how long, in microseconds.
pub(crate) fn before_tick() -> u64 {
    let aim = aim();
    MEASURED.store(true, Relaxed);
    let now = Instant::now();
    let wait = ticks().next(us(now), aim);
    if wait >= 100.0 {
        std::thread::sleep(Duration::from_nanos((wait * 1e3) as u64));
    }
    now.elapsed().as_micros() as u64
}

/// The title's submit thread begins a frame.
pub(crate) fn frame_begins() {
    if MEASURED.load(Relaxed) {
        FIRST.store(true, Relaxed);
    }
}

/// Whether the lists about to go to the graphics queue are a frame's first, to be given to
/// [`first_lists`]; once a frame.
#[inline]
pub(crate) fn first() -> bool {
    FIRST.load(Relaxed) && FIRST.swap(false, Relaxed)
}

/// Lists of a frame, not its first, went to a graphics queue that had stood since `since`.
pub(crate) fn stood(since: Instant) {
    if MEASURED.load(Relaxed) {
        // (A pause or a load is no frame's.)
        let us = (since.elapsed().as_nanos() as f64 / 1e3).min(30_000.0);
        ticks().stood += us;
        STOOD.fetch_add(us as u64, Relaxed);
    }
}

/// A frame's first lists went to the graphics queue at `at`; `fence` reaches `value` behind
/// everything sent there before. `idle`: the queue has stood since then with nothing to run.
pub(crate) fn first_lists(at: Instant, fence: &ID3D12Fence, value: u64, idle: Option<Instant>) {
    static TO: OnceLock<Option<Sender<Sent>>> = OnceLock::new();
    let to = TO.get_or_init(|| {
        let (to, sent) = channel::<Sent>();
        std::thread::Builder::new()
            .name("larp-lead".to_owned())
            .spawn(move || watch(&sent))
            .map_err(|e| tracing::warn!(error = %e, "Reflex: no thread to measure the card's lead; ticks are spaced by the period alone"))
            .ok()?;
        Some(to)
    });
    if let Some(to) = to {
        let _ = to.send(Sent { at, fence: fence.clone(), value, idle });
    }
}

struct Sent {
    at: Instant,
    fence: ID3D12Fence,
    value: u64,
    idle: Option<Instant>,
}

/// Measures each frame's lead as the card gets there, one after another.
fn watch(sent: &std::sync::mpsc::Receiver<Sent>) {
    let mut before: Option<Instant> = None;
    while let Ok(s) = sent.recv() {
        let ended = match s.idle {
            Some(since) => since,
            None => {
                // SAFETY: a live fence of the host's, a value whose signal is on its queue; a null
                // event makes the call wait.
                let waited = unsafe { s.fence.SetEventOnCompletion(s.value, windows::Win32::Foundation::HANDLE::default()) };
                if waited.is_err() {
                    before = None;
                    continue;
                }
                Instant::now()
            }
        };
        let lead = if ended >= s.at { (ended - s.at).as_nanos() as f64 / 1e3 } else { -((s.at - ended).as_nanos() as f64 / 1e3) };
        let period = before.replace(ended).map(|b| ended.saturating_duration_since(b).as_nanos() as f64 / 1e3);
        let mut ticks = ticks();
        if let Some(period) = period {
            ticks.ended(period);
        }
        ticks.lead = Some(lead.clamp(-50_000.0, 100_000.0));
        drop(ticks);
        LEADS[0].fetch_add(1, Relaxed);
        LEADS[1].fetch_add((lead + 100_000.0).max(0.0) as u64, Relaxed);
        LEADS[2].fetch_add(u64::from(lead < 0.0), Relaxed);
    }
}

/// For the Reflex line: the leads since the last, if any were measured.
pub(crate) fn line() -> Option<String> {
    let [n, sum, below] = LEADS.each_ref().map(|c| c.swap(0, Relaxed));
    let stood = STOOD.swap(0, Relaxed);
    let more = ticks().more;
    (n != 0).then(|| {
        format!(
            "; a frame's first lists reached the card {:.1} ms on average before it had run the frame before, in {below} of {n} too late; it stood {:.2} ms a frame between a frame's lists, for which {:.1} ms more are aimed at now",
            sum as f64 / n as f64 / 1e3 - 100.0,
            stood as f64 / n as f64 / 1e3,
            more / 1e3
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Frames of a card that takes `card` ms each and a processor that takes `tick` ms for the tick
    /// and `submit` ms from its end to the frame's first lists: the leads and the frames' period of
    /// the last of them.
    fn play(card: impl Fn(usize) -> f64, tick: f64, submit: f64) -> (Vec<f64>, f64) {
        play_in_two(card, tick, submit, 0.0, 0.0)
    }

    /// [`play`] with the card's work in two parts: `small` with the first lists, the rest `later`
    /// after them.
    fn play_in_two(card: impl Fn(usize) -> f64, tick: f64, submit: f64, small: f64, later: f64) -> (Vec<f64>, f64) {
        let mut ticks = Ticks::default();
        let (mut now, mut card_free, mut ended_before) = (0.0f64, 0.0f64, None::<f64>);
        let mut known: std::collections::VecDeque<(f64, f64, f64)> = Default::default();
        let (mut leads, mut ends) = (Vec::new(), Vec::new());
        for n in 0..600 {
            // What the card has ended by now is known.
            while known.front().is_some_and(|k| k.0 <= now) {
                let (at, period, lead) = known.pop_front().unwrap();
                let _ = at;
                if period > 0.0 {
                    ticks.ended(period);
                }
                ticks.lead = Some(lead);
            }
            now += ticks.next(now, LEAD_US);
            let sent = now + tick + submit;
            let lead = card_free - sent;
            known.push_back((card_free.max(sent), ended_before.map_or(0.0, |b| card_free - b), lead));
            ended_before = Some(card_free);
            let first_ran = card_free.max(sent) + small;
            ticks.stood += (sent + later - first_ran).max(0.0);
            card_free = first_ran.max(sent + later) + card(n) - small;
            leads.push(lead);
            ends.push(card_free);
            // The title begins the next tick when this one ends; two frames may be under way.
            now = (now + tick).max(if n >= 2 { ends[n - 2] } else { 0.0 });
        }
        let last = ends.len() - 1;
        (leads.split_off(300), (ends[last] - ends[last - 200]) / 200.0)
    }

    #[test]
    fn a_card_that_is_the_bound_gets_its_frames_early_and_never_stands() {
        let (leads, period) = play(|_| 33_000.0, 16_000.0, 4_000.0);
        assert!((period - 33_000.0).abs() < 50.0, "{period}");
        assert!(leads.iter().all(|l| (2_000.0..6_000.0).contains(l)), "{leads:?}");
    }

    #[test]
    fn frames_that_differ_by_a_few_milliseconds_seldom_leave_it_standing() {
        let card = |n: usize| 33_000.0 + 1_500.0 * ((n * 7919 % 13) as f64 / 6.0 - 1.0);
        let (leads, period) = play(card, 16_000.0, 4_000.0);
        assert!(period < 33_100.0, "{period}");
        assert!(leads.iter().filter(|l| **l < 0.0).count() < 6, "{leads:?}");
        assert!(leads.iter().sum::<f64>() / (leads.len() as f64) < 9_000.0, "{leads:?}");
    }

    #[test]
    fn a_processor_that_is_the_bound_is_not_held_back() {
        let (_, period) = play(|_| 10_000.0, 16_000.0, 4_000.0);
        assert!((period - 16_000.0).abs() < 400.0, "{period}");
    }

    /// The street run through: 26 ms of work on the card, 1 of them in the first lists and the rest
    /// 14 ms later. With a lead for the first lists alone the frame stayed at 33 ms and more.
    #[test]
    fn a_card_that_stands_inside_its_frames_is_given_them_earlier() {
        let (leads, period) = play_in_two(|_| 26_000.0, 16_000.0, 4_000.0, 1_000.0, 14_000.0);
        assert!(period < 26_400.0, "{period}");
        // As early as that needs, not as early as it could be.
        assert!(leads.iter().all(|l| *l < 18_000.0), "{leads:?}");
    }

    #[test]
    fn what_is_aimed_at_past_the_lead_goes_again_and_is_not_owed_without_a_wait() {
        let mut t = Ticks { period: 33_000.0, last: Some(0.0), stood: 8_000.0, waited: true, ..Default::default() };
        t.next(10_000.0, LEAD_US);
        assert_eq!(t.more, 8_000.0 * MORE_PART - LESS_US);
        for n in 1..60 {
            t.next(10_000.0 + f64::from(n) * 33_000.0, LEAD_US);
        }
        assert_eq!(t.more, 0.0);
        (t.stood, t.waited) = (8_000.0, false);
        t.next(3_000_000.0, LEAD_US);
        assert_eq!((t.more, t.stood), (0.0, 0.0));
    }

    #[test]
    fn a_load_begins_anew() {
        let mut t = Ticks { period: 33_000.0, lead: Some(0.0), last: Some(0.0), ..Default::default() };
        t.ended(900_000.0);
        assert_eq!(t.period, 0.0);
        assert_eq!(t.next(1_000_000.0, LEAD_US), 0.0);
    }
}
