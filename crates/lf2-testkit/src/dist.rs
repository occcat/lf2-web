//! Access to the locally built `dist/` directory with the real five-edition game assets.
//!
//! `dist/` is never committed, so tests that need it are `#[ignore]`d. Everything here is
//! read-only.

use lf2_core::{Edition, MemoryVfs};
use lf2_data::AssetDb;

#[cfg(not(target_arch = "wasm32"))]
use crate::manifest::{EditionManifest, ManifestEntry};
#[cfg(not(target_arch = "wasm32"))]
use lf2_data::guest_path;
#[cfg(not(target_arch = "wasm32"))]
use std::{
    fs,
    path::{Path, PathBuf},
};

/// Environment variable that overrides the `dist/` search.
#[cfg(not(target_arch = "wasm32"))]
pub const DIST_DIR_ENV: &str = "LF2_DIST_DIR";

/// Extensions needed to build an [`AssetDb`]: character, stage and background data plus indexes.
pub const DATA_EXTENSIONS: &[&str] = &["dat", "txt"];

/// Builds the asset database from a VFS that already holds an edition's data files.
///
/// Works on every target, so wasm32 callers can fill the VFS through their own host bindings.
pub fn edition_db_from_vfs(edition: Edition, vfs: &MemoryVfs) -> AssetDb {
    AssetDb::load_from_vfs(edition, vfs, "data/data.txt", Some("data/stage.dat"))
        .unwrap_or_else(|e| panic!("[{}] AssetDb::load_from_vfs failed: {e}", edition.as_str()))
}

/// The name that a file of `cas/` has in an uncompressed build, given its path or URL.
///
/// Names start with a hash of the content before packing. A packed file also has a hash of its
/// own bytes and another extension: `<content>-<bytes>.dat.zst` instead of `<content>.dat`.
#[cfg(not(target_arch = "wasm32"))]
pub fn unpacked_cas_name(path: &str) -> String {
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    match name.strip_suffix(".zst").and_then(|n| n.split_once('.')) {
        Some((stem, extension)) => {
            let content = stem.split_once('-').map_or(stem, |(content, _)| content);
            format!("{content}.{extension}")
        }
        None => name.to_owned(),
    }
}

/// A `dist/` directory that contains both `cas/` and `manifests/`.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone, Debug)]
pub struct DistDir {
    root: PathBuf,
}

#[cfg(not(target_arch = "wasm32"))]
impl DistDir {
    /// Finds `dist/`, panicking with instructions when there is none.
    pub fn locate() -> Self {
        Self::find().unwrap_or_else(|| {
            panic!(
                "no dist/ with cas/ and manifests/ above {} (build the assets or set {DIST_DIR_ENV})",
                env!("CARGO_MANIFEST_DIR")
            )
        })
    }

    /// Finds `dist/`, returning `None` when the assets are not available on this machine.
    ///
    /// `LF2_DIST_DIR` wins when set, and must then be valid: falling back to another directory
    /// would silently test the wrong assets. Otherwise the ancestors of this crate are searched,
    /// which also finds the main checkout's `dist/` from a nested worktree.
    pub fn find() -> Option<Self> {
        let configured = crate::env_dir(DIST_DIR_ENV);
        Self::search(configured, Path::new(env!("CARGO_MANIFEST_DIR")))
    }

    fn search(configured: Option<PathBuf>, start: &Path) -> Option<Self> {
        let is_dist = |dir: &Path| dir.join("cas").is_dir() && dir.join("manifests").is_dir();
        if let Some(root) = configured {
            assert!(
                is_dist(&root),
                "{DIST_DIR_ENV}={} does not contain cas/ and manifests/",
                root.display()
            );
            return Some(Self { root });
        }
        start
            .ancestors()
            .map(|dir| dir.join("dist"))
            .find(|dir| is_dist(dir))
            .map(|root| Self { root })
    }

    /// The `dist/` directory itself.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Every blob in `cas/` with `extension` (no leading dot, ASCII case ignored), sorted by path.
    ///
    /// Compressed blobs count as well, and are returned as they are.
    pub fn cas_files(&self, extension: &str) -> Vec<PathBuf> {
        let cas = self.root.join("cas");
        let mut files: Vec<PathBuf> = fs::read_dir(&cas)
            .unwrap_or_else(|e| panic!("read {}: {e}", cas.display()))
            .map(|item| {
                item.unwrap_or_else(|e| panic!("read {}: {e}", cas.display()))
                    .path()
            })
            .filter(|path| {
                let name = path.file_name().and_then(|name| name.to_str());
                name.is_some_and(|name| {
                    Path::new(&unpacked_cas_name(name))
                        .extension()
                        .is_some_and(|ext| ext.eq_ignore_ascii_case(extension))
                })
            })
            .collect();
        files.sort();
        files
    }

    /// Reads and parses `manifests/<edition>.json`.
    pub fn manifest(&self, edition: Edition) -> EditionManifest {
        let path = self
            .root
            .join("manifests")
            .join(format!("{}.json", edition.as_str()));
        let text =
            fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
        EditionManifest::parse(&text).unwrap_or_else(|e| panic!("parse {}: {e}", path.display()))
    }

    /// Reads the blob behind a manifest entry.
    pub fn read(&self, entry: &ManifestEntry) -> Vec<u8> {
        let path = self.root.join(&entry.url);
        fs::read(&path)
            .unwrap_or_else(|e| panic!("read {} ({}): {e}", path.display(), entry.logical_path))
    }

    /// Reads one file of an edition by its logical path, ignoring ASCII case.
    pub fn read_logical(&self, edition: Edition, logical_path: &str) -> Vec<u8> {
        let manifest = self.manifest(edition);
        let entry = manifest
            .find(logical_path)
            .unwrap_or_else(|| panic!("[{}] {logical_path} not in manifest", edition.as_str()));
        self.read(entry)
    }

    /// Copies an edition's files with one of `extensions` into `vfs` under their logical paths.
    pub fn load_into(&self, edition: Edition, extensions: &[&str], vfs: &mut MemoryVfs) {
        for entry in &self.manifest(edition).entries {
            if entry.has_extension(extensions) {
                vfs.write_file(&entry.logical_path, self.read(entry));
            }
        }
    }

    /// Like [`Self::load_into`], but to where the engine looks for the files of a guest.
    pub fn load_guest_into(&self, guest: Edition, extensions: &[&str], vfs: &mut MemoryVfs) {
        for entry in &self.manifest(guest).entries {
            if entry.has_extension(extensions) {
                vfs.write_file(&guest_path(guest, &entry.logical_path), self.read(entry));
            }
        }
    }

    /// Loads an edition's files with one of `extensions` into a new VFS.
    pub fn load_vfs(&self, edition: Edition, extensions: &[&str]) -> MemoryVfs {
        let mut vfs = MemoryVfs::new();
        self.load_into(edition, extensions, &mut vfs);
        vfs
    }

    /// Loads an edition's complete asset database.
    pub fn load_edition_db(&self, edition: Edition) -> AssetDb {
        edition_db_from_vfs(edition, &self.load_vfs(edition, DATA_EXTENSIONS))
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;
    use crate::synthetic::synthetic_vfs;

    /// Temporary directory removed on drop.
    struct TempTree(PathBuf);

    impl TempTree {
        fn new(name: &str) -> Self {
            let dir =
                std::env::temp_dir().join(format!("lf2_testkit_{name}_{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn write(&self, rel: &str, bytes: &[u8]) {
            let path = self.0.join(rel);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, bytes).unwrap();
        }
    }

    impl Drop for TempTree {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn search_walks_up_to_a_complete_dist() {
        let tree = TempTree::new("search");
        // The nearer dist/ lacks manifests/ and must be passed over.
        tree.write("repo/worktree/dist/cas/a.dat", b"");
        tree.write("repo/dist/cas/a.dat", b"");
        tree.write("repo/dist/manifests/vanilla.json", b"{}");
        let start = tree.0.join("repo/worktree/crates/x");
        let found = DistDir::search(None, &start).unwrap();
        assert_eq!(found.root(), tree.0.join("repo/dist"));

        let configured = tree.0.join("repo/dist");
        let found = DistDir::search(Some(configured.clone()), Path::new("/")).unwrap();
        assert_eq!(found.root(), configured);
    }

    #[test]
    #[should_panic(expected = "LF2_DIST_DIR=")]
    fn search_rejects_an_invalid_override() {
        let tree = TempTree::new("override");
        tree.write("dist/cas/a.dat", b"");
        tree.write("dist/manifests/vanilla.json", b"{}");
        // A valid dist/ is reachable from the start directory but must not be used instead.
        DistDir::search(Some(tree.0.join("missing")), &tree.0);
    }

    #[test]
    fn compressed_files_count_under_their_original_name() {
        let packed = "cas/0123456789abcdef0123-89abcdef.dat.zst";
        assert_eq!(unpacked_cas_name(packed), "0123456789abcdef0123.dat");
        for plain in ["0123456789abcdef0123.dat", "0123456789abcdef0123"] {
            assert_eq!(unpacked_cas_name(plain), plain);
            assert_eq!(unpacked_cas_name(&format!("dist\\cas\\{plain}")), plain);
        }

        let tree = TempTree::new("packed");
        tree.write("cas/1-2.dat.zst", b"");
        tree.write("cas/3.dat", b"");
        tree.write("cas/4-5.bmp.zst", b"");
        tree.write("manifests/vanilla.json", b"{}");
        let dist = DistDir::search(Some(tree.0.clone()), Path::new("/")).unwrap();
        let cas = tree.0.join("cas");
        assert_eq!(
            dist.cas_files("dat"),
            [cas.join("1-2.dat.zst"), cas.join("3.dat")]
        );
        assert_eq!(dist.cas_files("bmp"), [cas.join("4-5.bmp.zst")]);
        assert!(dist.cas_files("zst").is_empty());
    }

    #[test]
    fn loads_filtered_files_and_database_through_the_manifest() {
        let tree = TempTree::new("load");
        let mut files = Vec::new();
        for (i, (path, bytes)) in synthetic_vfs().iter().enumerate() {
            tree.write(&format!("cas/{i}.dat"), bytes);
            files.push(format!(r#""{path}": {{"url": "cas/{i}.dat"}}"#));
        }
        tree.write("cas/z.BMP", b"bmp");
        files.push(r#""data/ui/z.BMP": {"url": "cas/z.BMP"}"#.to_string());
        let manifest = format!(r#"{{"files": {{{}}}}}"#, files.join(","));
        tree.write("manifests/vanilla.json", manifest.as_bytes());
        let dist = DistDir::search(Some(tree.0.clone()), Path::new("/")).unwrap();

        assert_eq!(dist.cas_files("bmp"), [tree.0.join("cas/z.BMP")]);
        assert_eq!(dist.cas_files("dat").len(), files.len() - 1);
        assert_eq!(dist.read_logical(Edition::Vanilla, "DATA/UI/z.bmp"), b"bmp");
        let vfs = dist.load_vfs(Edition::Vanilla, &["bmp"]);
        assert_eq!(vfs.file_count(), 1);
        let db = dist.load_edition_db(Edition::Vanilla);
        assert_eq!(db.files.len(), 11);
    }
}
