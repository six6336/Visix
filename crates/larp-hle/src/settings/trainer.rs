//! F10's Trainer tab (`crate::trainer` does the work): a row per section, whose page Enter opens
//! (a row per option: a switch, a list or an action Enter runs); back returns to the sections.
//! Spawn's page has a row per class of vehicle instead, Weapons' a row per class of weapon first.
//! The switches and keys are kept in `trainer.ini` beside `settings.ini`. Darner's
//! (`settings/trainer.rs`), without its pad combinations.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU16, AtomicU32, Ordering};

use crate::modules::gameinput::mouse;
use crate::trainer::{self, ACTIONS, Section};

/// The section whose page is open (a `Section::ALL` index); none: the sections.
static PAGE: AtomicU32 = AtomicU32::new(u32::MAX);

/// The page open: none while the sections show.
pub(super) fn page() -> Option<usize> {
    let k = PAGE.load(Ordering::Relaxed) as usize;
    (k < Section::ALL.len()).then_some(k)
}

pub(super) fn set_page(k: Option<usize>) {
    PAGE.store(k.map_or(u32::MAX, |k| k as u32), Ordering::Relaxed);
}

/// Held by a test that turns the pages, which are one for the whole program.
#[cfg(test)]
pub(super) fn page_lock() -> std::sync::MutexGuard<'static, ()> {
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    ONE.lock().unwrap_or_else(|e| e.into_inner())
}

/// A row of the trainer's tab, in either style of the menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Entry {
    /// A section (a `Section::ALL` index): Enter opens its page.
    Section(usize),
    /// A class of vehicles or weapons.
    Class(usize),
    /// One of `ACTIONS`.
    Option(usize),
}

/// The rows of the page open: the sections and All switches off, or a section's.
pub(super) fn entries() -> Vec<Entry> {
    let Some(k) = page() else {
        return (0..Section::ALL.len()).map(Entry::Section).chain(all_off_row().map(Entry::Option)).collect();
    };
    let classes = if is_spawn(k) {
        0..vehicle_classes()
    } else if is_weapons(k) {
        vehicle_classes()..loadout_row() + 1
    } else {
        0..0
    };
    classes.map(Entry::Class).chain(fold_items(k).into_iter().map(Entry::Option)).collect()
}

/// Spawn's page: a row per class of vehicle.
pub(super) fn is_spawn(k: usize) -> bool {
    Section::ALL.get(k) == Some(&Section::Spawn)
}

/// Weapons' page: a row per class of weapon, then its options.
pub(super) fn is_weapons(k: usize) -> bool {
    Section::ALL.get(k) == Some(&Section::Weapons)
}

/// The one picked in each class: the vehicle classes (`crate::trainer::VEHICLE_CLASSES`),
/// then the weapon classes (`crate::trainer::WEAPON_CLASSES`).
static PICKED: [AtomicU16; 48] = [const { AtomicU16::new(0) }; 48];

pub(super) fn vehicle_classes() -> usize {
    trainer::VEHICLE_CLASSES.len().min(PICKED.len())
}

/// The weapon classes' rows: they follow the vehicle classes in [`PICKED`].
pub(super) fn weapon_classes() -> std::ops::Range<usize> {
    let start = vehicle_classes();
    start..(start + trainer::WEAPON_CLASSES.len()).min(PICKED.len())
}

/// The loadouts' row (`crate::trainer::LOADOUTS`): it follows the weapon classes.
pub(super) fn loadout_row() -> usize {
    weapon_classes().end
}

/// Whether class `c` gives weapons (a weapon class or the loadouts) rather than spawning.
pub(super) fn gives_weapons(c: usize) -> bool {
    weapon_class(c).is_some() || c == loadout_row()
}

/// Class `c`'s weapon class, when it is one.
pub(super) fn weapon_class(c: usize) -> Option<&'static trainer::WeaponClass> {
    c.checked_sub(vehicle_classes()).and_then(|w| trainer::WEAPON_CLASSES.get(w))
}

pub(super) fn class_label(c: usize) -> String {
    if c == loadout_row() {
        return t("trainer.loadouts");
    }
    match weapon_class(c) {
        Some(w) => t(&format!("trainer.weapons.{}", w.key)),
        None => t(&format!("trainer.vehicles.{}", trainer::VEHICLE_CLASSES[c].key)),
    }
}

/// A class's row's about and how-to: a weapon's or a vehicle's.
pub(super) fn class_about(c: usize) -> (&'static str, &'static str) {
    if c == loadout_row() {
        ("trainer.loadouts.about", "trainer.loadouts.how")
    } else if weapon_class(c).is_some() {
        ("trainer.weapons.about", "trainer.weapons.how")
    } else { ("trainer.vehicles.about", "trainer.vehicles.how") }
}

/// A class's names and the one picked.
pub(super) fn class_values(c: usize) -> (Vec<String>, usize) {
    let names: Vec<String> = match weapon_class(c) {
        None if c == loadout_row() => trainer::LOADOUTS.iter().map(|l| t(&format!("trainer.loadouts.{}", l.key))).collect(),
        Some(w) => w.weapons.iter().map(|v| v.0.to_owned()).collect(),
        None => trainer::VEHICLE_CLASSES[c].vehicles.iter().map(|v| v.0.to_owned()).collect(),
    };
    let at = (PICKED[c].load(Ordering::Relaxed) as usize).min(names.len().saturating_sub(1));
    (names, at)
}

pub(super) fn pick_vehicle(c: usize, at: usize) {
    PICKED[c].store(at as u16, Ordering::Relaxed);
}

/// The stage's locale key while class `c`'s picked vehicle is being spawned.
pub(super) fn spawn_stage_of(c: usize) -> Option<&'static str> {
    if gives_weapons(c) {
        return None;
    }
    let (key, stage) = trainer::spawn_stage()?;
    let (_, at) = class_values(c);
    (trainer::VEHICLE_CLASSES[c].vehicles.get(at)?.2 == key).then_some(match stage {
        trainer::SpawnStage::Asked => "trainer.spawn.asked",
        trainer::SpawnStage::Loading => "trainer.spawn.loading",
        trainer::SpawnStage::Placing => "trainer.spawn.placing",
    })
}

/// Spawns class `c`'s picked vehicle: the note.
pub(super) fn spawn_picked(c: usize) -> String {
    if !trainer::ready() {
        return t("trainer.not_ready");
    }
    let (names, at) = class_values(c);
    if c == loadout_row() {
        trainer::give_loadout(at);
        return larp_core::i18n::format("trainer.loadouts.note", &[&names[at]]);
    }
    if let Some(w) = weapon_class(c) {
        trainer::give_weapon(w.weapons[at].1);
        return larp_core::i18n::format("trainer.weapons.note", &[&names[at]]);
    }
    trainer::spawn_vehicle(trainer::VEHICLE_CLASSES[c].vehicles[at].2);
    larp_core::i18n::format("trainer.spawn.note", &[&names[at]])
}

/// The options on page `k`: its section's (All switches off is under the sections).
pub(super) fn fold_items(k: usize) -> Vec<usize> {
    (0..ACTIONS.len()).filter(|&i| Some(&ACTIONS[i].section) == Section::ALL.get(k) && !trainer::in_group(i) && !is_all_off(i)).collect()
}

/// A section's locale key.
pub(super) fn section_key(k: usize) -> &'static str {
    Section::ALL[k].locale_key()
}

/// A section card's name.
pub(super) fn fold_label(k: usize) -> String {
    t(section_key(k))
}

/// A section card's value: how many options it has, and how many are on.
pub(super) fn fold_value(k: usize) -> String {
    if is_spawn(k) {
        let n: usize = trainer::VEHICLE_CLASSES.iter().map(|c| c.vehicles.len()).sum();
        return larp_core::i18n::format("trainer.fold.vehicles", &[&n]);
    }
    let all = fold_items(k);
    let on = all.iter().filter(|&&i| trainer::is_on(i) || trainer::group_is_on(i)).count();
    if is_weapons(k) {
        let n: usize = trainer::WEAPON_CLASSES.iter().map(|c| c.weapons.len()).sum();
        return larp_core::i18n::format("trainer.fold.weapons", &[&n, &all.len()]);
    }
    larp_core::i18n::format("trainer.fold.value", &[&all.len(), &on])
}

/// The saves as they were before the trainer's first use of a day, in the launcher's
/// `save-backups` (`<date>-trainer`): copied on a thread of its own, once a run at most.
pub(crate) fn keep_saves() {
    static DONE: AtomicBool = AtomicBool::new(false);
    let Some(settings) = SETTINGS.get() else { return };
    if DONE.swap(true, Ordering::Relaxed) {
        return;
    }
    let (saves, backups) = (settings.with_file_name("saves"), settings.with_file_name("save-backups"));
    let _ = std::thread::Builder::new().name("visix-save-copy".into()).spawn(move || {
        match crate::modules::xgamesave::while_settled(|| copy_saves(&saves, &backups, &today())) {
            Ok(Some(to)) => tracing::info!(to = %to.display(), "trainer: the saves copied before its first use"),
            Ok(None) => {}
            Err(e) => tracing::warn!(error = %e, "trainer: the saves were not copied"),
        }
    });
}

/// The file whose folder has the saves (`settings.ini`), once [`load`] had it.
static SETTINGS: OnceLock<PathBuf> = OnceLock::new();

fn today() -> String {
    let mut now = windows_sys::Win32::Foundation::SYSTEMTIME::default();
    // SAFETY: fills the struct it is given.
    unsafe { windows_sys::Win32::System::SystemInformation::GetLocalTime(&mut now) };
    format!("{:04}{:02}{:02}", now.wYear, now.wMonth, now.wDay)
}

/// Copies `saves` to `backups/<day>-trainer/saves`, whole or not at all; none when that day's
/// copy is there or there is nothing to copy.
fn copy_saves(saves: &Path, backups: &Path, day: &str) -> std::io::Result<Option<PathBuf>> {
    fn copy(from: &Path, to: &Path) -> std::io::Result<()> {
        std::fs::create_dir_all(to)?;
        for e in std::fs::read_dir(from)? {
            let e = e?;
            let kind = e.file_type()?;
            if kind.is_dir() {
                copy(&e.path(), &to.join(e.file_name()))?;
            } else if kind.is_file() {
                std::fs::copy(e.path(), to.join(e.file_name()))?;
            }
        }
        Ok(())
    }
    let to = backups.join(format!("{day}-trainer"));
    if to.exists() || !saves.is_dir() {
        return Ok(None);
    }
    let half = backups.join(format!("~{day}-{}", std::process::id()));
    copy(saves, &half.join("saves"))?;
    std::fs::rename(&half, &to)?;
    Ok(Some(to))
}

fn file(settings: &Path) -> PathBuf {
    settings.with_file_name("trainer.ini")
}

fn t(key: &str) -> String {
    larp_core::i18n::text(key).to_owned()
}

/// Reads `trainer.ini` (none: no key bound). The switches in [`KEPT_AT_START`] come back on
/// as the file kept them (a player's request: vehicle invincibility and the like stay on at
/// every launch); every other switch starts off, whatever the file kept: one left on
/// (noclip, say) does not act before the player is in the game and has chosen it again.
pub(super) fn load(settings: &Path) {
    let _ = SETTINGS.set(settings.to_owned());
    let path = file(settings);
    if let Ok(text) = std::fs::read_to_string(&path) {
        let (on, keys) = at_start(&text);
        trainer::apply_config(on, &keys);
        trainer::set_locked(trainer::parse_locked(&text));
    }
}

/// The switches that come back on at the start when `trainer.ini` kept them on: ones that
/// only protect or help the player while on (health, vehicle care, police, ammo) or are a
/// lasting preference (cutscene skipping, the clock). Left out, so starting off: what moves
/// the player or camera (noclip, fly, free camera, frozen vehicle), what hides things
/// (invisibility, the HUD, people and traffic, see-through and night vision) and the one-scene
/// holds (suspect stars, hide me).
pub(super) const KEPT_AT_START: &[&str] = &[
    "invincible",
    "infinite_stamina",
    "no_ragdoll",
    "no_fall_damage",
    "infinite_focus",
    "fast_regen",
    "bulletproof",
    "fireproof",
    "explosion_proof",
    "stagger_proof",
    "never_drown",
    "super_strength",
    "infinite_ammo",
    "one_hit_kill",
    "more_damage",
    "fire_ammo",
    "explosive_ammo",
    "no_weapon_wear",
    "auto_flip",
    "invincible_vehicle",
    "auto_repair",
    "no_dents",
    "tyres_never_burst",
    "always_clean",
    "infinite_fuel",
    "unlimited_nitrous",
    "neon",
    "seatbelt",
    "never_wanted",
    "police_ignore",
    "everyone_ignores",
    "no_random_police",
    "sync_clock",
    "auto_waypoint",
    "skip_cutscenes",
    "auto_skip_fail",
];

/// The bits of [`KEPT_AT_START`].
fn kept_mask() -> u128 {
    KEPT_AT_START.iter().filter_map(|k| trainer::action_index(k)).fold(0, |m, i| m | 1 << i)
}

/// The switches and keys a run starts with, from `trainer.ini`'s text: its keys, and of the
/// switches it kept on only those in [`KEPT_AT_START`].
fn at_start(text: &str) -> (u128, Vec<u16>) {
    let (on, keys) = trainer::parse_config(text, mouse::parse_vk);
    (on & kept_mask(), keys)
}

fn save(settings: &Path) -> Result<(), String> {
    let keys: Vec<u16> = (0..ACTIONS.len()).map(trainer::key).collect();
    let text = trainer::config_text(trainer::switches(), &keys, mouse::vk_name);
    super::save(&file(settings), &text).map_err(|e| larp_core::i18n::format("trainer.not_saved", &[&e.to_string()]))
}

pub(super) fn label(i: usize) -> String {
    t(&format!("trainer.{}.label", ACTIONS[i].key))
}

pub(super) fn about(i: usize) -> String {
    t(&format!("trainer.{}.about", ACTIONS[i].key))
}

pub(super) fn is_toggle(i: usize) -> bool {
    ACTIONS[i].toggle
}

/// A row's values and the one it has: a switch's off and on, an action's run.
pub(super) fn values(i: usize) -> (Vec<String>, usize) {
    if trainer::is_list(i) {
        trainer::list_names(i)
    } else if is_toggle(i) {
        (vec![t("menu.choice.off"), t("menu.choice.on")], usize::from(trainer::is_on(i)))
    } else {
        (vec![t("trainer.run")], 0)
    }
}

/// A switch set (and saved): the note to show, if any.
pub(super) fn set(settings: &Path, i: usize, on: bool) -> Option<String> {
    if !is_toggle(i) || trainer::is_on(i) == on {
        return None;
    }
    trainer::set_on(i, on);
    save(settings).err().or_else(|| (!trainer::ready()).then(|| t("trainer.not_ready")))
}

/// "All switches off", under the sections.
pub(super) fn all_off_row() -> Option<usize> {
    trainer::action_index("all_off")
}

/// Option `i` back to off or to the title's own (nothing for a one-shot action), and saved.
pub(super) fn reset(settings: &Path, i: usize) {
    if is_toggle(i) {
        set(settings, i, false);
    } else if trainer::is_list(i) && !enter_runs(i) && values(i).1 != 0 {
        let own = if ACTIONS[i].key == "sea_level" { trainer::SEA_NORMAL } else { 0 };
        pick(settings, i, own);
    }
}

/// Whether row `i` is "All switches off".
pub(super) fn is_all_off(i: usize) -> bool {
    ACTIONS[i].key == "all_off"
}

/// Every switch off at once and saved, the hotkeys kept: the note. Each switch's frame
/// puts back what it changed, as when it is turned off on its own row.
pub(super) fn all_off(settings: &Path) -> String {
    trainer::set_switches(0);
    match save(settings) {
        Ok(()) => t("trainer.done.all_off"),
        Err(e) => e,
    }
}

/// An action asked for (it runs at the next script update): the note.
pub(super) fn run(i: usize) -> String {
    if !trainer::ready() {
        return t("trainer.not_ready");
    }
    trainer::fire(i);
    larp_core::i18n::format("trainer.asked", &[&label(i)])
}

/// A list row stepped with left or right (back when `back`): the note. A row of switches is saved.
pub(super) fn step(settings: &Path, i: usize, back: bool) -> String {
    trainer::step_list(i, back);
    kept(settings, i)
}

/// A list row set to pick `to` from its list: the note.
pub(super) fn pick(settings: &Path, i: usize, to: usize) -> String {
    trainer::pick_list(i, to);
    kept(settings, i)
}

/// Whether Enter runs what is picked on list row `i` (money, wetness, a profile) rather than
/// picking it: those are not opened as a list.
pub(super) fn enter_runs(i: usize) -> bool {
    matches!(ACTIONS[i].key, "jason_profile" | "lucia_profile") || (trainer::group_of(i).is_some() && !trainer::is_held_group(i))
}

fn kept(settings: &Path, i: usize) -> String {
    if trainer::is_held_group(i) && let Err(e) = save(settings) {
        return e;
    }
    label(i)
}

/// The notes under a row: the result of the last action and whether the trainer runs.
pub(super) fn notes() -> Vec<String> {
    let mut notes = Vec::new();
    if !trainer::ready() {
        notes.push(t("trainer.not_ready"));
    }
    let last = trainer::last();
    if last.starts_with("trainer.") {
        notes.push(larp_core::i18n::format("trainer.last", &[&trainer::last_text(&last, trainer::weather())]));
    }
    notes.push(format!("\t{}", t("trainer.warning")));
    notes
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The copy has every file, is made once a day, and a missing save folder makes none.
    #[test]
    fn saves_are_copied_once_a_day() {
        let dir = std::env::temp_dir().join(format!("visix-save-copy-{}", std::process::id()));
        let (saves, backups) = (dir.join("saves"), dir.join("save-backups"));
        assert_eq!(copy_saves(&saves, &backups, "20260101").unwrap(), None);
        std::fs::create_dir_all(saves.join("a/b")).unwrap();
        std::fs::write(saves.join("a/b/one"), "1").unwrap();
        let to = copy_saves(&saves, &backups, "20260101").unwrap().unwrap();
        std::fs::write(saves.join("a/b/one"), "2").unwrap();
        assert_eq!(copy_saves(&saves, &backups, "20260101").unwrap(), None);
        assert_eq!(std::fs::read_to_string(to.join("saves/a/b/one")).unwrap(), "1");
        assert_eq!(std::fs::read_dir(&backups).unwrap().count(), 1, "nothing half made is left");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A switch left on when the game closed (noclip) starts off at the next run; the keys
    /// bound to the options are kept.
    #[test]
    fn switches_left_on_start_off_and_keys_are_kept() {
        let noclip = trainer::action_index("noclip").expect("noclip");
        let mut keys = vec![0u16; ACTIONS.len()];
        keys[noclip] = u16::from(b'N');
        let text = trainer::config_text(1 << noclip, &keys, mouse::vk_name);
        assert_eq!(trainer::parse_config(&text, mouse::parse_vk).0, 1 << noclip, "the file keeps noclip on");
        let (on, kept) = at_start(&text);
        assert_eq!(on, 0, "noclip came back on at the start");
        assert_eq!(kept[noclip], u16::from(b'N'));
    }

    /// Vehicle invincibility left on comes back on at the next run; noclip beside it does not.
    #[test]
    fn kept_switches_come_back_on() {
        let car = trainer::action_index("invincible_vehicle").expect("invincible_vehicle");
        let noclip = trainer::action_index("noclip").expect("noclip");
        let text = trainer::config_text(1 << car | 1 << noclip, &vec![0u16; ACTIONS.len()], mouse::vk_name);
        assert_eq!(at_start(&text).0, 1 << car);
    }

    /// "All switches off" turns every switch off and saves that, keys kept as they were.
    #[test]
    fn all_off_saves_every_switch_off_and_keeps_keys() {
        let dir = std::env::temp_dir().join(format!("visix-trainer-all-off-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let settings = dir.join("settings.ini");
        let row = trainer::action_index("all_off").expect("all_off");
        assert!(is_all_off(row) && !ACTIONS[row].toggle);
        let car = trainer::action_index("invincible_vehicle").expect("invincible_vehicle");
        trainer::set_switches(1 << car);
        let keys: Vec<u16> = (0..ACTIONS.len()).map(trainer::key).collect();
        assert_eq!(all_off(&settings), t("trainer.done.all_off"));
        let text = std::fs::read_to_string(file(&settings)).unwrap();
        let (on, saved_keys) = trainer::parse_config(&text, mouse::parse_vk);
        assert_eq!(on, 0, "every switch saved off");
        assert_eq!(saved_keys, keys, "hotkeys kept");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Every name in the kept list is a switch of the trainer (a renamed one would drop out quietly).
    #[test]
    fn kept_names_are_switches() {
        for k in KEPT_AT_START {
            let i = trainer::action_index(k).unwrap_or_else(|| panic!("{k} is no trainer option"));
            assert!(ACTIONS[i].toggle, "{k} is an action, not a switch");
        }
        for k in ["noclip", "fly", "free_camera", "freeze_vehicle", "invisible", "hide_hud"] {
            assert!(!KEPT_AT_START.contains(&k), "{k} must start off");
        }
    }
}
