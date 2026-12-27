//! What each console has (`consoles.txt`, built in here and into the launcher): whose default a
//! value is, said beside it in the menu, and the presets that set every graphics option as Series S,
//! Series X or PS5 Pro has it. A preset is not kept by name: it is the one whose values the options
//! have, so changing one makes it the player's own ([`Preset::Custom`]). Those are put aside when a
//! console's preset is chosen and come back with `Custom`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use larp_core::i18n::text as t;

use super::{Opt, Pick, State, extra, menu, parse, save};

const TABLE: &str = include_str!("consoles.txt");

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Kind {
    Game,
    Own,
    Main,
    Size,
    Menu,
    Label,
}

pub(super) struct Row {
    pub(super) key: &'static str,
    pub(super) kind: Kind,
    /// Series S, Series X, PS5 Pro, as in the table.
    pub(super) cells: [&'static str; 3],
}

pub(super) static ROWS: LazyLock<Vec<Row>> = LazyLock::new(|| {
    TABLE
        .lines()
        .filter(|l| !l.starts_with('#') && !l.is_empty())
        .map(|l| {
            let p: Vec<&'static str> = l.split('\t').collect();
            let kind = match p[1] {
                "game" => Kind::Game,
                "own" => Kind::Own,
                "main" => Kind::Main,
                "size" => Kind::Size,
                "menu" => Kind::Menu,
                _ => Kind::Label,
            };
            Row { key: p[0], kind, cells: [p[2], p[3], p[4]] }
        })
        .collect()
});

fn row(key: &str) -> Option<&'static Row> {
    ROWS.iter().find(|r| r.key == key)
}

/// The consoles' places in [`Row::cells`].
const S: usize = 0;
const X: usize = 1;
const PRO: usize = 2;

const NAMES: [&str; 2] = ["series-s", "series-x"];

/// The console this run is.
fn running() -> usize {
    if crate::console::current() == crate::console::Console::SeriesS { S } else { X }
}

/// The game's own values as its starts left them beside the settings file, by console.
pub(super) type Seen = [BTreeMap<String, String>; 2];

pub(super) fn seen(settings: &Path) -> Seen {
    NAMES.map(|console| {
        let text = std::fs::read_to_string(settings.with_file_name(format!("defaults_{console}.ini"))).unwrap_or_default();
        text.lines()
            .filter(|l| !l.starts_with('#'))
            .filter_map(|l| l.split_once(" = "))
            .map(|(k, v)| (k.to_owned(), v.trim().to_owned()))
            .collect()
    })
}

/// The value the option has on Series S or Series X; none where that is not known, or where no
/// console has the option.
fn on_console(s: &State, opt: &Opt, console: usize) -> Option<String> {
    if opt.def.target.in_block() {
        if console == running()
            && let Some(v) = opt.title
        {
            return Some(opt.number(v));
        }
        // An earlier build wrote the game's fifth level as its number.
        if let Some(v) = s.seen[console].get(opt.def.key) {
            return Some(v.parse().map_or_else(|_| v.clone(), |n| opt.number(n)));
        }
    }
    row(opt.def.key).map(|r| r.cells[console]).filter(|v| !matches!(*v, "-" | "?")).map(str::to_owned)
}

/// The console chosen, for the next start if not for this one.
fn chosen(s: &State) -> usize {
    if menu::series_s(s) { S } else { X }
}

/// The value the option has when it is left at default on the chosen console, if known.
pub(super) fn at_default(s: &State, opt: &Opt) -> Option<String> {
    match opt.def.target.layer_default() {
        // Which of two it is, the card says.
        Some(_) if by_card(opt) => None,
        Some(_) if opt.def.target == larp_game::settings::Target::FirstPersonFov => on_console(s, opt, chosen(s)),
        Some(ours) => Some(ours.trim_end_matches(" EV").to_owned()),
        None => on_console(s, opt, chosen(s)),
    }
}

fn by_card(opt: &Opt) -> bool {
    use larp_game::settings::Target;
    matches!(opt.def.target, Target::Upscaler | Target::FrameGenerator)
}

/// The PS5 Pro preset's value; none where it has none.
fn on_pro(s: &State, opt: &Opt) -> Option<String> {
    match row(opt.def.key)?.cells[PRO] {
        "-" => None,
        "=" if opt.def.target.in_block() => on_console(s, opt, X),
        "=" => at_default(s, opt),
        v => Some(v.to_owned()),
    }
}

/// Whose value it is, in words: "Series S default, PS5 Pro". `default`: the row of the default,
/// whose value may not be known.
fn owners(s: &State, opt: &Opt, value: Option<&str>, default: bool) -> Vec<&'static str> {
    let is = |v: Option<String>| v.is_some() && v.as_deref() == value;
    let consoles = [on_console(s, opt, S), on_console(s, opt, X)];
    let mut of = Vec::new();
    match consoles.map(is) {
        [true, true] => of.push(t("look.default.sx")),
        [true, false] => of.push(t("look.default.s")),
        [false, true] => of.push(t("look.default.x")),
        [false, false] if !opt.def.target.in_block() && (default || is(at_default(s, opt))) => of.push(t("look.default.visix")),
        _ => {}
    }
    if is(on_pro(s, opt)) || default && by_card(opt) && row(opt.def.key).is_some_and(|r| r.cells[PRO] == "=") {
        of.push("PS5 Pro");
    }
    of
}

fn with_owners(text: String, of: &[&str]) -> String {
    if of.is_empty() { text } else { format!("{text} ({})", of.join(", ")) }
}

/// A value of an option as the menu writes it: the value alone.
pub(super) fn value_text(s: &State, opt: &Opt, pick: Pick) -> String {
    match pick {
        Some(i) => super::display_choice(opt.def.target, opt.def.choices[i].text),
        None if by_card(opt) => t("menu.default.dlss_or_fsr").to_owned(),
        None => match at_default(s, opt) {
            Some(v) if opt.def.target == larp_game::settings::Target::FirstPersonFov => format!("≈{v}"),
            Some(v) => super::display_choice(opt.def.target, &v),
            // Known once the title's settings first apply in this mode.
            None => t("look.default.unread").to_owned(),
        },
    }
}

/// And with whose default it is: "Medium (Series S default)".
pub(super) fn full_text(s: &State, opt: &Opt, pick: Pick) -> String {
    let value = match pick {
        Some(i) => Some(opt.def.choices[i].text.to_owned()),
        None => at_default(s, opt),
    };
    let default = pick.is_none();
    with_owners(value_text(s, opt, pick), &owners(s, opt, value.as_deref(), default))
}

/// The option's values as the menu lists them, each once: the default stands in the place of the
/// value it is, unless that very value is chosen; else before the rest.
pub(super) fn picks(s: &State, opt: &Opt) -> Vec<Pick> {
    let same = at_default(s, opt).and_then(|v| opt.def.choices.iter().position(|c| c.text == v));
    let all = 0..opt.def.choices.len();
    match same {
        Some(d) => all.map(|i| (i != d || opt.wanted == Some(i)).then_some(i)).collect(),
        None => std::iter::once(None).chain(all.map(Some)).collect(),
    }
}

/// Where the chosen value is in [`picks`].
pub(super) fn place(s: &State, opt: &Opt) -> usize {
    picks(s, opt).iter().position(|&p| p == opt.wanted).unwrap_or(0)
}

/// A start option's value with whose default it is.
pub(super) fn start_text(key: &str, value: &str, name: &str, default: bool) -> String {
    let mut of = Vec::new();
    if default {
        of.push(t("look.default.visix"));
    }
    if row(key).is_some_and(|r| r.kind == Kind::Menu && r.cells[PRO] == value) {
        of.push("PS5 Pro");
    }
    with_owners(name.to_owned(), &of)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Preset {
    SeriesS,
    SeriesX,
    Pro,
    Custom,
}

impl Preset {
    pub(super) const ALL: [Preset; 4] = [Preset::SeriesS, Preset::SeriesX, Preset::Pro, Preset::Custom];

    pub(super) fn name(self) -> &'static str {
        match self {
            Preset::SeriesS => "Xbox Series S",
            Preset::SeriesX => "Xbox Series X",
            Preset::Pro => "PS5 Pro (by feroz)",
            Preset::Custom => t("look.preset.custom"),
        }
    }

    fn series_s(self) -> bool {
        self == Preset::SeriesS
    }
}

/// What a preset writes for a row: `default`, or a value.
fn wants(p: Preset, r: &Row) -> &'static str {
    match (p, r.kind) {
        (Preset::SeriesS | Preset::SeriesX, Kind::Game | Kind::Own) => "default",
        (Preset::SeriesS, _) => dash(r.cells[S]),
        (Preset::SeriesX, _) => dash(r.cells[X]),
        _ => dash(r.cells[PRO]),
    }
}

fn dash(cell: &'static str) -> &'static str {
    if matches!(cell, "-" | "=" | "?") { "default" } else { cell }
}

/// The value the option would have with `value` written, on the preset's console.
fn stands(s: &State, opt: &Opt, console: usize, value: &str) -> Option<String> {
    if value != "default" {
        return Some(value.to_owned());
    }
    if opt.def.target.in_block() { on_console(s, opt, console) } else { at_default(s, opt) }
}

fn text_of(opt: &Opt) -> &'static str {
    opt.wanted.map_or("default", |i| opt.def.choices[i].text)
}

fn has(s: &State, p: Preset) -> bool {
    if menu::series_s(s) != p.series_s() {
        return false;
    }
    let console = if p.series_s() { S } else { X };
    ROWS.iter().filter(|r| matches!(r.kind, Kind::Game | Kind::Own | Kind::Main)).all(|r| {
        let Some(opt) = s.opts.iter().find(|o| o.def.key == r.key) else { return true };
        let (now, want) = (text_of(opt), wants(p, r));
        // The launcher writes out which upscaler the card's default is.
        now == want || by_card(opt) && want == "default" && matches!(now, "dlss" | "fsr") || {
            let v = stands(s, opt, console, want);
            v.is_some() && v == stands(s, opt, console, now)
        }
    })
}

/// The preset the options are.
pub(super) fn active(s: &State) -> Preset {
    [Preset::SeriesS, Preset::SeriesX, Preset::Pro].into_iter().find(|&p| has(s, p)).unwrap_or(Preset::Custom)
}

/// Where the player's own values are put aside.
fn own_file(s: &State) -> PathBuf {
    s.path.with_file_name("custom_preset.ini")
}

/// Every value a preset may change, as it is.
fn own_text(s: &State) -> String {
    let mut out = String::from("# The player's own values, put aside when a console's preset was chosen (F10 and the launcher).\n");
    out.push_str(&format!("console = {}\n", NAMES[usize::from(!menu::series_s(s))]));
    for r in ROWS.iter() {
        let value = match r.kind {
            Kind::Label => continue,
            Kind::Menu => menu::value(s, r.key).unwrap_or_else(|| "default".to_owned()),
            _ => match s.opts.iter().find(|o| o.def.key == r.key) {
                Some(o) => text_of(o).to_owned(),
                None => continue,
            },
        };
        out.push_str(&format!("{} = {value}\n", r.key));
    }
    out
}

/// Puts the player's own values aside, the ones put aside before kept once more.
fn put_aside(s: &State) -> std::io::Result<()> {
    let (path, text) = (own_file(s), own_text(s));
    match std::fs::read_to_string(&path) {
        Ok(was) if was == text => return Ok(()),
        Ok(was) => save(&path.with_extension("ini.before"), &was)?,
        Err(_) => {}
    }
    save(&path, &text)
}

/// Every option as preset `p` has it; [`Preset::Custom`]: as the player had them. What the
/// environment fixes stays. A line for the menu.
pub(super) fn choose(s: &mut State, p: Preset) -> String {
    let now = active(s);
    if p == now {
        return String::new();
    }
    let values: Vec<(String, String)> = if p == Preset::Custom {
        let Ok(text) = std::fs::read_to_string(own_file(s)) else {
            return t("look.preset.none").to_owned();
        };
        text.lines().filter(|l| !l.starts_with('#')).filter_map(|l| l.split_once(" = ")).map(|(k, v)| (k.to_owned(), v.trim().to_owned())).collect()
    } else {
        if now == Preset::Custom
            && let Err(e) = put_aside(s)
        {
            println!("settings       menu: the player's own values not put aside ({e}), so no preset set");
            return larp_core::i18n::format("look.preset.failed", &[&e.to_string()]);
        }
        let console = NAMES[usize::from(!p.series_s())];
        std::iter::once(("console".to_owned(), console.to_owned()))
            // (A window option no console says anything of stays the player's.)
            .chain(ROWS.iter().filter(|r| r.kind != Kind::Label && !(r.kind == Kind::Menu && wants(p, r) == "default")).map(|r| (r.key.to_owned(), wants(p, r).to_owned())))
            .collect()
    };
    println!("settings       menu: preset -> {}", p.name());
    for (key, value) in &values {
        if key == "console" {
            if !menu::console_fixed() && menu::series_s(s) != (value == NAMES[S]) {
                menu::switch_console(s);
            }
        } else if row(key).is_some_and(|r| r.kind == Kind::Menu) {
            if let Some(i) = extra::start(key)
                && !extra::fixed(i)
            {
                let values = extra::STARTS[i].values;
                let to = values.iter().position(|v| v.0 == value).unwrap_or_else(|| extra::default_place(i));
                if extra::current(s, i) != to {
                    extra::set(s, i, to);
                }
            }
        } else if let Some(o) = s.opts.iter().position(|o| o.def.key == key)
            && s.opts[o].env.is_none()
            && let Some(pick) = parse(s.opts[o].def, value)
        {
            menu::set_pick(s, o, pick);
        }
    }
    menu::write(s);
    larp_core::i18n::format("look.preset.set", &[&p.name()])
}

#[cfg(test)]
mod tests {
    use super::*;
    use larp_game::settings::{SETTINGS, Target};

    pub(super) fn state(dir: &Path) -> State {
        let opts = SETTINGS.iter().map(|def| Opt { def, wanted: None, running: None, queued: None, title: None, env: None }).collect();
        State {
            path: dir.join("settings.ini"),
            file: super::super::file::File::parse(""),
            opts,
            menu: menu::Menu::default(),
            manager: None,
            live: false,
            applied: false,
            seen: Seen::default(),
        }
    }

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("visix-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("made");
        dir
    }

    /// The table names every setting of the game's, and only values the options take.
    #[test]
    fn the_table_is_of_the_options_there_are() {
        for r in ROWS.iter() {
            if r.kind == Kind::Menu {
                let i = extra::start(r.key).unwrap_or_else(|| panic!("{} is no start option", r.key));
                for v in r.cells.iter().filter(|v| **v != "-") {
                    assert!(extra::STARTS[i].values.iter().any(|x| x.0 == *v), "{} {v}", r.key);
                }
                continue;
            }
            let def = SETTINGS.iter().find(|d| d.key == r.key).unwrap_or_else(|| panic!("{} is no option", r.key));
            for v in r.cells.iter().filter(|v| !matches!(**v, "-" | "=" | "?")) {
                let known = def.choices.iter().any(|c| c.text == *v) || *v == "custom" || def.target == Target::FirstPersonFov;
                assert!(known, "{} {v}", r.key);
            }
            assert_eq!(r.kind == Kind::Game || r.kind == Kind::Size, def.target.in_block(), "{}", r.key);
            // What Series S and Series X have of the layer's own is its default.
            if matches!(r.kind, Kind::Own | Kind::Label) && r.cells[S] != "-" && def.target != Target::FirstPersonFov {
                let ours = def.target.layer_default().map(|d| d.trim_end_matches(" EV"));
                assert_eq!([Some(r.cells[S]), Some(r.cells[X])], [ours; 2], "{}", r.key);
            }
        }
        for def in SETTINGS.iter().filter(|d| d.target.in_block()) {
            assert!(row(def.key).is_some(), "{} is not in the table", def.key);
        }
    }

    /// No value of any option is only "Default", in any language, for either console.
    #[test]
    fn every_value_is_named_and_whose_it_is_said() {
        let mut s = state(Path::new(""));
        let bare = ["default", "title"];
        for o in 0..s.opts.len() {
            let opt = &s.opts[o];
            let list = picks(&s, opt);
            let texts: Vec<String> = list.iter().map(|&p| full_text(&s, opt, p)).collect();
            assert_eq!(list.iter().filter(|p| p.is_none()).count(), 1, "{}: one default", opt.def.key);
            for (p, text) in list.iter().zip(&texts) {
                assert!(!text.is_empty() && !text.starts_with('(') && !text.starts_with("look.") && !bare.contains(&text.to_lowercase().as_str()), "{}: {text}", opt.def.key);
                let unread = matches!(opt.def.key, "ambient_lighting_quality" | "particle_lighting_quality" | "hair_quality" | "terrain_quality");
                if p.is_none() && !unread {
                    assert!(text.contains(" (") && text.ends_with(')'), "{}: whose is it: {text}", opt.def.key);
                }
            }
            let mut once = texts.clone();
            once.sort();
            once.dedup();
            assert_eq!(once.len(), texts.len(), "{}: a value twice: {texts:?}", opt.def.key);
        }
        let of = |s: &State, key: &str, text: &str| {
            let opt = s.opts.iter().find(|o| o.def.key == key).expect("there");
            let pick = picks(s, opt).into_iter().find(|&p| value_text(s, opt, p).eq_ignore_ascii_case(text)).expect("a value");
            full_text(s, opt, pick)
        };
        let (sd, xd, both, ours) = (t("look.default.s"), t("look.default.x"), t("look.default.sx"), t("look.default.visix"));
        let medium = t("menu.choice.medium");
        let high = t("menu.choice.high");
        assert_eq!(of(&s, "directional_shadow_quality", medium), format!("{medium} ({sd})"));
        assert_eq!(of(&s, "directional_shadow_quality", high), format!("{high} ({xd}, PS5 Pro)"));
        assert_eq!(of(&s, "frame_rate", "30"), format!("30 ({both})"));
        assert_eq!(of(&s, "frame_rate", "60"), "60 (PS5 Pro)");
        assert_eq!(of(&s, "present_queue", t("menu.choice.auto")), format!("{} ({ours})", t("menu.choice.auto")));
        assert_eq!(of(&s, "resolution", "3840x2160"), format!("3840x2160 ({xd}, PS5 Pro)"));
        // What a start in that mode read goes first.
        s.seen[S].insert("directional_shadow_quality".into(), "low".into());
        assert_eq!(of(&s, "directional_shadow_quality", medium), medium);
        s.seen[S].insert("ambient_lighting_quality".into(), "low".into());
        assert_eq!(of(&s, "ambient_lighting_quality", t("menu.choice.low")), format!("{} ({sd})", t("menu.choice.low")));
    }

    /// The PS5 Pro preset's low soft shadows flicker indoors for some; its note names the option
    /// and the value as the menu does.
    #[test]
    fn the_soft_shadows_note_names_the_option_and_value() {
        for (tag, _) in larp_core::i18n::languages() {
            let file = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../locales/{tag}.json"));
            let text = std::fs::read_to_string(&file).expect("a locale");
            let of = |key: &str| {
                let line = text.lines().find(|l| l.trim_start().starts_with(&format!("\"{key}\":"))).expect(key);
                line.split_once("\": \"").expect(key).1.trim_end().trim_end_matches(',').trim_end_matches('"').to_owned()
            };
            let note = of("look.preset.soft");
            for part in [of("setting.shadow_soft_shadows.label"), of("menu.choice.high")] {
                assert!(note.contains(&format!("\\\"{part}\\\"")), "{tag}: {note}");
            }
        }
    }

    #[test]
    fn a_preset_is_what_its_values_are_and_the_players_own_come_back() {
        let dir = folder("presets");
        let mut s = state(&dir);
        let find = |s: &State, key: &str| s.opts.iter().position(|o| o.def.key == key).expect("there");
        let mode = find(&s, "upscaler_mode");
        let haze = find(&s, "heat_haze");
        assert_eq!(active(&s), Preset::Custom, "performance is no console's");
        menu::set_pick(&mut s, haze, Some(1));
        let own = own_text(&s);
        for p in [Preset::Pro, Preset::SeriesS, Preset::SeriesX, Preset::Pro] {
            choose(&mut s, p);
            assert_eq!(active(&s), p);
            assert_eq!(menu::series_s(&s), p == Preset::SeriesS);
        }
        assert_eq!(text_of(&s.opts[find(&s, "bvh_quality")]), "ultra");
        assert_eq!(text_of(&s.opts[find(&s, "screen_edges")]), "still");
        assert_eq!(text_of(&s.opts[find(&s, "tree_quality")]), "medium", "written out though Series X has it");
        assert_eq!(menu::value(&s, "background_fps").as_deref(), Some("60"));
        // The size is the player's.
        let size = find(&s, "resolution");
        let small = parse(s.opts[size].def, "1920x1080").flatten();
        menu::set_pick(&mut s, size, small);
        assert_eq!(active(&s), Preset::Pro);
        // The same value, by leaving it at default, is still the preset's.
        let tree = find(&s, "tree_quality");
        let same = None;
        menu::set_pick(&mut s, tree, same);
        assert_eq!(active(&s), Preset::Pro);
        // Back to their own, all of it.
        choose(&mut s, Preset::Custom);
        assert_eq!(own_text(&s).lines().skip(2).collect::<Vec<_>>(), own.lines().skip(2).collect::<Vec<_>>());
        // One other value: the player's own.
        choose(&mut s, Preset::SeriesX);
        menu::set_pick(&mut s, mode, Some(0));
        assert_eq!(active(&s), Preset::Custom);
        std::fs::remove_dir_all(&dir).expect("removed");
    }
}
