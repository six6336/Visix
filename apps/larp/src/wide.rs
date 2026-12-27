//! Screens taller than 16:9 (16:10): runs `larp-wide`'s checked plan on the mapped image once, after the output
//! profile and before any title thread starts. Every expected byte of every wanted group is checked first; one
//! difference means no edit and one log line. `LARP_WIDE_LAYOUT=original` leaves the title's own.
//!
//! From Beer 0.15.5 (Beer-XOF, GPL-3.0-or-later). Wider screens (21:9, 32:9) keep the way they had here.
use larp_wide::{Group, GroupSet, Mode, Options};

fn mode() -> Mode {
    std::env::var("LARP_WIDE_LAYOUT").ok().and_then(|v| Mode::from_token(&v)).unwrap_or(Mode::Auto)
}

/// Whether the title's interface takes the shape of the whole output.
pub fn fills(output: (u32, u32)) -> bool {
    larp_wide::wanted(mode(), output) && u64::from(output.0) * 9 < u64::from(output.1) * 16
}

/// `LARP_WIDE_LAYOUT` (original or auto); `LARP_WIDE_GROUPS` (names, for finding faults).
pub fn install(base: usize, image_size: usize, hash: &str, output: (u32, u32), ui: (u32, u32)) {
    if !fills(output) {
        return;
    }
    if hash != crate::hooks::RETAIL_BUILD {
        tracing::warn!("wide-screen layout not applied: unsupported game version");
        println!("wide-screen    not applied: unsupported game version");
        return;
    }
    let groups = match std::env::var(larp_wide::ENV_GROUPS) {
        Ok(list) => match larp_wide::parse_groups(&list) {
            Ok(groups) => groups,
            Err(why) => {
                tracing::warn!("wide-screen layout not applied: {why}");
                println!("wide-screen    not applied: {why}");
                return;
            }
        },
        // The title's own way with the loading art is the better one here: it fills the output.
        Err(_) => GroupSet::standard().without(Group::LoadingArt),
    };
    let mut options = Options::new(output);
    options.ui = Some(ui);
    options.groups = groups;
    // SAFETY: the image is mapped for the whole run and no title thread has started; a read past its size is refused.
    let read = |rva: usize, n: usize| -> Option<Vec<u8>> {
        (rva.checked_add(n)? <= image_size).then(|| unsafe { std::slice::from_raw_parts((base + rva) as *const u8, n).to_vec() })
    };
    let plan = match larp_wide::plan(&options, &read) {
        Ok(plan) => plan,
        Err(refusal) => {
            tracing::warn!("{}", refusal.line());
            println!("wide-screen    {}", refusal.line());
            return;
        }
    };
    // SAFETY: every expected byte was just checked; `patch` checks them again as it writes.
    let mut write = |rva: usize, old: &[u8], new: &[u8]| unsafe { larp_loader::patch(base + rva, old, new) }.map_err(|e| e.to_string());
    match larp_wide::apply(&plan, &mut write) {
        Ok(n) => {
            tracing::info!(edits = n, groups = ?options.groups.names(), "wide-screen layout applied");
            println!("wide-screen    layout applied ({n} edits: {})", options.groups.names().join(", "));
        }
        Err(why) => {
            tracing::warn!("{why}");
            println!("wide-screen    {why}");
        }
    }
}
