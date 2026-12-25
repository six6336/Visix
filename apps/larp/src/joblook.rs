//! The title's job workers look a moment longer for the next job before they go to sleep
//! (`LARP_JOB_LOOK=<microseconds>`, at most 200; off unless set).
//!
//! The title cuts a frame's work into thousands of small jobs, which the workers of its two pools take
//! out of queues. A worker that finds none says that it sleeps and sleeps at once; whoever has a job then
//! pays for waking it. Here it looks on for a moment first. It counts as awake meanwhile, so nobody wakes
//! another one for what it will find. What follows is the title's own (and the layer's wait in place of
//! its event, `crate::hooks` `sysdep_worker_wait`).
//!
//! Not measured in Visix, so off: thirteen workers that look on share the cores and the laptop's power
//! with the threads a frame waits for and with the card. `LARP_AB=job_look:<seconds>` compares it (at
//! `LARP_JOB_LOOK`'s length, or [`USUAL_US`]) with the title's own by turns in one run.
//!
//! After the job workers' look of Hustler by way of Darner (`engine/jobs.rs`, GPL-3.0-or-later).

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering::*};
use std::time::{Duration, Instant};

/// A worker asks its pool for a job: `call +0x4D9D9F0`.
const ASKS: (usize, [u8; 5]) = (0x221_C25C, [0xE8, 0x8F, 0x17, 0xB8, 0x02]);
const TAKE: usize = 0x4D9_D9F0;
/// The length measured by turns when `LARP_JOB_LOOK` says none.
const USUAL_US: u64 = 30;
const MOST_US: u64 = 200;
/// Between two looks: about a tenth of a microsecond.
const PAUSES: u32 = 8;

type Take = unsafe extern "system" fn(*const Pool) -> usize;

/// A pool of the title's workers.
#[repr(C)]
struct Pool {
    _workers: usize,
    queues: *const Queue,
    _number: u32,
    count: u32,
    /// The last queue's number.
    last: i32,
    _left: AtomicU32,
    /// Nought when the title ends.
    runs: AtomicU32,
    _4: u32,
    _helped_by: *const Pool,
    /// Where its workers look when it has nothing.
    second: *const Pool,
    _8: usize,
}
const _: () = assert!(size_of::<Pool>() == 0x40);

/// One of its queues, a ring of 2,048 places.
#[repr(C)]
struct Queue {
    put: AtomicU32,
    taken: AtomicU32,
    _places: [AtomicU32; 0x1800],
}
const _: () = assert!(size_of::<Queue>() == 0x6008);

impl Pool {
    fn has_some(&self) -> bool {
        if self.queues.is_null() || self.last < 0 {
            return false;
        }
        // SAFETY: the title makes them with the pool, and they stay.
        let queues = unsafe { std::slice::from_raw_parts(self.queues, self.last as usize + 1) };
        queues.iter().any(|q| q.put.load(Relaxed) != q.taken.load(Relaxed))
    }
}

static ORIGINAL: AtomicUsize = AtomicUsize::new(0);

/// How long a worker looks on now (zero: not at all).
fn length() -> Duration {
    let asked = asked();
    match larp_hle::ab_way("job_look") {
        Some(false) => Duration::ZERO,
        Some(true) if asked.is_zero() => Duration::from_micros(USUAL_US),
        _ => asked,
    }
}

fn asked() -> Duration {
    static ASKED: OnceLock<Duration> = OnceLock::new();
    *ASKED.get_or_init(|| parse(std::env::var("LARP_JOB_LOOK").ok().as_deref()))
}

fn parse(value: Option<&str>) -> Duration {
    Duration::from_micros(value.and_then(|v| v.trim().parse::<u64>().ok()).unwrap_or(0).min(MOST_US))
}

/// In place of the title's function where a worker asks its own pool.
unsafe extern "system" fn next(pool: *const Pool) -> usize {
    // SAFETY: the function this stands in for, and the pool it was called with.
    let (take, pool) = unsafe { (std::mem::transmute::<usize, Take>(ORIGINAL.load(Acquire)), &*pool) };
    // SAFETY: as above.
    let job = unsafe { take(pool) };
    // (A pool with one worker has work now and then: that one sleeps.)
    if job != 0 || pool.count <= 1 {
        return job;
    }
    // SAFETY: as above.
    unsafe { look_on(pool, take, length()) }
}

/// There was nothing in `pool`: looks there and in its second one until there is something or `most` is over (nought).
///
/// # Safety
/// `take` takes a job out of a pool.
unsafe fn look_on(pool: &Pool, take: Take, most: Duration) -> usize {
    if most.is_zero() {
        return 0;
    }
    // SAFETY: the title's own, or none.
    let second = unsafe { pool.second.as_ref() };
    let begun = Instant::now();
    loop {
        for from in [Some(pool), second].into_iter().flatten() {
            if from.has_some() {
                // SAFETY: by contract. (Another worker may have been quicker.)
                let job = unsafe { take(from) };
                if job != 0 {
                    return job;
                }
            }
        }
        if begun.elapsed() >= most || pool.runs.load(Relaxed) == 0 {
            return 0;
        }
        for _ in 0..PAUSES {
            std::hint::spin_loop();
        }
    }
}

/// Has the workers of the title at `base` look on, if asked to. Call once, before the title runs.
pub fn install(blake3_hex: &str, base: usize) {
    if asked().is_zero() && larp_hle::ab_way("job_look").is_none() {
        return;
    }
    if larp_game::hooks::hooks(blake3_hex).is_none() {
        tracing::warn!("hook: none for this build (job workers' look)");
        return;
    }
    ORIGINAL.store(base + TAKE, Release);
    // SAFETY: the table is for this exact image, no title thread runs yet; the bytes are compared, and
    // `next` takes and gives what the title's function does.
    match unsafe { larp_loader::call_site(base + ASKS.0, &ASKS.1, next as *const () as usize) } {
        Ok(()) => tracing::info!(us = asked().as_micros() as u64, "hook: the job workers look on before they sleep (LARP_JOB_LOOK)"),
        Err(e) => tracing::warn!("hook: the job workers' look not placed: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_call_goes_where_it_says() {
        let away = i32::from_le_bytes(ASKS.1[1..].try_into().unwrap());
        assert_eq!((ASKS.1[0], (ASKS.0 + 5).wrapping_add_signed(away as isize)), (0xE8, TAKE));
    }

    #[test]
    fn off_unless_a_length_is_given() {
        for none in [None, Some(""), Some("0"), Some("a"), Some("-3")] {
            assert_eq!(parse(none), Duration::ZERO);
        }
        assert_eq!(parse(Some(" 30 ")), Duration::from_micros(30));
        assert_eq!(parse(Some("100000")), Duration::from_micros(MOST_US));
    }

    /// As the title's, but a job is the number of its queue and how many there were before it.
    unsafe extern "system" fn take(pool: *const Pool) -> usize {
        // SAFETY: the test's pool and queues.
        let queues = unsafe { std::slice::from_raw_parts((*pool).queues, (*pool).last as usize + 1) };
        for (number, q) in queues.iter().enumerate().rev() {
            let (put, taken) = (q.put.load(Acquire), q.taken.load(Acquire));
            if taken != put && q.taken.compare_exchange(taken, taken + 1, AcqRel, Acquire).is_ok() {
                return (number + 1) * 1000 + taken as usize;
            }
        }
        0
    }

    fn pool(second: *const Pool) -> &'static Pool {
        let queues: &'static [Queue] = Vec::leak(
            (0..3)
                .map(|_| Queue { put: AtomicU32::new(0), taken: AtomicU32::new(0), _places: [const { AtomicU32::new(0) }; 0x1800] })
                .collect(),
        );
        Box::leak(Box::new(Pool {
            _workers: 0,
            queues: queues.as_ptr(),
            _number: 0,
            count: 6,
            last: 2,
            _left: AtomicU32::new(0),
            runs: AtomicU32::new(1),
            _4: 0,
            _helped_by: std::ptr::null(),
            second,
            _8: 0,
        }))
    }

    #[test]
    fn a_worker_finds_a_job_of_either_pool_or_gives_up_in_time() {
        let other = pool(std::ptr::null());
        let own = pool(other);
        let look = |us| {
            // SAFETY: the test's own pools.
            unsafe { look_on(own, take, Duration::from_micros(us)) }
        };
        assert_eq!(look(0), 0);
        let begun = Instant::now();
        assert_eq!(look(50), 0);
        assert!(begun.elapsed() >= Duration::from_micros(50));
        // SAFETY: the test's queues.
        let put = |p: &Pool, q: usize| unsafe { (*p.queues.add(q)).put.fetch_add(1, Release) };
        put(other, 1);
        assert_eq!(look(50), 2000);
        put(own, 0);
        put(other, 1);
        assert_eq!((look(50), look(50), look(50)), (1000, 2001, 0));
        // The title ends: no waiting.
        own.runs.store(0, Relaxed);
        let begun = Instant::now();
        assert_eq!(look(200_000), 0);
        assert!(begun.elapsed() < Duration::from_millis(100));
    }
}
