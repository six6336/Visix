//! Two ways of one thing by turns in one run, for measuring (`LARP_AB=<name>[:<seconds a turn>]`; off
//! unless set).
//!
//! Two runs of the title differ by more than most changes are worth: other people walk by, the clock and
//! the weather have moved, the card is warmer. Turns of a few seconds in one run see the same scene, so
//! what is left between them is the change. The part named asks [`way`] each time it chooses; the meter
//! gives [`frame`] each time between presents, and the medians of both ways are logged after each pair of
//! turns.

use std::sync::{Mutex, OnceLock};
use std::time::Instant;

struct Turns {
    name: String,
    seconds: f64,
    start: Instant,
}

/// Seconds after a change of ways that are not counted: frames under way were begun the other way.
const SETTLE: f64 = 1.0;

fn turns() -> Option<&'static Turns> {
    static TURNS: OnceLock<Option<Turns>> = OnceLock::new();
    TURNS
        .get_or_init(|| {
            let (name, seconds) = parse(&std::env::var("LARP_AB").ok()?)?;
            tracing::info!(name, seconds, "two ways by turns, for measuring (LARP_AB)");
            Some(Turns { name, seconds, start: Instant::now() })
        })
        .as_ref()
}

fn parse(value: &str) -> Option<(String, f64)> {
    let (name, seconds) = value.trim().split_once(':').unwrap_or((value.trim(), "8"));
    let seconds = seconds.trim().parse::<f64>().ok().filter(|s| *s > SETTLE)?;
    (!name.is_empty()).then(|| (name.trim().to_owned(), seconds))
}

/// The turn at `elapsed` seconds: how many before it, and the seconds into it.
fn turn(elapsed: f64, seconds: f64) -> (u64, f64) {
    let n = (elapsed / seconds).floor();
    (n as u64, elapsed - n * seconds)
}

/// The way whose turn it is for the part `name`: `Some(false)` the first (without the change), `Some(true)`
/// the second; `None` where nothing or another part is measured.
pub(crate) fn way(name: &str) -> Option<bool> {
    let t = turns().filter(|t| t.name == name)?;
    Some(turn(t.start.elapsed().as_secs_f64(), t.seconds).0 % 2 == 1)
}

struct Seen {
    at: u64,
    /// Times between presents, µs: this pair of turns' and the run's, of each way.
    pair: [Vec<u32>; 2],
    run: [Vec<u32>; 2],
}

static SEEN: Mutex<Seen> = Mutex::new(Seen { at: 0, pair: [const { Vec::new() }; 2], run: [const { Vec::new() }; 2] });

/// Median, mean and 99th percentile in ms.
fn sums(times: &mut [u32]) -> [f64; 3] {
    if times.is_empty() {
        return [0.0; 3];
    }
    times.sort_unstable();
    let at = |share: f64| f64::from(times[((times.len() - 1) as f64 * share).round() as usize]) / 1e3;
    [at(0.5), times.iter().map(|&t| f64::from(t)).sum::<f64>() / times.len() as f64 / 1e3, at(0.99)]
}

/// Counts a time between two presents of `us` microseconds.
pub(crate) fn frame(us: u32) {
    let Some(t) = turns() else { return };
    let (n, into) = turn(t.start.elapsed().as_secs_f64(), t.seconds);
    let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    if n / 2 != seen.at / 2 {
        let mut pair = std::mem::take(&mut seen.pair);
        let [a, b] = [sums(&mut pair[0]), sums(&mut pair[1])];
        for (run, new) in seen.run.iter_mut().zip(&pair) {
            run.extend_from_slice(new);
        }
        let [ra, rb] = [sums(&mut seen.run[0].clone()), sums(&mut seen.run[1].clone())];
        tracing::info!(
            "A/B {}: this pair {:.2} -> {:.2} ms (mean {:.2} -> {:.2}, 99th {:.1} -> {:.1}; {} and {} frames); the run {:.2} -> {:.2}",
            t.name, a[0], b[0], a[1], b[1], a[2], b[2], pair[0].len(), pair[1].len(), ra[0], rb[0],
        );
    }
    seen.at = n;
    if into >= SETTLE {
        seen.pair[(n % 2) as usize].push(us);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_part_and_its_turn_are_read() {
        assert_eq!(parse("reflex"), Some(("reflex".to_owned(), 8.0)));
        assert_eq!(parse(" clear:5 "), Some(("clear".to_owned(), 5.0)));
        assert_eq!(parse(""), None);
        assert_eq!(parse("clear:0.5"), None, "no longer than the settling");
        assert_eq!(parse("clear:x"), None);
    }

    #[test]
    fn turns_follow_each_other() {
        assert_eq!(turn(0.0, 8.0), (0, 0.0));
        assert_eq!(turn(17.0, 8.0), (2, 1.0));
        assert_eq!(turn(9.5, 8.0), (1, 1.5));
    }

    #[test]
    fn the_sums_of_times() {
        assert_eq!(sums(&mut []), [0.0; 3]);
        assert_eq!(sums(&mut [3000, 1000, 2000]), [2.0, 2.0, 3.0]);
    }
}
