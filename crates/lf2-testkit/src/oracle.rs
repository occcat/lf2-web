//! Reference results recorded from the original C++ engine.
//!
//! The C++ sources are gone from the repository, so these tables are the only remaining
//! description of its behaviour. Two kinds exist:
//!
//! * Hash tables in this crate's `oracle/` directory. They hold no game content, are always
//!   compared, and are embedded in the crate so that they also work on wasm32.
//! * Dumps derived from game data, which cannot be committed. They are read from the directory
//!   named by `LF2_ORACLE_DIR` through `ExternalOracle`.

use std::collections::BTreeMap;
use std::str::FromStr;

#[cfg(not(target_arch = "wasm32"))]
use std::{
    io::Write,
    path::{Path, PathBuf},
};

/// Environment variable naming the directory with reference dumps that cannot be committed.
#[cfg(not(target_arch = "wasm32"))]
pub const ORACLE_DIR_ENV: &str = "LF2_ORACLE_DIR";

/// What the C++ `dat_loader` produced for one encrypted `.dat` blob.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CppDat {
    pub decrypted_len: usize,
    /// FNV-1a 64 of the decrypted text.
    pub decrypted_hash: u64,
    pub present_frames: usize,
    pub data_crc: i32,
    /// Same digest as `FileDef::hash_parity`.
    pub parsed_hash: u64,
}

/// What the C++ replay codec produced for one `.lfr` blob.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CppLfr {
    pub payload_len: usize,
    /// FNV-1a 64 of the decompressed payload.
    pub payload_hash: u64,
}

/// The committed `.dat` table, keyed by CAS file name.
pub fn cpp_dats() -> BTreeMap<&'static str, CppDat> {
    parse_table(include_str!("../oracle/cpp_dats.tsv"), |cols| {
        let &[decrypted_len, decrypted_hash, present_frames, data_crc, parsed_hash] = cols else {
            return None;
        };
        Some(CppDat {
            decrypted_len: int(decrypted_len)?,
            decrypted_hash: hash64(decrypted_hash)?,
            present_frames: int(present_frames)?,
            data_crc: int(data_crc)?,
            parsed_hash: hash64(parsed_hash)?,
        })
    })
}

/// The committed `.lfr` table, keyed by CAS file name.
pub fn cpp_lfrs() -> BTreeMap<&'static str, CppLfr> {
    parse_table(include_str!("../oracle/cpp_lfrs.tsv"), |cols| {
        let &[payload_len, payload_hash] = cols else {
            return None;
        };
        Some(CppLfr {
            payload_len: int(payload_len)?,
            payload_hash: hash64(payload_hash)?,
        })
    })
}

/// Parses `name<TAB>columns...` rows, panicking on any malformed or repeated row.
fn parse_table<'a, T>(
    tsv: &'a str,
    parse_row: impl Fn(&[&'a str]) -> Option<T>,
) -> BTreeMap<&'a str, T> {
    let mut table = BTreeMap::new();
    for line in tsv.lines() {
        let cols: Vec<&str> = line.split('\t').collect();
        let row = parse_row(&cols[1..]).unwrap_or_else(|| panic!("malformed oracle row: {line}"));
        let previous = table.insert(cols[0], row);
        assert!(previous.is_none(), "duplicate oracle row: {}", cols[0]);
    }
    table
}

fn int<T: FromStr>(text: &str) -> Option<T> {
    text.parse().ok()
}

fn hash64(text: &str) -> Option<u64> {
    u64::from_str_radix(text, 16).ok()
}

/// Directory of the committed tables, for tools that regenerate or extend them.
#[cfg(not(target_arch = "wasm32"))]
pub fn repo_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("oracle")
}

/// The directory named by `LF2_ORACLE_DIR`.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone, Debug)]
pub struct ExternalOracle {
    root: PathBuf,
}

#[cfg(not(target_arch = "wasm32"))]
impl ExternalOracle {
    /// Opens the external directory for the comparison described by `check`.
    ///
    /// Returns `None` when `LF2_ORACLE_DIR` is unset, after reporting the skipped comparison on
    /// stderr. Once the variable is set nothing is skipped: missing files are failures.
    pub fn open(check: &str) -> Option<Self> {
        let root = crate::env_dir(ORACLE_DIR_ENV);
        if root.is_none() {
            // Written to the stream directly because libtest hides `eprintln!` of passing tests.
            let note = format!("SKIPPED: {check} ({ORACLE_DIR_ENV} is not set)\n");
            let _ = std::io::stderr().write_all(note.as_bytes());
        }
        root.map(|root| Self { root })
    }

    /// Path of a reference file, panicking when it does not exist.
    pub fn file(&self, rel: &str) -> PathBuf {
        let path = self.root.join(rel);
        assert!(
            path.is_file(),
            "{ORACLE_DIR_ENV} is set but {} does not exist",
            path.display()
        );
        path
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn committed_tables_are_complete() {
        let dats = cpp_dats();
        assert_eq!(dats.len(), 380);
        assert!(dats.keys().all(|name| name.ends_with(".dat")));
        assert_eq!(
            dats["002432aa85eeea6b9f1c.dat"],
            CppDat {
                decrypted_len: 76_743,
                decrypted_hash: 0x2a9a_9a18_422f_10ef,
                present_frames: 198,
                data_crc: 388_231,
                parsed_hash: 0x2c0b_10a3_b593_d687,
            }
        );

        let lfrs = cpp_lfrs();
        assert_eq!(lfrs.len(), 80);
        assert!(lfrs.keys().all(|name| name.ends_with(".lfr")));
        assert_eq!(
            lfrs["010a64c830c6478bbbcd.lfr"],
            CppLfr {
                payload_len: 6_491_672,
                payload_hash: 0x6edd_eddc_4cd2_c745,
            }
        );
    }

    #[test]
    #[should_panic(expected = "malformed oracle row: a.lfr\t12")]
    fn malformed_rows_are_not_skipped() {
        parse_table("a.lfr\t12\n", |cols| match cols {
            [len, hash] => Some((int::<usize>(len)?, hash64(hash)?)),
            _ => None,
        });
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    #[should_panic(expected = "LF2_ORACLE_DIR is set but")]
    fn missing_external_file_is_a_failure() {
        let oracle = ExternalOracle { root: repo_dir() };
        assert!(oracle.file("cpp_dats.tsv").is_file());
        oracle.file("missing.json");
    }
}
