#![forbid(unsafe_code)]

//! Golden hashes that catch unintended changes of the simulation and of the software renderer.
//!
//! The scenarios run on assets made up in this crate, so they need neither the real game files nor
//! a file system. Native tests, the QA Wasm build and any future render path execute the same code
//! and are compared with the same text files in `golden/`. Set `LF2_BLESS=1` while running the
//! native tests to rewrite those files. See `docs/gameplay-tests.md` for when that is allowed.

pub mod assets;
pub mod battle;
pub mod digest;
pub mod frames;
pub mod lua;
pub mod pad;
pub mod record;

use lf2_core::Edition;

/// Suites that run everywhere. Each is recorded in `golden/<suite>.txt`.
pub const SUITES: [&str; 7] = ["vanilla", "ver1", "ver2", "ver3", "ntsd", "frames", "lua"];

/// Runs one suite and returns the body of its golden file, or `None` for an unknown name.
pub fn run_suite(name: &str) -> Option<String> {
    if name == "frames" {
        return Some(record::to_text(&frames::record_all()));
    }
    if name == "lua" {
        return Some(record::to_text(&lua::record_all()));
    }
    let edition = Edition::ALL.into_iter().find(|e| e.as_str() == name)?;
    let db = assets::synthetic_db(edition);
    let records: Vec<_> = battle::SCENARIOS
        .iter()
        .flat_map(|scenario| battle::record(scenario, &db))
        .collect();
    Some(record::to_text(&records))
}
