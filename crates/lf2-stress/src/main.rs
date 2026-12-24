#![forbid(unsafe_code)]

//! Smoothness stress runner. See `docs/gameplay-tests.md`.
//!
//! `plan` lists the cases, `run` plays them natively, `tools/stress_wasm.cjs` plays the same plan
//! on the Wasm build, and `report` turns any number of runs into one Markdown file.

mod census;
mod drive;
mod frames;
mod plan;
mod report;
mod stats;

use drive::Player;
use frames::{Run, RunWriter, COLUMNS};
use lf2_core::Edition;
use lf2_testkit::dist::DistDir;
use plan::{Case, Scope};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

const USAGE: &str = "usage:
  lf2-stress plan --matrix FILE --out FILE [--editions LIST] [--stride N] [--seeds N]
                  [--stage-ticks N] [--brawl-ticks N]
  lf2-stress run --plan FILE --out DIR [--label TEXT] [--threads N] [--cases LIST] [--repeat N]
  lf2-stress census --out FILE
  lf2-stress report --plan FILE --out FILE [--top N] RUN_DIR...";

/// Every file kind the engine reads during a match.
pub const MATCH_EXTENSIONS: &[&str] = &["dat", "txt", "bmp", "wav"];

type Result<T> = std::result::Result<T, Box<dyn Error + Send + Sync>>;

struct Args {
    options: BTreeMap<String, String>,
    positional: Vec<String>,
}

impl Args {
    fn parse(raw: impl IntoIterator<Item = String>) -> Result<Self> {
        let mut args = Self {
            options: BTreeMap::new(),
            positional: Vec::new(),
        };
        let mut raw = raw.into_iter();
        while let Some(arg) = raw.next() {
            match arg.strip_prefix("--") {
                Some(name) => {
                    let value = raw
                        .next()
                        .ok_or_else(|| format!("--{name} needs a value"))?;
                    args.options.insert(name.to_string(), value);
                }
                None => args.positional.push(arg),
            }
        }
        Ok(args)
    }

    fn path(&self, name: &str) -> Result<PathBuf> {
        let value = self.options.get(name);
        Ok(value
            .ok_or_else(|| format!("--{name} is required\n{USAGE}"))?
            .into())
    }

    fn number(&self, name: &str, default: usize) -> Result<usize> {
        self.options
            .get(name)
            .map_or(Ok(default), |v| Ok(v.parse()?))
    }

    fn list(&self, name: &str) -> Option<Vec<&str>> {
        Some(self.options.get(name)?.split(',').collect())
    }
}

fn main() -> Result<()> {
    let mut raw = std::env::args().skip(1);
    let command = raw.next().unwrap_or_default();
    let args = Args::parse(raw)?;
    match command.as_str() {
        "plan" => make_plan(&args),
        "run" => run(&args),
        "census" => census::write(&DistDir::locate(), &args.path("out")?),
        "report" => make_report(&args),
        _ => Err(USAGE.into()),
    }
}

fn make_plan(args: &Args) -> Result<()> {
    let dist = DistDir::locate();
    let matrix: Value = serde_json::from_slice(&fs::read(args.path("matrix")?)?)?;
    let scope = Scope {
        skill_stride: args.number("stride", 1)?,
        stage_ticks: args.number("stage-ticks", 600)?,
        brawl_ticks: args.number("brawl-ticks", 900)?,
        seeds: args.number("seeds", 1)? as u32,
    };
    let editions = match args.list("editions") {
        Some(names) => names
            .into_iter()
            .map(|name| {
                plan::edition_by_name(name).ok_or_else(|| format!("unknown edition {name}").into())
            })
            .collect::<Result<Vec<_>>>()?,
        None => Edition::ALL.to_vec(),
    };
    let mut cases = Vec::new();
    for edition in editions {
        let found = plan::build(
            &dist.load_edition_db(edition),
            &matrix[edition.as_str()],
            scope,
        );
        println!("{}: {} cases", edition.as_str(), found.len());
        cases.extend(found);
    }
    fs::write(args.path("out")?, plan::to_json(&cases).to_string())?;
    Ok(())
}

fn load_plan(path: &Path) -> Result<Vec<Case>> {
    let value: Value = serde_json::from_slice(&fs::read(path)?)?;
    plan::from_json(&value).ok_or_else(|| format!("{}: malformed plan", path.display()).into())
}

fn run(args: &Args) -> Result<()> {
    let plan = load_plan(&args.path("plan")?)?;
    let out = args.path("out")?;
    let cores = std::thread::available_parallelism()?.get();
    let threads = args.number("threads", cores)?.max(1);
    let mut selected: Vec<usize> = match args.list("cases") {
        Some(list) => list
            .into_iter()
            .map(str::parse)
            .collect::<std::result::Result<_, _>>()?,
        None => (0..plan.len()).collect(),
    };
    if let Some(bad) = selected.iter().find(|&&case| case >= plan.len()) {
        return Err(format!("case {bad} is not in the plan").into());
    }
    selected = selected.repeat(args.number("repeat", 1)?.max(1));

    let mut writers = (0..threads)
        .map(|worker| RunWriter::create(&out, worker))
        .collect::<std::io::Result<Vec<_>>>()?;
    let dist = DistDir::locate();
    let start = Instant::now();
    for edition in Edition::ALL {
        let jobs: Vec<usize> = selected
            .iter()
            .copied()
            .filter(|&case| plan[case].edition == edition)
            .collect();
        if jobs.is_empty() {
            continue;
        }
        let vfs = dist.load_vfs(edition, MATCH_EXTENSIONS);
        let next = AtomicUsize::new(0);
        std::thread::scope(|scope| {
            let workers: Vec<_> = writers
                .iter_mut()
                .take(jobs.len())
                .map(|writer| {
                    let (vfs, plan, jobs, next) = (&vfs, &plan, &jobs, &next);
                    scope.spawn(move || -> std::io::Result<()> {
                        let mut player = Player::new(edition, vfs.clone());
                        while let Some(&case) = jobs.get(next.fetch_add(1, Ordering::Relaxed)) {
                            let (log, frames) = player.run(case, &plan[case]);
                            writer.write(&log, &frames)?;
                        }
                        Ok(())
                    })
                })
                .collect();
            workers
                .into_iter()
                .try_for_each(|worker| worker.join().expect("worker panicked"))
        })?;
        println!(
            "{}: {} cases, {:.1}s elapsed",
            edition.as_str(),
            jobs.len(),
            start.elapsed().as_secs_f32()
        );
    }
    writers.into_iter().try_for_each(RunWriter::finish)?;
    let label = args.options.get("label").map_or("native", String::as_str);
    let meta = json!({
        "label": label,
        "target": format!("{}-{}", std::env::consts::ARCH, std::env::consts::OS),
        "threads": threads,
        "cores": cores,
        "seconds": start.elapsed().as_secs_f32(),
        "columns": COLUMNS,
    });
    fs::write(out.join("run.json"), meta.to_string())?;
    Ok(())
}

fn make_report(args: &Args) -> Result<()> {
    if args.positional.is_empty() {
        return Err(USAGE.into());
    }
    let plan = load_plan(&args.path("plan")?)?;
    let runs = args
        .positional
        .iter()
        .map(|dir| Run::load(Path::new(dir)))
        .collect::<std::io::Result<Vec<_>>>()?;
    let text = report::render(&plan, &runs, args.number("top", 15)?);
    fs::write(args.path("out")?, text)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arguments_split_into_options_and_run_directories() {
        let args = Args::parse(["--top", "3", "a", "--cases", "1,2", "b"].map(String::from));
        let args = args.unwrap();
        assert_eq!(args.number("top", 15).unwrap(), 3);
        assert_eq!(args.number("seeds", 7).unwrap(), 7);
        assert_eq!(args.list("cases").unwrap(), ["1", "2"]);
        assert_eq!(args.positional, ["a", "b"]);
        assert!(args.path("out").is_err());
        assert!(Args::parse(["--top".to_string()]).is_err());
    }
}
