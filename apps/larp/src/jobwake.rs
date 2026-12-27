//! How the title's sleeping job workers are woken (`LARP_JOB_WAKE_TREE=0`: one by one by the thread that has the jobs).
//!
//! Waking a worker is a call into Windows. The thread that hands out a frame's jobs (often the one the frame waits for)
//! paid for one per worker, up to thirteen in a row. Here it wakes two, and each worker that wakes up wakes two more of
//! those left. The idea is SHI8's (its job wake tree); this is written anew for Visix, none of its code is used.
//!
//! **No wake is lost.** The rest is left only to a worker that is inside [`sleep`] after it was left: that one, awake by
//! then or about to be, looks at what is left on its way out ([`Crew::inside`], [`Crew::left`]; both sides write theirs
//! before they read the other's, in one order). If neither of the two is, this thread wakes them all itself.
//!
//! Not measured in the game. `LARP_AB=job_wake:<seconds>` compares it with one by one, by turns in one run.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering::*};

#[link(name = "api-ms-win-core-synch-l1-2-0", kind = "raw-dylib")]
unsafe extern "system" {
    fn WaitOnAddress(
        address: *const std::ffi::c_void,
        compare_address: *const std::ffi::c_void,
        address_size: usize,
        dw_milliseconds: u32,
    ) -> i32;
    fn WakeByAddressSingle(address: *const std::ffi::c_void);
}

/// From one worker's place to the next, and in it the word that is 1 while the worker is awake.
const PLACE: usize = 0x40;
const AWAKE: usize = 0x10;
/// How many one thread wakes itself.
const EACH: u32 = 2;

/// The workers of one pool, a bit for each.
struct Crew {
    /// The first one's place: nought for none yet, 1 while it is being written.
    slots: AtomicUsize,
    count: AtomicUsize,
    /// Who is in [`sleep`].
    inside: AtomicU64,
    /// Who is marked awake but still to be woken.
    left: AtomicU64,
}

impl Crew {
    const NONE: Self = Self {
        slots: AtomicUsize::new(0),
        count: AtomicUsize::new(0),
        inside: AtomicU64::new(0),
        left: AtomicU64::new(0),
    };
}

/// The title has two pools. (One more than fit here is woken one by one.)
static CREWS: [Crew; 4] = [Crew::NONE; 4];

/// The crew whose places begin at `slots`, made if it is new.
fn crew(slots: usize, count: usize) -> Option<&'static Crew> {
    if count > 64 {
        return None;
    }
    for crew in &CREWS {
        let mut known = crew.slots.load(Acquire);
        if known == 0 {
            match crew.slots.compare_exchange(0, 1, Acquire, Acquire) {
                Ok(_) => {
                    crew.count.store(count, Relaxed);
                    crew.slots.store(slots, Release);
                    known = slots;
                }
                Err(now) => known = now,
            }
        }
        if known == slots {
            return (crew.count.load(Relaxed) == count).then_some(crew);
        }
        if known == 1 {
            // Another thread is writing it, maybe for the same pool.
            return None;
        }
    }
    None
}

/// The crew the worker at `slot` is of, and its bit there.
fn crew_of(slot: usize) -> Option<(&'static Crew, usize, u64)> {
    CREWS.iter().find_map(|crew| {
        let slots = crew.slots.load(Acquire);
        let number = slot.checked_sub(slots)? / PLACE;
        (slots > 1 && number < crew.count.load(Relaxed)).then(|| (crew, slots, 1 << number))
    })
}

/// # Safety
/// `slots` are a pool's places, and `number` is one of them.
unsafe fn awake<'a>(slots: usize, number: usize) -> &'a AtomicU32 {
    // SAFETY: as the caller says.
    unsafe { &*((slots + number * PLACE + AWAKE) as *const AtomicU32) }
}

fn numbers(mut set: u64) -> impl Iterator<Item = usize> {
    std::iter::from_fn(move || {
        let number = (set != 0).then(|| set.trailing_zeros() as usize)?;
        set &= set - 1;
        Some(number)
    })
}

/// Wakes those of `set`, all marked awake: two here, and the others by them.
///
/// # Safety
/// As [`awake`], for each of `set`.
unsafe fn wake_all_of(crew: &Crew, slots: usize, set: u64) {
    let mut own = set;
    if set.count_ones() > EACH {
        let first = numbers(set).take(EACH as usize).fold(0, |all, number| all | 1 << number);
        crew.left.fetch_or(set & !first, SeqCst);
        own = first;
        if crew.inside.load(SeqCst) & first == 0 {
            own |= crew.left.swap(0, SeqCst);
        }
    }
    for number in numbers(own) {
        // SAFETY: as the caller says; the call only takes the address.
        unsafe { WakeByAddressSingle(std::ptr::from_ref(awake(slots, number)).cast()) };
    }
}

fn asked() -> bool {
    static ASKED: OnceLock<bool> = OnceLock::new();
    *ASKED.get_or_init(|| {
        !matches!(std::env::var("LARP_JOB_WAKE_TREE").ok().as_deref().map(str::trim), Some("0" | "false" | "off" | "no"))
    })
}

/// Sees to it that `wanted` of the pool's `count` workers are awake, or all; gives how many it woke.
///
/// # Safety
/// `slots` are the places of a pool of `count` workers, which stay.
pub unsafe fn wake(slots: usize, count: usize, wanted: i32) -> u32 {
    let tree = larp_hle::ab_way("job_wake").unwrap_or_else(asked);
    // SAFETY: as the caller says.
    unsafe { wake_by(slots, count, wanted, tree) }
}

/// # Safety
/// As [`wake`].
unsafe fn wake_by(slots: usize, count: usize, wanted: i32, tree: bool) -> u32 {
    let mut wanted = wanted.min(count as i32);
    for number in 0..count {
        // SAFETY: as the caller says.
        wanted -= unsafe { awake(slots, number) }.load(Acquire) as i32;
    }
    if wanted <= 0 {
        return 0;
    }
    let crew = if tree { crew(slots, count) } else { None };
    let (mut set, mut woken) = (0, 0);
    for number in 0..count {
        // SAFETY: as the caller says.
        let awake = unsafe { awake(slots, number) };
        if awake.load(Relaxed) != 0 || awake.compare_exchange(0, 1, SeqCst, Relaxed).is_err() {
            continue;
        }
        if crew.is_some() {
            set |= 1 << number;
        } else {
            // SAFETY: the call only takes the address.
            unsafe { WakeByAddressSingle(std::ptr::from_ref(awake).cast()) };
        }
        woken += 1;
        wanted -= 1;
        if wanted <= 0 {
            break;
        }
    }
    if let Some(crew) = crew {
        // SAFETY: as the caller says; all of the set are the pool's.
        unsafe { wake_all_of(crew, slots, set) };
    }
    woken
}

/// The worker at `slot` sleeps until it is marked awake, or for `most_ms`.
///
/// # Safety
/// `slot` is a worker's place, which stays.
pub unsafe fn sleep(slot: usize, most_ms: u32) {
    let of = crew_of(slot);
    if let Some((crew, _, bit)) = of {
        crew.inside.fetch_or(bit, SeqCst);
    }
    // SAFETY: as the caller says.
    unsafe { wait(awake(slot, 0), most_ms) };
    if let Some((crew, slots, bit)) = of {
        crew.inside.fetch_and(!bit, SeqCst);
        if crew.left.load(SeqCst) != 0 {
            let left = crew.left.swap(0, SeqCst);
            // SAFETY: only the pool's own are left there.
            unsafe { wake_all_of(crew, slots, left) };
        }
    }
}

fn wait(awake: &AtomicU32, most_ms: u32) {
    for _ in 0..16 {
        if awake.load(Acquire) != 0 {
            return;
        }
        std::hint::spin_loop();
    }
    let asleep = 0u32;
    // SAFETY: two words of memory, for the call.
    unsafe { WaitOnAddress(std::ptr::from_ref(awake).cast(), std::ptr::from_ref(&asleep).cast(), 4, most_ms) };
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicBool;
    use std::time::{Duration, Instant};

    #[repr(C, align(64))]
    struct Place([AtomicU32; 16]);

    /// A pool of threads that sleep as the title's do; they stay.
    struct Pool {
        places: &'static [Place],
        ran: &'static AtomicU64,
        ends: &'static AtomicBool,
    }

    /// Longer than a test may take: a lost wake is seen as such.
    const LONG_MS: u32 = 60_000;

    impl Pool {
        fn new(count: usize) -> Self {
            let places: &[Place] = (0..count).map(|_| Place([const { AtomicU32::new(0) }; 16])).collect::<Vec<_>>().leak();
            let ran: &AtomicU64 = Box::leak(Box::default());
            let ends: &AtomicBool = Box::leak(Box::default());
            for (number, place) in places.iter().enumerate() {
                std::thread::spawn(move || {
                    let mut turn = number as u32;
                    while !ends.load(Relaxed) {
                        // SAFETY: the place stays.
                        unsafe { sleep(std::ptr::from_ref(place).addr(), LONG_MS) };
                        if place.0[4].load(Acquire) == 0 {
                            continue;
                        }
                        // Jobs of unlike length, so some are on their way to sleep when the next wake comes.
                        turn = turn.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                        for _ in 0..(turn >> 16) % 400 {
                            std::hint::spin_loop();
                        }
                        // Asleep first and counted then: the test's next wake finds it so.
                        place.0[4].store(0, SeqCst);
                        ran.fetch_add(1, SeqCst);
                    }
                });
            }
            Self { places, ran, ends }
        }

        fn wake(&self, wanted: i32, tree: bool) -> u32 {
            // SAFETY: the places stay.
            unsafe { wake_by(self.places.as_ptr().addr(), self.places.len(), wanted, tree) }
        }

        fn wait_for(&self, runs: u64) {
            let begun = Instant::now();
            while self.ran.load(SeqCst) < runs {
                assert!(begun.elapsed() < Duration::from_secs(20), "a wake was lost: {} of {runs}", self.ran.load(SeqCst));
                std::thread::yield_now();
            }
        }

        fn end(self) {
            self.ends.store(true, SeqCst);
            for _ in 0..200 {
                self.wake(i32::MAX, false);
                std::thread::sleep(Duration::from_millis(1));
            }
        }
    }

    #[test]
    fn everyone_marked_awake_wakes_up() {
        let pool = Pool::new(13);
        let mut runs = 0;
        for round in 0..20_000 {
            // Now and then one is asked for while others still run.
            runs += u64::from(pool.wake(1 + round % 13, true));
            if round % 3 != 0 {
                pool.wait_for(runs);
            }
        }
        pool.wait_for(runs);
        assert_eq!(pool.ran.load(SeqCst), runs);
        pool.end();
    }

    #[test]
    fn both_ways_in_one_run() {
        let pool = Pool::new(6);
        let mut runs = 0;
        for round in 0..6_000 {
            runs += u64::from(pool.wake(6, round / 7 % 2 == 0));
            pool.wait_for(runs);
        }
        pool.end();
    }

    #[test]
    fn no_more_than_wanted() {
        let places: &[Place] = (0..8).map(|_| Place([const { AtomicU32::new(0) }; 16])).collect::<Vec<_>>().leak();
        let slots = places.as_ptr().addr();
        places[1].0[4].store(1, SeqCst);
        // SAFETY: the places stay.
        let woken = |wanted| unsafe { wake_by(slots, 8, wanted, true) };
        assert_eq!(woken(1), 0);
        assert_eq!(woken(3), 2);
        assert_eq!(woken(99), 5);
        assert_eq!(woken(99), 0);
        // Nobody slept, so nothing is left to anyone.
        assert!(crew_of(slots).is_none_or(|(crew, ..)| crew.left.load(SeqCst) == 0));
    }

    #[test]
    #[ignore = "measures this computer"]
    fn what_a_wake_costs() {
        let pool = Pool::new(13);
        let mut runs = 0;
        for tree in [false, true, false, true] {
            let (mut own, mut all) = (Vec::new(), Vec::new());
            for _ in 0..3000 {
                std::thread::sleep(Duration::from_micros(300));
                let begun = Instant::now();
                runs += u64::from(pool.wake(13, tree));
                own.push(begun.elapsed());
                pool.wait_for(runs);
                all.push(begun.elapsed());
            }
            own.sort();
            all.sort();
            println!("tree {tree}: the waker {:?} (worst 1% {:?}), until all ran {:?} (worst 1% {:?})", own[1500], own[2970], all[1500], all[2970]);
        }
        pool.end();
    }
}
