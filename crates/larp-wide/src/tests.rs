use super::*;
use std::cell::RefCell;
use std::collections::BTreeMap;

/// A made-up image: bytes the tests set, zero elsewhere. It stands in for the supported image only in shape;
/// whether the real bytes match is for a run to show.
#[derive(Default)]
struct Image(RefCell<BTreeMap<usize, u8>>);

impl Image {
    fn set(&self, at: usize, bytes: &[u8]) {
        let mut m = self.0.borrow_mut();
        for (i, b) in bytes.iter().enumerate() {
            m.insert(at + i, *b);
        }
    }
    fn get(&self, at: usize, n: usize) -> Vec<u8> {
        let m = self.0.borrow();
        (0..n).map(|i| m.get(&(at + i)).copied().unwrap_or(0)).collect()
    }
}

fn rel(target: usize, next: usize) -> [u8; 4] {
    (target as i64 - next as i64).to_le_bytes()[..4].try_into().unwrap()
}

/// The stock bytes the plan reads before it can name what it expects.
fn base_image() -> Image {
    let img = Image::default();
    let table = [1.7778f32, 1.3333, 1.0, 1.5, 1.6, 1.25, 2.0, 1.0];
    img.set(0x654FC80, &table.iter().flat_map(|f| f.to_le_bytes()).collect::<Vec<u8>>());
    img.set(0x58048D8, &rel(0xA9438EC, 0x58048DC));
    img.set(0x416324C, &[1, 2, 3, 4, 0x10, 0x20, 0x30, 0x40]);
    img
}

/// The image with every expected byte of the edits in place. Planning reads only the aspect table, the screen
/// rectangle and the field of view site (`base_image`); every other site's expected bytes come from the edits.
fn stock_for(o: &Options) -> Image {
    let img = base_image();
    for (at, old, _) in all_edits(o, &img) {
        img.set(at, &old);
    }
    img
}

fn all_edits(o: &Options, img: &Image) -> Vec<Patch> {
    let read = |at: usize, n: usize| Some(img.get(at, n));
    let ui = o.ui.unwrap_or(o.output);
    let mut p = Vec::new();
    if o.groups.contains(Group::Ui) {
        p.extend(groups::ui(o.output, ui, &read).unwrap());
    }
    if o.groups.contains(Group::Aspect) {
        p.extend(groups::aspect(o.output, &read).unwrap());
    }
    if let (true, Some(s)) = (o.groups.contains(Group::Fov), o.fov_scale.filter(|s| (s - 1.0).abs() > 1e-6)) {
        p.extend(groups::fov(s, &read).unwrap());
    }
    if o.groups.contains(Group::Fit) {
        p.extend(groups::fit());
    }
    if o.groups.contains(Group::LoadingArt) {
        p.extend(groups::loading_art_group());
    }
    p
}

fn everything() -> Options {
    let mut o = Options::new((3440, 1440));
    o.groups = GroupSet::all();
    o.fov_scale = Some(1.2);
    o
}

fn plan_on(img: &Image, o: &Options) -> Result<Vec<Patch>, Refusal> {
    plan(o, &|at, n| Some(img.get(at, n)))
}

#[test]
fn a_stock_image_gives_a_plan_and_applying_it_changes_exactly_the_planned_bytes() {
    let o = everything();
    let img = stock_for(&o);
    let p = plan_on(&img, &o).expect("every expected byte is there");
    assert!(p.len() > 20);
    let mut writes = 0;
    let n = apply(&p, &mut |at, old, new| {
        assert_eq!(img.get(at, old.len()), old, "{at:#x}");
        assert_eq!(old.len(), new.len(), "{at:#x}: an edit keeps its length");
        img.set(at, new);
        writes += 1;
        Ok(())
    })
    .unwrap();
    assert_eq!(n, p.len());
    assert_eq!(writes, p.len());
    for (at, _, new) in &p {
        assert_eq!(&img.get(*at, new.len()), new, "{at:#x}");
    }
}

#[test]
fn one_differing_byte_refuses_the_whole_plan_and_names_it() {
    let o = everything();
    let img = stock_for(&o);
    let p = plan_on(&img, &o).unwrap();
    for victim in [p[0].0, p[p.len() / 2].0, p[p.len() - 1].0] {
        let img = stock_for(&o);
        let mut b = img.get(victim, 1);
        b[0] ^= 0xff;
        img.set(victim, &b);
        let r = plan_on(&img, &o).unwrap_err();
        assert!(r.differing.contains(&victim), "{victim:#x}: {r:?}");
        assert!(r.line().contains("not applied") && !r.line().contains('\n'));
    }
}

#[test]
fn a_second_run_on_an_edited_image_is_refused() {
    let o = everything();
    let img = stock_for(&o);
    let p = plan_on(&img, &o).unwrap();
    apply(&p, &mut |at, _, new| {
        img.set(at, new);
        Ok(())
    })
    .unwrap();
    assert!(plan_on(&img, &o).is_err(), "edited bytes are not the expected bytes");
}

#[test]
fn a_failed_write_puts_back_the_earlier_ones() {
    let o = everything();
    let img = stock_for(&o);
    let before: Vec<(usize, Vec<u8>)> = plan_on(&img, &o).unwrap().iter().map(|(at, old, _)| (*at, old.clone())).collect();
    let p = plan_on(&img, &o).unwrap();
    let mut seen = 0;
    let err = apply(&p, &mut |at, old, new| {
        if seen == 5 && new != old {
            seen += 1;
            return Err("refused".to_owned());
        }
        seen += 1;
        img.set(at, new);
        Ok(())
    });
    assert!(err.is_err());
    for (at, old) in before {
        assert_eq!(img.get(at, old.len()), old, "{at:#x} was not put back");
    }
}

#[test]
fn no_two_edits_touch_the_same_bytes_and_the_caves_stay_in_their_room() {
    let o = everything();
    let img = stock_for(&o);
    let p = plan_on(&img, &o).unwrap();
    let mut spans: Vec<(usize, usize)> = p.iter().map(|(a, o, _)| (*a, *a + o.len())).collect();
    spans.sort_unstable();
    assert!(spans.windows(2).all(|w| w[0].1 <= w[1].0), "{spans:x?}");
    let caves: Vec<&Patch> = p.iter().filter(|(a, _, _)| (0x5F40000..0x5F41000).contains(a)).collect();
    assert!(caves.len() >= 5);
    for (at, _, new) in caves {
        assert!(*at + new.len() <= groups::CAVES_END, "{at:#x} runs past the room before the next cave");
    }
}

#[test]
fn jumps_into_caves_land_on_the_cave_and_calls_land_where_they_did() {
    let o = everything();
    let img = stock_for(&o);
    let p = plan_on(&img, &o).unwrap();
    let target = |at: usize, new: &[u8], op: usize| (at + op + 4).wrapping_add_signed(i32::from_le_bytes(new[op..op + 4].try_into().unwrap()) as isize);
    let find = |at: usize| p.iter().find(|x| x.0 == at).unwrap();
    // loading art: the view update and the scale-mode read jump into the loading-art cave
    let (_, _, new) = find(0x13CC090);
    assert_eq!(new[0], 0xe9);
    assert_eq!(target(0x13CC090, new, 1), groups::SHOWALL_CAVE);
    let (_, _, new) = find(0x13CC16F);
    assert_eq!(new[0], 0xe9);
    assert!((groups::SHOWALL_CAVE..groups::CAVES_END).contains(&target(0x13CC16F, new, 1)));
    // the fit canvas call goes to the fit cave
    let (_, _, new) = find(0x12a5002);
    assert_eq!(new[0], 0xe8);
    assert_eq!(target(0x12a5002, new, 1), groups::FIT_CAVE);
    // the camera aspect calls now go to the stub
    for call in [0x417AB11usize, 0x4193A69, 0x418AAC9, 0x41798AA, 0x4163225] {
        let (_, old, new) = find(call + 1);
        assert_eq!(old.len(), 4);
        assert_eq!(target(call + 1, new, 0) , 0x5F409EE);
    }
}

#[test]
fn the_aspect_table_gets_the_output_shape_only_when_no_entry_has_it() {
    let img = stock_for(&everything());
    let p = plan_on(&img, &everything()).unwrap();
    let (_, old, new) = p.iter().find(|x| x.0 == 0x654FC80 + 0x14).expect("21:9 is not in the table");
    assert_eq!(old, &1.25f32.to_le_bytes());
    assert!((f32::from_le_bytes(new[..4].try_into().unwrap()) - 3440.0 / 1440.0).abs() < 1e-4);
    // 16:10 is already in the made-up table (1.6): no table edit, the stub reads that entry
    let mut o = Options::new((2560, 1600));
    o.groups = GroupSet::all();
    let img = stock_for(&o);
    let p = plan_on(&img, &o).unwrap();
    assert!(p.iter().all(|x| x.0 != 0x654FC80 + 0x14));
}

#[test]
fn the_fov_group_needs_a_scale_and_a_scale_of_one_is_nothing() {
    let mut o = Options::new((3440, 1440));
    o.groups = GroupSet::all();
    for scale in [None, Some(1.0)] {
        o.fov_scale = scale;
        let img = stock_for(&o);
        assert!(plan_on(&img, &o).unwrap().iter().all(|x| x.0 != 0x416324C), "{scale:?}");
    }
    o.fov_scale = Some(1.2);
    let img = stock_for(&o);
    assert!(plan_on(&img, &o).unwrap().iter().any(|x| x.0 == 0x416324C));
}

#[test]
fn an_unreadable_image_is_a_refusal_not_a_panic() {
    let o = everything();
    let r = plan(&o, &|_, _| None).unwrap_err();
    assert!(!r.unreadable.is_empty());
}

#[test]
fn group_names_parse_and_an_unknown_one_fails_the_whole_list() {
    assert_eq!(parse_groups("all").unwrap(), GroupSet::all());
    assert_eq!(parse_groups("ui, aspect").unwrap().names(), ["ui", "aspect"]);
    assert_eq!(parse_groups("loading_art fit").unwrap().names(), ["fit", "loading_art"]);
    assert_eq!(parse_groups("").unwrap(), GroupSet::default());
    assert!(parse_groups("ui,hud").is_err());
    assert_eq!(GroupSet::standard().names(), ["ui", "aspect", "fit", "loading_art"]);
}

#[test]
fn the_option_acts_only_on_a_screen_that_is_not_16_9() {
    for wide in [(2560, 1080), (3440, 1440), (5120, 1440), (5120, 2160), (2560, 1600), (1920, 1200), (3840, 1080), (3840, 1200)] {
        assert!(wanted(Mode::Auto, wide), "{wide:?}");
        assert!(!wanted(Mode::Off, wide), "{wide:?}");
    }
    for plain in [(1920, 1080), (2560, 1440), (3840, 2160), (1280, 720), (7680, 4320)] {
        assert!(!wanted(Mode::Auto, plain), "{plain:?}");
    }
    assert_eq!(Mode::default(), Mode::Off);
    assert_eq!(Mode::from_token("Auto"), Some(Mode::Auto));
    assert_eq!(Mode::from_token("off"), Some(Mode::Off));
    assert_eq!(Mode::from_token("original"), Some(Mode::Off));
    assert_eq!(Mode::from_token("sideways"), None);
}

#[test]
fn the_sites_the_title_profile_owns_are_never_written() {
    let o = everything();
    let img = stock_for(&o);
    let p = plan_on(&img, &o).unwrap();
    // the output mode entry, the temporal scale, the UI pool pair and its size check
    for owned in [0x615C100usize, 0x28F1E7E, 0x247AD45, 0x247AD4A, 0x247AF2B] {
        assert!(
            p.iter().all(|(at, old, _)| owned < *at || owned >= *at + old.len()),
            "{owned:#x} belongs to the output profile"
        );
    }
}

/// Beer's interface of another size writes the window skip first, with the same bytes: the plan leaves that one out
/// and keeps the rest.
#[test]
fn the_edit_the_interface_size_has_made_already_does_not_refuse_the_plan() {
    let o = everything();
    let img = stock_for(&o);
    let whole = plan_on(&img, &o).unwrap();
    img.set(0x32BE289, &[0xeb, 0x2c]);
    let rest = plan_on(&img, &o).expect("the same bytes are no difference");
    assert_eq!(rest.len() + 1, whole.len());
    assert!(rest.iter().all(|(at, ..)| *at != 0x32BE289));
    img.set(0x32BE289, &[0xeb, 0x2d]);
    assert!(plan_on(&img, &o).is_err());
}

/// At 21:9 the title fills the output with its loading art itself: only that group's edits stay away.
#[test]
fn the_layout_without_its_loading_art_keeps_every_other_edit() {
    let mut o = everything();
    let img = stock_for(&o);
    let whole = plan_on(&img, &o).unwrap();
    o.groups = o.groups.without(Group::LoadingArt);
    let rest = plan_on(&img, &o).unwrap();
    let art: Vec<usize> = groups::loading_art_group().iter().map(|(at, ..)| *at).collect();
    assert!(!o.groups.contains(Group::LoadingArt) && o.groups.contains(Group::Fit));
    assert_eq!(rest.len() + art.len(), whole.len());
    assert!(rest.iter().all(|(at, ..)| !art.contains(at)));
}
