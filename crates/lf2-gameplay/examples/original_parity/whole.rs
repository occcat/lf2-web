//! Whole ticks in stage mode, the original's `0x0041BC90` against [`WorldState::step_battle_frame`].
//!
//! `flow.rs` calls the function that directs a stage and nothing else, so it cannot see at which point
//! of a tick that happens. Here the chapters begin the same way, and then complete ticks run:
//!
//! * The original side has no computer players, so nobody but the players' own frames move them.
//! * The players are carried to the right, each at the speed of `flow.rs`.
//! * All enemies there fall together, at the tick 80 and every 90 ticks after that.
//!
//! `run.cjs` has the other half of these rules.

use crate::{
    flow::{is_enemy, parse, Walk},
    report::difference,
    scene::{integers, Tick},
};
use lf2_core::{Edition, MAX_OBJECTS};
use lf2_data::AssetDb;
use lf2_gameplay::{FrameInput, SimObserver, WorldState};
use std::{
    fmt::Write,
    fs::{self, File},
    io::{BufRead, BufReader},
    path::Path,
};

struct WithoutComputers;

impl SimObserver for WithoutComputers {
    fn computers_decide(&self) -> bool {
        false
    }
}

const STATE: [&str; 4] = ["stage", "phase", "player bound", "camera"];

fn state(world: &WorldState) -> [i32; STATE.len()] {
    let stage = &world.stage_runtime;
    [
        stage.current_stage_id as i32,
        if stage.phase_spawned {
            stage.current_phase as i32
        } else {
            -1
        },
        world.stage_player_x_bound,
        world.camera_x,
    ]
}

fn begin(walk: &Walk, db: &AssetDb, edition: Edition) -> WorldState {
    let mut world = walk.begin(db, edition);
    for &[slot, ..] in &walk.fighters {
        let fighter = &mut world.pool.slots[slot as usize];
        fighter.frame_id1 = 0;
        fighter.z = walk.arena[1] + 20;
        fighter.z_position = f64::from(fighter.z);
    }
    world
}

fn act(walk: &Walk, world: &mut WorldState, db: &AssetDb, tick: usize) {
    if tick % 90 == 80 {
        for slot in 20..MAX_OBJECTS {
            if is_enemy(world, db, slot) {
                let enemy = &mut world.pool.slots[slot];
                (enemy.hp, enemy.dark_hp) = (0, 0);
            }
        }
    }
    for &[slot, _, _, speed, _] in &walk.fighters {
        let fighter = &mut world.pool.slots[slot as usize];
        fighter.x_position += f64::from(speed);
        fighter.x = fighter.x_position as i32;
    }
}

/// How the walks of an edition compare.
#[derive(Default)]
pub struct Outcome {
    pub walks: usize,
    /// Ticks of the original, and those before the first difference of their walk.
    pub ticks: usize,
    pub agreed: usize,
    /// Walks in which the compiled original itself broke off.
    pub broken: usize,
    /// The first difference of each walk that has one.
    pub different: Vec<String>,
}

/// Plays the walks in the port and compares each tick with the recording.
pub fn compare(dir: &Path, name: &str, edition: Edition, db: &AssetDb) -> Outcome {
    let text = fs::read_to_string(dir.join(format!("{name}.flow"))).unwrap();
    let path = dir.join(format!("{name}.whole-trace"));
    let file = File::open(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let mut trace = BufReader::new(file);
    let mut outcome = Outcome::default();
    for mut walk in parse(&text) {
        walk.fighters.retain(|&[slot, ..]| slot < 8);
        walk.others.clear();
        let mut world = begin(&walk, db, edition);
        let mut first: Option<String> = None;
        outcome.walks += 1;
        for tick in 1.. {
            match integers::<1>(&mut trace) {
                [1] => outcome.ticks += 1,
                [end] => {
                    outcome.broken += usize::from(end < 0);
                    break;
                }
            }
            let expected = integers::<{ STATE.len() }>(&mut trace);
            let original = Tick::read(&mut trace);
            if first.is_some() {
                continue;
            }
            act(&walk, &mut world, db, tick);
            world.step_battle_frame(db, &FrameInput::default(), &mut WithoutComputers);
            let found = state(&world);
            let differs = (0..STATE.len()).find(|&k| expected[k] != found[k]);
            first = match (difference(&original, &Tick::of(&world, db)), differs) {
                (Some((kind, detail)), _) => Some(format!("{kind} {detail}")),
                (_, Some(k)) => Some(format!("{} {} vs {}", STATE[k], expected[k], found[k])),
                _ => None,
            }
            .map(|detail| format!("{} t{tick} {detail}", walk.name));
            outcome.agreed += usize::from(first.is_none());
        }
        outcome.different.extend(first);
    }
    let rest = trace.fill_buf().unwrap();
    assert!(
        rest.is_empty(),
        "{name}.whole-trace does not belong to {name}.flow"
    );
    outcome
}

/// Returns a one-line summary, followed by a line for every walk that differs.
pub fn report(outcome: &Outcome) -> String {
    let mut out = format!(
        "{} of {} walks differ in whole ticks, {} of {} ticks before that",
        outcome.different.len(),
        outcome.walks,
        outcome.agreed,
        outcome.ticks
    );
    if outcome.broken > 0 {
        write!(out, ", {} broken off by the original", outcome.broken).unwrap();
    }
    for line in &outcome.different {
        write!(out, "\n  {line}").unwrap();
    }
    out
}
