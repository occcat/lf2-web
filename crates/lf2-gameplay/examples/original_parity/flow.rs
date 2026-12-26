//! Every chapter from its first stage to "STAGE CLEAR!" and beyond, directed by the original's
//! `0x00437860` with `0x00436FC0` and by the port's `WorldState::step_stage`.
//!
//! Nobody fights. In each tick both sides do the same things before the function runs:
//!
//! * An enemy who was there for `life` ticks and a few more, depending on its slot, disappears. If
//!   it can join, it joins.
//! * The fighters walk to the right as far as they may, each at its own speed, and lose HP. Whoever
//!   has none left stays where they are.
//! * When the chapter is over, the ticks are counted, and after 144 of them somebody presses a key.
//!
//! `run.cjs` has the other half of these rules.

use crate::{
    report::difference,
    scene::{integers, numbers, Tick},
};
use lf2_core::{Edition, MAX_OBJECTS, TYPE_CHARACTER, TYPE_LIGHT_WEAPON};
use lf2_data::{AssetDb, BackgroundDef, PhaseIr};
use lf2_gameplay::{StageOverlay, WorldEvent, WorldState};
use std::{
    fmt::Write,
    fs::{self, File},
    io::{BufRead, BufReader, Read},
    path::Path,
};

/// Slot, frame, speed and the HP lost every five ticks. The third one falls soon.
const FIGHTERS: [[i32; 4]; 5] = [
    [0, 9, 9, 1],
    [1, 11, 5, 2],
    [2, 17, 7, 12],
    [3, 18, 4, 0],
    [12, 5, 6, 1],
];
/// Three clones of the first fighter, a stick on the ground and one in somebody's hand.
const OTHERS: usize = 300;
const LIFE: i32 = 4;
/// Generous for a chapter. Survival never ends, and one round of it is enough.
const LIMITS: [i32; 2] = [12_000, 1_500];
const KEY_AFTER: i32 = 144;

pub struct Walk {
    pub name: String,
    stage: u32,
    difficulty: i32,
    players: usize,
    random: [i32; 2],
    pub arena: [i32; 3],
    /// Slot, id, frame, speed, HP lost.
    pub fighters: Vec<[i32; 5]>,
    /// Slot, id, `clone`, `weapon_type`.
    pub others: Vec<[i32; 4]>,
}

fn phase_line(stage: u32, number: usize, phase: &PhaseIr) -> String {
    let entries: Vec<String> = phase
        .enemies
        .iter()
        .map(|e| {
            let role = if e.is_boss {
                2
            } else {
                i32::from(e.is_soldier)
            };
            format!(
                "{},{},{},{},{},{},{},{},{},{},{role}",
                e.id,
                e.spawn_x,
                e.hp,
                e.times,
                e.reserve,
                e.join,
                e.join_reserve,
                e.act,
                e.spawn_y,
                e.ratio
            )
        })
        .collect();
    format!(
        "stage\t{stage}\t{number}\t{}\t{}\t{}\t{}\n",
        phase.bound,
        phase.when_clear_goto_phase,
        i32::from(!phase.music.is_empty()),
        entries.join(";")
    )
}

/// All stages as `run.cjs` reads them, then a walk through every chapter in each difficulty.
pub fn list(db: &AssetDb) -> String {
    let mut out = String::new();
    for (id, stage) in &db.stages.stages {
        for (number, phase) in stage.phases.iter().enumerate() {
            out += &phase_line(*id, number, phase);
        }
    }
    let fighter = db.roster[1].id;
    let stick = db.files.iter().find(|f| f.obj_type == TYPE_LIGHT_WEAPON);
    let stick = stick.expect("every edition has light weapons").id;
    let fighters = FIGHTERS
        .map(|[slot, frame, speed, hurt]| format!("{slot},{fighter},{frame},{speed},{hurt}"));
    let others: Vec<String> = [(fighter, 0, 0); 3]
        .into_iter()
        .chain([(stick, -1, 0), (stick, -1, -1)])
        .enumerate()
        .map(|(n, (id, clone, held))| format!("{},{id},{clone},{held}", OTHERS + n))
        .collect();
    let mut count = 0;
    for first in db.stages.stages.keys().filter(|id| id.is_multiple_of(10)) {
        let background = (first / 10).min(5) as usize + 1;
        let arena = db.backgrounds.get(background).unwrap_or(&db.backgrounds[0]);
        let limit = LIMITS[usize::from(*first == 50)];
        for (difficulty, players) in [(-1, 1), (0, 2), (1, 3), (2, 4), (1, 1)] {
            count += 1;
            writeln!(
                out,
                "walk {first}/{difficulty}/{players}\t{first}\t{difficulty}\t{players}\t{},{}\t{},{},{}\t{LIFE}\t{}\t{}\t{limit}",
                count * 83 % 1234,
                count * 211 % 3000,
                arena.width,
                arena.zboundary_min,
                arena.zboundary_max,
                fighters[..players].join(";") + ";" + &fighters[4],
                others.join(";"),
            )
            .unwrap();
        }
    }
    out
}

pub fn parse(text: &str) -> impl Iterator<Item = Walk> + '_ {
    let walks = text.lines().filter(|line| line.starts_with("walk "));
    walks.map(|line| {
        let columns: Vec<&str> = line.split('\t').collect();
        let &[name, stage, difficulty, players, random, arena, _, fighters, others, _] =
            columns.as_slice()
        else {
            panic!("malformed walk: {line}");
        };
        Walk {
            name: name["walk ".len()..].to_owned(),
            stage: stage.parse().unwrap(),
            difficulty: difficulty.parse().unwrap(),
            players: players.parse().unwrap(),
            random: numbers(random)[0],
            arena: numbers(arena)[0],
            fighters: numbers(fighters),
            others: numbers(others),
        }
    })
}

const STATE: [&str; 11] = [
    "stage",
    "phase",
    "clear",
    "exit",
    "counter",
    "shutter",
    "ending",
    "boss",
    "camera bound",
    "player bound",
    "camera",
];
/// Fields of an object that [`Tick`] leaves out: reserve, join, join_reserve, max_hp, AI targets.
const HELD: usize = 6;

/// What one side shows after a tick.
#[derive(Clone, Debug, Default, PartialEq)]
struct View {
    state: [i32; STATE.len()],
    overlay: StageOverlay,
    /// The game's own sounds, by `UiSoundId`.
    sounds: Vec<i32>,
    /// Pieces of music and silences.
    music: [usize; 2],
}

/// The rest of the record that a tick begins with.
fn read_view(trace: &mut impl Read) -> View {
    let [state @ .., _, notes]: [i32; STATE.len() + 2] = integers(trace);
    let state: [i32; STATE.len()] = state;
    let mut view = View {
        state,
        ..Default::default()
    };
    for _ in 0..notes {
        let overlay = &mut view.overlay;
        match integers::<4>(trace) {
            [1, 0x109, 299, 0x19] | [1, 0xa5, 299, 3] => overlay.title = true,
            // The rest of "STAGE 1-2".
            [1, 0x1cc | 0x1ea | 0x208, 299, _] => assert!(overlay.title),
            [1, 0x294, 299, 0x18] => overlay.go = true,
            [1, 0xd7, 0x12a, 0x25] => overlay.stage_clear = true,
            [2, 0, 0x6d, 0x1b8] => overlay.blackout = true,
            [2, 0, y, height] => {
                assert_eq!((y - 0x87) % 0x2b, 0);
                overlay.shutter = height;
            }
            [3, sound, ..] => view.sounds.push(sound),
            [kind @ 4..=5, ..] => view.music[kind as usize - 4] += 1,
            other => panic!("unexpected note {other:?}"),
        }
    }
    view
}

fn held(world: &WorldState, slot: usize) -> [i32; HELD] {
    let o = &world.pool.slots[slot];
    [
        o.reserve,
        o.join_hp,
        o.join_reserve,
        o.max_hp,
        o.ai_target_x,
        o.ai_target_z,
    ]
}

pub fn is_enemy(world: &WorldState, db: &AssetDb, slot: usize) -> bool {
    let object = &world.pool.slots[slot];
    let file = db.file(object.file_idx);
    world.pool.exists[slot]
        && object.team == 5
        && file.is_some_and(|file| file.obj_type == TYPE_CHARACTER)
}

impl Walk {
    pub fn begin(&self, db: &AssetDb, edition: Edition) -> WorldState {
        let mut world = WorldState::new(edition);
        world.difficulty = self.difficulty;
        let [width, zboundary_min, zboundary_max] = self.arena;
        let arena = BackgroundDef {
            width,
            zboundary_min,
            zboundary_max,
            ..db.backgrounds[0].clone()
        };
        world.set_background(&arena, 0);
        for seat in &mut world.slots[..self.players] {
            (seat.joined, seat.is_human) = (true, true);
        }
        let mut place = |slot: i32, id: i32, x: i32, frame: i32| {
            let (file_idx, file) = db.file_by_id(id as u32).expect("known object");
            world.pool.exists[slot as usize] = true;
            let object = &mut world.pool.slots[slot as usize];
            object.reset();
            (object.file_idx, object.weapon_hp) = (file_idx, file.weapon_hp);
            (object.x, object.x_position) = (x, f64::from(x));
            (object.y, object.y_position) = (0, 0.0);
            (object.z, object.z_position) = (zboundary_min, f64::from(zboundary_min));
            // At rest, as run.cjs places them, whatever a newborn object starts with.
            (object.x_velocity, object.y_velocity, object.z_velocity) = (0.0, 0.0, 0.0);
            (object.pic_x_gain, object.y_accl, object.z_accl) = (0.0, 0.0, 0.0);
            (object.frame_id1, object.team, object.owner) = (frame as u32, 1, slot);
        };
        for &[slot, id, frame, ..] in &self.fighters {
            place(slot, id, 200, frame);
        }
        for &[slot, id, ..] in &self.others {
            place(slot, id, 300, 0);
        }
        for &[slot, ..] in &self.fighters {
            world.pool.slots[slot as usize].mp = 100;
        }
        for &[slot, _, clone, held] in &self.others {
            let object = &mut world.pool.slots[slot as usize];
            (object.clone, object.weapon_type) = (clone, held);
        }
        world.start_stage(self.stage);
        let table = *world.rng.table();
        let [i, j] = self.random.map(|v| v as u32);
        world.rng.load_table(&table, i, j);
        world
    }

    /// What happens in the tick `tick` before the stage is directed.
    fn act(&self, world: &mut WorldState, db: &AssetDb, tick: i32, age: &mut [i32; MAX_OBJECTS]) {
        for (slot, age) in age.iter_mut().enumerate().skip(20) {
            if !is_enemy(world, db, slot) {
                *age = 0;
                continue;
            }
            *age += 1;
            if *age < LIFE + slot as i32 * 7 % 5 {
                continue;
            }
            let object = &mut world.pool.slots[slot];
            if object.join_hp > 0 {
                object.team = 1;
                (object.hp, object.dark_hp, object.max_hp) =
                    (object.join_hp, object.join_hp, object.join_hp);
                (object.join_hp, object.reserve) = (0, object.join_reserve);
            } else {
                world.pool.exists[slot] = false;
            }
        }
        let bound = world.stage_player_x_bound;
        let limit = if bound > 0 { bound } else { world.bg_width };
        for &[slot, _, _, speed, hurt] in &self.fighters {
            let object = &mut world.pool.slots[slot as usize];
            if tick % 5 == 0 {
                object.hp = (object.hp - hurt).max(0);
                object.dark_hp = (object.dark_hp - hurt / 3).max(0);
            }
            let step = if object.hp > 0 { speed } else { 0 };
            object.x = (object.x + step).min(limit);
            object.x_position = f64::from(object.x);
        }
        if world.stage_runtime.cleared {
            world.round_counter += 1;
            if world.round_counter >= KEY_AFTER {
                world.stage_fade = 1;
            }
        }
    }
}

fn view(world: &WorldState) -> View {
    let runtime = &world.stage_runtime;
    let events = |kind: fn(&WorldEvent) -> bool| {
        world
            .world_events
            .iter()
            .filter(|event| kind(event))
            .count()
    };
    View {
        state: [
            runtime.current_stage_id as i32,
            if runtime.phase_spawned {
                runtime.current_phase as i32
            } else {
                -1
            },
            i32::from(runtime.phase_clear),
            i32::from(world.stage_exit_open),
            world.stage_banner_counter,
            // The original uses one counter for the shutters and for the way into the dark.
            world.stage_shutter + (world.stage_fade - 1).max(0),
            match world.stage_fade {
                0 => i32::from(runtime.cleared),
                _ => 3,
            },
            i32::from(runtime.boss_alive),
            world.stage_camera_bound,
            world.stage_player_x_bound,
            world.camera_x,
        ],
        overlay: world.stage_overlay,
        sounds: (world.world_events.iter())
            .filter_map(|event| match event {
                WorldEvent::UiSound(id) => Some(*id as i32),
                _ => None,
            })
            .collect(),
        music: [
            events(|e| matches!(e, WorldEvent::BgmPlay(_))),
            events(|e| matches!(e, WorldEvent::BgmPause(true))),
        ],
    }
}

/// How the walks of an edition compare.
#[derive(Default)]
pub struct Outcome {
    pub walks: usize,
    pub ticks: usize,
    /// Phases both sides began, by walk.
    pub phases: usize,
    /// The first difference of each walk that has one.
    pub different: Vec<String>,
}

/// Walks through every chapter in the port and compares each tick with the recording.
pub fn compare(dir: &Path, name: &str, edition: Edition, db: &AssetDb) -> Outcome {
    let text = fs::read_to_string(dir.join(format!("{name}.flow"))).unwrap();
    let path = dir.join(format!("{name}.flow-trace"));
    let file = File::open(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let mut trace = BufReader::new(file);
    let mut outcome = Outcome::default();
    for walk in parse(&text) {
        let mut world = walk.begin(db, edition);
        let mut age = [0; MAX_OBJECTS];
        let mut first: Option<String> = None;
        let mut objects = (Tick::default(), Vec::new());
        let mut last = View::default();
        let (mut tick, mut over) = (0, false);
        outcome.walks += 1;
        while let [1] = integers::<1>(&mut trace) {
            tick += 1;
            let mut original = read_view(&mut trace);
            if let [1] = integers::<1>(&mut trace) {
                let read = Tick::read(&mut trace);
                let held: Vec<[i32; HELD]> =
                    read.objects.iter().map(|_| integers(&mut trace)).collect();
                objects = (read, held);
            }
            if first.is_some() || over {
                continue;
            }

            world.world_events.clear();
            walk.act(&mut world, db, tick, &mut age);
            let next_chapter = world.stage_fade == 21;
            world.step_stage(db);
            let port = view(&world);
            outcome.ticks += 1;
            let [stage, phase, ..] = original.state;
            let mut note = |detail: String| {
                let detail = format!("{} t{tick} {stage}:{phase} {detail}", walk.name);
                first.get_or_insert(detail);
            };
            if next_chapter {
                // Now the original starts a new match or shows the ending, which is not part of this.
                over = true;
                if world.curtain_active != (last.state[0] / 10 == 4) {
                    note(format!("curtain {}", world.curtain_active));
                } else if !world.curtain_active && original.state[0] != port.state[0] {
                    note(format!("next chapter {}", port.state[0]));
                }
                continue;
            }

            if original.state[1] < 0 {
                // The original leaves the answer of the stage before.
                original.state[2] = port.state[2];
            }
            // After a phase that keeps its bound the original's counter stops at -1. It means the
            // same as 0 as long as the stage goes on, see `step_title_and_arrow`.
            original.state[4] = original.state[4].max(0);
            if original.state[..2] != last.state[..2] {
                outcome.phases += usize::from(original.state[1] >= 0);
            }
            last = original.clone();
            for ((name, o), p) in STATE.iter().zip(original.state).zip(port.state) {
                if o != p {
                    note(format!("{name} {o} vs {p}"));
                }
            }
            if original.overlay != port.overlay {
                note(format!("{:?} vs {:?}", original.overlay, port.overlay));
            }
            if original.sounds != port.sounds {
                note(format!("sounds {:?} vs {:?}", original.sounds, port.sounds));
            }
            if original.music != port.music {
                note(format!("music {:?} vs {:?}", original.music, port.music));
            }
            let mine = Tick::of(&world, db);
            if let Some((kind, detail)) = difference(&objects.0, &mine) {
                note(format!("{kind} {detail}"));
            }
            for (object, expected) in objects.0.objects.iter().zip(&objects.1) {
                let found = held(&world, usize::from(object.slot));
                if found != *expected {
                    note(format!("#{} {expected:?} vs {found:?}", object.slot));
                }
            }
        }
        outcome.different.extend(first);
    }
    let rest = trace.fill_buf().unwrap();
    assert!(
        rest.is_empty(),
        "{name}.flow-trace does not belong to {name}.flow"
    );
    outcome
}

/// Returns a one-line summary, followed by a line for every walk that differs.
pub fn report(outcome: &Outcome) -> String {
    let mut out = format!(
        "{} of {} walks differ, {} ticks and {} phases compared",
        outcome.different.len(),
        outcome.walks,
        outcome.ticks,
        outcome.phases
    );
    for line in &outcome.different {
        write!(out, "\n  {line}").unwrap();
    }
    out
}
