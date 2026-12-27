//! Visix's launcher has a window with this menu's settings. Its list of them, `launcher/hustler-settings.txt` at the top of Visix's source, is
//! written here from the menu's own: with `VISIX_WRITE=1` the test writes it, without it says whether it is still right.
use darner_game::settings::{Choice, Page, RENAMED_KEYS, SETTINGS, Setting, Target, When};

use super::base::{at_once, begin, ours, ready};
use super::extra::{STARTS, Start, Store, start, words_key};
use super::look::places;

/// Rows that are no settings to choose before the game runs: actions, what shows at the moment, what only some cards have (the menu looks), and
/// those kept in files of the controls' own (the menu writes one of two, by who has the keyboard and mouse).
const LEFT: &[&str] = &[
    "language", "picture_preset", "panel_shown", "frame_warp", "frame_warp_reach", "neural_rendering", "neural_rendering_scale",
    "volumetrics_raymarch_quality", // (What the game has there is not known, and a row without a value says nothing.)
    "sensitivity", "invert_y", "vehicle_auto_center", "native_mouse", "menu_mouse", "bindings_only",
];

/// A word of the settings as the menu's texts name it, or as it is.
fn named(text: &str) -> String {
    let key = format!("menu.choice.{}", text.replace(' ', "_"));
    if super::i18n::lookup(&key).is_some() { key } else { text.to_owned() }
}

fn when(def: &Setting) -> &'static str {
    match def.when {
        When::Now => "now",
        When::Reset => "reset",
        When::Start(_) => "start",
    }
}

/// "game", or "*" and what this program does by itself.
fn usual(def: &Setting) -> String {
    // (Of these two the program has its own way while nothing is said, as `crate::settings::shown` knows.)
    match def.key {
        "scaling_mode" => return crate::scale::unsaid(def.choices.iter().map(|c| c.text)).map_or("game".into(), |text| format!("*{text}")),
        "sync_interval" => return format!("*{}", crate::render::refresh::unsaid()),
        _ => {}
    }
    // (Under the name the setting had before, as Visix's own table of what the console has still calls it.)
    let Some(text) = def.target.layer_default() else {
        return RENAMED_KEYS.iter().find(|(_, now)| *now == def.key).map_or("game".into(), |(old, _)| format!("game:{old}"));
    };
    if def.target == Target::Upscaler {
        return "*card".into();
    }
    let text = if def.target == Target::DlssPreset { "m" } else { text.trim_end_matches(" EV") };
    let number = text.trim_end_matches(['%', '°']).parse::<f64>().ok();
    let same = |c: &&Choice| {
        c.text.eq_ignore_ascii_case(text) || number.is_some_and(|n| c.text.trim_end_matches(['%', '°']).parse::<f64>().is_ok_and(|v| (v - n).abs() < 1e-6))
    };
    format!("*{}", def.choices.iter().find(same).map_or_else(|| named(text), |c| c.text.to_owned()))
}

/// A row of the menu's table; what it is by itself, and its place in the file, are as the program has them.
fn setting(row: &super::Setting) -> Option<String> {
    let def = SETTINGS.iter().find(|d| d.key == row.key).filter(|d| !d.ini_only())?;
    let store = if def.page == Page::Picture { "picture" } else { "untested" };
    let about = format!("setting.{}.about", def.key);
    let native = format!("{about}.native");
    let about = if super::i18n::lookup(&native).is_some() { native } else { about };
    let values: Vec<_> = row.choices.iter().filter(|c| def.choices.iter().any(|d| d.text == c.text)).map(|c| format!("{}={}", c.text, named(c.text))).collect();
    Some(format!("{store}\t{0}\tsetting.{0}.label\t{about}\t{1}\t{2}\t{3}\t{4}\n", def.key, usual(def), when(def), def.env.unwrap_or(""), values.join("|")))
}

fn row(o: &Start) -> Option<String> {
    if super::lighting::locked(o.key) {
        return None;
    }
    let (label, about) = (words_key(o.key, "label")?, words_key(o.key, "about")?);
    // A setting of this program's under the menu's name for it.
    if let Some(def) = SETTINGS.iter().find(|d| d.key == ours::name(o.key)) {
        if def.ini_only() {
            return None;
        }
        let store = if def.page == Page::Picture { "picture" } else { "untested" };
        let mut values = Vec::new();
        for (value, name) in o.values {
            if let Some(Some(i)) = ours::choice(o.key, value, def) {
                values.push(format!("{}={name}", def.choices[i].text));
            }
        }
        return Some(format!("{store}\t{}\t{label}\t{about}\t{}\t{}\t{}\t{}\n", def.key, usual(def), when(def), def.env.unwrap_or(""), values.join("|")));
    }
    if !ready::start(o.key) || super::extra::not_in_build(o.key).is_some() {
        return None;
    }
    let store = if o.store == Store::Menu { "menu" } else { "controls" };
    let first = at_once::variable(o.key).or(o.first).filter(|v| o.store == Store::Menu && !v.starts_with("--")).unwrap_or("");
    let when = if at_once::is(o.key) || !begin::has(o.key) { "now" } else { "start" };
    let values: Vec<_> = o.values.iter().map(|(v, name)| format!("{v}={name}")).collect();
    let default = if o.key == "panel_scale" { "100" } else { o.values[0].0 };
    Some(format!("{store}\t{}\t{label}\t{about}\t={default}\t{when}\t{first}\t{}\n", o.key, values.join("|")))
}

#[test]
fn the_launcher_has_the_same_settings() {
    super::i18n::initialize(Some("en"));
    let mut out = String::from("# Made by the test the_launcher_has_the_same_settings of Visix Hustler (VISIX_WRITE=1); not edited by hand.\n");
    let mut seen = Vec::new();
    for (tab, sections) in places() {
        out.push_str(&format!("tab\t{tab}\n"));
        for (title, keys) in sections {
            out.push_str(&format!("section\t{title}\n"));
            for key in keys {
                let plain = key.trim_start_matches('+');
                if key.starts_with('*') || LEFT.contains(&plain) || seen.contains(&ours::name(plain)) {
                    continue;
                }
                let line = if key.starts_with('+') {
                    start(plain).and_then(|i| row(&STARTS[i]))
                } else {
                    super::SETTINGS.iter().find(|d| d.key == key).and_then(setting)
                };
                if let Some(line) = line {
                    assert!(line.split('\t').count() == 8 && !line.trim_end().ends_with('\t'), "{line}");
                    for text in line.split('\t').skip(2).take(2) {
                        assert!(super::i18n::lookup(text).is_some(), "{key}: no text {text}");
                    }
                    out.push_str(&line);
                    seen.push(ours::name(plain));
                }
            }
        }
    }
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../../launcher/hustler-settings.txt");
    if std::env::var_os("VISIX_WRITE").is_some() {
        std::fs::write(path, &out).expect("written");
    }
    // (Darner's own tree has no launcher.)
    if let Ok(there) = std::fs::read_to_string(path) {
        assert_eq!(there.replace("\r\n", "\n"), out);
    }
}
