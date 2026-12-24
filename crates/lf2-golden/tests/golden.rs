//! Runs every synthetic suite and compares it with `golden/<suite>.txt`.
//!
//! `LF2_BLESS=1` rewrites the files instead.

mod common;

use lf2_golden::run_suite;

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
