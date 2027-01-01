//! Where files from other players stay, so that they have to come only once.
//!
//! The folder is laid out like `dist/`:
//!
//! ```text
//! cas/                      the files, for everything below. Each is called after its SHA-256
//! manifests/<edition>.json  an edition that is there as a whole
//! guests/<edition>.json     which of its files other editions need
//! guest-only/manifests/…    the same for editions of which only those files came
//! guest-only/guests/…
//! ```
//!
//! A manifest is written once all of its files are there. Files that came before that are found again
//! under their names, so nothing else has to be remembered when the connection breaks.

use std::collections::HashSet;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use crate::error::StreamError;
use crate::security::verify_sha256;
use crate::share::{GuestList, ShareSet, SharedFile, SharedManifest, MAX_MANIFEST_BYTES};

/// See the [module](self). Nothing is created before there is something to keep.
#[derive(Clone, Debug)]
pub struct BorrowedStore {
    root: PathBuf,
}

/// What belongs to a [`ShareSet`].
#[derive(Clone, Debug, PartialEq)]
pub struct Borrowed {
    pub manifest: SharedManifest,
    /// Always there for [`ShareSet::Guest`].
    pub guests: Option<GuestList>,
}

impl BorrowedStore {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn path_of(&self, file: &SharedFile) -> PathBuf {
        self.root.join("cas").join(&file.name)
    }

    fn folder(&self, guest_only: bool, inner: &str) -> PathBuf {
        let root = if guest_only {
            self.root.join("guest-only")
        } else {
            self.root.clone()
        };
        root.join(inner)
    }

    /// Where the manifest of `set` is, or with `guests` the list of files for other editions.
    fn json_path(&self, set: &ShareSet, inner: &str) -> PathBuf {
        let guest_only = matches!(set, ShareSet::Guest(_));
        let name = format!("{}.json", set.edition());
        self.folder(guest_only, inner).join(name)
    }

    /// Everything that has a manifest, sorted by name.
    fn listed(&self, guest_only: bool) -> Vec<ShareSet> {
        let entries = fs::read_dir(self.folder(guest_only, "manifests"));
        let names = entries.into_iter().flatten().flatten();
        let names = names.filter_map(|entry| entry.file_name().into_string().ok());
        let sets = names.filter_map(|name| {
            let edition = name.strip_suffix(".json")?;
            let prefix = if guest_only { "guest:" } else { "" };
            format!("{prefix}{edition}").parse().ok()
        });
        let mut sets: Vec<ShareSet> = sets.collect();
        sets.sort();
        sets
    }

    /// Reads `file`, if it is there and undamaged.
    pub fn read(&self, file: &SharedFile) -> Option<Vec<u8>> {
        let bytes = read_at_most(&self.path_of(file), file.packed)?;
        (bytes.len() == file.packed && verify_sha256(&bytes, &file.sha256).is_ok()).then_some(bytes)
    }

    /// Those of `files` that have to come yet. Of files with the same content there is one.
    pub fn missing<'a>(&self, files: &'a [SharedFile]) -> Vec<&'a SharedFile> {
        let mut seen = HashSet::new();
        let different = files.iter().filter(|file| seen.insert(&file.name));
        different.filter(|file| self.read(file).is_none()).collect()
    }

    /// Keeps `bytes`, which are said to be `file`. They are checked before anything is written.
    pub fn put(&self, file: &SharedFile, bytes: &[u8]) -> Result<(), StreamError> {
        file.check(bytes)?;
        if bytes.len() != file.packed {
            return Err(StreamError::Codec(format!(
                "{} has a wrong length",
                file.name
            )));
        }
        write(&self.path_of(file), bytes)
    }

    /// Notes that all of `set` is there. It takes the place of what was there under that name.
    ///
    /// # Errors
    /// If a file of `manifest` is missing or damaged, and if the disk does not take it.
    pub fn finish(&self, set: &ShareSet, new: &Borrowed) -> Result<(), StreamError> {
        let manifest = &new.manifest;
        if manifest.edition() != set.edition()
            || (new.guests.is_none() && matches!(set, ShareSet::Guest(_)))
        {
            return Err(StreamError::Json(format!("this is not {set}")));
        }
        if let Some(file) = self.missing(manifest.files()).first() {
            return Err(StreamError::Io(format!("{} is missing", file.path)));
        }
        let old = self.manifest_of(set);
        let list = self.json_path(set, "guests");
        match &new.guests {
            Some(guests) => write(&list, guests.to_json().as_bytes())?,
            None if list.exists() => fs::remove_file(&list).map_err(|err| failed(&list, &err))?,
            None => {}
        }
        write(
            &self.json_path(set, "manifests"),
            manifest.to_json().as_bytes(),
        )?;
        if let Some(old) = old {
            self.drop_files_of(&old);
        }
        Ok(())
    }

    /// What is there of `set`, if it is complete. An edition can stand in for its own guests.
    pub fn open(&self, set: &ShareSet) -> Option<Borrowed> {
        let manifest = self.manifest_of(set);
        let found = manifest.and_then(|manifest| {
            let text = read_at_most(&self.json_path(set, "guests"), MAX_MANIFEST_BYTES);
            let guests = text.and_then(|text| GuestList::read(&text, &manifest).ok());
            let as_long = |file: &SharedFile| {
                let found = fs::metadata(self.path_of(file));
                found.is_ok_and(|found| found.len() == file.packed as u64)
            };
            let complete = manifest.files().iter().all(as_long);
            complete.then_some(Borrowed { manifest, guests })
        });
        match set {
            ShareSet::Edition(_) => found,
            ShareSet::Guest(edition) => {
                found.filter(|found| found.guests.is_some()).or_else(|| {
                    let whole = self.open(&ShareSet::Edition(edition.clone()))?;
                    let guests = whole.guests?;
                    Some(Borrowed {
                        manifest: whole.manifest.for_guest(&guests),
                        guests: Some(guests),
                    })
                })
            }
        }
    }

    /// All that is complete. Editions that can stand in for their guests are not named twice.
    pub fn sets(&self) -> Vec<ShareSet> {
        let whole = self.listed(false).into_iter();
        let whole = whole.filter(|set| self.open(set).is_some());
        let parts = self.listed(true).into_iter().filter(|set| {
            let whole = self.open(&ShareSet::Edition(set.edition().to_owned()));
            whole.is_none_or(|whole| whole.guests.is_none()) && self.open(set).is_some()
        });
        whole.chain(parts).collect()
    }

    fn manifest_of(&self, set: &ShareSet) -> Option<SharedManifest> {
        let text = read_at_most(&self.json_path(set, "manifests"), MAX_MANIFEST_BYTES)?;
        SharedManifest::from_peer(&text, set.edition()).ok()
    }

    /// Removes the files of a manifest that is gone, unless another one names them as well.
    fn drop_files_of(&self, old: &SharedManifest) {
        let all = self.listed(false).into_iter().chain(self.listed(true));
        let manifests: Vec<_> = all.filter_map(|set| self.manifest_of(&set)).collect();
        let files = manifests.iter().flat_map(|manifest| manifest.files());
        let needed: HashSet<&str> = files.map(|file| file.name.as_str()).collect();
        for file in old.files() {
            if !needed.contains(file.name.as_str()) {
                // Whatever stays only takes up space.
                let _ = fs::remove_file(self.path_of(file));
            }
        }
    }
}

fn failed(path: &Path, err: &std::io::Error) -> StreamError {
    StreamError::Io(format!("{}: {err}", path.display()))
}

/// Reads a file that should have `most` bytes at most. There is nothing if it is longer.
fn read_at_most(path: &Path, most: usize) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    let file = fs::File::open(path).ok()?;
    file.take(most as u64 + 1).read_to_end(&mut bytes).ok()?;
    (bytes.len() <= most).then_some(bytes)
}

/// Writes a file in one step: nobody sees half of it, not even another copy of the game that gets the
/// same file at the same time.
fn write(path: &Path, bytes: &[u8]) -> Result<(), StreamError> {
    static COUNT: AtomicU32 = AtomicU32::new(0);
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder).map_err(|err| failed(folder, &err))?;
    }
    let unique = format!(
        "{}-{}",
        std::process::id(),
        COUNT.fetch_add(1, Ordering::Relaxed)
    );
    let new = path.with_extension(format!("{unique}.new"));
    let done = fs::write(&new, bytes).and_then(|()| fs::rename(&new, path));
    done.map_err(|err| {
        let _ = fs::remove_file(&new);
        failed(path, &err)
    })
}
