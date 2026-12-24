//! Looks through the game files for anything that would show up wrong or not at all on screen,
//! without running the game. See `docs/asset-audit.md`.
//!
//! ```text
//! cargo run --release -p lf2-render --example asset_audit -- <dir> [<edition>...]
//! ```

mod bitmap;
mod finding;
mod kept;
mod objects;
mod original;
mod placement;
mod reach;
mod report;
mod scenes;
#[cfg(test)]
mod tests;
mod ui;

use bitmap::Bitmaps;
use finding::Finding;
use lf2_core::{to_lower_posix_path, Edition, MemoryVfs};
use lf2_data::AssetDb;
use lf2_testkit::dist::{edition_db_from_vfs, DistDir};
use lf2_testkit::report_skipped;
use report::{Results, Totals};
use serde_json::Value;
use std::collections::BTreeSet;
use std::fmt::Write;
use std::{fs, path::Path};

/// Names of everything an edition ships.
#[derive(Default)]
struct Shipped {
    files: BTreeSet<String>,
    /// `None` where nobody put any music, which no check needs.
    music: Option<BTreeSet<String>>,
}

fn audit(db: &AssetDb, vfs: &MemoryVfs, shipped: &Shipped) -> (Totals, Vec<Finding>) {
    let bitmaps = Bitmaps::new(vfs);
    let mut findings = Vec::new();
    let objects = objects::load(db, &bitmaps);
    objects::check(db, &bitmaps, &objects, &mut findings);
    scenes::check_backgrounds(db, &bitmaps, &mut findings);
    scenes::check_stages(db, shipped.music.as_ref(), &mut findings);
    scenes::check_sounds(db, &objects, &shipped.files, &mut findings);
    ui::check(&bitmaps, &mut findings);
    kept::mark(db.edition, &mut findings);
    findings.sort_by_key(|f| (f.cause, f.severity, f.known.is_some()));
    let frames = || db.files.iter().flat_map(|file| &file.frames.frames);
    let totals = Totals {
        objects: db.files.len(),
        frames: frames().count(),
        pictures: frames().filter(|f| f.pic != objects::INVISIBLE).count(),
        sheets: db.files.iter().map(|file| file.sheets.len()).sum(),
        backgrounds: db.backgrounds.len(),
        layers: db.backgrounds.iter().map(|bg| bg.layers.len()).sum(),
        stages: db.stages.stages.len(),
        sounds: db.sound_paths.len(),
        ui: ui::count(),
    };
    (totals, findings)
}

/// Building the assets without `ffmpeg` leaves the music out.
fn has_music(dist: &DistDir) -> bool {
    dist.root().join("bgm").is_dir()
}

/// Files and music tracks in the manifest that are really there.
fn shipped(dist: &DistDir, edition: Edition) -> Shipped {
    let exists = |path: &str| dist.root().join(path).is_file();
    let entries = dist.manifest(edition).entries;
    let present = entries.into_iter().filter(|entry| exists(&entry.url));
    let path = dist
        .root()
        .join(format!("manifests/{}.json", edition.as_str()));
    let text = fs::read_to_string(path).expect("read before");
    let manifest: Value = serde_json::from_str(&text).expect("parsed before");
    let tracks = manifest["bgm"].as_object().into_iter().flatten();
    let playable = tracks.filter(|(_, file)| file.as_str().is_some_and(exists));
    let music: BTreeSet<String> = playable
        .map(|(name, _)| to_lower_posix_path(name))
        .collect();
    Shipped {
        files: present
            .map(|e| to_lower_posix_path(&e.logical_path))
            .collect(),
        music: has_music(dist).then_some(music),
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [dir, editions @ ..] = args.as_slice() else {
        panic!("usage: asset_audit <dir> [<edition>...]");
    };
    let (dir, dist) = (Path::new(dir), DistDir::locate());
    fs::create_dir_all(dir).expect("output directory");
    let wanted = |e: &&Edition| editions.is_empty() || editions.iter().any(|n| n == e.as_str());
    let results = audit_editions(&dist, Edition::ALL.iter().filter(wanted).copied());
    for (edition, (_, findings)) in &results {
        let mut lines = String::new();
        for finding in findings {
            writeln!(lines, "{}", finding.to_json(*edition)).unwrap();
        }
        let path = dir.join(format!("{}.jsonl", edition.as_str()));
        fs::write(path, lines).expect("result file");
        println!("{}: {} findings", edition.as_str(), findings.len());
    }
    fs::write(dir.join("summary.md"), report::write(&results)).expect("summary file");
}

fn audit_editions(dist: &DistDir, editions: impl Iterator<Item = Edition>) -> Results {
    if !has_music(dist) {
        report_skipped("bgm", "music of the stages", "no dist/bgm");
    }
    std::thread::scope(|scope| {
        let audits = editions.map(|edition| {
            let audit = move || {
                let vfs = dist.load_vfs(edition, &["dat", "txt", "bmp"]);
                let db = edition_db_from_vfs(edition, &vfs);
                audit(&db, &vfs, &shipped(dist, edition))
            };
            (edition, scope.spawn(audit))
        });
        let audits: Vec<_> = audits.collect();
        let joined = audits
            .into_iter()
            .map(|(e, audit)| (e, audit.join().expect("audit")));
        joined.collect()
    })
}
