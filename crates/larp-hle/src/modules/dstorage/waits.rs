//! How long the title waits for storage, in every build: one line at most
//! each half minute, from a worker. The queue's wait (from Submit until a
//! worker takes the request) says whether the workers get to run; the status
//! wait (from Submit to the status entry the title polls) is what the title
//! sees of it, so late map data shows here.

use std::sync::atomic::{AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

const EVERY_MS: u64 = 30_000;
/// Upper ends of the buckets in milliseconds; one more bucket is over them.
const ENDS_MS: [u64; 6] = [4, 16, 50, 100, 500, 2000];

struct Waits {
    counts: [AtomicU32; ENDS_MS.len() + 1],
    longest_us: AtomicU64,
}

static QUEUE: Waits = Waits::new();
static STATUS: Waits = Waits::new();

impl Waits {
    const fn new() -> Waits {
        Waits { counts: [const { AtomicU32::new(0) }; ENDS_MS.len() + 1], longest_us: AtomicU64::new(0) }
    }

    fn add(&self, wait: Duration) {
        self.counts[bucket(wait)].fetch_add(1, Relaxed);
        self.longest_us.fetch_max(wait.as_micros() as u64, Relaxed);
    }

    /// The counts since the last call, by bucket, and the longest wait.
    fn take(&self) -> ([u32; ENDS_MS.len() + 1], f64) {
        (std::array::from_fn(|i| self.counts[i].swap(0, Relaxed)), self.longest_us.swap(0, Relaxed) as f64 / 1000.0)
    }
}

fn bucket(wait: Duration) -> usize {
    ENDS_MS.iter().position(|&end| wait <= Duration::from_millis(end)).unwrap_or(ENDS_MS.len())
}

/// A status entry was written, `wait` after its Submit.
pub(super) fn status(wait: Duration) {
    STATUS.add(wait);
}

/// A worker took a request, `wait` after its Submit. Called with no lock held.
pub(super) fn queue(wait: Duration) {
    QUEUE.add(wait);
    static START: OnceLock<Instant> = OnceLock::new();
    static LAST: AtomicU64 = AtomicU64::new(0);
    let now = START.get_or_init(Instant::now).elapsed().as_millis() as u64;
    let last = LAST.load(Relaxed);
    if now.saturating_sub(last) < EVERY_MS || LAST.compare_exchange(last, now, Relaxed, Relaxed).is_err() {
        return;
    }
    let (queue, queue_max) = QUEUE.take();
    let (status, status_max) = STATUS.take();
    tracing::info!(
        "dstorage waits, last {:.0} s, requests up to 4/16/50/100/500/2000/over ms: queue {queue:?} longest {queue_max:.1} ms; \
         status {status:?} longest {status_max:.1} ms",
        (now - last) as f64 / 1000.0
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn waits_fall_in_their_bucket_and_are_taken_once() {
        let waits = Waits::new();
        for ms in [0, 4, 5, 100, 2000, 2001] {
            waits.add(Duration::from_millis(ms));
        }
        assert_eq!(waits.take(), ([2, 1, 0, 1, 0, 1, 1], 2001.0));
        assert_eq!(waits.take(), ([0; 7], 0.0));
    }
}
