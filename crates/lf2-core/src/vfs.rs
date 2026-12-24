//! Case-insensitive POSIX in-memory virtual filesystem (`MemoryVfs`).

use std::collections::{BTreeMap, BTreeSet};

/// Normalizes a path to POSIX separators (`\` -> `/`), collapses repeated slashes,
/// and strips leading `./` and `/` prefixes while preserving original case.
pub fn normalize_posix_path(path: &str) -> String {
    let mut norm = String::with_capacity(path.len());
    let mut prev_slash = false;
    for ch in path.chars() {
        let c = if ch == '\\' { '/' } else { ch };
        if c == '/' {
            if !prev_slash {
                norm.push('/');
                prev_slash = true;
            }
        } else {
            norm.push(c);
            prev_slash = false;
        }
    }
    let mut s = norm.as_str();
    loop {
        if let Some(rest) = s.strip_prefix("./") {
            s = rest;
        } else if let Some(rest) = s.strip_prefix('/') {
            s = rest;
        } else {
            break;
        }
    }
    while s.len() > 1 && s.ends_with('/') {
        s = &s[..s.len() - 1];
    }
    if s == "." || s == "/" {
        String::new()
    } else {
        s.to_string()
    }
}

/// Converts a path to normalized lowercase POSIX format (parity with `core/vfs_path.h`).
pub fn to_lower_posix_path(path: &str) -> String {
    normalize_posix_path(path).to_ascii_lowercase()
}

/// In-memory case-insensitive virtual filesystem supporting exact-match first and lowercase fallback.
#[derive(Clone, Debug, Default)]
pub struct MemoryVfs {
    files: BTreeMap<String, Vec<u8>>,
    lower_index: BTreeMap<String, String>,
    dirs: BTreeSet<String>,
    revision: u64,
}

impl MemoryVfs {
    pub fn new() -> Self {
        Self::default()
    }

    /// Changes whenever a file is written or removed, so that lookups that failed before know when
    /// they are worth repeating.
    #[inline]
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Creates a single directory entry (normalized).
    pub fn mkdir(&mut self, path: &str) {
        let norm = normalize_posix_path(path);
        if !norm.is_empty() {
            self.dirs.insert(norm.to_ascii_lowercase());
        }
    }

    /// Recursively creates a directory and all its parent directories.
    pub fn mkdir_tree(&mut self, path: &str) {
        let norm = to_lower_posix_path(path);
        if norm.is_empty() {
            return;
        }
        let mut acc = String::with_capacity(norm.len());
        for part in norm.split('/') {
            if part.is_empty() {
                continue;
            }
            if !acc.is_empty() {
                acc.push('/');
            }
            acc.push_str(part);
            self.dirs.insert(acc.clone());
        }
    }

    /// Returns true if a directory was created explicitly or implicitly by a written file.
    pub fn dir_exists(&self, path: &str) -> bool {
        let lower = to_lower_posix_path(path);
        if lower.is_empty() {
            return true;
        }
        self.dirs.contains(&lower)
    }

    /// Writes a file blob into the VFS, replacing any existing case-equivalent entry
    /// and ensuring parent directories exist.
    pub fn write_file(&mut self, path: &str, data: impl Into<Vec<u8>>) {
        let norm = normalize_posix_path(path);
        if norm.is_empty() {
            return;
        }
        if let Some(slash) = norm.rfind('/') {
            self.mkdir_tree(&norm[..slash]);
        }
        let lower = norm.to_ascii_lowercase();
        if let Some(prev_key) = self.lower_index.insert(lower, norm.clone()) {
            if prev_key != norm {
                self.files.remove(&prev_key);
            }
        }
        self.files.insert(norm, data.into());
        self.revision += 1;
    }

    /// Resolves a path by exact normalized match first, then lowercase fallback.
    pub fn resolve_key(&self, path: &str) -> Option<&str> {
        let norm = normalize_posix_path(path);
        if self.files.contains_key(&norm) {
            return self.files.get_key_value(&norm).map(|(k, _)| k.as_str());
        }
        let lower = norm.to_ascii_lowercase();
        self.lower_index.get(&lower).map(String::as_str)
    }

    /// Reads a file by exact normalized path first, falling back to lowercase lookup.
    pub fn read_file(&self, path: &str) -> Option<&[u8]> {
        let norm = normalize_posix_path(path);
        if let Some(bytes) = self.files.get(&norm) {
            return Some(bytes.as_slice());
        }
        let lower = norm.to_ascii_lowercase();
        let canonical = self.lower_index.get(&lower)?;
        self.files.get(canonical).map(Vec::as_slice)
    }

    /// Removes a file from the VFS (exact or case-insensitive match). Returns true if removed.
    pub fn unlink(&mut self, path: &str) -> bool {
        self.revision += 1;
        let norm = normalize_posix_path(path);
        let lower = norm.to_ascii_lowercase();
        if let Some(canonical) = self.lower_index.remove(&lower) {
            self.files.remove(&canonical);
            true
        } else {
            self.files.remove(&norm).is_some()
        }
    }

    /// Returns true if a file exists at `path` (exact or case-insensitive match).
    pub fn exists(&self, path: &str) -> bool {
        self.resolve_key(path).is_some()
    }

    /// Clears all files and directories from the VFS.
    pub fn clear(&mut self) {
        self.files.clear();
        self.lower_index.clear();
        self.dirs.clear();
        self.revision += 1;
    }

    /// Number of stored files.
    pub fn file_count(&self) -> usize {
        self.files.len()
    }

    /// Total payload bytes stored across all files.
    pub fn total_bytes(&self) -> usize {
        self.files.values().map(Vec::len).sum()
    }

    /// Iterates over `(canonical_path, bytes)` entries.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &[u8])> {
        self.files.iter().map(|(k, v)| (k.as_str(), v.as_slice()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_normalization_and_case_insensitive_lookup() {
        assert_eq!(
            normalize_posix_path(r".\Data\LouisEX.dat"),
            "Data/LouisEX.dat"
        );
        assert_eq!(normalize_posix_path("/./data//davis.dat"), "data/davis.dat");
        assert_eq!(
            to_lower_posix_path(r"sprite\sys\LouisEX_0.BMP"),
            "sprite/sys/louisex_0.bmp"
        );

        let mut vfs = MemoryVfs::new();
        vfs.mkdir_tree("data/sub/dir");
        assert!(vfs.dir_exists("data/sub"));
        assert!(vfs.dir_exists("DATA\\SUB\\DIR"));

        vfs.write_file("data/louisEX.dat", b"hello".to_vec());
        assert!(vfs.exists("data/louisEX.dat"));
        assert!(vfs.exists("./data\\LOUISEX.DAT"));
        assert!(vfs.exists("/data/louisex.dat"));
        assert_eq!(vfs.read_file("DATA\\louisex.dat"), Some(&b"hello"[..]));

        // Overwrite with different casing replaces old entry cleanly
        vfs.write_file("DATA/LOUISEX.DAT", b"world".to_vec());
        assert_eq!(vfs.file_count(), 1);
        assert_eq!(vfs.read_file("data/louisEX.dat"), Some(&b"world"[..]));

        assert!(vfs.unlink("data/louisex.dat"));
        assert!(!vfs.exists("data/louisEX.dat"));
        assert_eq!(vfs.total_bytes(), 0);
    }

    #[test]
    fn every_content_change_moves_the_revision() {
        let mut vfs = MemoryVfs::new();
        let mut last = vfs.revision();
        let mut moved = |vfs: &MemoryVfs| std::mem::replace(&mut last, vfs.revision()) != last;
        vfs.write_file("a", b"1".to_vec());
        assert!(moved(&vfs));
        vfs.write_file("a", b"2".to_vec());
        assert!(moved(&vfs));
        vfs.unlink("a");
        assert!(moved(&vfs));
        vfs.clear();
        assert!(moved(&vfs));
        let _ = vfs.read_file("a");
        assert!(!moved(&vfs));
    }
}
