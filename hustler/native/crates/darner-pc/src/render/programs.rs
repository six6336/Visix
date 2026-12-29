//! The pipelines of the engine's pipeline objects ([`super::pipelines`] has them by description).
//!
//! The engine draws with an object of its device's; what it described when it created the object was written down then
//! ([`super::device::described`]). An object's address is used again when it is gone, so the description decides: another one at the same address
//! is another pipeline.
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::time::{Duration, Instant};

use super::ahead::{Drawn, Wanted, name_of};
use super::compiled::Name;
use super::corners::Form;
use super::created;
use super::desc::Pipeline;
use super::fast::Map;
use super::light;
use super::pipelines::{Made, Pipelines, VertexForms};
use super::slow::{self, On};

/// After so many turns what was drawn with in them is written down ([`Drawn::lately`]).
const LATELY: u32 = 120;

/// From this many microseconds on that a draw stood for a pipeline, the next start makes that one before the others.
const STOOD: u64 = 2_000;

/// Puts the pipelines that draws stood for in front of the others, the longest wait first; the rest keep their order. (The next start makes them in that
/// order, and may have no room for all.)
fn prioritize(names: &mut [Name], waits: &Map<Name, u64>) {
    // (Sorting keeps the order of equals.)
    names.sort_by_key(|name| std::cmp::Reverse(waits.get(name).copied().unwrap_or(0)));
}

/// What the engine's object stands for.
pub(crate) struct Program {
    of: Pipeline,
    /// The engine's words for it.
    words: Arc<[u8]>,
    /// As drawn as a rule, and the form that leaves out pixels of each four ([`super::engine::quad_pixels`]).
    whole: OnceLock<Arc<Made>>,
    quad: OnceLock<Arc<Made>>,
    /// The vertex (or quarters) form that draws in the place of a mesh pipeline ([`super::corners`]).
    forms: Option<Box<VertexForms>>,
    vertex_whole: OnceLock<Arc<Made>>,
    vertex_quad: OnceLock<Arc<Made>>,
    writes: OnceLock<Arc<Made>>,
    /// The raw form of a dispatch behind the reflections ([`super::rr::raw`]).
    raw: Option<Arc<Made>>,
    pub(crate) samples: u32,
    pub(crate) sample_mask: u32,
    /// Which of the passes a player can leave out it is of ([`light::part_of`]).
    light: u8,
    /// What of ours follows it while rays find nothing.
    pub(crate) role: Option<super::recorder::estimate::Role>,
}

/// The words the engine described an object with.
pub(crate) type Describe = Box<dyn Fn(usize) -> Option<Arc<[u8]>> + Send + Sync>;

/// The pipeline of a dispatch's raw form ([`super::pack::Pack::with_raw`]).
fn raw_form(of: &Pipeline) -> Pipeline {
    Pipeline { compute: of.compute.map(super::pack::raw_of), ..of.clone() }
}

type Known = (Arc<[u8]>, Option<Arc<Program>>);

pub(crate) struct Programs {
    pub(crate) pipelines: Pipelines,
    /// Whether a compute program has a raw form.
    has_raw: Box<dyn Fn(u64) -> bool + Send + Sync>,
    describe: Describe,
    by_object: RwLock<Map<usize, Known>>,
    /// Draws wait this long for a pipeline that is not made yet; then they are left out.
    wait: Duration,
    /// The list of what is drawn with, for the next start.
    drawn: Option<Drawn>,
    /// The longest a draw stood for each, since the last such list ([`prioritize`]).
    stood: Mutex<Map<Name, u64>>,
    pub(crate) counts: Counts,
    failed: Mutex<Vec<String>>,
}

#[derive(Default)]
pub(crate) struct Counts {
    objects: AtomicU64,
    /// Objects nobody described, or whose description says something new.
    unknown: AtomicU64,
    /// Draws and dispatches left out because their pipeline was not there yet, and because there never will be one.
    pub(crate) late: AtomicU64,
    pub(crate) without: AtomicU64,
    waited_us: AtomicU64,
    /// Threads whose draw waits now.
    standing: AtomicU64,
}

impl Program {
    /// Its programs' hashes: compute, vertex, pixel.
    pub(super) fn hashes(&self) -> [Option<u64>; 3] {
        [self.of.compute, self.of.vertex, self.of.pixel]
    }

    /// Whether this pipeline has a vertex (or quarters) form ([`super::corners`]).
    pub(crate) fn has_vertex_form(&self) -> bool {
        self.forms.is_some()
    }

    /// Its programs' hashes, for people.
    pub(crate) fn names(&self) -> String {
        let of = &self.of;
        let mut names: Vec<String> = Vec::new();
        for (stage, hash) in [("cs", of.compute), ("ms", of.mesh), ("vs", of.vertex), ("ps", of.pixel)] {
            names.extend(hash.map(|h| format!("{stage}={h:016x}")));
        }
        names.join(" ")
    }
}

impl Programs {
    pub(crate) fn new(pipelines: Pipelines, describe: Describe, wait: Duration) -> Programs {
        Programs {
            pipelines,
            has_raw: Box::new(|_| false),
            describe,
            by_object: RwLock::default(),
            wait,
            drawn: None,
            stood: Mutex::default(),
            counts: Counts::default(),
            failed: Mutex::default(),
        }
    }

    /// With the raw forms of `pack`.
    pub(crate) fn with_raw_of(self, pack: Arc<super::pack::Pack>) -> Programs {
        Programs { has_raw: Box::new(move |hash| pack.has_raw(hash, super::desc::Stage::Compute)), ..self }
    }

    /// Writes down from now on what is drawn with.
    pub(crate) fn noted_in(self, drawn: Option<Drawn>) -> Programs {
        Programs { drawn, ..self }
    }

    fn prepare_one(&self, of: &Pipeline, quad: bool) {
        if let Some(VertexForms { draws, writes }) = self.pipelines.vertex_forms_of(of) {
            let _ = self.pipelines.drawing_for(&draws, quad, name_of(of, quad), true);
            if let Some(writes) = writes {
                let _ = self.pipelines.prepare(&writes, false);
            }
        } else {
            let _ = self.pipelines.prepare(of, quad);
        }
    }

    fn is_kept_on_disk(&self, of: &Pipeline, quad: bool) -> bool {
        let ready = |p: &Pipeline, q: bool| self.pipelines.missing(p, q).is_ok_and(|(what, _)| what == super::pipelines::Missing::Nothing);
        match self.pipelines.vertex_forms_of(of) {
            Some(VertexForms { draws, writes }) => ready(&draws, quad) && writes.as_ref().is_none_or(|w| ready(w, false)),
            None => ready(of, quad),
        }
    }

    /// Makes what was drawn with in earlier runs, the first of `before` first, and leaves room for what is new. (Behind what a draw waits for.)
    pub(crate) fn ahead(&self, before: &[Wanted]) {
        before.iter().take(self.pipelines.most() * 3 / 4).for_each(|(of, quad)| self.prepare_one(of, *quad));
    }

    /// Makes what runs usually draw with ([`super::usual`]), as far as the room of [`Self::ahead`] goes, behind the `before` of this PC's own runs.
    /// How many that are.
    pub(crate) fn usual(&self, lists: &[std::path::PathBuf], before: &[Wanted]) -> usize {
        let room = (self.pipelines.most() * 3 / 4).saturating_sub(before.len());
        let mut all = super::usual::wanted(lists, before);
        // (One that is not on disk would be compiled beside the game. That is for the step before play.)
        all.retain(|(of, quad)| self.is_kept_on_disk(of, *quad));
        all.truncate(room);
        all.iter().for_each(|(of, quad)| self.prepare_one(of, *quad));
        all.len()
    }

    /// Has the driver compile what is in this PC's own list ([`super::met`]) and not kept yet: some pipelines more after each run. How many that were.
    pub(crate) fn keep(&self, list: &Path) -> usize {
        let all = created::pipelines(list).unwrap_or_default();
        all.iter()
            .filter(|of| match self.pipelines.vertex_forms_of(of) {
                Some(VertexForms { draws, writes }) => {
                    let a = self.pipelines.keep(&draws, false) == Ok(true);
                    let b = writes.as_ref().is_some_and(|w| self.pipelines.keep(w, false) == Ok(true));
                    a || b
                }
                None => self.pipelines.keep(of, false) == Ok(true),
            })
            .count()
    }

    /// A turn of the pipelines is over ([`Pipelines::turn`]). Now and then it is written down what was drawn with lately.
    ///
    /// # Safety
    /// As there.
    pub(crate) unsafe fn turn(&self, through: &dyn Fn(Instant) -> bool) {
        // SAFETY: the caller's.
        let now = unsafe { self.pipelines.turn(through) };
        if now.is_multiple_of(LATELY)
            && let Some(d) = &self.drawn
        {
            let mut names = self.pipelines.wanted_since(now - LATELY);
            let stood = std::mem::take(&mut *self.stood.lock().unwrap_or_else(|e| e.into_inner()));
            if !stood.is_empty() {
                prioritize(&mut names, &stood);
            }
            d.lately(&names);
        }
    }

    fn note(&self, of: &Pipeline, quad: bool, words: &[u8]) {
        if let Some(d) = &self.drawn {
            d.note(of, quad, words);
        }
    }

    /// What an API object of the engine's draws with. `None`: nobody knows it.
    pub(crate) fn of(&self, object: usize) -> Option<Arc<Program>> {
        let words = (self.describe)(object)?;
        if let Some((w, p)) = self.by_object.read().unwrap_or_else(|e| e.into_inner()).get(&object)
            && Arc::ptr_eq(w, &words)
        {
            return p.clone();
        }
        let program = match created::pipeline(&words) {
            Ok(of) => {
                let forms = self.pipelines.vertex_forms_of(&of).map(Box::new);
                let whole = OnceLock::new();
                if forms.is_none() {
                    let _ = whole.set(self.pipelines.get(&of, false));
                }
                self.note(&of, false, &words);
                // (Not noted: the list is of what the engine described.)
                let raw = of.compute.filter(|&hash| (self.has_raw)(hash)).map(|_| self.pipelines.get(&raw_form(&of), false));
                let (samples, sample_mask) = of.graphics.as_ref().map_or((1, 1), |g| (g.samples.Count.max(1), g.sample_mask));
                self.counts.objects.fetch_add(1, Relaxed);
                let light = light::part_of(&of);
                Some(Arc::new(Program {
                    light,
                    role: super::recorder::estimate::role_of(&of),
                    of,
                    words: words.clone(),
                    whole,
                    quad: OnceLock::new(),
                    forms,
                    vertex_whole: OnceLock::new(),
                    vertex_quad: OnceLock::new(),
                    writes: OnceLock::new(),
                    raw,
                    samples,
                    sample_mask,
                }))
            }
            Err(why) => {
                self.counts.unknown.fetch_add(1, Relaxed);
                self.say(&format!("a pipeline's description: {why}"));
                None
            }
        };
        self.by_object.write().unwrap_or_else(|e| e.into_inner()).insert(object, (words, program.clone()));
        program
    }

    /// The pipeline to draw with now. `None`: not yet, or never (counted), or the player wants none of it.
    pub(crate) fn ready<'a>(&self, p: &'a Program, quad: bool) -> Option<&'a Arc<Made>> {
        if light::left_out(p.light) {
            return None;
        }
        // (Until it is made, and if it never is, the usual one goes on.)
        if let Some(raw) = p.raw.as_ref().filter(|_| super::rr::raw()) {
            if self.pipelines.want(raw) {
                static SAID: std::sync::Once = std::sync::Once::new();
                SAID.call_once(|| tracing::info!("Ray Reconstruction: the programs behind the reflections run in their raw forms"));
                return Some(raw);
            }
            if raw.failed().is_none() {
                // (Its state may have gone while nobody wanted it.)
                let _ = self.pipelines.get(&raw_form(&p.of), false);
            }
        }
        let with_mask = || {
            self.note(&p.of, true, &p.words);
            self.pipelines.get(&p.of, true)
        };
        let made = if quad { p.quad.get_or_init(with_mask) } else { p.whole.get_or_init(|| self.pipelines.get(&p.of, false)) };
        if self.pipelines.want(made) {
            return Some(made);
        }
        if let Some(why) = made.failed() {
            self.counts.without.fetch_add(1, Relaxed);
            self.say(why);
            return None;
        }
        // (It may only have been asked for ahead of its time, or its state went because nobody wanted it for long: now it is wanted.)
        let _ = self.pipelines.get(&p.of, quad);
        if let Some(of) = made.stuck() {
            self.counts.late.fetch_add(1, Relaxed);
            self.say(&format!("{of}: the driver has been compiling it for more than half a minute; what it draws is left out until it is there"));
            return None;
        }
        let began = Instant::now();
        self.counts.standing.fetch_add(1, Relaxed);
        let there = !self.wait.is_zero() && made.wait(self.wait).is_some();
        self.counts.standing.fetch_sub(1, Relaxed);
        let stood = began.elapsed();
        self.counts.waited_us.fetch_add(stood.as_micros() as u64, Relaxed);
        slow::spent(On::Programs, stood);
        if there
            && stood.as_micros() as u64 >= STOOD
            && self.drawn.is_some()
            && let Ok(mut all) = self.stood.try_lock()
        {
            let longest = all.entry(super::ahead::name_of(&p.of, quad)).or_default();
            *longest = (*longest).max(stood.as_micros() as u64);
        }
        if !there {
            // (Whoever asks only once would else never hear why.)
            made.failed().inspect(|why| self.say(why));
            self.counts.late.fetch_add(1, Relaxed);
        }
        there.then_some(made)
    }

    /// What to draw with now in the place of the mesh program's pipeline ([`super::corners`]).
    pub(crate) fn vertex<'a>(&self, p: &'a Program, quad: bool) -> Option<(&'a Made, Form<'a>)> {
        let VertexForms { draws, writes: numbers } = &**p.forms.as_ref()?;
        let name = || name_of(&p.of, quad);
        let slot = if quad { &p.vertex_quad } else { &p.vertex_whole };
        let made = slot.get_or_init(|| {
            if quad {
                self.note(&p.of, true, &p.words);
            }
            self.pipelines.drawing_for(draws, quad, name(), false)
        });
        let writes = numbers.as_ref().map(|of| p.writes.get_or_init(|| self.pipelines.get(of, false)));
        let all = (&**made, writes.map_or(Form::Quarters, |writes| Form::Vertices(writes)));
        let there = [Some(made), writes].map(|m| m.is_none_or(|m| self.pipelines.want(m)));
        if there == [true; 2] {
            return Some(all);
        }
        if [Some(made), writes].into_iter().flatten().any(|m| m.failed().is_some()) {
            return None;
        }
        let _ = (self.pipelines.drawing_for(draws, quad, name(), false), numbers.as_ref().map(|of| self.pipelines.get(of, false)));
        let mesh = if quad { p.quad.get() } else { p.whole.get() };
        if mesh.is_some_and(|m| self.pipelines.want(m)) {
            return None;
        }
        let began = Instant::now();
        self.counts.standing.fetch_add(1, Relaxed);
        let ok = !self.wait.is_zero() && [Some(made), writes].into_iter().flatten().all(|m| m.wait(self.wait).is_some());
        self.counts.standing.fetch_sub(1, Relaxed);
        let stood = began.elapsed();
        self.counts.waited_us.fetch_add(stood.as_micros() as u64, Relaxed);
        slow::spent(On::Programs, stood);
        ok.then_some(all)
    }

    fn say(&self, why: &str) {
        let mut f = self.failed.lock().unwrap_or_else(|e| e.into_inner());
        if f.len() < 40 && !f.iter().any(|w| w == why) {
            tracing::warn!(why, "PC renderer: a pipeline that will not draw");
            f.push(why.to_owned());
        }
    }

    pub(crate) fn waiting(&self) -> u64 {
        self.pipelines.stats().waiting
    }

    /// How draws wait, for the player ([`crate::panels::building`]).
    pub(super) fn waits(&self) -> crate::panels::building::Counts {
        let s = self.pipelines.stats();
        let [standing, waited] = [&self.counts.standing, &self.counts.waited_us].map(|n| n.load(Relaxed));
        crate::panels::building::Counts { standing, waited, compiled: s.made.saturating_sub(s.from_disk), loaded: s.from_disk }
    }

    /// Draws left out until their pipeline was there, and pipelines made.
    pub(super) fn late(&self) -> u64 {
        self.counts.late.load(Relaxed)
    }

    pub(super) fn made(&self) -> u64 {
        self.pipelines.stats().made
    }

    pub(crate) fn line(&self) -> String {
        let (c, s) = (&self.counts, self.pipelines.stats());
        let n = |v: &AtomicU64| v.load(Relaxed);
        format!(
            "pipelines: {} objects of the engine's ({} not understood), {} made in {:.0} ms of threads (longest {:.0} ms), {} of them from disk in {:.0} ms, {} gone again ({} \
             may stay), {} waiting, {} failed; \
             {} draws left out until theirs is there, {} for good; waited {} ms; {} root signatures; {}; {} drawn with so far, in all runs",
            n(&c.objects),
            n(&c.unknown),
            s.made,
            s.milliseconds,
            s.longest_milliseconds,
            s.from_disk,
            s.from_disk_milliseconds,
            s.gone,
            self.pipelines.most(),
            s.waiting,
            s.failed,
            n(&c.late),
            n(&c.without),
            n(&c.waited_us) / 1000,
            s.signatures,
            self.pipelines.kept(),
            self.drawn.as_ref().map_or(0, Drawn::len)
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_draws_stood_for_goes_first_and_the_rest_keep_their_order() {
        let waits = [(3, 2500), (5, 7200), (6, 8400), (7, 7200)].into_iter().collect();
        let mut names = [1, 2, 3, 4, 5, 7];
        prioritize(&mut names, &waits);
        assert_eq!(names, [5, 7, 3, 1, 2, 4], "the one that is not in the list is not put in");
        prioritize(&mut names, &Map::default());
        assert_eq!(names, [5, 7, 3, 1, 2, 4]);
    }
}
