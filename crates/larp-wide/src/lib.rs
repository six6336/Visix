//! Wide-screen layout (from Beer 0.15.5, Beer-XOF, GPL-3.0-or-later).
//!
//! Makes the picture, the camera and the loading art right for an output that is not 16:9 (21:9, 32:9, 16:10).
//! Each group is a list of edits `(rva, expected bytes, new bytes)` for the supported game version. Nothing is
//! written unless every expected byte of every wanted group is there: one difference means no edit at all and one
//! refusal for the caller to log. There is no thread and no unsafe code here: the caller reads the image through
//! a closure and writes through another (`apps/larp` passes its checked patch function), so the whole plan can be
//! tested against a made-up image.
//!
//! Sites the title's output profile already writes (the output mode entry, the temporal scale, the UI pool and
//! its size check) are not touched here; they stay with the caller.
mod groups;

/// One edit: the offset in the image, the bytes that must be there, the bytes to put there.
pub type Patch = (usize, Vec<u8>, Vec<u8>);
pub(crate) type Read<'a> = &'a dyn Fn(usize, usize) -> Option<Vec<u8>>;

/// The environment variable that picks groups for finding faults: a list of group names (see [`Group::name`]),
/// separated by commas or spaces, or `all`. Unset means every group the option turns on.
pub const ENV_GROUPS: &str = "LARP_WIDE_GROUPS";

/// The player's option "Wide-screen layout".
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    /// Nothing is changed.
    #[default]
    Off,
    /// The groups run only when the output is not 16:9.
    Auto,
}

impl Mode {
    pub fn from_token(token: &str) -> Option<Self> {
        match token.trim().to_ascii_lowercase().as_str() {
            "original" | "off" | "0" | "false" => Some(Self::Off),
            "auto" | "on" | "1" | "true" => Some(Self::Auto),
            _ => None,
        }
    }
}

/// A group of edits that can be switched on its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    /// UI composite projection, default viewport, screen rectangle and the UI plane's size.
    Ui,
    /// Camera aspect (3D and cutscenes) and the field of view's aspect factor.
    Aspect,
    /// Camera field of view multiplier (needs `Options::fov_scale`).
    Fov,
    /// Full-screen canvases that stretch get the viewport's shape.
    Fit,
    /// Loading art shown whole and centred.
    LoadingArt,
}

impl Group {
    pub const ALL: [Group; 5] = [Group::Ui, Group::Aspect, Group::Fov, Group::Fit, Group::LoadingArt];

    pub fn name(self) -> &'static str {
        match self {
            Group::Ui => "ui",
            Group::Aspect => "aspect",
            Group::Fov => "fov",
            Group::Fit => "fit",
            Group::LoadingArt => "loading_art",
        }
    }

    fn bit(self) -> u8 {
        1 << Group::ALL.iter().position(|g| *g == self).unwrap()
    }
}

/// A set of groups.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GroupSet(u8);

impl GroupSet {
    /// Every group that needs no extra value: what the option turns on.
    pub fn standard() -> Self {
        Self([Group::Ui, Group::Aspect, Group::Fit, Group::LoadingArt].iter().fold(0, |m, g| m | g.bit()))
    }

    pub fn all() -> Self {
        Self(Group::ALL.iter().fold(0, |m, g| m | g.bit()))
    }

    pub fn without(self, g: Group) -> Self {
        Self(self.0 & !g.bit())
    }

    pub fn contains(self, g: Group) -> bool {
        self.0 & g.bit() != 0
    }

    pub fn names(self) -> Vec<&'static str> {
        Group::ALL.iter().filter(|g| self.contains(**g)).map(|g| g.name()).collect()
    }
}

/// Reads a list of group names. An unknown name is an error, and the caller then applies nothing.
pub fn parse_groups(list: &str) -> Result<GroupSet, String> {
    let mut set = 0;
    for word in list.split([',', ' ', ';']).map(str::trim).filter(|w| !w.is_empty()) {
        if word.eq_ignore_ascii_case("all") {
            set |= GroupSet::all().0;
        } else if let Some(g) = Group::ALL.iter().find(|g| g.name().eq_ignore_ascii_case(word)) {
            set |= g.bit();
        } else {
            return Err(format!("unknown wide-screen group `{word}`"));
        }
    }
    Ok(GroupSet(set))
}

/// What to apply.
#[derive(Clone, Debug)]
pub struct Options {
    /// The output size in pixels.
    pub output: (u32, u32),
    /// The UI plane's size; the output size when `None`.
    pub ui: Option<(u32, u32)>,
    /// Field of view multiplier for `Group::Fov`; 1.0 or `None` leaves it.
    pub fov_scale: Option<f64>,
    pub groups: GroupSet,
}

impl Options {
    pub fn new(output: (u32, u32)) -> Self {
        Self { output, ui: None, fov_scale: None, groups: GroupSet::standard() }
    }
}

/// Whether the output's shape is not 16:9 (more than half a percent away from it).
pub fn is_not_16_9((w, h): (u32, u32)) -> bool {
    let (a, b) = (u64::from(w) * 9, u64::from(h) * 16);
    h > 0 && a.abs_diff(b) * 200 > b
}

/// Whether the groups should run: `Auto` and an output that is not 16:9.
pub fn wanted(mode: Mode, output: (u32, u32)) -> bool {
    mode == Mode::Auto && is_not_16_9(output)
}

/// Why nothing may be written.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Refusal {
    /// Sites that could not be read.
    pub unreadable: Vec<usize>,
    /// Sites whose bytes are not the expected ones (another game version, or already edited).
    pub differing: Vec<usize>,
    /// Sites two edits both want (a fault in the tables, never a player's doing).
    pub overlapping: Vec<usize>,
}

impl Refusal {
    fn is_empty(&self) -> bool {
        self.unreadable.is_empty() && self.differing.is_empty() && self.overlapping.is_empty()
    }

    /// One line for the log.
    pub fn line(&self) -> String {
        let show = |v: &[usize]| {
            let mut s = v.iter().take(6).map(|a| format!("{a:#x}")).collect::<Vec<_>>().join(", ");
            if v.len() > 6 {
                s += &format!(" and {} more", v.len() - 6);
            }
            s
        };
        let mut parts = vec![];
        if !self.differing.is_empty() {
            parts.push(format!("bytes differ at {}", show(&self.differing)));
        }
        if !self.unreadable.is_empty() {
            parts.push(format!("cannot read {}", show(&self.unreadable)));
        }
        if !self.overlapping.is_empty() {
            parts.push(format!("edits overlap at {}", show(&self.overlapping)));
        }
        format!("wide-screen layout not applied: {}", parts.join("; "))
    }
}

/// The edits for `o`, all checked against the image through `read(rva, length)`. `Err` means write nothing.
pub fn plan(o: &Options, read: Read) -> Result<Vec<Patch>, Refusal> {
    let mut refusal = Refusal::default();
    let mut list: Vec<Patch> = Vec::new();
    let ui = o.ui.unwrap_or(o.output);
    let mut add = |site: Option<Vec<Patch>>, probe: usize| match site {
        Some(mut p) => list.append(&mut p),
        None => refusal.unreadable.push(probe),
    };
    if o.groups.contains(Group::Ui) {
        add(groups::ui(o.output, ui, read), 0x58048D8);
    }
    if o.groups.contains(Group::Aspect) {
        add(groups::aspect(o.output, read), 0x654FC80);
    }
    if o.groups.contains(Group::Fov) {
        if let Some(scale) = o.fov_scale.filter(|s| (s - 1.0).abs() > 1e-6) {
            add(groups::fov(scale, read), 0x416324C);
        }
    }
    if o.groups.contains(Group::Fit) {
        add(Some(groups::fit()), 0);
    }
    if o.groups.contains(Group::LoadingArt) {
        add(Some(groups::loading_art_group()), 0);
    }
    for (at, old, _) in &list {
        match read(*at, old.len()) {
            None => refusal.unreadable.push(*at),
            Some(cur) if cur != *old => refusal.differing.push(*at),
            Some(_) => {}
        }
    }
    let mut spans: Vec<(usize, usize)> = list.iter().map(|(at, old, _)| (*at, *at + old.len())).collect();
    spans.sort_unstable();
    for w in spans.windows(2) {
        if w[1].0 < w[0].1 {
            refusal.overlapping.push(w[1].0);
        }
    }
    if refusal.is_empty() { Ok(list) } else { Err(refusal) }
}

/// Writes the plan through `write(rva, expected, new)`. If a write fails, the ones already made are put back
/// (best effort) and the error is returned. Returns how many edits were made.
pub fn apply(plan: &[Patch], write: &mut dyn FnMut(usize, &[u8], &[u8]) -> Result<(), String>) -> Result<usize, String> {
    for (i, (at, old, new)) in plan.iter().enumerate() {
        if let Err(e) = write(*at, old, new) {
            for (at, old, new) in plan[..i].iter().rev() {
                let _ = write(*at, new, old);
            }
            return Err(format!("wide-screen layout: write at {at:#x} failed ({e}); earlier edits put back"));
        }
    }
    Ok(plan.len())
}

#[cfg(test)]
mod tests;
