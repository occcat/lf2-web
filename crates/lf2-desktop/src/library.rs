//! Where the files of the editions are. Those in the player's own folder come first, then those that
//! other players gave in an online room.
//!
//! The player's folder has one of two forms:
//! 1. `manifests/<edition>.json` -> `cas/*`, as `tools/build_assets.py` writes them, there or in
//!    `dist/` below it. `guests/<edition>.json` names the files that the fighters of that edition
//!    need in others.
//! 2. The files of the game itself: `data/data.txt`, `bg/`, `sprite/`. They do not say which edition
//!    they are, so they count as the one that the game was started with. Guests are in
//!    `guest/<edition>/`.

use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use lf2_core::constants::Edition;
use lf2_core::vfs::{to_lower_posix_path, MemoryVfs};
use lf2_data::guest_path;
use lf2_stream::{Borrowed, BorrowedStore, GuestList, ShareSet, SharedFile, SharedManifest};
use serde_json::Value;

use crate::app_host::is_engine_asset_ext;

/// Who plays along with an edition unless the player says otherwise, as on the web page.
pub(crate) fn usual_guest(edition: Edition) -> Option<Edition> {
    match edition {
        Edition::Vanilla => None,
        Edition::Kate1 | Edition::Kate2 | Edition::Kate3 => Some(Edition::Ntsd),
        Edition::Ntsd => Some(Edition::Kate3),
    }
}

/// Where the files from other players stay, unless the system does not name a place for this user.
pub fn default_borrowed_dir() -> Option<PathBuf> {
    borrowed_dir_for(std::env::consts::OS, |name| std::env::var_os(name))
}

fn borrowed_dir_for(os: &str, var: impl Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    // A relative path would depend on where the game was started.
    let dir = |name| var(name).map(PathBuf::from).filter(|dir| dir.is_absolute());
    let base = match os {
        // Not the folder that follows the user to other computers: this can be 100 MB.
        "windows" => dir("LOCALAPPDATA"),
        "macos" => dir("HOME").map(|home| home.join("Library/Application Support")),
        _ => dir("XDG_DATA_HOME").or_else(|| dir("HOME").map(|home| home.join(".local/share"))),
    };
    base.map(|base| base.join("lf2-desktop").join("borrowed"))
}

/// The files of a whole edition, once they are mounted.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Found {
    /// None if the edition is not there.
    pub files: usize,
    /// They came from other players.
    pub borrowed: bool,
}

/// Sets of files from other players, with what belongs to them.
pub(crate) type Parts = Arc<Vec<(ShareSet, Borrowed)>>;

/// Whether the game cannot run without the file at `path`. Any other one may come later.
pub(crate) fn is_game_data(path: &str) -> bool {
    matches!(path.rsplit_once('.'), Some((_, "dat" | "txt")))
}

/// The files of `parts` and where the engine looks for them, in lower case.
pub(crate) fn places(
    parts: &[(ShareSet, Borrowed)],
) -> impl Iterator<Item = (String, &SharedFile)> {
    parts.iter().flat_map(|(set, content)| {
        let guest = match set {
            ShareSet::Edition(_) => None,
            ShareSet::Guest(guest) => Edition::from_key(guest),
        };
        content.manifest.files().iter().map(move |file| {
            let path = match guest {
                Some(guest) => guest_path(guest, &file.path),
                None => file.path.clone(),
            };
            (to_lower_posix_path(&path), file)
        })
    })
}

/// See the [module](self).
#[derive(Clone, Debug)]
pub struct Library {
    own: PathBuf,
    start: Edition,
    borrowed: Option<BorrowedStore>,
    /// What is still coming from the others in a room. Its game data are in the folder for that,
    /// and whatever else is there by now.
    incoming: Option<Parts>,
}

impl Library {
    /// `own` is the player's folder, `start` the edition that the game was started with, and
    /// `borrowed` the folder for files from other players, if they are to be used.
    pub fn new(own: PathBuf, start: Edition, borrowed: Option<PathBuf>) -> Self {
        let borrowed = borrowed.map(BorrowedStore::new);
        Self {
            own,
            start,
            borrowed,
            incoming: None,
        }
    }

    pub fn own(&self) -> &Path {
        &self.own
    }

    pub fn start(&self) -> Edition {
        self.start
    }

    /// Whether the player's folder has the files of the game itself in it.
    fn is_raw(&self) -> bool {
        self.own.join("data").join("data.txt").is_file()
    }

    /// Whether `set` is there, as far as that can be told without reading its files.
    pub fn has(&self, set: &ShareSet) -> bool {
        let borrowed = self.borrowed.as_ref();
        self.owns(set)
            || self.incoming(set).is_some()
            || borrowed.is_some_and(|store| store.open(set).is_some())
    }

    /// Lets `parts` be mounted before all of their files are there.
    pub(crate) fn set_incoming(&mut self, parts: Option<Parts>) {
        self.incoming = parts;
    }

    /// Forgets those that nobody waits for any more, and returns them.
    pub(crate) fn drop_incoming(&mut self, is_over: impl Fn(&ShareSet) -> bool) -> Vec<ShareSet> {
        let sets = self.incoming_sets();
        let (over, rest): (Vec<_>, Vec<_>) = sets.into_iter().partition(is_over);
        if !over.is_empty() {
            let parts = self.incoming.take().unwrap_or_default();
            let parts = parts.iter().filter(|(set, _)| rest.contains(set));
            let parts: Vec<_> = parts.cloned().collect();
            self.incoming = (!parts.is_empty()).then(|| Arc::new(parts));
        }
        over
    }

    /// The sets that are still coming.
    pub(crate) fn incoming_sets(&self) -> Vec<ShareSet> {
        let parts = self.incoming.iter().flat_map(|parts| parts.iter());
        parts.map(|(set, _)| set.clone()).collect()
    }

    /// Where the files of these sets belong, one path per line.
    pub(crate) fn incoming_paths(&self) -> String {
        let parts = self.incoming.iter().flat_map(|parts| places(parts));
        let paths: Vec<String> = parts.map(|(path, _)| path).collect();
        paths.join("\n")
    }

    fn incoming(&self, set: &ShareSet) -> Option<&Borrowed> {
        let mut parts = self.incoming.iter().flat_map(|parts| parts.iter());
        parts
            .find(|(part, _)| part == set)
            .map(|(_, content)| content)
    }

    /// The guests that play along with the first edition if nobody names any.
    pub fn usual_guests(&self) -> Vec<Edition> {
        let usual = usual_guest(self.start).into_iter();
        let is_here = |guest: &Edition| self.has(&ShareSet::Guest(guest.as_str().into()));
        usual.filter(is_here).collect()
    }

    /// Where files from other players stay.
    pub fn borrowed(&self) -> Option<&BorrowedStore> {
        self.borrowed.as_ref()
    }

    /// The files of the player's folder by their SHA-256, and where they are.
    pub(crate) fn own_files(&self) -> HashMap<String, (SharedFile, BorrowedStore)> {
        let editions = Edition::ALL.into_iter().filter_map(|edition| {
            let set = ShareSet::Edition(edition.as_str().into());
            self.open_own(&set)
        });
        let files = editions.flat_map(|(found, store)| {
            let files = found.manifest.files().to_vec().into_iter();
            files.map(move |file| (file.sha256.clone(), (file, store.clone())))
        });
        files.collect()
    }

    /// Whether `set` comes from the player's folder, if it is there at all.
    pub(crate) fn owns(&self, set: &ShareSet) -> bool {
        let Some(edition) = Edition::from_key(set.edition()) else {
            return false;
        };
        let packed = find_manifest(&self.own, edition);
        match (set, packed) {
            (ShareSet::Edition(_), packed) => {
                packed.is_some() || (edition == self.start && self.is_raw())
            }
            (ShareSet::Guest(_), Some((dist, _))) => guest_list(&dist, edition).is_file(),
            (ShareSet::Guest(_), None) => {
                let table = guest_path(edition, "data/data.txt");
                self.own.join(table).is_file()
            }
        }
    }

    /// Mounts all files of `edition`.
    pub fn mount(&self, edition: Edition, vfs: &mut MemoryVfs) -> Result<Found, String> {
        let files = if let Some((dist, manifest)) = find_manifest(&self.own, edition) {
            mount_cas_manifest(&dist, &manifest, vfs, |path| Some(path.to_owned()))?
        } else if edition == self.start && self.is_raw() {
            mount_raw_directory(&self.own, "", vfs)
        } else {
            0
        };
        if files > 0 {
            return Ok(Found {
                files,
                borrowed: false,
            });
        }
        let set = ShareSet::Edition(edition.as_str().into());
        let files = self.mount_borrowed(&set, vfs, str::to_owned).unwrap_or(0);
        Ok(Found {
            files,
            borrowed: files > 0,
        })
    }

    /// Mounts the files that the fighters of `guest` need where the engine looks for them, and
    /// returns how many more there are now. They all have to be there, or somebody would be
    /// invisible in the middle of a match.
    pub fn mount_guest(&self, guest: Edition, vfs: &mut MemoryVfs) -> Result<usize, String> {
        let problem = match mount_own_guest(&self.own, guest, vfs) {
            Ok(files) => return Ok(files),
            Err(problem) => problem,
        };
        let set = ShareSet::Guest(guest.as_str().into());
        let files = self.mount_borrowed(&set, vfs, |path| guest_path(guest, path));
        files.ok_or(problem)
    }

    /// Mounts what came from other players. A damaged file is as bad as a missing one: then there is
    /// nothing at all, unless it is one that may still come.
    fn mount_borrowed(
        &self,
        set: &ShareSet,
        vfs: &mut MemoryVfs,
        place: impl Fn(&str) -> String,
    ) -> Option<usize> {
        let store = self.borrowed.as_ref()?;
        let incoming = self.incoming(set);
        let found = incoming.cloned().or_else(|| store.open(set))?;
        let files = found.manifest.files().iter().filter_map(|file| {
            let bytes = store.read(file);
            let may_come = incoming.is_some() && !is_game_data(&file.path);
            (bytes.is_some() || !may_come).then(|| Some((&file.path, bytes?)))
        });
        let Some(files) = files.collect::<Option<Vec<_>>>() else {
            eprintln!("[lf2-desktop] the borrowed files of {set} are damaged");
            return None;
        };
        let count = files.len();
        for (path, bytes) in files {
            vfs.write_file(&place(path), bytes);
        }
        Some(count)
    }

    /// What other players can have from here. The files of the game itself are not among it: nothing
    /// says what they are.
    pub fn lends(&self) -> Vec<ShareSet> {
        let own = Edition::ALL.into_iter().filter_map(|edition| {
            let set = ShareSet::Edition(edition.as_str().into());
            self.open_own(&set).map(|(found, _)| (set, found.guests))
        });
        let own: Vec<_> = own.collect();
        let borrowed = self.borrowed.iter().flat_map(BorrowedStore::sets);
        // An edition stands in for its guests, if it has the list of them.
        let borrowed = borrowed.filter(|set| {
            let same = own.iter().find(|(own, _)| own.edition() == set.edition());
            match set {
                ShareSet::Edition(_) => same.is_none(),
                ShareSet::Guest(_) => same.is_none_or(|(_, guests)| guests.is_none()),
            }
        });
        let borrowed: Vec<_> = borrowed.collect();
        own.into_iter()
            .map(|(set, _)| set)
            .chain(borrowed)
            .collect()
    }

    /// What is there of `set` in a form that can be handed over, and where its files are.
    pub fn open(&self, set: &ShareSet) -> Option<(Borrowed, BorrowedStore)> {
        self.open_own(set).or_else(|| {
            let store = self.borrowed.as_ref()?;
            Some((store.open(set)?, store.clone()))
        })
    }

    fn open_own(&self, set: &ShareSet) -> Option<(Borrowed, BorrowedStore)> {
        let edition = Edition::from_key(set.edition())?;
        let (dist, manifest) = find_manifest(&self.own, edition)?;
        let manifest = SharedManifest::from_own(&fs::read(manifest).ok()?, edition.as_str());
        let manifest = manifest
            .map_err(|err| eprintln!("[lf2-desktop] nobody can have these files: {err}"))
            .ok()?;
        let list = fs::read(guest_list(&dist, edition)).ok();
        let guests = list.and_then(|list| GuestList::read(&list, &manifest).ok());
        let manifest = match (set, &guests) {
            (ShareSet::Edition(_), _) => manifest,
            (ShareSet::Guest(_), Some(guests)) => manifest.for_guest(guests),
            (ShareSet::Guest(_), None) => return None,
        };
        // The store is laid out in the same way.
        Some((Borrowed { manifest, guests }, BorrowedStore::new(dist)))
    }
}

/// Where a folder with manifests names the files that the fighters of `guest` need.
fn guest_list(dist: &Path, guest: Edition) -> PathBuf {
    dist.join("guests").join(format!("{}.json", guest.as_str()))
}

fn mount_own_guest(own: &Path, guest: Edition, vfs: &mut MemoryVfs) -> Result<usize, String> {
    let name = guest.as_str();
    let Some((dist, manifest)) = find_manifest(own, guest) else {
        // With the files of the game itself, those of its guests were mounted as well.
        let table = guest_path(guest, "data/data.txt");
        if vfs.exists(&table) {
            return Ok(0);
        }
        if own.join(&table).is_file() {
            return Ok(mount_raw_directory(own, &guest_path(guest, ""), vfs));
        }
        let dir = own.display();
        return Err(format!(
            "no files of the guest {name}: {dir} has neither manifests/{name}.json nor {table}"
        ));
    };
    let list = guest_list(&dist, guest);
    let failed = |err: &dyn std::fmt::Display| {
        let list = list.display();
        format!("read {list}: {err}. Make it with  python tools/build_assets.py --guests-only")
    };
    let text = fs::read_to_string(&list).map_err(|err| failed(&err))?;
    let content: Value = serde_json::from_str(&text).map_err(|err| failed(&err))?;
    let paths = content["paths"].as_array().into_iter().flatten();
    let paths: HashSet<&str> = paths.filter_map(Value::as_str).collect();
    if paths.is_empty() {
        return Err(failed(&"it names no files"));
    }
    let count = mount_cas_manifest(&dist, &manifest, vfs, |path| {
        paths.contains(path).then(|| guest_path(guest, path))
    })?;
    if count < paths.len() {
        let missing = paths.len() - count;
        return Err(format!(
            "{missing} files of the guest {name} are missing from {}. \
             Make them again with  python tools/build_assets.py",
            dist.display()
        ));
    }
    Ok(count)
}

/// Finds the manifest of `edition` in `assets_dir` or in `dist/` below it. Returns the folder with
/// `manifests/` and `cas/`, and the manifest itself.
pub(crate) fn find_manifest(assets_dir: &Path, edition: Edition) -> Option<(PathBuf, PathBuf)> {
    [assets_dir.to_path_buf(), assets_dir.join("dist")]
        .into_iter()
        .map(|dist| {
            let name = format!("{}.json", edition.as_str());
            let manifest = dist.join("manifests").join(name);
            (dist, manifest)
        })
        .find(|(_, manifest)| manifest.is_file())
}

/// Mounts the files of a manifest under the names that `place` gives them, and leaves those out for
/// which it has none.
fn mount_cas_manifest(
    dist_root: &Path,
    manifest_path: &Path,
    vfs: &mut MemoryVfs,
    place: impl Fn(&str) -> Option<String>,
) -> Result<usize, String> {
    let text = fs::read_to_string(manifest_path)
        .map_err(|e| format!("read {}: {e}", manifest_path.display()))?;
    let Some(files_pos) = text.find("\"files\"") else {
        return Err(format!(
            "manifest {} missing \"files\" object",
            manifest_path.display()
        ));
    };
    let bytes = &text.as_bytes()[files_pos..];
    let mut i = 0usize;
    let mut current_key: Option<String> = None;
    let mut count = 0usize;

    while i < bytes.len() {
        if bytes[i] == b'"' {
            i += 1;
            let mut s = String::new();
            while i < bytes.len() && bytes[i] != b'"' {
                if bytes[i] == b'\\' && i + 1 < bytes.len() {
                    i += 1;
                }
                s.push(bytes[i] as char);
                i += 1;
            }
            i += 1;
            while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            if i < bytes.len() && bytes[i] == b':' {
                i += 1;
                while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                    i += 1;
                }
                if i < bytes.len() && bytes[i] == b'{' {
                    if s != "files" {
                        current_key = Some(s);
                    }
                } else if s == "url" && i < bytes.len() && bytes[i] == b'"' {
                    i += 1;
                    let mut url = String::new();
                    while i < bytes.len() && bytes[i] != b'"' {
                        if bytes[i] == b'\\' && i + 1 < bytes.len() {
                            i += 1;
                        }
                        url.push(bytes[i] as char);
                        i += 1;
                    }
                    i += 1;
                    if let Some(ref logical) = current_key {
                        let lower = logical.to_ascii_lowercase();
                        if is_engine_asset_ext(&lower) && !logical.split('/').any(|seg| seg == "..")
                        {
                            if let Some(path) = place(logical) {
                                if let Ok(raw) = fs::read(dist_root.join(&url)) {
                                    vfs.write_file(&path, raw);
                                    count += 1;
                                }
                            }
                        }
                    }
                }
            }
        } else {
            i += 1;
        }
    }

    Ok(count)
}

/// Mounts what is in `folder` of `root` and below it, under the names that it has in `root`.
fn mount_raw_directory(root: &Path, folder: &str, vfs: &mut MemoryVfs) -> usize {
    let mut count = 0usize;
    let mut stack = vec![root.join(folder)];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
                if matches!(
                    name.as_str(),
                    ".git" | "target" | ".worktree" | "node_modules"
                ) {
                    continue;
                }
                stack.push(path);
            } else if path.is_file() {
                let Ok(rel) = path.strip_prefix(root) else {
                    continue;
                };
                let rel_str = rel.to_string_lossy().replace('\\', "/");
                let lower = rel_str.to_ascii_lowercase();
                if is_engine_asset_ext(&lower) {
                    if let Ok(raw) = fs::read(&path) {
                        vfs.write_file(&rel_str, raw);
                        count += 1;
                    }
                }
            }
        }
    }
    count
}

#[cfg(test)]
pub(crate) mod tests {
    use std::io::Write;

    use lf2_data::encrypt_dat;
    use lf2_render::encode_bmp_24bpp_dims;
    use lf2_stream::sha256_hex;
    use lf2_testkit::synthetic::synthetic_vfs;
    use serde_json::{json, Map};

    use super::*;

    /// The pictures and sounds of the editions: what the page of a room shows, what every match uses,
    /// and what nobody asks for.
    pub(crate) const LATE_FILES: [&str; 3] =
        ["data/ui/charmenu.bmp", "data/001.wav", "sprite/extra.bmp"];

    fn sound() -> Vec<u8> {
        let mut wav = b"RIFF\x28\x10\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0".to_vec();
        wav.extend(22050u32.to_le_bytes());
        wav.extend(44100u32.to_le_bytes());
        wav.extend(b"\x02\0\x10\0data\x04\x10\0\0");
        wav.resize(wav.len() + 4100, 1);
        wav
    }

    /// Writes `editions` below `dir` as `tools/build_assets.py` does, each with the list of what its
    /// fighters need in others. `weapon_hp` makes different game data of them.
    pub(crate) fn write_packed(dir: &Path, editions: &[&str], weapon_hp: u32) {
        let mut vfs = synthetic_vfs();
        let text = format!("<bmp_begin>\nname: Item\nweapon_hp: {weapon_hp}\n<bmp_end>\n");
        vfs.write_file("data/hoe.dat", encrypt_dat(text.as_bytes()));
        for (path, width) in LATE_FILES.into_iter().zip([8, 0, 16]) {
            let pixels = vec![100; width as usize * 8 * 4];
            let bytes = match width {
                0 => sound(),
                _ => encode_bmp_24bpp_dims(width, 8, &pixels).unwrap(),
            };
            vfs.write_file(path, bytes);
        }
        for folder in ["cas", "manifests", "guests"] {
            fs::create_dir_all(dir.join(folder)).unwrap();
        }
        let mut files = Map::new();
        for (path, bytes) in vfs.iter() {
            let (sha256, kind) = (sha256_hex(bytes), &path[path.len() - 3..]);
            let url = format!("cas/{}.{kind}", &sha256[..16]);
            fs::write(dir.join(&url), bytes).unwrap();
            let size = bytes.len();
            let info = json!({"url": url, "size": size, "compressedSize": size, "sha256": sha256});
            files.insert(path.to_owned(), info);
        }
        // Arenas are for hosts only.
        let paths: Vec<&String> = files
            .keys()
            .filter(|path| !path.starts_with("bg/"))
            .collect();
        for edition in editions {
            let family = if edition.starts_with("ver") {
                "kate"
            } else {
                edition
            };
            let list = json!({"edition": edition, "family": family, "paths": paths});
            let manifest = json!({"edition": edition, "family": family, "files": files});
            let name = format!("{edition}.json");
            fs::write(dir.join("guests").join(&name), list.to_string()).unwrap();
            fs::write(dir.join("manifests").join(&name), manifest.to_string()).unwrap();
        }
    }

    fn sets(names: &[&str]) -> Vec<ShareSet> {
        names.iter().map(|name| name.parse().unwrap()).collect()
    }

    /// Hands `set` from one library to the folder of another, as an online room does.
    pub(crate) fn lend(from: &Library, set: &str, folder: &Path) {
        let set: ShareSet = set.parse().unwrap();
        let (found, theirs) = from.open(&set).unwrap();
        let manifest = found.manifest.to_json();
        let manifest = SharedManifest::from_peer(manifest.as_bytes(), set.edition()).unwrap();
        let ours = BorrowedStore::new(folder);
        for (their, our) in found.manifest.files().iter().zip(manifest.files()) {
            ours.put(our, &theirs.read(their).unwrap()).unwrap();
        }
        let guests = found.guests;
        ours.finish(&set, &Borrowed { manifest, guests }).unwrap();
    }

    #[test]
    fn what_is_still_coming_is_there_for_the_game_and_not_for_others() {
        let root = std::env::temp_dir().join(format!("lf2_coming_{}", std::process::id()));
        write_packed(&root.join("theirs"), &["ver3"], 2);
        let theirs = Library::new(root.join("theirs"), Edition::Vanilla, None);
        let borrowed = root.join("borrowed");
        let store = BorrowedStore::new(&borrowed);
        let mut library = Library::new(root.join("own"), Edition::Vanilla, Some(borrowed));
        let content = |set: &str| {
            let (found, folder) = theirs.open(&set.parse().unwrap()).unwrap();
            let manifest = found.manifest.to_json();
            let manifest = SharedManifest::from_peer(manifest.as_bytes(), "ver3").unwrap();
            let guests = found.guests.clone();
            (Borrowed { manifest, guests }, found, folder)
        };
        let (edition, found, folder) = content("ver3");
        let parts = vec![
            ("ver3".parse().unwrap(), edition.clone()),
            ("guest:ver3".parse().unwrap(), content("guest:ver3").0),
        ];
        let files = || found.manifest.files().iter().zip(edition.manifest.files());
        let keep = |is_wanted: &dyn Fn(&str) -> bool| {
            for (their, our) in files().filter(|(their, _)| is_wanted(&their.path)) {
                store.put(our, &folder.read(their).unwrap()).unwrap();
            }
        };
        let count = |library: &Library| {
            let mut vfs = MemoryVfs::new();
            let found = library.mount(Edition::Kate3, &mut vfs).unwrap();
            let guest = library.mount_guest(Edition::Kate3, &mut vfs).ok();
            assert_eq!(found.files + guest.unwrap_or(0), vfs.file_count());
            (found.files, guest.is_some())
        };
        let [edition, guest] = ["ver3", "guest:ver3"].map(|set| set.parse().unwrap());

        keep(&|path| is_game_data(path) && path != "data/hoe.dat");
        assert!(!library.has(&edition));
        library.set_incoming(Some(Arc::new(parts)));
        assert!(library.has(&edition) && library.has(&guest));
        assert_eq!(count(&library), (0, false), "the game cannot run like that");
        keep(&is_game_data);
        let all = files().count();
        assert_eq!(count(&library), (all - LATE_FILES.len(), true));
        keep(&|path| path == LATE_FILES[0]);
        assert_eq!(count(&library), (all - LATE_FILES.len() + 1, true));
        assert_eq!(library.lends(), []);
        assert!(library.open(&edition).is_none());

        let paths = library.incoming_paths();
        let paths: Vec<&str> = paths.lines().collect();
        assert!(paths.contains(&LATE_FILES[1]));
        assert!(paths.contains(&"guest/ver3/data/001.wav"));
        assert_eq!(library.drop_incoming(|_| false), []);
        let over = library.drop_incoming(|set| *set == edition);
        assert_eq!(over, std::slice::from_ref(&edition));
        assert!(!library.has(&edition) && library.has(&guest));
        assert_eq!(library.drop_incoming(|_| true), [guest]);
        assert_eq!(library.incoming_paths(), "");
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn the_files_of_the_player_come_before_those_of_others() {
        let root = std::env::temp_dir().join(format!("lf2_library_{}", std::process::id()));
        let (dist, borrowed) = (root.join("own"), root.join("borrowed"));
        let (theirs, other) = (root.join("theirs"), root.join("other"));
        write_packed(&dist.join("dist"), &["vanilla"], 1);
        write_packed(&theirs, &["vanilla", "ver1", "ver3"], 2);
        write_packed(&other, &["ntsd"], 3);
        let their = Library::new(theirs, Edition::Vanilla, None);
        let others = Library::new(other, Edition::Vanilla, None);
        assert_eq!(their.lends(), sets(&["vanilla", "ver1", "ver3"]));
        assert!(!borrowed.exists());
        for set in ["vanilla", "ver3"] {
            lend(&their, set, &borrowed);
        }
        lend(&others, "guest:ntsd", &borrowed);

        let alone = Library::new(dist.clone(), Edition::Vanilla, None);
        let library = Library::new(dist, Edition::Vanilla, Some(borrowed.clone()));
        let weapon = |library: &Library, edition| {
            let mut vfs = MemoryVfs::new();
            let found = library.mount(edition, &mut vfs).unwrap();
            let weapon = vfs.read_file("data/hoe.dat").map(<[u8]>::to_vec);
            assert_eq!(found.files > 0, weapon.is_some());
            (found.borrowed, weapon)
        };
        let mine = weapon(&alone, Edition::Vanilla);
        assert!(!mine.0 && mine.1.is_some());
        assert_eq!(weapon(&library, Edition::Vanilla), mine);
        assert_eq!(weapon(&alone, Edition::Kate3), (false, None));
        let (is_borrowed, lent) = weapon(&library, Edition::Kate3);
        assert!(is_borrowed);
        assert_eq!(lent, weapon(&their, Edition::Kate3).1);
        assert_eq!(weapon(&library, Edition::Kate1), (false, None));

        // Of NTSD there are only the files for its fighters in other editions.
        assert_eq!(weapon(&library, Edition::Ntsd), (false, None));
        let mut vfs = MemoryVfs::new();
        let files = library.mount_guest(Edition::Ntsd, &mut vfs).unwrap();
        assert_eq!(files, vfs.file_count());
        assert!(vfs.exists("guest/ntsd/data/hoe.dat"));
        assert!(!vfs.exists("guest/ntsd/bg/arena.dat"));
        assert!(library.mount_guest(Edition::Kate3, &mut vfs).is_ok());
        let problem = library.mount_guest(Edition::Kate1, &mut vfs).unwrap_err();
        assert!(problem.contains("no files of the guest ver1"), "{problem}");

        for (set, is_there) in [
            ("vanilla", true),
            ("ver3", true),
            ("guest:ver3", true),
            ("guest:ntsd", true),
            ("ntsd", false),
            ("ver1", false),
        ] {
            assert_eq!(library.has(&set.parse().unwrap()), is_there, "{set}");
        }
        // What was borrowed goes on to the next one. Of two there is the player's own.
        assert_eq!(library.lends(), sets(&["vanilla", "ver3", "guest:ntsd"]));
        let (found, store) = library.open(&"vanilla".parse().unwrap()).unwrap();
        assert_ne!(store.root(), borrowed);
        assert!(found
            .manifest
            .files()
            .iter()
            .all(|file| store.read(file).is_some()));

        // One damaged file, and all of it is as good as gone.
        let (found, store) = library.open(&"ver3".parse().unwrap()).unwrap();
        let path = store.path_of(&found.manifest.files()[0]);
        let length = fs::metadata(&path).unwrap().len() as usize;
        fs::File::create(&path)
            .unwrap()
            .write_all(&vec![0; length])
            .unwrap();
        assert_eq!(weapon(&library, Edition::Kate3), (false, None));
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn the_files_of_the_game_itself_are_those_of_the_first_edition() {
        let root = std::env::temp_dir().join(format!("lf2_raw_library_{}", std::process::id()));
        for (path, bytes) in synthetic_vfs().iter() {
            for folder in ["", "guest/ntsd"] {
                let file = root.join(folder).join(path);
                fs::create_dir_all(file.parent().unwrap()).unwrap();
                fs::write(file, bytes).unwrap();
            }
        }
        let library = Library::new(root.clone(), Edition::Kate2, None);
        assert!(library.has(&"ver2".parse().unwrap()));
        assert!(!library.has(&"ver3".parse().unwrap()));
        assert_eq!(library.usual_guests(), [Edition::Ntsd]);
        let mut vfs = MemoryVfs::new();
        let other = library.mount(Edition::Kate3, &mut vfs).unwrap();
        assert_eq!((other, vfs.file_count()), (Found::default(), 0));
        // The guests can come into another edition, which a room brought along.
        let files = library.mount_guest(Edition::Ntsd, &mut vfs).unwrap();
        assert_eq!(files, synthetic_vfs().file_count());
        assert!(vfs.exists("guest/ntsd/data/data.txt"));
        assert!(!vfs.exists("data/data.txt"));
        // Nothing says what these files are, so nobody gets them.
        assert_eq!(library.lends(), []);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn borrowed_files_stay_on_this_computer() {
        let dir = |os, names: &[&str]| {
            borrowed_dir_for(os, |name| {
                let path = if cfg!(windows) { "C:\\u" } else { "/u" };
                names.contains(&name).then(|| path.into())
            })
        };
        let ends = |dir: Option<PathBuf>, end: &str| dir.unwrap().ends_with(end);
        let all = ["HOME", "APPDATA", "LOCALAPPDATA", "XDG_DATA_HOME"];
        assert!(ends(dir("windows", &all), "lf2-desktop/borrowed"));
        assert_eq!(dir("windows", &["APPDATA"]), None);
        let mac = "Library/Application Support/lf2-desktop/borrowed";
        assert!(ends(dir("macos", &all), mac));
        assert!(ends(
            dir("linux", &["HOME"]),
            ".local/share/lf2-desktop/borrowed"
        ));
        assert_eq!(dir("linux", &[]), None);
    }
}
