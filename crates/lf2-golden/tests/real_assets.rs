//! Golden hashes with the real game data of a local `dist/`.
//!
//! The recorded digests only hold for the exact data files they were made with. Each edition's
//! section therefore starts with a fingerprint of those files, and an edition whose local files
//! are different is skipped with a message.

mod common;

use lf2_core::Edition;
use lf2_golden::battle::{record, SCENARIOS};
use lf2_golden::digest::hash_bytes;
use lf2_golden::record::to_text;
use lf2_testkit::dist::{unpacked_cas_name, DistDir, DATA_EXTENSIONS};
use std::fmt::Write as _;

const SUITE: &str = "real-assets";
/// Together these cover versus play, items, partner fusion, `stage.dat` and the army spawner.
const PLAYED: [&str; 4] = ["duel", "brawl", "stage", "battle"];

/// Identifies the data files of an edition. `cas/` names contain a hash of the content, which is
/// the same whether or not the files are compressed.
fn fingerprint(dist: &DistDir, edition: Edition) -> u64 {
    let mut files: Vec<String> = dist
        .manifest(edition)
        .entries
        .iter()
        .filter(|entry| {
            DATA_EXTENSIONS.iter().any(|extension| {
                entry
                    .logical_path
                    .to_ascii_lowercase()
                    .ends_with(&format!(".{extension}"))
            })
        })
        .map(|entry| {
            let name = unpacked_cas_name(&entry.url);
            format!("{} cas/{name}\n", entry.logical_path)
        })
        .collect();
    files.sort();
    hash_bytes(files.concat().as_bytes())
}

fn fingerprint_line(edition: Edition, fingerprint: u64) -> String {
    format!("# assets {} {fingerprint:016x}\n", edition.as_str())
}

#[test]
#[ignore = "needs the real game data in dist/"]
fn real_assets_match_golden() {
    let dist = DistDir::locate();
    let path = common::golden_dir().join(format!("{SUITE}.txt"));
    let recorded = std::fs::read_to_string(&path).unwrap_or_default();

    let runs: Vec<(Edition, u64, String)> = std::thread::scope(|scope| {
        let workers: Vec<_> = Edition::ALL
            .into_iter()
            .map(|edition| {
                let (dist, recorded) = (&dist, &recorded);
                scope.spawn(move || {
                    let fingerprint = fingerprint(dist, edition);
                    // By line, because Git may check the file out with CRLF line endings.
                    let known = recorded
                        .lines()
                        .any(|line| line == fingerprint_line(edition, fingerprint).trim_end());
                    if !known && !common::blessing() {
                        lf2_testkit::report_skipped(
                            "dist",
                            &format!("golden hashes of {}", edition.as_str()),
                            &format!("other data files than the recorded run, fingerprint {fingerprint:016x}"),
                        );
                        return None;
                    }
                    let db = dist.load_edition_db(edition);
                    let records: Vec<_> = SCENARIOS
                        .iter()
                        .filter(|scenario| PLAYED.contains(&scenario.name))
                        .flat_map(|scenario| record(scenario, &db))
                        .collect();
                    Some((edition, fingerprint, to_text(&records)))
                })
            })
            .collect();
        workers
            .into_iter()
            .filter_map(|worker| worker.join().expect("edition thread"))
            .collect()
    });

    if common::blessing() {
        let mut preamble = String::new();
        for (edition, fingerprint, _) in &runs {
            let _ = write!(preamble, "{}", fingerprint_line(*edition, *fingerprint));
        }
        let text: String = runs.into_iter().map(|(.., text)| text).collect();
        common::check_or_bless(SUITE, &preamble, &text);
        return;
    }
    for (edition, _, actual) in &runs {
        let prefix = format!("{}/", edition.as_str());
        let expected: String = recorded
            .lines()
            .filter(|line| line.starts_with(&prefix))
            .flat_map(|line| [line, "\n"])
            .collect();
        common::assert_matches(SUITE, &expected, actual);
    }
}
