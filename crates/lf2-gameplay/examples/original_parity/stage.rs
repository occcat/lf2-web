//! Every entry of every stage, brought on by the original's `0x00437400` and by the port.

use crate::{
    report::difference,
    scene::{numbers, Tick},
};
use lf2_core::{Edition, GameMode};
use lf2_data::{AssetDb, BackgroundDef};
use lf2_gameplay::{
    FrameInput, Object, StageRuntime, StageSpawnEnv, StageUnitSpawnState, WorldState,
    DEFAULT_HERO_BAG,
};
use std::{
    fmt::Write,
    fs::{self, File},
    io::{BufRead, BufReader, Read},
    path::Path,
};

/// Ticks played after a phase has come on. The original side has no computer players, so the
/// comparison ends where the port's start to move.
const TICKS: usize = 12;

/// Id, x, hp, times, reserve, join, join_reserve, act, y: the order of the original's record.
type Entry = [i32; 9];

/// A phase as both sides play it.
struct Phase {
    name: String,
    bound: i32,
    difficulty: i32,
    /// Where the random draws stand.
    random: [i32; 2],
    /// Width and depth of the background.
    arena: [i32; 3],
    ticks: usize,
    entries: Vec<Entry>,
}

/// Lists all phases for `tools/original_parity/run.cjs`, one per line, in each difficulty. The first
/// line is the bag of heroes, which the original keeps in its data segment.
pub fn list(db: &AssetDb) -> String {
    let mut out = String::from("#");
    for hero in DEFAULT_HERO_BAG {
        write!(out, "\t{hero}").unwrap();
    }
    out.push('\n');
    let mut count = 0;
    let mut line = |name: &str, bound: i32, stage: u32, ticks: usize, entries: &str| {
        // The background of the chapter, as the app picks it.
        let background = (stage / 10).min(5) as usize + 1;
        let arena = db.backgrounds.get(background).unwrap_or(&db.backgrounds[0]);
        for difficulty in [-1, 0, 1, 2] {
            count += 1;
            let ticks = if difficulty == 1 { ticks } else { 0 };
            writeln!(
                out,
                "{name}/{difficulty}\t{bound}\t{difficulty}\t{},{}\t{},{},{}\t{ticks}\t{entries}",
                count * 83 % 1234,
                count * 211 % 3000,
                arena.width,
                arena.zboundary_min,
                arena.zboundary_max,
            )
            .unwrap();
        }
    };
    for (id, stage) in &db.stages.stages {
        for (index, phase) in stage.phases.iter().enumerate() {
            let entries: Vec<String> = phase
                .enemies
                .iter()
                .map(|e| {
                    let fields = [
                        e.id as i32,
                        e.spawn_x,
                        e.hp,
                        e.times as i32,
                        e.reserve,
                        e.join,
                        e.join_reserve,
                        e.act,
                        e.spawn_y,
                    ];
                    fields.map(|f| f.to_string()).join(",")
                })
                .collect();
            let name = format!("{id}:{index}");
            line(&name, phase.bound, *id, TICKS, &entries.join(";"));
        }
    }
    // More than two rounds of the bag, and both ends of the phase many times.
    for (name, entry) in [
        ("heroes", "1000,-1000,500,1,0,0,0,9,0"),
        ("bandits", "3000,-1000,60,1,0,0,0,9,0"),
        ("hunters", "3001,400,60,1,2,90,1,9,-50"),
    ] {
        line(name, 900, 0, 0, &[entry; 40].join(";"));
    }
    out
}

fn parse(text: &str) -> impl Iterator<Item = Phase> + '_ {
    text.lines().skip(1).map(|line| {
        let columns: Vec<&str> = line.split('\t').collect();
        let &[name, bound, difficulty, random, arena, ticks, entries] = columns.as_slice() else {
            panic!("malformed phase: {line}");
        };
        Phase {
            name: name.to_owned(),
            bound: bound.parse().unwrap(),
            difficulty: difficulty.parse().unwrap(),
            random: numbers(random)[0],
            arena: numbers(arena)[0],
            ticks: ticks.parse().unwrap(),
            entries: numbers(entries),
        }
    })
}

/// What [`Tick`] does not say about a new object.
const BIRTH: [&str; 9] = [
    "whole x",
    "whole y",
    "whole z",
    "reserve",
    "join",
    "join_reserve",
    "owner",
    "max_hp",
    "last frame",
];

fn birth(o: &Object) -> [i32; BIRTH.len()] {
    [
        o.x,
        o.y,
        o.z,
        o.reserve,
        o.join_hp,
        o.join_reserve,
        o.owner,
        o.max_hp,
        o.frame_id2 as i32,
    ]
}

fn integers(trace: &mut impl Read, count: usize) -> Vec<i32> {
    let mut bytes = vec![0; 4 * count];
    trace
        .read_exact(&mut bytes)
        .expect("the recording ends too early");
    bytes
        .chunks_exact(4)
        .map(|b| i32::from_le_bytes(b.try_into().unwrap()))
        .collect()
}

impl Phase {
    /// Brings on all entries in the port and returns the slot each of them got.
    fn enter(&self, db: &AssetDb, edition: Edition) -> (WorldState, Vec<i32>) {
        let mut world = WorldState::new(edition);
        world.mode = GameMode::Vs;
        world.difficulty = self.difficulty;
        let [width, zboundary_min, zboundary_max] = self.arena;
        let arena = BackgroundDef {
            width,
            zboundary_min,
            zboundary_max,
            ..db.backgrounds[0].clone()
        };
        world.set_background(&arena, 0);
        let table = *world.rng.table();
        let [i, j] = self.random.map(|v| v as u32);
        world.rng.load_table(&table, i, j);

        let env = StageSpawnEnv {
            difficulty: self.difficulty,
            bound: self.bound,
            bg_zmin: zboundary_min,
            bg_zmax: zboundary_max,
            slot_reserved: None,
        };
        let mut runtime = StageRuntime::new();
        let mut enter = |entry: &Entry| {
            let &[id, spawn_x, hp, _, reserve, join_hp, join_reserve, act, spawn_y] = entry;
            let mut unit = StageUnitSpawnState {
                id,
                spawn_x,
                hp,
                reserve,
                join_hp,
                join_reserve,
                act,
                spawn_y,
                ..Default::default()
            };
            runtime.spawn_unit(&mut world.pool, db, &mut world.rng, &mut unit, 0, env)
        };
        let slots = self.entries.iter().map(&mut enter).collect();
        (world, slots)
    }
}

/// How the entries of an edition compare.
#[derive(Default)]
pub struct Outcome {
    pub entries: usize,
    /// Entries that differ in any field when their phase has come on.
    pub different: Vec<String>,
    /// Phases played on, and the first difference in each of them.
    pub played: usize,
    pub later: Vec<String>,
}

/// Brings on every phase in the port and compares it with the recording.
pub fn compare(dir: &Path, name: &str, edition: Edition, db: &AssetDb) -> Outcome {
    let text = fs::read_to_string(dir.join(format!("{name}.stages"))).unwrap();
    let path = dir.join(format!("{name}.stage-trace"));
    let file = File::open(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let mut trace = BufReader::new(file);
    let mut outcome = Outcome::default();
    for phase in parse(&text) {
        let (mut world, slots) = phase.enter(db, edition);
        let expected = integers(&mut trace, slots.len());
        let original = Tick::read(&mut trace);
        let births: Vec<Vec<i32>> = (0..original.objects.len())
            .map(|_| integers(&mut trace, BIRTH.len()))
            .collect();
        let port = Tick::of(&world, db);

        outcome.entries += slots.len();
        for (index, slot) in slots.iter().enumerate() {
            let place = format!("{}#{index} id {}", phase.name, phase.entries[index][0]);
            if *slot != expected[index] {
                let values = format!("{place}: slot {} vs {slot}", expected[index]);
                outcome.different.push(values);
                continue;
            }
            let at = |side: &Tick| side.objects.iter().position(|o| i32::from(o.slot) == *slot);
            let (Some(o), Some(p)) = (at(&original), at(&port)) else {
                continue; // The edition has no such object, and neither side brought one on.
            };
            let alone = |side: &Tick, k: usize| Tick {
                draws: 0,
                objects: vec![side.objects[k]],
            };
            let mut found: Vec<String> = difference(&alone(&original, o), &alone(&port, p))
                .map(|(_, detail)| detail)
                .into_iter()
                .collect();
            let object = birth(&world.pool.slots[*slot as usize]);
            for ((field, o), p) in BIRTH.iter().zip(&births[o]).zip(object) {
                if *o != p {
                    found.push(format!("{field} {o} vs {p}"));
                }
            }
            if !found.is_empty() {
                let values = format!("{place}: {}", found.join(", "));
                outcome.different.push(values);
            }
        }
        if original.draws != port.draws {
            let values = format!("{}: draws {} vs {}", phase.name, original.draws, port.draws);
            outcome.different.push(values);
        }

        let mut first = None;
        for tick in 1..=phase.ticks {
            world.step_frame(db, &FrameInput::default());
            let (original, port) = (Tick::read(&mut trace), Tick::of(&world, db));
            first = first.or_else(|| {
                difference(&original, &port)
                    .filter(|(kind, _)| !matches!(*kind, "wait" | "random"))
                    .map(|(kind, detail)| format!("{} t{tick} {kind} {detail}", phase.name))
            });
        }
        outcome.played += usize::from(phase.ticks > 0);
        outcome.later.extend(first);
    }
    let rest = trace.fill_buf().unwrap();
    assert!(
        rest.is_empty(),
        "{name}.stage-trace does not belong to {name}.stages"
    );
    outcome
}

/// Writes `<edition>.stages.tsv`, a line per difference, and returns a one-line summary.
pub fn write(dir: &Path, name: &str, outcome: &Outcome) -> String {
    let mut table = String::from("when\tdifference\n");
    for (when, lines) in [("entry", &outcome.different), ("later", &outcome.later)] {
        for line in lines {
            writeln!(table, "{when}\t{line}").unwrap();
        }
    }
    fs::write(dir.join(format!("{name}.stages.tsv")), table).unwrap();
    format!(
        "{} of {} entries differ, {} of {} phases do within {TICKS} ticks",
        outcome.different.len(),
        outcome.entries,
        outcome.later.len(),
        outcome.played
    )
}
