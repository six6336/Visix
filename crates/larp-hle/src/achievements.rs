//! The title's achievements, kept on this computer.
//!
//! The title reports progress to Xbox Live: it asks for a token for each report and hands the
//! report over with it (`crate::modules::xuser`). There is no service here, so the report is read
//! at that point and its progress kept beside the settings file, in `achievements.txt`: a line
//! `<number> <percent> <day it was completed>` each. Nothing is sent and no account gets anything.
//!
//! What is reported is as in LARPing Man Bad's `achievements` (GPL-3.0). The names are the game's own;
//! the numbers are their places in the published list, which the title's own targets agree with
//! (250 stunts, 42 range medals, 14 drone races, 100 vehicles, ...).

use std::collections::{BTreeMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// The most of a report that is read.
pub const LONGEST: usize = 64 * 1024;
/// How long a notice stays.
const SHOWN_FOR: Duration = Duration::from_secs(6);
/// A game played before this was kept reports everything it has at once: for this long after the
/// first report ever, what is complete is counted, not announced one by one.
const FIRST_REPORTS: Duration = Duration::from_secs(60);

pub struct Achievement {
    pub id: u32,
    pub name: &'static str,
    pub score: u16,
    /// Not described until it is had.
    pub secret: bool,
    en: &'static str,
    tr: &'static str,
}

const fn a(id: u32, name: &'static str, score: u16, en: &'static str, tr: &'static str) -> Achievement {
    Achievement { id, name, score, secret: en.is_empty(), en, tr }
}

/// Every one; those without a description are secret.
pub const ALL: [Achievement; 54] = [
    a(1, "Just Like Paradise", 5, "", ""),
    a(2, "Paradise Lost", 20, "", ""),
    a(3, "T**s Ass Drug Money", 20, "", ""),
    a(4, "Vice City, Baby!", 20, "", ""),
    a(5, "Top Of The World, Ma", 20, "", ""),
    a(6, "You Gotta Know When to Get Off", 50, "", ""),
    a(7, "Trust", 10, "", ""),
    a(8, "Break the Bank", 25, "", ""),
    a(9, "Family Matters", 15, "", ""),
    a(10, "DWNFALL", 15, "", ""),
    a(11, "Hi-Jacked", 25, "", ""),
    a(12, "Snow Storm", 25, "", ""),
    a(13, "A Long Road", 100, "Reach 100% completion.", "Oyunu %100 tamamla."),
    a(14, "Cunning Stunts", 40, "Complete 250 stunts.", "250 gösteri atlayışı tamamla."),
    a(15, "Master of None", 20, "Try every type of activity once.", "Her etkinlik türünü bir kez dene."),
    a(16, "The Shootist", 40, "Win gold in every shooting range challenge.", "Bütün atış poligonu görevlerinde altın madalya al."),
    a(17, "Top Fun", 15, "Win a drone race at every location.", "Her konumda bir drone yarışı kazan."),
    a(18, "Earn Cash, Not Kudos", 20, "Win 20 different races.", "20 farklı yarış kazan."),
    a(19, "Baited My Tackle", 10, "Beat Cal in a fishing challenge.", "Cal'ı bir balık tutma yarışında yen."),
    a(20, "Stick Fiddler", 10, "Complete an arcade game.", "Bir atari oyununu bitir."),
    a(21, "Road to Rehabilitation", 15, "", ""),
    a(22, "This Was No Boat Accident", 15, "", ""),
    a(23, "The Lone Rider", 15, "", ""),
    a(24, "Strangers & Freaks", 30, "Complete the missions of 8 strangers.", "8 yabancının görev dizisini tamamla."),
    a(25, "Supply & Demand", 20, "", ""),
    a(26, "Spin On This!", 15, "", ""),
    a(27, "Positive Mental Attitude", 10, "Meditate at every spot in Leonida.", "Leonida'daki bütün noktalarda meditasyon yap."),
    a(28, "Fair Game", 15, "", ""),
    a(29, "Don't Touch My Deck", 30, "Complete 3 sets of collectible cards.", "3 koleksiyon kartı setini tamamla."),
    a(30, "You WAiNKer!", 30, "WAiNK at 100 locations.", "100 konumda WAiNK yap."),
    a(31, "One Last Thing", 5, "Complete 50 challenges.", "50 meydan okumayı tamamla."),
    a(32, "Hot Together", 20, "Lose a 4-star wanted level with your partner.", "Partnerinle birlikte 4 yıldızlı aranma seviyesinden kurtul."),
    a(33, "Retail Therapy", 20, "Rob 3 shops in a row with your partner while wanted.", "Partnerinle, aranma seviyesini kaybetmeden art arda 3 dükkân soy."),
    a(34, "Whip It Good", 20, "Discover 100 vehicles.", "100 araç keşfet."),
    a(35, "Gunslinger", 10, "Take down 5 enemies in one use of Combat Focus.", "Tek bir Odaklanma kullanımında 5 düşman indir."),
    a(36, "Catch Me If You Can", 10, "", ""),
    a(37, "Challenging Tank", 10, "", ""),
    a(38, "Sneakthief", 10, "Rob a jewelry store without being detected.", "Fark edilmeden bir kuyumcu soy."),
    a(39, "Maximum Withdrawal", 40, "Rob 5 bank vaults and escape.", "5 banka kasasını soyup kaç."),
    a(40, "A Classic Blitz Play", 10, "Rob an armored truck and escape.", "Bir zırhlı aracı soyup kaç."),
    a(41, "The Goodtime State", 20, "Explore all of Leonida.", "Leonida'nın tamamını keşfet."),
    a(42, "Pest Control", 20, "Rob an illegal operation of each gang.", "Her çetenin bir yasa dışı işletmesini soy."),
    a(43, "In The Beginning...", 5, "", ""),
    a(44, "Capital Offense", 5, "", ""),
    a(45, "Let's Go Bowling", 5, "", ""),
    a(46, "Personal Best", 5, "", ""),
    a(47, "Actions Speak Louder", 5, "", ""),
    a(48, "Bad Luck, I Guess", 5, "", ""),
    a(49, "The Truth Is Out There", 5, "", ""),
    a(50, "Ten Pin", 5, "", ""),
    a(51, "Dime on the Dollar", 20, "Launder $250,000 of marked bills.", "250.000 $ işaretli para akla."),
    a(52, "Treat Yo Self", 15, "Spend $100,000 in shops.", "Dükkânlarda 100.000 $ harca."),
    a(53, "Little Boxes", 15, "Buy every garage.", "Bütün garajları satın al."),
    a(54, "On the Spot", 15, "Register 10 vehicles in the Scooter Bros app.", "Scooter Bros uygulamasına 10 araç kaydet."),
];

impl Achievement {
    /// What is to be done, in Turkish or else in English; none of a secret one.
    pub fn about(&self) -> Option<&'static str> {
        let text = if larp_core::i18n::language().starts_with("tr") { self.tr } else { self.en };
        (!text.is_empty()).then_some(text)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Progress {
    pub percent: u8,
    /// `2026-12-23`; empty where it was complete before this was kept.
    pub day: String,
}

/// Whether `url` is where progress is reported to:
/// `https://achievements.xboxlive.com/users/<user>/achievements/<configuration>/update`.
fn reported_to(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    let Some(rest) = lower.strip_prefix("https://achievements.xboxlive.com") else { return false };
    let rest = rest.strip_prefix(":443").unwrap_or(rest);
    let parts: Vec<&str> = rest.split('/').collect();
    matches!(parts[..], ["", "users", user, "achievements", scid, "update"] if !user.is_empty() && !scid.is_empty())
}

/// The value after `"key":` in a flat JSON object: a number, or a string's text.
fn value<'a>(object: &'a str, key: &str) -> Option<&'a str> {
    let at = object.find(&format!("\"{key}\""))? + key.len() + 2;
    let rest = object[at..].trim_start().strip_prefix(':')?.trim_start();
    Some(match rest.strip_prefix('"') {
        Some(text) => &text[..text.find('"')?],
        None => rest.split([',', '}', ']']).next()?.trim(),
    })
}

/// The numbers and percentages of a report
/// (`{"action":"progressUpdate",…,"achievements":[{"id":"14","percentComplete":45},…]}`).
fn read(body: &[u8]) -> Vec<(u32, u8)> {
    let Ok(text) = std::str::from_utf8(body) else { return Vec::new() };
    if value(text, "action") != Some("progressUpdate") {
        return Vec::new();
    }
    let Some(list) = text.find("\"achievements\"").map(|at| &text[at..]) else { return Vec::new() };
    list.split('{')
        .skip(1)
        .filter_map(|object| {
            let object = &object[..object.find('}')?];
            let id: u32 = value(object, "id")?.parse().ok()?;
            let percent: f64 = value(object, "percentComplete")?.parse().ok()?;
            // Rounded down: 99.6 is not complete.
            (1..=4096).contains(&id).then_some((id, percent.clamp(0.0, 100.0) as u8))
        })
        .collect()
}

fn parse(text: &str) -> BTreeMap<u32, Progress> {
    text.lines()
        .filter_map(|line| {
            let mut words = line.split_whitespace();
            let id: u32 = words.next()?.parse().ok()?;
            let percent: u8 = words.next()?.parse().ok()?;
            Some((id, Progress { percent: percent.min(100), day: words.next().unwrap_or_default().to_owned() }))
        })
        .collect()
}

fn written(kept: &BTreeMap<u32, Progress>) -> String {
    kept.iter().map(|(id, p)| format!("{id}\t{}\t{}\r\n", p.percent, p.day)).collect()
}

/// Takes a report in, never backwards: whether anything changed, and what is newly complete.
fn take(kept: &mut BTreeMap<u32, Progress>, report: &[(u32, u8)], day: &str) -> (bool, Vec<u32>) {
    let (mut changed, mut complete) = (false, Vec::new());
    for &(id, percent) in report {
        let had = kept.get(&id).map_or(0, |p| p.percent);
        if percent <= had {
            continue;
        }
        changed = true;
        let done = percent == 100;
        kept.insert(id, Progress { percent, day: if done { day.to_owned() } else { String::new() } });
        if done {
            complete.push(id);
        }
    }
    (changed, complete)
}

enum Notice {
    Complete(u32),
    /// How many were complete already, at the first reports.
    Counted(usize),
}

#[derive(Default)]
struct Book {
    /// None: not kept (no folder, or a file that could not be read, which is not written over).
    file: Option<PathBuf>,
    kept: BTreeMap<u32, Progress>,
    /// No report has ever been kept: what the first ones say is counted.
    new: bool,
    counting: Option<(Instant, Vec<u32>)>,
    unsaved: bool,
    notices: VecDeque<Notice>,
    running: bool,
}

static BOOK: Mutex<Option<Book>> = Mutex::new(None);
static CHANGED: Condvar = Condvar::new();
/// 0: with a sound, 1: silent, 2: none.
static NOTICES: AtomicU8 = AtomicU8::new(0);

/// How it is told: `sound`, `silent` or `off` (`LARP_ACHIEVEMENTS`, the menu's `achievements`).
/// They are kept either way.
pub fn set_notices(how: &str) {
    NOTICES.store(match how { "silent" => 1, "off" => 2, _ => 0 }, Ordering::Relaxed);
}

fn open(file: &Path) -> Book {
    match std::fs::read_to_string(file) {
        Ok(text) => Book { file: Some(file.to_owned()), kept: parse(&text), ..Book::default() },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Book { file: Some(file.to_owned()), new: true, ..Book::default() },
        Err(e) => {
            tracing::warn!(file = %file.display(), error = %e, "achievements: not read, so not kept in this run");
            Book::default()
        }
    }
}

fn book() -> MutexGuard<'static, Option<Book>> {
    let mut book = BOOK.lock().unwrap_or_else(|e| e.into_inner());
    if book.is_none() {
        let storage = crate::runtime::title().storage;
        if !storage.as_os_str().is_empty() {
            if let Ok(how) = std::env::var("LARP_ACHIEVEMENTS") {
                set_notices(how.trim());
            }
            *book = Some(open(&storage.with_file_name("achievements.txt")));
        }
    }
    book
}

/// What is kept of `id`.
pub fn progress(id: u32) -> Progress {
    book().as_ref().and_then(|b| b.kept.get(&id).cloned()).unwrap_or_default()
}

/// The title asks for a token to send `body` to `url`. Nothing is written on its thread.
pub fn asked_token(method: &str, url: &str, body: &[u8]) {
    if !method.eq_ignore_ascii_case("POST") || !reported_to(url) {
        return;
    }
    let report = read(body);
    let mut guard = book();
    let Some(b) = guard.as_mut().filter(|_| !report.is_empty()) else { return };
    let (changed, complete) = take(&mut b.kept, &report, &today());
    if !changed {
        return;
    }
    b.unsaved = true;
    if std::mem::take(&mut b.new) {
        b.counting = Some((Instant::now() + FIRST_REPORTS, Vec::new()));
    }
    match &mut b.counting {
        Some((_, counted)) => counted.extend(complete),
        None => b.notices.extend(complete.into_iter().map(Notice::Complete)),
    }
    if !std::mem::replace(&mut b.running, true)
        && std::thread::Builder::new().name("achievements".into()).spawn(keep).is_err()
    {
        b.running = false;
    }
    CHANGED.notify_one();
}

/// Writes what changed and shows the notices, one after the other.
fn keep() {
    let mut showing: Option<Instant> = None;
    let mut guard = book();
    loop {
        let Some(b) = guard.as_mut() else { return };
        if std::mem::take(&mut b.unsaved)
            && let Some(file) = b.file.clone()
        {
            let text = written(&b.kept);
            drop(guard);
            if let Err(e) = save(&file, &text) {
                tracing::warn!(file = %file.display(), error = %e, "achievements: not written");
            }
            guard = book();
            continue;
        }
        let now = Instant::now();
        if b.counting.as_ref().is_some_and(|c| now >= c.0) {
            let counted = b.counting.take().map(|c| c.1).unwrap_or_default();
            match counted[..] {
                [] => {}
                [one] => b.notices.push_back(Notice::Complete(one)),
                _ => b.notices.push_back(Notice::Counted(counted.len())),
            }
        }
        if showing.is_some_and(|until| now >= until) {
            showing = None;
            larp_gpu::overlay::hide_notice();
        }
        if showing.is_none()
            && let Some(notice) = b.notices.pop_front()
        {
            let how = NOTICES.load(Ordering::Relaxed);
            if how != 2 {
                larp_gpu::overlay::show_notice(panel(&notice));
                showing = Some(now + SHOWN_FOR);
                if how == 0 {
                    let _ = std::thread::Builder::new().name("achievement sound".into()).spawn(play);
                }
            }
            continue;
        }
        let next = [showing, b.counting.as_ref().map(|c| c.0)].into_iter().flatten().min();
        guard = match next {
            Some(at) => CHANGED.wait_timeout(guard, at.saturating_duration_since(now)).unwrap_or_else(|e| e.into_inner()).0,
            None => CHANGED.wait(guard).unwrap_or_else(|e| e.into_inner()),
        };
    }
}

/// Written beside and put in its place, so that a stop halfway leaves the file as it was.
fn save(file: &Path, text: &str) -> std::io::Result<()> {
    let beside = file.with_extension("txt.new");
    std::fs::write(&beside, text)?;
    std::fs::rename(&beside, file)
}

fn panel(notice: &Notice) -> larp_gpu::overlay::Panel {
    use larp_gpu::overlay::{Band, Panel, Row, Span, Tone};
    let (head, text) = match notice {
        Notice::Complete(id) => match ALL.iter().find(|a| a.id == *id) {
            Some(a) => (format!("{} · {}G", larp_core::i18n::text("achievements.unlocked"), a.score), a.name.to_owned()),
            None => (larp_core::i18n::text("achievements.unlocked").to_owned(), format!("#{id}")),
        },
        Notice::Counted(n) => {
            (larp_core::i18n::text("look.tab.achievements").to_owned(), larp_core::i18n::format("achievements.counted", &[n]))
        }
    };
    let row = |text: String, tone| Row { band: Band::Plain, spans: vec![Span { column: 0, text, tone }] };
    Panel { columns: 34, rows: vec![row(head, Tone::Heading), row(text, Tone::Text)] }.fit(34)
}

/// The day here, as `2026-12-23`.
fn today() -> String {
    // SAFETY: fills the structure it returns.
    let t = unsafe {
        let mut t = std::mem::zeroed::<windows_sys::Win32::Foundation::SYSTEMTIME>();
        windows_sys::Win32::System::SystemInformation::GetLocalTime(&mut t);
        t
    };
    format!("{:04}-{:02}-{:02}", t.wYear, t.wMonth, t.wDay)
}

/// Two soft notes, a fifth apart, as a WAVE file.
fn chime() -> Vec<u8> {
    const RATE: u32 = 44_100;
    let samples = (0..RATE * 7 / 10).flat_map(|i| {
        let t = i as f32 / RATE as f32;
        let note = |start: f32, hz: f32, loud: f32, fade: f32| {
            let t = t - start;
            if t < 0.0 { 0.0 } else { (std::f32::consts::TAU * hz * t).sin() * loud * (t / 0.007).min(1.0) * (-fade * t).exp() }
        };
        let sum = note(0.0, 523.25, 0.55, 7.5) + note(0.0, 1046.5, 0.16, 11.0) + note(0.11, 783.99, 0.65, 5.2) + note(0.11, 1567.98, 0.18, 8.5);
        let end = ((0.7 - t) / 0.04).clamp(0.0, 1.0);
        ((sum * end * 0.24).clamp(-1.0, 1.0) * f32::from(i16::MAX)) as i16
    }.to_le_bytes());
    let data: Vec<u8> = samples.collect();
    let mut wave = Vec::with_capacity(44 + data.len());
    wave.extend(b"RIFF");
    wave.extend((36 + data.len() as u32).to_le_bytes());
    wave.extend(b"WAVEfmt ");
    wave.extend(16u32.to_le_bytes());
    wave.extend([1u8, 0, 1, 0]);
    wave.extend(RATE.to_le_bytes());
    wave.extend((RATE * 2).to_le_bytes());
    wave.extend([2u8, 0, 16, 0]);
    wave.extend(b"data");
    wave.extend((data.len() as u32).to_le_bytes());
    wave.extend(data);
    wave
}

fn play() {
    use windows::Win32::Media::Audio::{PlaySoundW, SND_MEMORY, SND_NODEFAULT, SND_SYNC};
    let wave = chime();
    // SAFETY: a whole WAVE file in memory, which outlives the call: it returns once played.
    unsafe {
        let _ = PlaySoundW(windows::core::PCWSTR(wave.as_ptr().cast()), None, SND_MEMORY | SND_SYNC | SND_NODEFAULT);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const URL: &str = "https://achievements.xboxlive.com/users/xuid(1)/achievements/00000000-0000-0000-0000-00007952987a/update";

    #[test]
    fn the_list_is_the_published_one() {
        assert!(ALL.iter().enumerate().all(|(i, a)| a.id == i as u32 + 1));
        assert_eq!(ALL.iter().map(|a| u32::from(a.score)).sum::<u32>(), 1000);
        assert_eq!(ALL.iter().filter(|a| a.secret).count(), 28);
        assert!(ALL.iter().all(|a| a.en.is_empty() == a.tr.is_empty()));
    }

    #[test]
    fn only_reports_of_progress_are_read() {
        assert!(reported_to(URL));
        assert!(reported_to(&URL.replace(".com/", ".com:443/")));
        for other in ["", "https://achievements.xboxlive.com/users/1/achievements/2", "https://userpresence.xboxlive.com/users/1/achievements/2/update"] {
            assert!(!reported_to(other), "{other}");
        }
        assert!(!reported_to(&format!("{URL}?a=b")));
        let body = br#"{"action": "progressUpdate", "serviceConfigId":"x","titleId":"1","userId":"2","achievements":[{"id":"14","percentComplete":45},{"percentComplete" : "100", "id" : 3},{"id":"13","percentComplete":99.6},{"id":"0","percentComplete":5},{"id":"x"}]}"#;
        assert_eq!(read(body), [(14, 45), (3, 100), (13, 99)]);
        assert!(read(br#"{"action":"other","achievements":[{"id":"1","percentComplete":100}]}"#).is_empty());
        assert!(read(&body[..body.len() / 2]).len() <= 1);
        assert!(read(b"").is_empty() && read(&[0xFF, 0]).is_empty() && read(b"{\"action\"").is_empty());
    }

    #[test]
    fn progress_only_goes_up_and_comes_back_from_the_file() {
        let mut kept = BTreeMap::new();
        assert_eq!(take(&mut kept, &[(14, 45), (3, 100)], "2026-12-23"), (true, vec![3]));
        assert_eq!(take(&mut kept, &[(14, 20), (3, 100)], "2026-12-24"), (false, vec![]));
        assert_eq!(kept[&14].percent, 45);
        let text = written(&kept);
        assert_eq!(text, "3\t100\t2026-12-23\r\n14\t45\t\r\n");
        assert_eq!(parse(&text), kept);
        // Another layer's file: number and percent only; a damaged line is passed over.
        assert_eq!(parse("5\t100\nabc\n7 300\n").keys().copied().collect::<Vec<_>>(), [5]);

        let dir = std::env::temp_dir().join(format!("visix-achievements-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("achievements.txt");
        assert!(open(&file).new);
        save(&file, &text).unwrap();
        save(&file, &text).unwrap();
        let back = open(&file);
        assert!(!back.new && back.kept == kept);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_notices_say_which() {
        let of = |n: Notice| panel(&n).rows.iter().map(|r| r.spans[0].text.clone()).collect::<Vec<_>>();
        assert!(of(Notice::Complete(14))[0].ends_with("40G") && of(Notice::Complete(14))[1] == "Cunning Stunts");
        assert_eq!(of(Notice::Complete(99))[1], "#99");
        assert!(of(Notice::Counted(7))[1].contains('7'));
        let wave = chime();
        assert_eq!(wave.len() - 44, u32::from_le_bytes(wave[40..44].try_into().unwrap()) as usize);
    }
}
