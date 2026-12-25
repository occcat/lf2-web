#![forbid(unsafe_code)]

//! Plays every move with real key presses and checks each drawn frame.
//! See `docs/gameplay-tests.md`.

mod album;
mod cases;
mod cells;
mod check;
mod expect;
mod explore;
mod moves;
mod picture;
mod plan;
mod report;
mod script;
mod session;
mod show;
mod trail;

use album::Album;
use cases::Cases;
use explore::{Explorer, FrameKey};
use lf2_core::{Edition, MemoryVfs, TYPE_CHARACTER};
use lf2_data::AssetDb;
use lf2_testkit::dist::DistDir;
use plan::{Job, Scope};
use report::{Looks, Totals};
use session::Session;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{mpsc, Arc};
use std::time::Instant;

const USAGE: &str = "usage:
  lf2-visual run --out DIR [--editions LIST] [--fighters IDS] [--opponents N] [--crowds N]
                 [--duels no] [--threads N] [--cases yes] [--known FILES]
  lf2-visual show --scene TEXT --out FILE [--script TEXT] [--from TICK] [--to TICK] [--every N]
                  [--slot N] [--size N] [--columns N] [--follow yes]";

/// What drawing needs. Sounds are never decoded.
const EXTENSIONS: &[&str] = &["dat", "txt", "bmp"];

type Result<T> = std::result::Result<T, Box<dyn Error + Send + Sync>>;

pub struct Args(BTreeMap<String, String>);

impl Args {
    fn parse(raw: impl IntoIterator<Item = String>) -> Result<Self> {
        let mut raw = raw.into_iter();
        let mut options = BTreeMap::new();
        while let Some(name) = raw.next() {
            let name = name.strip_prefix("--").ok_or(USAGE)?.to_string();
            let value = raw
                .next()
                .ok_or_else(|| format!("--{name} needs a value"))?;
            options.insert(name, value);
        }
        Ok(Self(options))
    }

    fn text(&self, name: &str) -> Result<&str> {
        let value = self.0.get(name).map(String::as_str);
        value.ok_or_else(|| format!("--{name} is required\n{USAGE}").into())
    }

    fn number<T: std::str::FromStr>(&self, name: &str, default: T) -> Result<T>
    where
        T::Err: Error + Send + Sync + 'static,
    {
        let value = self.0.get(name);
        Ok(value
            .map(|text| text.parse())
            .transpose()?
            .unwrap_or(default))
    }

    fn list(&self, name: &str) -> Vec<&str> {
        let value = self.0.get(name);
        value.map_or_else(Vec::new, |text| text.split(',').collect())
    }
}

fn main() -> Result<()> {
    let mut raw = std::env::args().skip(1);
    let command = raw.next().unwrap_or_default();
    let args = Args::parse(raw)?;
    match command.as_str() {
        "run" => run(&args),
        "show" => show::show(&args),
        _ => Err(USAGE.into()),
    }
}

fn run(args: &Args) -> Result<()> {
    let out = PathBuf::from(args.text("out")?);
    let names = args.list("editions");
    let editions: Vec<Edition> = Edition::ALL
        .into_iter()
        .filter(|edition| names.is_empty() || names.contains(&edition.as_str()))
        .collect();
    if editions.is_empty() || (!names.is_empty() && editions.len() != names.len()) {
        return Err("unknown edition".into());
    }
    let fighters = args.list("fighters");
    let fighters: Vec<u32> = fighters
        .into_iter()
        .map(str::parse)
        .collect::<std::result::Result<_, _>>()?;
    let scope = Scope {
        crowds: args.number("crowds", 40)?,
        opponents: args.number("opponents", 0)?,
        duels: args.0.get("duels").is_none_or(|duels| duels != "no"),
    };
    let cores = std::thread::available_parallelism()?.get();
    let threads = args.number("threads", cores)?.max(1);
    let cases = args.0.contains_key("cases");
    let mut known = HashSet::new();
    for path in args.list("known") {
        known.extend(report::known_looks(Path::new(path))?);
    }
    for edition in editions {
        let out = out.join(edition.as_str());
        run_edition(edition, &fighters, scope, threads, cases, &out, &mut known)?;
    }
    Ok(())
}

fn run_edition(
    edition: Edition,
    fighters: &[u32],
    scope: Scope,
    threads: usize,
    cases: bool,
    out: &Path,
    known: &mut HashSet<String>,
) -> Result<()> {
    let begin = Instant::now();
    fs::create_dir_all(out)?;
    let vfs = DistDir::locate().load_vfs(edition, EXTENSIONS);
    let db = Session::new(edition, vfs.clone()).db;
    let jobs = plan::jobs(edition, &db, fighters, scope);
    let album = Album::default();
    let cases = cases.then(|| Cases::create(&out.join("cases.txt"), &db));
    let cases = cases.transpose()?;
    let table = Table {
        edition,
        vfs: &vfs,
        album: &album,
        cases: cases.as_ref(),
    };
    let mut totals = Totals::default();
    let mut retried = BTreeSet::new();
    let mut jobs = jobs;
    // Commands may lead to poses with commands of their own.
    while !jobs.is_empty() {
        table.play(&jobs, threads, &mut totals);
        jobs = plan::retries(&db, &totals, &mut retried);
    }
    if let Some(cases) = cases {
        println!("{} ways to draw an object written down", cases.finish()?);
    }
    let seconds = begin.elapsed().as_secs_f32();
    let looks = report::looks(&db, &vfs, &totals);
    let covered = album.covered();
    write(out, &db, &totals, &looks, &covered, seconds)?;
    draw_sheets(out, &db, &album, &looks, known)?;
    let clear = looks.into_iter().filter(|(key, _)| !covered.contains(key));
    known.extend(clear.map(|(_, look)| look));
    Ok(())
}

/// Where the matches of an edition are played.
struct Table<'a> {
    edition: Edition,
    vfs: &'a MemoryVfs,
    album: &'a Album,
    cases: Option<&'a Cases>,
}

impl Table<'_> {
    /// Plays the matches and adds what they showed. The outcome does not depend on the number of
    /// threads.
    fn play(&self, jobs: &[Job], threads: usize, totals: &mut Totals) {
        let first = totals.jobs + totals.failed.len();
        let next = AtomicUsize::new(0);
        std::thread::scope(|threads_scope| {
            let (sender, receiver) = mpsc::channel();
            for _ in 0..threads.min(jobs.len()) {
                let (sender, vfs, next) = (sender.clone(), self.vfs.clone(), &next);
                threads_scope.spawn(move || {
                    let mut session = Session::new(self.edition, vfs);
                    while let Some((i, job)) = take(jobs, next) {
                        let explorer =
                            Explorer::new(&mut session, self.album, self.cases, job, first + i);
                        if sender.send((i, explorer.run())).is_err() {
                            break;
                        }
                    }
                });
            }
            drop(sender);
            // In the order of the plan, not in the one they finish in, and as soon as it allows: what the
            // matches saw takes many times the memory of the totals.
            let mut waiting = BTreeMap::new();
            let mut jobs = jobs.iter().enumerate().peekable();
            for (i, result) in receiver {
                waiting.insert(i, result);
                while let Some(result) = jobs.peek().and_then(|(i, _)| waiting.remove(i)) {
                    let scene = &jobs.next().expect("just looked at").1.scene;
                    match result {
                        Ok(outcome) => totals.add(outcome),
                        Err(reason) => totals.failed.push(format!("{scene}: {reason}")),
                    }
                }
            }
            for (_, job) in jobs {
                totals.failed.push(format!("{}: did not finish", job.scene));
            }
        });
    }
}

fn take<'a>(jobs: &'a [Job], next: &AtomicUsize) -> Option<(usize, &'a Job)> {
    let i = next.fetch_add(1, Ordering::Relaxed);
    Some((i, jobs.get(i)?))
}

fn write(
    out: &Path,
    db: &Arc<AssetDb>,
    totals: &Totals,
    looks: &Looks,
    covered: &BTreeSet<FrameKey>,
    seconds: f32,
) -> Result<()> {
    let summary = report::summary(totals, seconds);
    for (name, value) in [
        ("findings", report::findings(db, totals)),
        ("coverage", report::coverage(db, totals)),
        ("moves", report::failed_moves(db, totals)),
        ("reached", report::reached(totals)),
        ("frames", report::first_sites(totals, looks, covered)),
        ("summary", summary.clone()),
    ] {
        let text = serde_json::to_string_pretty(&value)?;
        fs::write(out.join(format!("{name}.json")), text)?;
    }
    println!("{}", serde_json::to_string_pretty(&summary)?);
    Ok(())
}

/// Contact sheets of all frames whose look is not `known` yet.
fn draw_sheets(
    out: &Path,
    db: &AssetDb,
    album: &Album,
    looks: &Looks,
    known: &HashSet<String>,
) -> Result<()> {
    let wanted = |key: &FrameKey| looks.get(key).is_some_and(|look| !known.contains(look));
    let edition = db.edition.as_str();
    let mut objects = Vec::new();
    for file in &db.files {
        if file.obj_type != TYPE_CHARACTER {
            objects.push(file.id);
            continue;
        }
        let title = format!("{edition} {} {}", file.id, file.name);
        for (i, sheet) in album.sheets(&title, &[file.id], wanted).iter().enumerate() {
            sheet.save(&out.join(format!("sheets/{:03}-{i}.png", file.id)))?;
        }
    }
    let sheets = album.sheets(&format!("{edition} objects"), &objects, wanted);
    for (i, sheet) in sheets.iter().enumerate() {
        sheet.save(&out.join(format!("sheets/objects-{i:02}.png")))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use check::Kind;
    use script::Scene;

    /// Battles among computer fighters and a stage, in every edition.
    #[test]
    #[ignore = "needs the game data in dist/"]
    fn battles_are_drawn_by_the_rules_of_the_original() {
        for edition in Edition::ALL {
            let vfs = DistDir::locate().load_vfs(edition, EXTENSIONS);
            let mut scenes: Vec<_> = (1..=4).map(|seed| Scene::crowd(edition, seed)).collect();
            scenes.push(Scene::stage(edition, 10, 1));
            let job = |scene| Job {
                scene,
                thorough: false,
                from: None,
            };
            let jobs: Vec<Job> = scenes.into_iter().map(job).collect();
            let mut totals = Totals::default();
            let album = Album::default();
            let table = Table {
                edition,
                vfs: &vfs,
                album: &album,
                cases: None,
            };
            table.play(&jobs, jobs.len(), &mut totals);
            assert!(totals.failed.is_empty(), "{:?}", totals.failed);
            assert!(totals.unfinished.is_empty(), "{:?}", totals.unfinished);
            let wrong = totals
                .findings
                .iter()
                .find(|(subject, _)| matches!(subject.kind, Kind::Mismatch | Kind::Gpu));
            assert!(wrong.is_none(), "{} {wrong:#?}", edition.as_str());
            assert!(totals.seen.len() > 300, "{}", totals.seen.len());
            assert!(totals.gpu_pictures > 0);
        }
    }
}
