//! The pipelines that took a second or more to make, noted beside the blobs
//! in [`FILE`] and made ahead of the other listed ones at the next start
//! (after Kelvaroq 0.4.6's `pipeline/make/slow.rs`, GPL-3.0-or-later): where
//! their blobs are of no more use (a new driver, a new translator) the
//! longest compiles begin first, at the menu, with every worker there, not
//! last or in the world. `LARP_PIPELINE_SLOW_FIRST=0`: in the list's order.

use std::collections::HashSet;
use std::io::Write;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

const FILE: &str = "slow-keys.txt";
const SLOW: Duration = Duration::from_secs(1);

fn read(text: &str) -> HashSet<String> {
    text.lines().filter_map(|l| l.split_ascii_whitespace().next()).filter(|k| k.len() == 32).map(str::to_owned).collect()
}

/// The keys earlier runs noted.
fn known() -> &'static HashSet<String> {
    static KNOWN: OnceLock<HashSet<String>> = OnceLock::new();
    KNOWN.get_or_init(|| {
        let keys = super::blobs::dir()
            .and_then(|d| std::fs::read_to_string(d.join(FILE)).ok())
            .map_or_else(HashSet::new, |t| read(&t));
        if !keys.is_empty() {
            tracing::info!(
                noted = keys.len(),
                "pipelines: those an earlier run took a second or more to make are made first (LARP_PIPELINE_SLOW_FIRST)"
            );
        }
        keys
    })
}

/// Whether the pipeline with `key` goes ahead of the queued ones.
pub(super) fn first(key: &str) -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("LARP_PIPELINE_SLOW_FIRST").map_or(true, |v| v.trim() != "0")) && known().contains(key)
}

/// The host made the pipeline with `key` in `took`.
pub(super) fn made(key: &str, took: Duration) {
    if took < SLOW || known().contains(key) {
        return;
    }
    static NOTED: Mutex<Option<HashSet<String>>> = Mutex::new(None);
    let mut noted = NOTED.lock().unwrap_or_else(|e| e.into_inner());
    if !noted.get_or_insert_with(HashSet::new).insert(key.to_owned()) {
        return;
    }
    let Some(dir) = super::blobs::dir() else { return };
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(dir.join(FILE)) {
        let _ = writeln!(f, "{key} {}", took.as_millis());
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn whole_keys_are_read_and_a_line_cut_short_is_not() {
        let a = "0123456789abcdef0123456789abcdef";
        let keys = super::read(&format!("{a} 1500\n\n{a} 2000\n0123"));
        assert_eq!(keys.into_iter().collect::<Vec<_>>(), [a]);
    }
}
