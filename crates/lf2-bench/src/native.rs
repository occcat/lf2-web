//! Command line: `lf2-bench [--edition NAME] [FILTER]` or `lf2-bench --trace [--edition NAME]`.

use lf2_bench::{edition_cases, load_app, synthetic_cases, trace::trace_edition, Case};
use lf2_core::{Edition, MemoryVfs};
use lf2_testkit::dist::DistDir;
use std::time::{Duration, Instant};

/// Short samples rarely get preempted, so the median stays meaningful on a busy machine.
const SAMPLE_TARGET: Duration = Duration::from_micros(500);
const SAMPLES: usize = 401;
const CASE_BUDGET: Duration = Duration::from_secs(3);

pub fn run() {
    let mut trace = false;
    let mut editions = Vec::new();
    let mut filter = String::new();
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--trace" => trace = true,
            "--edition" => {
                let name = args.next().unwrap_or_default();
                let edition = Edition::ALL.into_iter().find(|e| e.as_str() == name);
                editions.push(edition.unwrap_or_else(|| panic!("unknown edition `{name}`")));
            }
            _ => filter = arg,
        }
    }

    if trace {
        if editions.is_empty() {
            editions = Edition::ALL.to_vec();
        }
        for edition in editions {
            let vfs = edition_vfs(&DistDir::locate(), edition);
            print!("{}", trace_edition(&mut load_app(edition, vfs), 3));
        }
        return;
    }

    println!(
        "{:<34}{:>12}{:>12}{:>9}",
        "case", "median us", "min us", "samples"
    );
    for mut case in synthetic_cases() {
        measure(&mut case, &filter);
    }
    let Some(dist) = DistDir::find() else {
        println!("no dist/ on this machine, skipping the cases with real frames");
        return;
    };
    if editions.is_empty() {
        editions.push(Edition::Vanilla);
    }
    for edition in editions {
        for mut case in edition_cases(edition, edition_vfs(&dist, edition)) {
            measure(&mut case, &filter);
        }
    }
}

fn edition_vfs(dist: &DistDir, edition: Edition) -> MemoryVfs {
    dist.load_vfs(edition, &["dat", "txt", "bmp"])
}

/// Prints the time of one run of `case`: the median and the fastest of many short samples.
fn measure(case: &mut Case, filter: &str) {
    if !case.name.contains(filter) {
        return;
    }
    let mut time_runs = |runs: u32| {
        let start = Instant::now();
        for _ in 0..runs {
            case.run();
        }
        start.elapsed()
    };
    time_runs(3);
    let mut runs = 1;
    while time_runs(runs) < SAMPLE_TARGET {
        runs *= 2;
    }
    let started = Instant::now();
    let mut samples = Vec::with_capacity(SAMPLES);
    while samples.len() < SAMPLES && (samples.len() < 9 || started.elapsed() < CASE_BUDGET) {
        samples.push(time_runs(runs).as_secs_f64() * 1e6 / f64::from(runs));
    }
    samples.sort_by(f64::total_cmp);
    let (median, min) = (samples[samples.len() / 2], samples[0]);
    println!(
        "{:<34}{median:>12.2}{min:>12.2}{:>9}",
        case.name,
        samples.len()
    );
}
