//! Textures of the engine's pool whose turn is long over (`docs/PC_RENDER.md`, "Textures at rest").
//!
//! The engine lays 640 or so of its targets over one another: those that are never needed at the same time lie on the same pages, 1.7 GB of
//! textures on 270 MB. Here each has memory of its own, from the first time something is done with it. So what a map, a scope or one effect took
//! stayed for good, and after some minutes the card held half a gigabyte of pictures nobody would look at again.
//!
//! The engine says which pages lie behind which texture ([`memory::pool_pages`]). When something else on one of them was written after a texture was
//! last used, what the texture held is gone on the console: the engine has to fill it before it reads it again. Such a one can go here too, and is made
//! anew when it is used. It only does while the card's memory is short, after some seconds. One that had to come back stays from then on: a map or a scope
//! takes four pictures as large as the screen, and to make them again each time it opened took up to 0.4 seconds of a frame. Only when the memory
//! is nearly used up it goes once more, behind those that never came back, and later each time.
//!
//! Ported from Ememas07/tequila (`2e1260be`, `ecb045d3`, GPL-3.0-or-later; itself after Tequila's `crates/larp-gpu/src/coldtargets.rs`),
//! kept opt-in (`DARNER_PC_RENDER_REST=1`) until measured in play.
use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use super::{card, sizes};
use crate::system::memory;

/// They are looked at this often, and no more often than after so many frames. (More than a list lives for: what two looks lie between is in order.)
const EVERY: Duration = Duration::from_millis(250);
const FRAMES: u32 = 12;
/// Looks after which one that is not used may go: five seconds. Twice as many each time it came back, up to so often.
const REST: u32 = 20;
const DOUBLED: u32 = 5;
/// So many go at one look at the most, and so many bytes: letting go of memory takes its time as well.
const MOST: usize = 24;
const MOST_BYTES: u64 = 128 << 20;

#[cfg(test)]
thread_local! {
    /// Overrides [`on`] on the current thread (tests).
    pub(super) static TEST_ON: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

fn parse_default_off(raw: Option<&str>) -> bool {
    raw.map(str::trim)
        .is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("on") || v.eq_ignore_ascii_case("true") || v.eq_ignore_ascii_case("yes"))
}

/// Off by default until measured in play; `DARNER_PC_RENDER_REST=1` (or `LARP_PC_RENDER_REST=1`) turns it on.
pub(super) fn on() -> bool {
    #[cfg(test)]
    if let Some(value) = TEST_ON.get() {
        return value;
    }
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let v = std::env::var("DARNER_PC_RENDER_REST").or_else(|_| std::env::var("LARP_PC_RENDER_REST"));
        parse_default_off(v.ok().as_deref())
    })
}

/// Where a texture lies in the pool, and in which look's time it was used and written last.
#[derive(Default)]
pub(super) struct Turns {
    pages: Vec<u32>,
    used: AtomicU32,
    written: AtomicU32,
}

impl Turns {
    pub(super) fn of(pages: Vec<u32>) -> Turns {
        Turns { pages, ..Default::default() }
    }

    pub(super) fn pages(&self) -> &[u32] {
        &self.pages
    }

    /// (Every thread that records looks textures up all the time: the number is only written when it is another.)
    #[inline]
    fn note(at: &AtomicU32, now: u32) {
        if at.load(Relaxed) != now {
            at.store(now, Relaxed);
        }
    }

    #[inline]
    pub(super) fn used(&self, now: u32) {
        Self::note(&self.used, now);
    }

    #[inline]
    pub(super) fn written(&self, now: u32) {
        Self::note(&self.used, now);
        Self::note(&self.written, now);
    }
}

/// How often an object's texture came back after it had gone, and whether it is gone now.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Came {
    back: u32,
    away: bool,
}

/// How much there is left of the card's memory.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Left {
    Enough,
    /// What nobody will want again goes.
    Short,
    /// What came back before goes too.
    Little,
}

impl Left {
    pub(super) fn now() -> Left {
        if card::tight() {
            Left::Little
        } else if card::short() {
            Left::Short
        } else {
            Left::Enough
        }
    }
}

/// Looks one has to rest for that came back so often.
fn needed(back: u32) -> u32 {
    REST << back.min(DOUBLED)
}

/// What the last look found, in bytes: all in the pool that are there, and those of them that could go.
#[derive(Clone, Copy, Default)]
struct Found {
    count: usize,
    bytes: u64,
    resting: u64,
}

struct Looked {
    at: Instant,
    frames: u32,
    found: Found,
}

pub(super) struct Books {
    /// The number of the look to come.
    now: AtomicU32,
    looked: Mutex<Looked>,
    came: Mutex<HashMap<usize, Came>>,
    /// Where the memory of each object of the pool's begins.
    lies: Mutex<HashMap<usize, u64>>,
    went: [AtomicU64; 2],
    back: [AtomicU64; 2],
}

impl Default for Books {
    fn default() -> Books {
        Books {
            now: AtomicU32::new(1),
            looked: Mutex::new(Looked { at: Instant::now(), frames: 0, found: Found::default() }),
            came: Mutex::default(),
            lies: Mutex::default(),
            went: Default::default(),
            back: Default::default(),
        }
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Books {
    #[inline]
    pub(super) fn now(&self) -> u32 {
        self.now.load(Relaxed)
    }

    /// A frame ended: whether it is time for a look.
    pub(super) fn is_due(&self) -> bool {
        if !on() {
            return false;
        }
        let mut looked = lock(&self.looked);
        looked.frames += 1;
        let due = looked.frames >= FRAMES && looked.at.elapsed() >= EVERY;
        if due {
            (looked.at, looked.frames) = (Instant::now(), 0);
        }
        due
    }

    /// The next frame's end is time for a look (tests).
    #[cfg(test)]
    pub(super) fn hurry(&self) {
        let mut looked = lock(&self.looked);
        looked.frames = FRAMES;
        looked.at -= EVERY;
    }

    /// One look over all textures of the pool (the object, its turns, its bytes): which of them go now, by their place in the row.
    pub(super) fn look<'a>(&self, all: impl Iterator<Item = (usize, &'a Turns, u64)>, left: Left) -> Vec<usize> {
        let now = self.now.fetch_add(1, Relaxed);
        let all: Vec<_> = all.collect();
        // When each page was written last, by whoever lies there.
        let mut last = vec![0u32; memory::pool_pages_most() + 1];
        for (_, turns, _) in &all {
            let written = turns.written.load(Relaxed);
            for &page in &turns.pages {
                last[page as usize] = last[page as usize].max(written);
            }
        }
        let came = lock(&self.came);
        let mut found = Found { count: all.len(), ..Default::default() };
        let mut may: Vec<(u32, u64, usize)> = Vec::new();
        for (n, (object, turns, bytes)) in all.iter().enumerate() {
            found.bytes += bytes;
            let used = turns.used.load(Relaxed);
            // (Two that were used in the time of one look have no order. So the other one has to come a whole look later.)
            let over = || turns.pages.iter().any(|&page| last[page as usize] > used + 1);
            let back = came.get(object).map_or(0, |c| c.back);
            if now.saturating_sub(used) >= needed(back) && over() {
                found.resting += bytes;
                if left == Left::Little || back == 0 {
                    may.push((back, *bytes, n));
                }
            }
        }
        drop(came);
        lock(&self.looked).found = found;
        if left == Left::Enough {
            return Vec::new();
        }
        // Those that came back least often first, and of them the largest.
        may.sort_unstable_by_key(|&(back, bytes, n)| (back, std::cmp::Reverse(bytes), n));
        let mut sum = 0;
        let fits = |&(_, bytes, _): &(u32, u64, usize)| {
            let fits = sum == 0 || sum + bytes <= MOST_BYTES;
            sum += if fits { bytes } else { 0 };
            fits
        };
        may.into_iter().filter(fits).take(MOST).map(|(.., n)| n).collect()
    }

    /// Whether one that was to go in the last look was not used since. (Asked while nobody can come for it.)
    pub(super) fn still(&self, turns: &Turns) -> bool {
        turns.used.load(Relaxed) + REST <= self.now()
    }

    pub(super) fn went(&self, object: usize, bytes: u64) {
        lock(&self.came).entry(object).or_default().away = true;
        self.went[0].fetch_add(1, Relaxed);
        self.went[1].fetch_add(bytes, Relaxed);
    }

    /// The object at `object` got a texture.
    pub(super) fn made(&self, object: usize, bytes: u64) {
        if let Some(came) = lock(&self.came).get_mut(&object).filter(|c| c.away) {
            *came = Came { back: came.back + 1, away: false };
            self.back[0].fetch_add(1, Relaxed);
            self.back[1].fetch_add(bytes, Relaxed);
        }
    }

    /// The engine made an object for a texture whose memory begins at `address`.
    pub(super) fn made_at(&self, address: u64, object: usize) {
        if memory::in_pool(address) {
            lock(&self.lies).insert(object, address);
        } else {
            lock(&self.lies).remove(&object);
        }
    }

    /// The pages of the pool a texture lies on; none: it lies elsewhere, and has what is in it for good.
    pub(super) fn pages(&self, object: usize, words: &[u32; 14]) -> Vec<u32> {
        let address = lock(&self.lies).get(&object).copied();
        address.zip(sizes::of(words)).map_or(Vec::new(), |(address, size)| memory::pool_pages(address, size.bytes))
    }

    /// There is no object at `object` any more.
    pub(super) fn gone(&self, object: usize) {
        lock(&self.came).remove(&object);
        lock(&self.lies).remove(&object);
    }

    pub(super) fn line(&self) -> String {
        let Found { count, bytes, resting } = lock(&self.looked).found;
        let [went, went_bytes, back, back_bytes] = [&self.went[0], &self.went[1], &self.back[0], &self.back[1]].map(|n| n.load(Relaxed));
        format!(
            "{count} lie over one another in the engine's pool, {} MiB, and {} MiB of those rest; {went} went for want of room, {} MiB, and {back} came back, {} MiB",
            bytes >> 20,
            resting >> 20,
            went_bytes >> 20,
            back_bytes >> 20
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Left::*;

    const MIB: u64 = 1 << 20;

    /// Looks `times` times with these used and written before each: what went at the last one.
    fn looks(books: &Books, all: &[(usize, &Turns, u64)], busy: &[&Turns], times: u32, left: Left) -> Vec<usize> {
        let mut went = Vec::new();
        for _ in 0..times {
            busy.iter().for_each(|t| t.written(books.now()));
            went = books.look(all.iter().copied(), left);
            if !went.is_empty() {
                break;
            }
        }
        went
    }

    #[test]
    fn rest_is_opt_in_by_default() {
        assert!(!parse_default_off(None));
        assert!(!parse_default_off(Some("")));
        assert!(!parse_default_off(Some("0")));
        assert!(!parse_default_off(Some("false")));
        assert!(!parse_default_off(Some("off")));
        assert!(parse_default_off(Some("1")));
        assert!(parse_default_off(Some("true")));
        assert!(parse_default_off(Some("ON")));
        assert!(parse_default_off(Some(" yes ")));
    }

    #[test]
    fn only_what_another_one_was_written_over_goes_and_only_while_memory_is_short() {
        let books = Books::default();
        // The second lies on a page of the first, the third on pages of its own, the fourth on a page of the fifth.
        let [first, second, third, fourth, fifth] = [vec![1, 2, 3], vec![3, 4], vec![5, 6], vec![7], vec![7, 8]].map(Turns::of);
        let all = [(1, &first, 8 * MIB), (2, &second, 4 * MIB), (3, &third, 64 * MIB), (4, &fourth, MIB), (5, &fifth, MIB)];
        all.iter().for_each(|a| a.1.written(books.now()));
        // Nobody was written since: all stay, however long.
        assert!(looks(&books, &all, &[], 3 * REST, Little).is_empty());
        // Another goes on being used, and there is room.
        assert!(looks(&books, &all, &[&second], 3 * REST, Enough).is_empty());
        assert_eq!(lock(&books.looked).found.resting, 8 * MIB);
        // And there is none.
        assert_eq!(looks(&books, &all, &[&second], 1, Short), [0]);
        assert!(books.still(&first) && !books.still(&second));
        // It is looked at as a use, too, when it is only read.
        first.used(books.now());
        assert!(!books.still(&first) && looks(&books, &all, &[&second], REST - 1, Little).is_empty());
    }

    #[test]
    fn one_that_comes_back_rests_for_longer_each_time() {
        let books = Books::default();
        let (rare, usual) = (Turns::of(vec![1]), Turns::of(vec![1]));
        let all = [(7, &rare, MIB), (8, &usual, MIB)];
        for back in 0..8 {
            rare.written(books.now());
            assert!(looks(&books, &all, &[&usual], needed(back) - 1, Little).is_empty(), "{back}");
            assert_eq!(looks(&books, &all, &[&usual], 2, Little), [0], "{back}");
            books.went(7, MIB);
            books.made(7, MIB);
            // (Made twice at the same time, or for an object that never went: that is no return.)
            books.made(7, MIB);
            books.made(9, MIB);
        }
        assert_eq!(lock(&books.came)[&7], Came { back: 8, away: false });
        books.gone(7);
        assert!(lock(&books.came).is_empty());
    }

    #[test]
    fn one_that_came_back_stays_until_there_is_little_left() {
        let books = Books::default();
        let [map, once, usual] = [vec![1], vec![1], vec![1]].map(Turns::of);
        let all = [(7, &map, 60 * MIB), (8, &usual, MIB)];
        map.written(books.now());
        assert_eq!(looks(&books, &all, &[&usual], 2 * REST, Short), [0]);
        books.went(7, 60 * MIB);
        // The map opens and closes, again and again, and no memory of its own has to be made.
        books.made(7, 60 * MIB);
        for _ in 0..5 {
            map.written(books.now());
            assert!(looks(&books, &all, &[&usual], 4 * needed(1), Short).is_empty());
        }
        // Nearly nothing is left: it goes too, but behind one that never came back, however small.
        let all = [(7, &map, 60 * MIB), (8, &usual, MIB), (9, &once, MIB)];
        assert_eq!(looks(&books, &all, &[&usual], 1, Little), [2, 0]);
    }

    #[test]
    fn the_largest_go_first_and_not_all_at_once() {
        let books = Books::default();
        let old: Vec<Turns> = (0..60).map(|_| Turns::of(vec![1])).collect();
        let new = Turns::of(vec![1]);
        let bytes = |n: usize| if n == 41 { 200 * MIB } else if n == 7 { 100 * MIB } else { MIB };
        let mut all: Vec<_> = old.iter().enumerate().map(|(n, t)| (n, t, bytes(n))).collect();
        all.push((99, &new, MIB));
        old.iter().for_each(|t| t.written(books.now()));
        // One that is larger than the limit goes alone.
        assert_eq!(looks(&books, &all, &[&new], 2 * REST, Short), [41]);
        all.remove(41);
        let next = looks(&books, &all, &[&new], 1, Short);
        assert_eq!((next[0], next.len()), (7, MOST));
    }
}
