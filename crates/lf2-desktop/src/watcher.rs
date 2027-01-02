//! Pure-Rust `notify` filesystem watcher for tick-boundary asset & Lua script hot-reloading.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};

#[cfg(not(target_os = "android"))]
type SystemWatcher = notify::RecommendedWatcher;
/// The files of an installed app do not change.
#[cfg(target_os = "android")]
type SystemWatcher = std::convert::Infallible;

#[cfg(any(test, not(target_os = "android")))]
const WATCHED_EXTENSIONS: &[&str] = &["lua", "dat", "txt", "bmp", "wav", "mp3", "json"];

/// Background hot-reload file watcher forwarding modified asset/script paths to the game loop.
pub struct HotReloadWatcher {
    _watcher: Option<SystemWatcher>,
    rx: Receiver<PathBuf>,
    watched_root: PathBuf,
}

impl HotReloadWatcher {
    /// Start watching `root` recursively. Fails gracefully into a no-op channel if `root` does
    /// not exist or OS watcher limits are reached.
    pub fn start(root: &Path) -> Self {
        let (tx, rx) = mpsc::channel::<PathBuf>();
        Self {
            _watcher: root.exists().then(|| watch(root, tx)).flatten(),
            rx,
            watched_root: root.to_path_buf(),
        }
    }

    pub fn is_active(&self) -> bool {
        self._watcher.is_some()
    }

    pub fn watched_root(&self) -> &Path {
        &self.watched_root
    }

    /// Non-blocking drain of deduplicated changed paths ready for tick-boundary hot-reload.
    pub fn drain_changes(&self) -> Vec<PathBuf> {
        let mut unique = BTreeSet::new();
        while let Ok(p) = self.rx.try_recv() {
            unique.insert(p);
        }
        unique.into_iter().collect()
    }
}

#[cfg(not(target_os = "android"))]
fn watch(root: &Path, changes: Sender<PathBuf>) -> Option<SystemWatcher> {
    use notify::{Event, EventKind, RecursiveMode, Watcher};

    let mut watcher = notify::recommended_watcher(move |res: notify::Result<Event>| {
        let Ok(event) = res else { return };
        if !matches!(event.kind, EventKind::Modify(_) | EventKind::Create(_)) {
            return;
        }
        for path in event.paths {
            if is_watched_asset(&path) {
                let _ = changes.send(path);
            }
        }
    })
    .ok()?;
    watcher.watch(root, RecursiveMode::Recursive).ok()?;
    Some(watcher)
}

#[cfg(target_os = "android")]
fn watch(_root: &Path, _changes: Sender<PathBuf>) -> Option<SystemWatcher> {
    None
}

#[cfg(any(test, not(target_os = "android")))]
fn is_watched_asset(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|ext| WATCHED_EXTENSIONS.contains(&ext.to_ascii_lowercase().as_str()))
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_watched_asset_extensions() {
        assert!(is_watched_asset(Path::new("scripts/shadow_blade.lua")));
        assert!(is_watched_asset(Path::new("data/Kate.DAT")));
        assert!(is_watched_asset(Path::new("sprite/sys/davis_0.bmp")));
        assert!(!is_watched_asset(Path::new("Thumbs.db")));
        assert!(!is_watched_asset(Path::new("notes.tmp")));
    }

    #[test]
    fn gracefully_handles_missing_directory() {
        let watcher = HotReloadWatcher::start(Path::new("/nonexistent/lf2/assets/dir"));
        assert!(!watcher.is_active());
        assert!(watcher.drain_changes().is_empty());
    }
}
