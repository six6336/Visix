//! The patch groups: each returns (rva, expected bytes, new bytes) edits for the supported game version.
//! From Beer 0.15.5 (Beer-XOF, GPL-3.0-or-later). No unsafe code: bytes come in
//! through a reader and go out as a list, so every group can be tested against a made-up image.
use super::{Patch, Read};

const HOOK: usize = 0x4FA3227;
const CAVE: usize = 0x5F40966;
const BACK_COPY: usize = 0x4FA3249;
const BACK_CMP: usize = 0x4FA322C;
pub(crate) const CAVE2: usize = CAVE + 0x6C;
const ASPECT_TABLE: usize = 0x654FC80;
const FOV_HOOK: usize = 0x416324C;
const FOV_BACK: usize = 0x4163254;
const FALLBACK: usize = 0x615A3EC;
const SCREEN_RECT: usize = 0x58048D8;
const SCREEN_RECT_END: usize = 0x58048DC;
const BASE_ASPECT_GETTER: usize = 0x73C0D0;
const CAMERA_ASPECT_CALLS: [usize; 5] = [0x417AB11, 0x4193A69, 0x418AAC9, 0x41798AA, 0x4163225];
const STUB: usize = 0x5F409EE;
const FOV_ASPECT_DISP: usize = 0x4163244;
const SMALL_PROFILE_UI: usize = 0xA9438F4;
const FIT_HOOK: usize = 0x12a5002;
pub(crate) const FIT_CAVE: usize = 0x5F40A00;
const DESIGN_GETTER: usize = 0x7bcd50;
const VIEW_UPDATE: usize = 0x13CC090;
const VIEW_ENTRY: &str = "565755534881ecc8000000";
const SCALE_MODE_READ: usize = 0x13CC16F;
pub(crate) const SHOWALL_CAVE: usize = FIT_CAVE + 0x6E;
#[cfg(test)]
/// The first byte after the caves of these groups (the menu cave of a later group starts here).
pub(crate) const CAVES_END: usize = 0x5F40B00;

fn f32b(v: f64) -> [u8; 4] {
    (v as f32).to_le_bytes()
}

fn rel(target: usize, next: usize) -> [u8; 4] {
    (target as i64 - next as i64).to_le_bytes()[..4].try_into().unwrap()
}

fn hex(s: &str) -> Vec<u8> {
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
}

/// Tiny assembler: bytes at RVA `at`, rel32 to RVAs or to labels resolved by `resolve`.
struct Asm {
    at: usize,
    c: Vec<u8>,
    labels: Vec<(&'static str, usize)>,
    fix: Vec<(usize, &'static str)>,
}

impl Asm {
    fn new(at: usize) -> Self {
        Self { at, c: vec![], labels: vec![], fix: vec![] }
    }
    fn b(&mut self, h: &str) -> &mut Self {
        self.c.extend(hex(h));
        self
    }
    fn d(&mut self, v: u32) -> &mut Self {
        self.c.extend(v.to_le_bytes());
        self
    }
    fn to(&mut self, rva: usize) -> &mut Self {
        let n = self.at + self.c.len() + 4;
        self.c.extend(rel(rva, n));
        self
    }
    fn j(&mut self, op: &str, l: &'static str) -> &mut Self {
        self.b(op);
        self.fix.push((self.c.len(), l));
        self.c.extend([0; 4]);
        self
    }
    fn l(&mut self, l: &'static str) -> &mut Self {
        self.labels.push((l, self.c.len()));
        self
    }
    fn resolve(&mut self) {
        for (p, l) in std::mem::take(&mut self.fix) {
            let t = self.labels.iter().find(|x| x.0 == l).unwrap_or_else(|| panic!("label {l}")).1;
            self.c[p..p + 4].copy_from_slice(&rel(t, p + 4));
        }
    }
}

/// The UI composite projection and the screen rectangle for an output that is not 16:9.
fn ui_cave(w: f64, h: f64) -> Vec<u8> {
    let (a, a2, b, b2) = (f32b(2.0 / 3840.0), f32b(2.0 / w), f32b(-2.0 / 2160.0), f32b(-2.0 / h));
    let mut c = Vec::new();
    c.extend(hex("803d"));
    c.extend(rel(SMALL_PROFILE_UI, CAVE + c.len() + 5));
    c.push(0x00);
    let j_skip = c.len();
    c.extend(hex("7500"));
    c.extend(hex("488d9424c000000031c9"));
    let lp = c.len();
    c.extend(hex("8b048a3d"));
    c.extend(a);
    c.extend(hex("7509c7048a"));
    c.extend(a2);
    c.extend(hex("eb183d"));
    c.extend(b);
    c.extend(hex("7511817c8aec"));
    c.extend(a2);
    c.extend(hex("7507c7048a"));
    c.extend(b2);
    c.extend(hex("ffc183f978"));
    c.extend([0x72, (lp as i64 - (c.len() as i64 + 2)) as u8]);
    let done = c.len();
    c[j_skip + 1] = (done - (j_skip + 2)) as u8;
    c.extend(hex("4584ff0f85"));
    c.extend(rel(BACK_COPY, CAVE + c.len() + 4));
    c.push(0xe9);
    c.extend(rel(BACK_CMP, CAVE + c.len() + 4));
    assert!(c.len() <= CAVE2 - CAVE);
    c
}

/// Camera field of view multiplier cave.
fn fov_cave(scale: f64, orig: &[u8]) -> Vec<u8> {
    let c2 = CAVE2;
    let mut c = hex("c5c2593d");
    c.extend(rel(c2 + 21, c2 + 8));
    let target = (FOV_HOOK as i64 + 8 + i32::from_le_bytes(orig[4..8].try_into().unwrap()) as i64) as usize;
    c.extend(hex("c5f82e3d"));
    c.extend(rel(target, c2 + 16));
    c.push(0xe9);
    c.extend(rel(FOV_BACK, c2 + 21));
    c.extend(f32b(scale));
    c
}

fn fit_cave() -> Vec<u8> {
    let mut a = Asm { at: FIT_CAVE, c: vec![], labels: vec![], fix: vec![] };
    a.b("488b83e8000000").b("4885c0").j("0f84", "out")
        .b("83781c01").j("0f85", "out")
        .b("80b95501000000").j("0f84", "out")
        .b("48b8").d(3840f32.to_bits()).d(2160f32.to_bits())
        .b("48398198000000").j("0f85", "out")
        .b("837f0400").j("0f84", "out")
        .b("c5fa10819c000000c5fa5907c5fa5e4704")
        .b("c5fa5f8198000000c5fa118198000000")
        .l("out").b("e9").to(DESIGN_GETTER);
    a.resolve();
    assert!(a.c.len() <= SHOWALL_CAVE - FIT_CAVE);
    a.c
}

fn showall_cave() -> (Vec<u8>, usize) {
    let mut a = Asm { at: SHOWALL_CAVE, c: vec![], labels: vec![], fix: vec![] };
    a.b("83b9f000000003").j("0f85", "out")
        .b("8b81bc000000").b("6bc010").b("99").b("41b809000000").b("41f7f8")
        .b("448b89b8000000").b("4439c8").j("0f8d", "out")
        .b("4129c1").b("41d1f9").b("440389b0000000")
        .b("448989c0000000").b("448b91b4000000").b("448991c4000000")
        .b("8981c8000000").b("448b91bc000000").b("448991cc000000")
        .b("8389d000000004")
        .l("out").b(VIEW_ENTRY).b("e9").to(VIEW_UPDATE + VIEW_ENTRY.len() / 2);
    let mode_at = a.c.len();
    a.b("8b86f0000000")
        .b("83f803").b("7505").b("b801000000")
        .b("e9").to(SCALE_MODE_READ + 6);
    a.resolve();
    (a.c, mode_at)
}

fn loading_art() -> Vec<Patch> {
    let (cave, mode_at) = showall_cave();
    let jmp = |from: usize, to: usize, len: usize| { let mut j = vec![0xe9]; j.extend(rel(to, from + 5)); j.resize(len, 0x90); j };
    vec![
        (SHOWALL_CAVE, vec![0; cave.len()], cave),
        (VIEW_UPDATE, hex(VIEW_ENTRY), jmp(VIEW_UPDATE, SHOWALL_CAVE, VIEW_ENTRY.len() / 2)),
        (SCALE_MODE_READ, hex("8b86f0000000"), jmp(SCALE_MODE_READ, SHOWALL_CAVE + mode_at, 6)),
    ]
}

/// UI composite projection, default viewport, screen rectangle, the pixel size the UI scales by and the narrowed
/// window skip, for an output `(w, h)` and a UI size `(uw, uh)`.
pub(crate) fn ui((rx, ry): (u32, u32), (uw, uh): (u32, u32), read: Read) -> Option<Vec<Patch>> {
    let (w, h) = (rx as f64, ry as f64);
    let mut p: Vec<Patch> = Vec::new();
    let cave = ui_cave(w, h);
    p.push((CAVE, vec![0xcc; cave.len()], cave));
    let mut j = vec![0xe9];
    j.extend(rel(CAVE, HOOK + 5));
    p.push((HOOK, hex("4584ff751d"), j));
    p.push((FALLBACK, [3840f32.to_le_bytes(), 2160f32.to_le_bytes()].concat(), [(w as f32).to_le_bytes(), (h as f32).to_le_bytes()].concat()));
    let cur_sr = read(SCREEN_RECT, 4)?;
    let expected_sr = if cur_sr == rel(0x0615C100, SCREEN_RECT_END) { cur_sr } else { rel(0xA9438EC, SCREEN_RECT_END).to_vec() };
    p.push((SCREEN_RECT, expected_sr, rel(0xA9438CC, SCREEN_RECT_END).to_vec()));
    p.push((0x1F77FC8, rel(0xA9438CC, 0x1F77FCC).to_vec(), rel(0xA9438EC, 0x1F77FCC).to_vec()));
    // The interface of another size (`hud_virtual`) needs the same edit and has made it by now.
    if read(0x32BE289, 2)? != hex("eb2c") {
        p.push((0x32BE289, hex("762c"), hex("eb2c")));
    }
    p.push((0x1F77FD7, rel(0xA9438D0, 0x1F77FDB).to_vec(), rel(0xA9438F0, 0x1F77FDB).to_vec()));
    let mov = |op: &str, v: u32| [hex(op), v.to_le_bytes().to_vec(), vec![0x90]].concat();
    p.push((0x5EB2614, [hex("448b0d"), rel(0xA9438F0, 0x5EB261B).to_vec()].concat(), mov("41b9", uh)));
    p.push((0x5EB261B, [hex("448b05"), rel(0xA9438EC, 0x5EB2622).to_vec()].concat(), mov("41b8", uw)));
    Some(p)
}

/// Camera aspect (3D and cutscenes) and the field of view's aspect factor, from the output's shape.
pub(crate) fn aspect((rx, ry): (u32, u32), read: Read) -> Option<Vec<Patch>> {
    let (w, h) = (rx as f64, ry as f64);
    let mut p: Vec<Patch> = Vec::new();
    let tbl: Vec<f32> = read(ASPECT_TABLE, 32)?.chunks(4).map(|c| f32::from_le_bytes(c.try_into().unwrap())).collect();
    let aspect = (w / h) as f32;
    let mut tbl2 = tbl.clone();
    if !tbl.iter().any(|t| (t - aspect).abs() < 0.005) {
        p.push((ASPECT_TABLE + 0x14, 1.25f32.to_le_bytes().to_vec(), aspect.to_le_bytes().to_vec()));
        tbl2[5] = aspect;
    }
    let i = (0..8).min_by(|&a, &b| (tbl2[a] - aspect).abs().total_cmp(&(tbl2[b] - aspect).abs())).unwrap();
    let entry = ASPECT_TABLE + 4 * i;
    let mut stub = hex("c5fa1005");
    stub.extend(rel(entry, STUB + 8));
    stub.push(0xc3);
    p.push((STUB, vec![0xcc; 9], stub));
    for c in CAMERA_ASPECT_CALLS {
        p.push((c + 1, rel(BASE_ASPECT_GETTER, c + 5).to_vec(), rel(STUB, c + 5).to_vec()));
    }
    p.push((FOV_ASPECT_DISP, rel(0x615A1C0, FOV_ASPECT_DISP + 4).to_vec(), rel(entry, FOV_ASPECT_DISP + 4).to_vec()));
    Some(p)
}

/// Camera field of view multiplier.
pub(crate) fn fov(scale: f64, read: Read) -> Option<Vec<Patch>> {
    let orig = read(FOV_HOOK, 8)?;
    let mut j = vec![0xe9];
    j.extend(rel(CAVE2, FOV_HOOK + 5));
    j.extend([0x90; 3]);
    let cave = fov_cave(scale, &orig);
    Some(vec![(CAVE2, vec![0xcc; cave.len()], cave), (FOV_HOOK, orig, j)])
}

/// Widens a stretched full-screen canvas's design size to the viewport's shape: the cave plus its call site.
pub(crate) fn fit() -> Vec<Patch> {
    let cave = fit_cave();
    let call = |to: usize| [vec![0xe8], rel(to, FIT_HOOK + 5).to_vec()].concat();
    vec![(FIT_CAVE, vec![0; cave.len()], cave), (FIT_HOOK, call(DESIGN_GETTER), call(FIT_CAVE))]
}

/// Loading screen art shown whole, centred, instead of zoomed with the top and bottom cut off.
pub(crate) fn loading_art_group() -> Vec<Patch> {
    loading_art()
}
