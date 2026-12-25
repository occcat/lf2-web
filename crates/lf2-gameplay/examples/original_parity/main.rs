//! Compares the port with the original battle loop, tick by tick. See `docs/original-parity.md`.
//!
//! ```text
//! cargo run --release -p lf2-gameplay --example original_parity -- export  <dir> <edition>...
//! cargo run --release -p lf2-gameplay --example original_parity -- compare <dir> <edition>...
//! cargo run --release -p lf2-gameplay --example original_parity -- stages  <dir> <edition>...
//! cargo run --release -p lf2-gameplay --example original_parity -- show    <dir> <edition> <scene>...
//! cargo run --release -p lf2-gameplay --example original_parity -- reach   <edition> <object id>:<frame>...
//! ```

mod flow;
mod image;
mod reach;
mod report;
mod scene;
mod stage;
mod whole;

use lf2_core::Edition;
use lf2_testkit::dist::DistDir;
use std::{fs, path::Path};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [command, dir, editions @ ..] = args.as_slice() else {
        panic!("usage: original_parity export|compare|show|reach ..., see the top of main.rs");
    };
    let dist = DistDir::locate();
    let find = |name: &String| {
        *Edition::ALL
            .iter()
            .find(|e| e.as_str() == name)
            .expect("unknown edition")
    };
    if command == "reach" {
        // Here the second argument is the edition.
        reach::print(&dist.load_edition_db(find(dir)), editions);
        return;
    }
    let dir = Path::new(dir);
    if command == "show" {
        let edition = find(&editions[0]);
        report::show(
            dir,
            &editions[0],
            edition,
            &dist.load_edition_db(edition),
            &editions[1..],
        );
        return;
    }
    std::thread::scope(|scope| {
        for name in editions {
            let edition = find(name);
            let dist = &dist;
            scope.spawn(move || {
                let db = dist.load_edition_db(edition);
                match command.as_str() {
                    "export" => {
                        let write = |extension: &str, data: &[u8]| {
                            fs::write(dir.join(format!("{name}.{extension}")), data).unwrap();
                        };
                        write("image", &image::write(&db, scene::ARENA));
                        write("stages", stage::list(&db).as_bytes());
                        write("flow", flow::list(&db).as_bytes());
                    }
                    "compare" => {
                        let rows = report::compare(dir, name, edition, &db);
                        println!("{name}: {}", report::write(dir, name, &rows));
                    }
                    "stages" => {
                        let outcome = stage::compare(dir, name, edition, &db);
                        println!("{name}: {}", stage::write(dir, name, &outcome));
                        let outcome = flow::compare(dir, name, edition, &db);
                        println!("{name}: {}", flow::report(&outcome));
                        let outcome = whole::compare(dir, name, edition, &db);
                        println!("{name}: {}", whole::report(&outcome));
                    }
                    _ => panic!("unknown command {command}"),
                }
            });
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use lf2_testkit::oracle::ExternalOracle;

    /// Scenes on which the port agrees with the original in every tick. A rule that moves away from
    /// the original lowers them; raise them when it moves closer.
    const IDENTICAL: [(Edition, usize); 5] = [
        (Edition::Vanilla, 1502),
        (Edition::Kate1, 2961),
        (Edition::Kate2, 3200),
        (Edition::Kate3, 3200),
        (Edition::Ntsd, 3411),
    ];

    /// Needs the recordings described in `docs/original-parity.md`, in `original-parity/` below
    /// `LF2_ORACLE_DIR`.
    #[test]
    #[ignore = "requires dist/ and recordings of the original"]
    fn no_scene_moves_away_from_the_original() {
        let Some(oracle) = ExternalOracle::open("moves against the original's battle loop") else {
            return;
        };
        let dist = DistDir::locate();
        std::thread::scope(|scope| {
            for (edition, expected) in IDENTICAL {
                let (oracle, dist) = (&oracle, &dist);
                scope.spawn(move || {
                    let name = edition.as_str();
                    let trace = oracle.file(&format!("original-parity/{name}.trace"));
                    oracle.file(&format!("original-parity/{name}.scenes"));
                    let db = dist.load_edition_db(edition);
                    let rows = report::compare(trace.parent().unwrap(), name, edition, &db);
                    let same = rows.iter().filter(|row| row.first.is_none()).count();
                    assert!(
                        same >= expected,
                        "{name}: {same} identical scenes instead of {expected}"
                    );
                });
            }
        });
    }

    /// Needs the recordings described in `docs/original-parity.md`, in `original-parity/` below
    /// `LF2_ORACLE_DIR`.
    #[test]
    #[ignore = "requires dist/ and recordings of the original"]
    fn every_stage_entry_comes_on_like_in_the_original() {
        let Some(oracle) = ExternalOracle::open("stage entries against the original's") else {
            return;
        };
        let dist = DistDir::locate();
        for edition in Edition::ALL {
            let name = edition.as_str();
            oracle.file(&format!("original-parity/{name}.stages"));
            let trace = oracle.file(&format!("original-parity/{name}.stage-trace"));
            let db = dist.load_edition_db(edition);
            let outcome = stage::compare(trace.parent().unwrap(), name, edition, &db);
            assert!(outcome.entries > 1000, "{name}: {}", outcome.entries);
            assert_eq!(outcome.different, Vec::<String>::new(), "{name}");
        }
    }

    /// Walks through a chapter, as stage/difficulty/players, that must part from the original.
    const DEPARTURES: [(Edition, &[&str]); 5] = [
        (Edition::Vanilla, &[]),
        // The object pool runs full, and the port gives up clones to let the last enemies on.
        (Edition::Kate1, &["40/2/4"]),
        // A Bandit that hides in the air of the secret room is brought within the players' reach.
        (Edition::Kate2, &["40/-1/1", "40/2/4"]),
        (
            Edition::Kate3,
            &[
                // The original never opens the exit of a stage whose last two phases share a bound.
                "0/-1/1", "0/0/2", "0/1/1", "0/1/3", "0/2/4", "10/-1/1", "10/0/2", "10/1/1",
                "10/1/3", "10/2/4",
                // The exit lies beyond the background, where nobody can go.
                "30/-1/1", "30/0/2", "30/1/1", "30/1/3",
            ],
        ),
        (Edition::Ntsd, &[]),
    ];

    /// Needs the recordings described in `docs/original-parity.md`, in `original-parity/` below
    /// `LF2_ORACLE_DIR`.
    #[test]
    #[ignore = "requires dist/ and recordings of the original"]
    fn stages_go_on_like_in_the_original() {
        let Some(oracle) = ExternalOracle::open("stage progress against the original's") else {
            return;
        };
        let dist = DistDir::locate();
        for (edition, departures) in DEPARTURES {
            let name = edition.as_str();
            oracle.file(&format!("original-parity/{name}.flow"));
            let trace = oracle.file(&format!("original-parity/{name}.flow-trace"));
            let db = dist.load_edition_db(edition);
            let outcome = flow::compare(trace.parent().unwrap(), name, edition, &db);
            assert!(outcome.phases > 500, "{name}: {}", outcome.phases);
            let mut different: Vec<&str> = (outcome.different.iter())
                .filter_map(|line| line.split_whitespace().next())
                .collect();
            different.sort_unstable();
            let details = outcome.different.join("\n");
            assert_eq!(different, departures, "{name}:\n{details}");
        }
    }

    /// Needs the recordings described in `docs/original-parity.md`, in `original-parity/` below
    /// `LF2_ORACLE_DIR`. The other two editions differ in a few walks nobody has explained yet.
    #[test]
    #[ignore = "requires dist/ and recordings of the original"]
    fn whole_ticks_of_a_stage_go_like_in_the_original() {
        let Some(oracle) = ExternalOracle::open("whole ticks of a stage against the original's")
        else {
            return;
        };
        let dist = DistDir::locate();
        // In NTSD the clones of the sand creatures in 1-1 fall with their master.
        let sand = ["0/-1/1", "0/0/2", "0/1/1", "0/2/4"];
        for (edition, departures, agreed) in [
            (Edition::Vanilla, &[][..], (30, 21_000)),
            (Edition::Kate1, &[], (25, 17_500)),
            (Edition::Ntsd, &sand, (25, 17_176)),
        ] {
            let name = edition.as_str();
            oracle.file(&format!("original-parity/{name}.flow"));
            let trace = oracle.file(&format!("original-parity/{name}.whole-trace"));
            let db = dist.load_edition_db(edition);
            let outcome = whole::compare(trace.parent().unwrap(), name, edition, &db);
            let mut different: Vec<&str> = (outcome.different.iter())
                .filter_map(|line| line.split_whitespace().next())
                .collect();
            different.sort_unstable();
            let details = outcome.different.join("\n");
            assert_eq!(different, departures, "{name}:\n{details}");
            assert_eq!((outcome.walks, outcome.agreed), agreed, "{name}");
        }
    }
}
