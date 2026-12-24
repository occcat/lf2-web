//! Runs every synthetic suite and compares it with `golden/<suite>.txt`.
//!
//! `LF2_BLESS=1` rewrites the files instead. `LF2_GOLDEN_DUMP=<dir>` additionally saves the frames
//! of the rendering scenes as bitmaps, for looking at what changed.

mod common;

use lf2_golden::{frames, run_suite, SUITES};

fn check(suite: &str) {
    let actual = run_suite(suite).expect("known suite");
    common::check_or_bless(suite, "", &actual);
}

#[test]
fn vanilla_matches_golden() {
    check("vanilla");
}

#[test]
fn ver1_matches_golden() {
    check("ver1");
}

#[test]
fn ver2_matches_golden() {
    check("ver2");
}

#[test]
fn ver3_matches_golden() {
    check("ver3");
}

#[test]
fn ntsd_matches_golden() {
    check("ntsd");
}

#[test]
fn frames_match_golden() {
    if let Some(dir) = std::env::var_os("LF2_GOLDEN_DUMP") {
        let dir = std::path::PathBuf::from(dir);
        std::fs::create_dir_all(&dir).expect("create the dump directory");
        frames::render_all(|scene, frame, framebuffer| {
            let bmp = framebuffer.encode_bmp_24bpp().expect("encode the frame");
            let path = dir.join(format!("{}-{frame}.bmp", scene.name));
            std::fs::write(path, bmp).expect("write the frame");
        });
    }
    check("frames");
}

/// The Node script runs whatever suites have a golden file, so the two lists must agree.
#[test]
fn every_golden_file_belongs_to_a_suite() {
    let mut files: Vec<String> = std::fs::read_dir(common::golden_dir())
        .expect("read golden/")
        .map(|entry| entry.expect("read golden/").file_name())
        .map(|name| name.to_string_lossy().into_owned())
        .collect();
    files.sort();
    let mut expected: Vec<String> = SUITES
        .iter()
        .chain(&["real-assets"])
        .map(|suite| format!("{suite}.txt"))
        .collect();
    expected.sort();
    assert_eq!(files, expected);
}
