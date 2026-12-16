//! Placed textures the host refused, made again later (after Kelvaroq
//! 0.4.6's `textures/events/retry.rs`, GPL-3.0-or-later).
//!
//! The host can have no memory for a texture, or none for the bytes of its
//! upload, at the moment the title places it. The title places it once, so
//! its views read null (or nothing at all was copied) until the title loads
//! it again: a blurred or missing surface that stays. Here the entry stays
//! in the registry with a ticket, and a drain makes the texture and its
//! upload again: one a frame at most, each after a wait that doubles from
//! [`FIRST`] to [`LONGEST`] frames. A later event at the address, or the
//! release of any of its memory, ends the ticket. `LARP_TEXTURE_RETRY=0`:
//! refused textures stay refused, as before.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed};

use super::{EVENT, Hosted, Late, Pending, Registry, send_late, told, with_queue, with_registry};

const FIRST: u64 = 8;
const LONGEST: u64 = 256;
/// The most tickets at once; a refusal past them stays refused.
const CAPACITY: usize = 256;

static COUNT: AtomicUsize = AtomicUsize::new(0);
/// Refusals noted, tries again, textures that came in after a refusal.
static TALLY: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];

pub(super) fn enabled() -> bool {
    static ON: std::sync::LazyLock<bool> =
        std::sync::LazyLock::new(|| std::env::var("LARP_TEXTURE_RETRY").map_or(true, |v| v.trim() != "0"));
    *ON
}

struct Ticket {
    /// The entry's event it stands for.
    serial: u64,
    next: u64,
    wait: u64,
    /// Title slots made null for want of the texture, to be made again.
    slots: BTreeSet<u64>,
}

#[derive(Default)]
pub(super) struct Tickets(BTreeMap<u64, Ticket>);

impl Tickets {
    /// The ticket at `address` ends: the slots that waited for it.
    pub(super) fn end(&mut self, address: u64) -> BTreeSet<u64> {
        match self.0.remove(&address) {
            Some(t) => {
                COUNT.fetch_sub(1, Relaxed);
                t.slots
            }
            None => BTreeSet::new(),
        }
    }

    /// A refusal at `address` of the event `serial`. False: no room for it.
    fn refused(&mut self, address: u64, serial: u64, now: u64) -> bool {
        let full = self.0.len() >= CAPACITY;
        match self.0.get_mut(&address) {
            Some(t) => {
                if t.serial != serial {
                    (t.serial, t.wait) = (serial, FIRST);
                }
                t.next = now + t.wait;
                t.wait = (t.wait * 2).min(LONGEST);
            }
            None if full => return false,
            None => {
                self.0.insert(address, Ticket { serial, next: now + FIRST, wait: FIRST * 2, slots: BTreeSet::new() });
                COUNT.fetch_add(1, Relaxed);
            }
        }
        true
    }

    /// The slot at `handle` was made null where `address` has a ticket.
    pub(super) fn slot_null(&mut self, address: u64, handle: u64) {
        if let Some(t) = self.0.get_mut(&address) {
            t.slots.insert(handle);
        }
    }

    /// The ticket due the longest, its next try put off.
    fn due(&mut self, now: u64) -> Option<(u64, u64)> {
        let (&address, t) = self.0.iter_mut().filter(|(_, t)| t.next <= now).min_by_key(|(_, t)| t.next)?;
        t.next = now + t.wait;
        Some((address, t.serial))
    }
}

pub(super) fn any() -> bool {
    COUNT.load(Relaxed) != 0
}

/// The read of `late` was refused (no texture, or no upload memory at the
/// drain): noted for another try. False where there is none to come.
pub(super) fn refused(late: &Late) -> bool {
    if !enabled() || late.address == 0 {
        return false;
    }
    let now = crate::frame::current();
    let noted = with_registry(|r| {
        let serial = match r.entries.get(&late.address) {
            Some(e) if Arc::ptr_eq(&e.hosted, &late.hosted) => e.serial,
            _ => return false,
        };
        r.retries.refused(late.address, serial, now)
    });
    if noted {
        TALLY[0].fetch_add(1, Relaxed);
        say();
    }
    noted
}

/// `late`'s bytes were read into upload memory for a texture that is there.
pub(super) fn read(late: &Late) {
    if !any() {
        return;
    }
    let slots = with_registry(|r| {
        let its = r.entries.get(&late.address).is_some_and(|e| Arc::ptr_eq(&e.hosted, &late.hosted));
        if !its || !r.retries.0.contains_key(&late.address) {
            return None;
        }
        Some(r.retries.end(late.address))
    });
    if let Some(slots) = slots {
        TALLY[2].fetch_add(1, Relaxed);
        if !slots.is_empty() {
            with_queue(|q| q.remakes.extend(slots));
        }
        say();
    }
}

/// Queues the try that is due, at the first drain of a frame.
pub(super) fn schedule() {
    static LAST: AtomicU64 = AtomicU64::new(u64::MAX);
    if !any() {
        return;
    }
    let now = crate::frame::current();
    if LAST.swap(now, Relaxed) == now {
        return;
    }
    let _one = EVENT.lock().unwrap_or_else(|e| e.into_inner());
    with_registry(|r| again(r, now));
}

fn again(r: &mut Registry, now: u64) {
    let Some((address, serial)) = r.retries.due(now) else { return };
    let Some(e) = r.entries.get_mut(&address).filter(|e| e.serial == serial) else {
        r.retries.end(address);
        return;
    };
    if e.hosted.queued.load(Relaxed) != 0 {
        return;
    }
    if e.hosted.unmade() {
        let Some(fresh) = Hosted::make(&e.shape, e.hosted.kind).map(Arc::new) else { return };
        fresh.enter();
        // (Slots held for the refused one are decided again: it left.)
        std::mem::replace(&mut e.hosted, fresh).leave();
        told(address);
    }
    TALLY[1].fetch_add(1, Relaxed);
    e.hosted.queued.fetch_add(1, Relaxed);
    let late = Late::new(e.hosted.clone(), e.shape.clone(), address);
    with_queue(|q| q.uploads.push(Pending { late: late.clone(), frame: now }));
    send_late(&late);
}

fn say() {
    let [refused, tries, came] = TALLY.each_ref().map(|n| n.load(Relaxed));
    if (refused + came).is_power_of_two() {
        tracing::info!(
            refused,
            tries,
            came,
            waiting = COUNT.load(Relaxed),
            "textures: placements the host had no memory for, made again later (LARP_TEXTURE_RETRY; said at powers of two)"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_refusal_is_tried_again_after_a_doubling_wait_and_ends_once() {
        let mut t = Tickets::default();
        assert!(t.refused(0x1000, 7, 100));
        t.slot_null(0x1000, 0xA);
        t.slot_null(0x2000, 0xB);
        assert_eq!(t.due(100 + FIRST - 1), None);
        assert_eq!(t.due(100 + FIRST), Some((0x1000, 7)));
        assert_eq!(t.due(100 + FIRST), None, "put off until the try's answer");
        assert!(t.refused(0x1000, 7, 110));
        assert_eq!(t.due(110 + FIRST), None);
        assert_eq!(t.due(110 + FIRST * 2), Some((0x1000, 7)));
        for _ in 0..20 {
            t.refused(0x1000, 7, 200);
        }
        assert_eq!(t.due(200 + LONGEST), Some((0x1000, 7)));
        assert_eq!(t.end(0x1000).into_iter().collect::<Vec<_>>(), [0xA]);
        assert!(t.end(0x1000).is_empty());
    }

    #[test]
    fn a_later_event_starts_the_wait_anew_and_the_tickets_are_bounded() {
        let mut t = Tickets::default();
        for i in 0..CAPACITY as u64 {
            assert!(t.refused(i + 1, 1, 0));
        }
        assert!(!t.refused(0x9999, 1, 0));
        t.refused(1, 1, 0);
        assert!(t.refused(1, 2, 50));
        assert_eq!(t.0[&1].next, 50 + FIRST);
        for i in 0..CAPACITY as u64 {
            t.end(i + 1);
        }
    }
}
