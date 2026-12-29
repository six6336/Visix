//! Granules of heaps that are nearly empty move together, so that the heaps can go (`DARNER_PC_RENDER_SPACE_TOGETHER=0` disables it; on by default).
//!
//! One granule in use keeps its heap. When the engine allocates a large stretch and then releases most of it, the remaining granules scatter across
//! many heaps, keeping all of them alive. When card memory is nearly full (`card::short()`) and at least 96 MiB of heaps can be freed, the granules
//! of the emptiest heaps move into free slots of the fullest heaps at the end of a frame while no list is open and the card is through with all of
//! them (`Lists::quiet`, waiting at most 100 ms), and while nobody writes through [`Space::write`]. Addresses stay the same (including main windows,
//! seam windows, second addresses below 2 GiB, and 12-byte texel windows).
//!
//! From Ememas07/tequila (`df9a9679`, `547263fb`, GPL-3.0), adapted for Visix Hustler and kept opt-in until measured in play.
use std::collections::HashSet;

use super::super::mapper::CopyTile;
use super::*;

/// So much has to come of it.
const LEAST: usize = (96 << 20) / HEAP as usize;
/// So much moves at a time at the most: the card copies that in some 20 ms.
const MOST: u32 = ((192 << 20) / GRANULE) as u32;
const PER_HEAP: u32 = (HEAP / GRANULE) as u32;
/// How often it is looked whether it is worth it, and how long nothing is done when it was. After a time when the card was not through soon enough
/// it is twice as long each time.
const EVERY: Duration = Duration::from_secs(2);
const AGAIN: Duration = Duration::from_secs(30);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stop {
    Ok,
    Least,
    Most,
    Spare,
}

impl Stop {
    fn as_str(self) -> &'static str {
        match self {
            Stop::Ok => "ok",
            Stop::Least => "least",
            Stop::Most => "most",
            Stop::Spare => "spare",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Check {
    non_empty: u32,
    free_granules: u32,
    fit: u32,
    moves: u32,
    stopped: Stop,
}

struct Plan {
    going: Vec<u32>,
    check: Check,
}

pub(super) struct Turn {
    next: Instant,
    wanted: bool,
    late: u32,
    last: Option<Check>,
    next_unsent_log: Option<Instant>,
}

impl Default for Turn {
    fn default() -> Turn {
        Turn { next: Instant::now() + EVERY, wanted: false, late: 0, last: None, next_unsent_log: None }
    }
}

/// Which heaps run empty when what is in them moves into the others, of these (the number, and how many granules are in use). At least `spare` granules stay
/// free in those. None: too little would come of it.
fn plan(mut heaps: Vec<(u32, u32)>, spare: u32) -> Plan {
    // (One with nothing in it goes by itself.)
    heaps.retain(|h| h.1 != 0);
    let non_empty = heaps.len() as u32;
    heaps.sort_unstable_by_key(|&(n, used)| (used, std::cmp::Reverse(n)));
    let free_granules: u32 = heaps.iter().map(|h| PER_HEAP - h.1).sum();
    let mut room = free_granules;
    let mut moves = 0u32;
    let mut going = Vec::new();
    let mut broke = Stop::Least;
    for &(n, used) in &heaps {
        let next_moves = moves + used;
        let next_room = room - (PER_HEAP - used);
        if next_moves > MOST {
            broke = Stop::Most;
            break;
        }
        if next_moves + spare > next_room {
            broke = Stop::Spare;
            break;
        }
        moves = next_moves;
        room = next_room;
        going.push(n);
    }
    let fit = going.len() as u32;
    let stopped = if going.len() < LEAST {
        going.clear();
        broke
    } else {
        Stop::Ok
    };
    Plan { going, check: Check { non_empty, free_granules, fit, moves, stopped } }
}

#[cfg(test)]
fn emptied(heaps: Vec<(u32, u32)>, spare: u32) -> Vec<u32> {
    plan(heaps, spare).going
}

/// Off by default; `DARNER_PC_RENDER_SPACE_TOGETHER=1` (or `on`/`true`/`yes`) opts in.
fn parse_on(raw: Option<&str>) -> bool {
    raw.is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "on" | "true" | "yes"))
}

fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| parse_on(std::env::var("DARNER_PC_RENDER_SPACE_TOGETHER").ok().as_deref()))
}

impl Space {
    fn turn(&self) -> MutexGuard<'_, Turn> {
        self.turn.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn plan_of(b: &Backing) -> Plan {
        let dealt = b.heaps.iter().enumerate().filter(|(_, t)| t.heap.is_some() && !t.shows.is_empty());
        plan(dealt.map(|(n, t)| (n as u32, t.used)).collect(), LOW as u32)
    }

    /// Whether granules are to move together now: opted in, the card is `full`, and enough comes of it.
    pub(crate) fn wants_together(&self, full: bool) -> bool {
        on() && self.wants_together_if(full)
    }

    fn wants_together_if(&self, full: bool) -> bool {
        if !full {
            return false;
        }
        let mut turn = self.turn();
        if turn.next <= Instant::now() {
            turn.next = Instant::now() + EVERY;
            let p = Self::plan_of(&self.lock());
            self.counts.together_checks.fetch_add(1, Relaxed);
            turn.last = Some(p.check);
            turn.wanted = !p.going.is_empty();
        }
        turn.wanted
    }

    /// `Lists::quiet` returned early because `unsent` command lists were still open on recording threads.
    pub(crate) fn not_quiet_unsent(&self, unsent: usize, sent: usize) {
        self.counts.together_unsent.fetch_add(1, Relaxed);
        let mut turn = self.turn();
        let now = Instant::now();
        if turn.next_unsent_log.is_none_or(|t| t <= now) {
            turn.next_unsent_log = Some(now + AGAIN);
            tracing::info!(
                "PC renderer: buffers did not move together: {unsent} command lists still open ({sent} sent on card); {} times so far",
                self.counts.together_unsent.load(Relaxed)
            );
        }
    }

    /// Concise diagnostic summary for `Space::line()`.
    pub(super) fn together_diag(&self) -> String {
        let c = &self.counts;
        let checks = c.together_checks.load(Relaxed);
        let unsent = c.together_unsent.load(Relaxed);
        let empty = c.together_aborted_empty.load(Relaxed);
        let room = c.together_aborted_room.load(Relaxed);
        let last = self.turn().last;
        match last {
            Some(k) => format!(
                "checks={checks}, last={}/{LEAST} heaps ({} non-empty, {} MiB free vs {} MiB LOW, {} MiB moves, stop={}), unsent={unsent}, aborted={empty}/{room}",
                k.fit,
                k.non_empty,
                (u64::from(k.free_granules) * GRANULE) >> 20,
                (LOW as u64 * GRANULE) >> 20,
                (u64::from(k.moves) * GRANULE) >> 20,
                k.stopped.as_str()
            ),
            None => format!("checks={checks}, last=none, unsent={unsent}, aborted={empty}/{room}"),
        }
    }

    /// The card was not through soon enough: it was `waited` for in vain.
    pub(crate) fn not_together(&self, waited: Duration) {
        let mut turn = self.turn();
        turn.late += 1;
        let pause = AGAIN * (1 << turn.late.min(6));
        (turn.next, turn.wanted) = (Instant::now() + pause, false);
        self.counts.not_together.fetch_add(1, Relaxed);
        self.counts.together_waited_us.fetch_add(waited.as_micros() as u64, Relaxed);
        tracing::info!(
            "PC renderer: buffers did not move together: the card was not through after {:.1} ms; not again for {} s",
            waited.as_secs_f64() * 1e3,
            pause.as_secs()
        );
    }

    /// Moves them. Only while the card is through with all lists and nobody begins one. The heaps go some frames later: whoever read through a pointer
    /// just now finds the same bytes there until then. The card was `waited` for before.
    pub(crate) fn put_together(&self, waited: Duration) {
        let began = Instant::now();
        self.counts.together_waited_us.fetch_add(waited.as_micros() as u64, Relaxed);
        let _nobody_writes = self.moving.write().unwrap_or_else(|e| e.into_inner());
        let mut b = self.lock();
        let p = Self::plan_of(&b);
        let going = p.going;
        let gone: HashSet<u32> = going.iter().copied().collect();
        // The fullest heaps are filled first, those with nothing in them not at all.
        let mut room: Vec<(u32, u32)> = b.free.iter().copied().filter(|t| !gone.contains(&t.0) && b.heaps[t.0 as usize].used != 0).collect();
        room.sort_by_key(|t| (std::cmp::Reverse(b.heaps[t.0 as usize].used), *t));
        let mut moves: Vec<((u32, u32), u64)> = b.places.iter().filter(|(_, t)| gone.contains(&t.0)).map(|(g, t)| (*t, *g)).collect();
        moves.sort_unstable();
        if going.is_empty() || moves.len() > room.len() {
            if going.is_empty() {
                self.counts.together_aborted_empty.fetch_add(1, Relaxed);
                tracing::info!(
                    "PC renderer: buffers did not move together: plan became empty ({}/{LEAST} heaps, {} MiB free, stop={})",
                    p.check.fit,
                    (u64::from(p.check.free_granules) * GRANULE) >> 20,
                    p.check.stopped.as_str()
                );
            } else {
                self.counts.together_aborted_room.fetch_add(1, Relaxed);
                tracing::info!(
                    "PC renderer: buffers did not move together: need {} free slots for {} heaps, only {} in free set",
                    moves.len(),
                    going.len(),
                    room.len()
                );
            }
            // (Not worth it any more. Else the next frame would wait for the card again.)
            drop(b);
            let mut turn = self.turn();
            turn.last = Some(p.check);
            turn.wanted = false;
            return;
        }
        let place = |t: (u32, u32)| u64::from(t.1) * GRANULE;
        let copies: Vec<CopyTile> = moves
            .iter()
            .zip(&room)
            .map(|(&(old, _), &new)| {
                let (from, into) = (b.heaps[old.0 as usize].there(), b.heaps[new.0 as usize].there());
                CopyTile { from: from._whole.clone(), at: place(old), to: into._whole.clone(), into: place(new), len: GRANULE }
            })
            .collect();
        // Submit the GPU copies BEFORE mutating the books: if creating or submitting the copy list fails, nothing changes.
        let copy_list = match self.mapper.copy_tiles(&copies) {
            Ok(list) => list,
            Err(why) => {
                tracing::warn!(why, "PC renderer: buffers did not move together");
                drop(b);
                self.turn().wanted = false;
                return;
            }
        };
        let mut runs = Runs::default();
        let mut pointers: Vec<(u64, usize, usize)> = Vec::new();
        for (&(old, g), &new) in moves.iter().zip(&room) {
            b.free.remove(&new);
            b.heaps[old.0 as usize].used -= 1;
            b.heaps[new.0 as usize].used += 1;
            b.places.insert(g, new);
            // Every place in the windows that shows it: its own, a second address, the window before, those for texels of 12 bytes.
            let mut shows: Vec<Place> = b.heaps[old.0 as usize].shows[old.1 as usize].iter().copied().filter(|p| b.shown.get(p) == Some(&old)).collect();
            shows.sort_unstable();
            shows.dedup();
            shows.into_iter().for_each(|(window, earlier, to)| runs.add(window.into(), earlier.into(), to, new));
            let (from, into) = (b.heaps[old.0 as usize].there(), b.heaps[new.0 as usize].there());
            if from.cpu != 0 && into.cpu != 0 {
                pointers.push((g, from.cpu + place(old) as usize, into.cpu + place(new) as usize));
            }
        }
        if let Err(why) = self.map(&mut b, runs.0) {
            // (Only a window that is not there fails, and these are.)
            tracing::error!(why, "PC renderer: memory of buffers that moved together is not shown everywhere");
        }
        let heaps: Vec<Heap> = going.iter().filter_map(|&n| self.nothing_leads_to(&mut b, n)).collect();
        self.mapper.settle();
        // Copies and tile remappings have completed on the GPU; now safe to drop the transient copy list.
        drop(copy_list);
        for &(g, old, new) in &pointers {
            // (Shown in place meanwhile, or NO_ADDRESS without ReBAR: keep its own.)
            if self.granule(g) == old {
                self.set_granule(g, new);
            }
        }
        let c = &self.counts;
        c.together.fetch_add(heaps.len() as u64, Relaxed);
        c.together_moved.fetch_add(moves.len() as u64, Relaxed);
        let (count, now) = (heaps.len() as u64, self.frame.load(Relaxed));
        b.moved_heaps.extend(heaps.into_iter().map(|h| (now, h)));
        drop(b);
        let mut turn = self.turn();
        *turn = Turn { next: Instant::now() + AGAIN, wanted: false, late: 0, last: Some(p.check), next_unsent_log: turn.next_unsent_log };
        tracing::info!(
            "PC renderer: buffers moved together: {} MiB of them, for {} MiB of heaps that go; {:.1} ms, after {:.1} ms until the card was through",
            (moves.len() as u64 * GRANULE) >> 20,
            (count * HEAP) >> 20,
            began.elapsed().as_secs_f64() * 1e3,
            waited.as_secs_f64() * 1e3
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::testgpu::Gpu;

    #[test]
    fn off_by_default_until_opted_in() {
        assert!(!on());
        assert!(!parse_on(None));
        assert!(parse_on(Some("1")));
        assert!(parse_on(Some("on")));
        assert!(!parse_on(Some("0")));
        assert!(!parse_on(Some("off")));
        assert!(!parse_on(Some("FALSE")));
        let Some(gpu) = Gpu::get() else { return };
        let space = Space::made(&gpu.device, false).expect("the space");
        space.turn().next = Instant::now();
        assert!(!space.wants_together(false));
    }

    #[test]
    fn plan_reports_exact_stop_reason_for_each_gate() {
        // Enough room and heaps -> Ok.
        let p = plan((0..200).map(|n| (n, 32)).collect(), 128);
        assert_eq!(p.check.stopped, Stop::Ok);
        assert_eq!(p.check.fit, 96);
        assert_eq!(p.going.len(), 96);
        // No non-empty heaps -> Least.
        let p = plan(Vec::new(), 128);
        assert_eq!(p.check.stopped, Stop::Least);
        assert!(p.going.is_empty());
        assert_eq!(p.check.non_empty, 0);
        // 20 heaps of 1 used with spare=128: room runs out before LEAST (24) -> Spare at 17 heaps.
        let p = plan((0..20).map(|n| (n, 1)).collect(), 128);
        assert_eq!(p.check.stopped, Stop::Spare);
        assert!(p.going.is_empty());
        assert_eq!(p.check.non_empty, 20);
        // Many mostly-full heaps: room - spare runs out before LEAST -> Spare.
        let p = plan((0..400).map(|n| (n, 60)).collect(), 128);
        assert_eq!(p.check.stopped, Stop::Spare);
        assert!(p.going.is_empty());
        assert!(p.check.fit < LEAST as u32);
    }

    #[test]
    fn only_heaps_whose_granules_fit_into_the_others_run_empty_and_only_for_enough() {
        // Half of all: the emptier half of the heaps goes, but for what stays free.
        let half: Vec<(u32, u32)> = (0..200).map(|n| (n, 32)).collect();
        let going = emptied(half, 128);
        assert_eq!(going.len(), 96, "{} may move", MOST / 32);
        assert!(going.contains(&199) && !going.contains(&0), "the last ones go");
        // The emptiest first; those with nothing in them are no business of this.
        let mixed: Vec<(u32, u32)> = (0..40).map(|n| (n, 0)).chain((40..80).map(|n| (n, 4))).chain((80..100).map(|n| (n, 50))).collect();
        let going = emptied(mixed, 128);
        assert!((LEAST..=40).contains(&going.len()) && going.iter().all(|n| (40..80).contains(n)), "{going:?}");
        // Full ones, a few, none.
        assert!(emptied((0..400).map(|n| (n, 60)).collect(), 128).is_empty());
        assert!(emptied((0..20).map(|n| (n, 1)).collect(), 128).is_empty() && emptied(Vec::new(), 128).is_empty());
    }

    /// Everything reads the same at the same addresses afterwards, for the card and the processor, what the card wrote as well; and the heaps go.
    fn moves_together(copies: bool) {
        let Some(gpu) = Gpu::get() else { return };
        let space = Space::made(&gpu.device, copies).expect("the space");
        // 160 heaps full; then three of four granules go, but for runs here and there. It crosses the seam of two windows.
        const COUNT: u64 = 160 * PER_HEAP as u64;
        let from = 5 * STEP - COUNT / 2 * GRANULE;
        let at = |n: u64| from + n * GRANULE;
        let word = |n: u64| [n as u32 ^ 0x5a5a_0000, n as u32];
        for n in 0..COUNT {
            let bytes = word(n);
            space.hold(at(n), GRANULE).expect("held");
            // SAFETY: eight bytes of ours.
            unsafe { space.write(at(n) + 0x100, bytes.as_ptr().cast(), 8) }.expect("written");
        }
        let seam = 5 * STEP;
        space.hold(seam - GRANULE, 2 * GRANULE).expect("held");
        let stays = |n: u64| n % 4 == 0 || at(n) == seam || at(n) == seam - GRANULE;
        (0..COUNT).filter(|&n| !stays(n)).for_each(|n| space.let_go(at(n), GRANULE));
        (0..=FRAMES).for_each(|_| space.frame());
        // One granule in `leaving`/`left` while compaction runs: it must still retire cleanly after FRAMES more frames.
        let leaving_idx = COUNT - 4;
        assert!(stays(leaving_idx));
        space.let_go(at(leaving_idx), GRANULE);
        // A second address, a window for texels of 12 bytes, and something the card wrote.
        let low = space.short(at(8), 64).expect("a second address");
        let twelve = space.on_twelve(at(12) + 0x100, 120).map(|(window, at, _)| (window.clone(), at));
        crate::render::mapper::tests::before(&gpu.device, &gpu.queue);
        let (window, place) = space.place(at(16)).expect("a window");
        // SAFETY: inside windows that are live.
        gpu.run(|list| unsafe { list.CopyBufferRegion(window, place + 0x200, space.place(at(20)).unwrap().0, space.place(at(20)).unwrap().1 + 0x100, 8) });
        let before = space.counts.heaps.load(Relaxed);
        assert!(!space.wants_together_if(false));
        space.turn().next = Instant::now();
        assert!(space.wants_together_if(true));
        space.put_together(Duration::from_millis(7));
        assert!(!space.wants_together_if(true), "not again at once");
        // With little to gain by now it is over at once, and the next frame does not wait for the card again.
        space.turn().wanted = true;
        space.put_together(Duration::ZERO);
        assert!(!space.wants_together_if(true), "nothing to gain");
        // A card that was not through is left alone for longer each time.
        let pause = || space.turn().next - Instant::now();
        space.not_together(Duration::from_millis(100));
        let first = pause();
        space.not_together(Duration::from_millis(100));
        assert!(first > AGAIN && pause() > first + AGAIN, "{first:?}");
        assert_eq!(space.counts.together_waited_us.load(Relaxed), 207_000);
        crate::render::mapper::tests::before(&gpu.device, &gpu.queue);
        let read = |at: u64| {
            let (window, place) = space.place(at).expect("a window");
            let bytes = gpu.read_buffer(window, place, 8);
            [0, 4].map(|n| u32::from_le_bytes(bytes[n..n + 4].try_into().unwrap()))
        };
        for n in (0..COUNT).filter(|&n| stays(n)) {
            if !copies {
                let mut own = [0u32; 2];
                // SAFETY: eight bytes of ours.
                assert!(unsafe { space.read(at(n) + 0x100, own.as_mut_ptr().cast(), 8) } && own == word(n), "the processor at {n}: {own:x?}");
            }
            assert_eq!(read(at(n) + 0x100), word(n), "the card at {n}");
        }
        assert_eq!(read(at(16) + 0x200), word(20), "what the card wrote");
        assert_eq!(read(low + 0x100), word(8), "at the second address");
        if let Some((window, place)) = twelve {
            assert_eq!(gpu.read_buffer(&window, place, 4), word(12)[0].to_le_bytes(), "in a window that begins earlier");
        }
        // What is written now is seen, and what is held anew has memory.
        for n in 0..64 {
            space.hold(at(4 * n + 1), GRANULE).expect("held");
            let bytes = word(9000 + n);
            // SAFETY: eight bytes of ours.
            unsafe { space.write(at(4 * n + 1), bytes.as_ptr().cast(), 8).and(space.write(at(4 * n), bytes.as_ptr().cast(), 8)) }.expect("written");
        }
        crate::render::mapper::tests::before(&gpu.device, &gpu.queue);
        (0..64).for_each(|n| assert_eq!((read(at(4 * n)), read(at(4 * n + 1)), read(at(4 * n) + 0x100)), (word(9000 + n), word(9000 + n), word(4 * n))));
        (0..=FRAMES).for_each(|_| space.frame());
        assert!(!space.lock().places.contains_key(&(at(leaving_idx) / GRANULE)), "the leaving granule retired cleanly after moving");
        let after = space.counts.heaps.load(Relaxed);
        assert!(before - after >= LEAST as u64 * HEAP, "{} MiB of {}", (before - after) >> 20, before >> 20);
        println!("{} of {} MiB of heaps went; {}", (before - after) >> 20, before >> 20, space.line());
    }

    #[test]
    fn buffers_that_move_together_read_the_same_and_their_heaps_go() {
        moves_together(false);
    }

    #[test]
    fn they_do_so_where_the_processor_does_not_reach_the_card() {
        moves_together(true);
    }

    /// Others write all the time while buffers move, and every time what they wrote last is there.
    #[test]
    fn nothing_written_while_they_move_is_lost() {
        let Some(gpu) = Gpu::get() else { return };
        let space = Space::made(&gpu.device, false).expect("the space");
        const COUNT: u64 = 160 * PER_HEAP as u64;
        let at = |n: u64| (9 << 32) + n * GRANULE;
        (0..COUNT).for_each(|n| {
            let _ = space.hold(at(n), GRANULE).expect("held");
        });
        (0..COUNT).filter(|n| n % 4 != 0).for_each(|n| space.let_go(at(n), GRANULE));
        (0..=FRAMES).for_each(|_| space.frame());
        let over = AtomicBool::new(false);
        let last: Vec<u32> = std::thread::scope(|s| {
            let writers: Vec<_> = (0..4u64)
                .map(|w| {
                    let (space, over) = (&space, &over);
                    s.spawn(move || {
                        let mut round = 0u32;
                        while !over.load(Relaxed) || round < 3 {
                            round += 1;
                            for n in (0..COUNT / 4).filter(|n| n % 4 == w) {
                                // SAFETY: four bytes of ours.
                                unsafe { space.write(at(4 * n), (&raw const round).cast(), 4) }.expect("written");
                            }
                        }
                        round
                    })
                })
                .collect();
            std::thread::sleep(Duration::from_millis(20));
            space.put_together(Duration::ZERO);
            assert!(space.counts.together.load(Relaxed) >= LEAST as u64);
            std::thread::sleep(Duration::from_millis(5));
            over.store(true, Relaxed);
            writers.into_iter().map(|w| w.join().unwrap()).collect()
        });
        crate::render::mapper::tests::before(&gpu.device, &gpu.queue);
        for n in (0..COUNT / 4).step_by(7) {
            let (window, place) = space.place(at(4 * n)).expect("a window");
            assert_eq!(gpu.read_buffer(window, place, 4), last[(n % 4) as usize].to_le_bytes(), "at {n}");
        }
    }
}
