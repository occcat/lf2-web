//! `ENGINE_FINGERPRINT` has to be the same for everybody who built the same sources.

use lf2_gameplay::ENGINE_FINGERPRINT;
use std::path::Path;

#[allow(dead_code)]
#[path = "../build.rs"]
mod build;

fn sources() -> Vec<(String, Vec<u8>)> {
    build::sources(&Path::new(env!("CARGO_MANIFEST_DIR")).join("..")).expect("the sources")
}

#[test]
fn the_same_sources_have_the_same_fingerprint() {
    println!("engine fingerprint: {ENGINE_FINGERPRINT:08x}");
    assert_eq!(build::fingerprint(sources()), ENGINE_FINGERPRINT);
    assert_eq!(build::fingerprint(sources()), ENGINE_FINGERPRINT);
}

/// Windows may check the files out with other line endings and list them in another order.
#[test]
fn neither_line_endings_nor_the_order_of_the_files_count() {
    let mut elsewhere = sources();
    elsewhere.reverse();
    for (_, text) in &mut elsewhere {
        let unix = String::from_utf8(std::mem::take(text)).unwrap();
        *text = unix.replace("\r\n", "\n").replace('\n', "\r\n").into();
    }
    assert_eq!(build::fingerprint(elsewhere), ENGINE_FINGERPRINT);
}

#[test]
fn any_other_difference_counts() {
    let file = |path: &str, text: &str| (path.to_owned(), text.as_bytes().to_vec());
    let of = |files: &[(String, Vec<u8>)]| build::fingerprint(files.to_vec());
    let sources = [file("a/src/lib.rs", "one\n"), file("b/src/lib.rs", "two\n")];
    for other in [
        vec![file("a/src/lib.rs", "one\n"), file("b/src/lib.rs", "twO\n")],
        vec![file("a/src/lib.rs", "two\n"), file("b/src/lib.rs", "one\n")],
        vec![file("a/src/lib.rs", "one\n"), file("b/src/new.rs", "two\n")],
        vec![file("a/src/lib.rs", "one\n")],
        vec![file("a/src/lib.rsb", "/src/lib.rsone\ntwo\n")],
    ] {
        assert_ne!(of(&other), of(&sources), "{other:?}");
    }
}

/// Only what decides how a match goes, and nothing that tells one computer from another.
#[test]
fn only_the_simulation_counts() {
    let crates = ["lf2-core", "lf2-data", "lf2-gameplay", "lf2-lua"];
    let mut seen = [false; 4];
    for (path, _) in sources() {
        let of = crates
            .iter()
            .position(|name| path.starts_with(&format!("{name}/src/")));
        seen[of.unwrap_or_else(|| panic!("{path} has no part in it"))] = true;
        assert!(
            path.ends_with(".rs") && !path.contains(['\\', ':']),
            "{path}"
        );
    }
    assert_eq!(seen, [true; 4]);
}
