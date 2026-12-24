//! Long headless census of objects parked on undefined frames, using the real five-edition
//! `dist/` assets (READ-ONLY).
//!
//! Run via: `cargo test -p lf2-gameplay --release --test missing_frame_census -- --ignored --nocapture`

use lf2_core::{
    Edition, GameMode, ObjSlot, FACING_RIGHT, MAX_FRAMES, MAX_OBJECTS, RANDOM_ROSTER_ID,
    TYPE_CHARACTER, TYPE_CRIMINAL,
};
use lf2_data::{AssetDb, FileDef};
use lf2_gameplay::{FrameInput, SimObserver, WorldState};
use lf2_testkit::dist::DistDir;
use std::collections::BTreeMap;
use std::thread;

const BATTLE_TICKS: u32 = 4500;
const STAGE_TICKS: u32 = 6000;
/// First phase of each of the first four stages.
const STAGES: [u32; 4] = [0, 10, 20, 30];
/// Full heal interval that keeps all eight fighters casting for the whole battle.
const HEAL_TICKS: u32 = 300;
/// A stone dropped from the sky lands within about 60 ticks, bounces included.
const MAX_DWELL_TICKS: u32 = 150;

#[derive(Default)]
struct Tally {
    objects: u32,
    object_ticks: u64,
    shadow_ticks: u64,
    max_dwell: u32,
}

/// Follows every slot and sums up the time spent on undefined frames per `(file id, frame)`.
struct Census {
    /// `(file id, consecutive ticks)` for objects currently on an undefined frame.
    dwell: Vec<Option<(u32, u32)>>,
    tallies: BTreeMap<(u32, u32), Tally>,
    peak: usize,
}

impl Census {
    fn new() -> Self {
        Self {
            dwell: vec![None; MAX_OBJECTS],
            tallies: BTreeMap::new(),
            peak: 0,
        }
    }

    fn start_match(&mut self) {
        self.dwell.fill(None);
    }

    fn observe(&mut self, world: &WorldState, db: &AssetDb) {
        let mut live = 0;
        for slot in 0..MAX_OBJECTS {
            let obj = &world.pool.slots[slot];
            let file = db.file(obj.file_idx).filter(|f| {
                world.pool.exists[slot]
                    && (obj.frame_id1 as usize) < MAX_FRAMES
                    && !f.frames.is_present(obj.frame_id1 as i32)
            });
            let Some(file) = file else {
                self.dwell[slot] = None;
                continue;
            };
            live += 1;
            let ticks = match self.dwell[slot] {
                Some((id, ticks)) if id == file.id => ticks + 1,
                _ => 1,
            };
            self.dwell[slot] = Some((file.id, ticks));
            let tally = self.tallies.entry((file.id, obj.frame_id1)).or_default();
            tally.objects += u32::from(ticks == 1);
            tally.object_ticks += 1;
            tally.shadow_ticks += u64::from(world.is_shadow_visible(db, ObjSlot(slot as u16)));
            tally.max_dwell = tally.max_dwell.max(ticks);
        }
        self.peak = self.peak.max(live);
    }

    fn report(&self, edition: Edition, db: &AssetDb) {
        println!(
            "[{}] peak on undefined frames: {}",
            edition.as_str(),
            self.peak
        );
        for (&(id, frame), t) in &self.tallies {
            let path = db
                .file_by_id(id)
                .map_or("?", |(_, f)| f.source_path.as_str());
            println!(
                "  id {id:>3} frame {frame:>3} {path}: {} objects, {} object-ticks, \
                 {} with shadow, longest {}",
                t.objects, t.object_ticks, t.shadow_ticks, t.max_dwell
            );
        }
    }
}

fn new_world(edition: Edition, db: &AssetDb, seed: u32) -> WorldState {
    let mut world = WorldState::new(edition);
    world.rng.reseed(seed);
    let bg = seed as usize % db.backgrounds.len();
    world.set_background(&db.backgrounds[bg], bg);
    world
}

/// Spawns a fighter into a slot of the humans and hands it to the computer.
///
/// The tests look for the fighters there, and F7 heals nobody else in a stage.
fn spawn_ai_player(world: &mut WorldState, db: &AssetDb, slot: usize, id: u32, team: u32, x: i32) {
    let z = (world.bg_zmin + world.bg_zmax) / 2;
    assert!(world.spawn_fighter(db, slot, id, team, x, z, true));
    world.slots[slot].is_human = false;
}

/// Plays every battle and stage of one edition and returns what it saw on undefined frames.
fn survey(edition: Edition, db: &AssetDb) -> Census {
    let idle = FrameInput::default();
    let roster: Vec<u32> = db
        .roster
        .iter()
        .map(|r| r.id)
        .filter(|&id| id != RANDOM_ROSTER_ID)
        .collect();
    let mut census = Census::new();
    let mut play = |world: &mut WorldState, ticks: u32| {
        census.start_match();
        for tick in 1..=ticks {
            if tick % HEAL_TICKS == 0 {
                world.recover_cmd = 1;
            }
            world.step_frame(db, &idle);
            census.observe(world, db);
        }
    };

    // Consecutive groups of eight, so every playable fighter gets a battle.
    for (round, start) in (0..roster.len()).step_by(8).enumerate() {
        let mut world = new_world(edition, db, round as u32 + 1);
        world.mode = GameMode::Vs;
        let (width, z) = (world.bg_width, (world.bg_zmin + world.bg_zmax) / 2);
        for seat in 0..8 {
            let id = roster[(start + seat) % roster.len()];
            let x = width * (seat as i32 + 1) / 9;
            assert!(world.spawn_fighter(db, seat, id, seat as u32 % 2 + 1, x, z, false));
        }
        play(&mut world, BATTLE_TICKS);
    }

    for (n, stage) in STAGES.into_iter().enumerate() {
        let mut world = new_world(edition, db, n as u32 + 101);
        for slot in 0..2 {
            let id = roster[(n * 2 + slot) % roster.len()];
            spawn_ai_player(&mut world, db, slot, id, 1, 200 + 80 * slot as i32);
        }
        world.start_stage(db, stage);
        play(&mut world, STAGE_TICKS);
    }
    census
}

/// Runs `job` on all editions side by side; they share nothing.
fn for_each_edition<T: Send>(job: impl Fn(Edition, &AssetDb) -> T + Sync) -> Vec<(Edition, T)> {
    let dist = DistDir::locate();
    thread::scope(|scope| {
        let handles = Edition::ALL.map(|edition| {
            let (dist, job) = (&dist, &job);
            scope.spawn(move || (edition, job(edition, &dist.load_edition_db(edition))))
        });
        handles.map(|h| h.join().expect("edition thread")).into()
    })
}

#[test]
#[ignore = "requires local dist/manifests/ real game assets"]
fn no_object_stays_on_an_undefined_frame() {
    let surveys = for_each_edition(|edition, db| (db.clone(), survey(edition, db)));

    let mut stuck = Vec::new();
    for (edition, (db, census)) in &surveys {
        census.report(*edition, db);
        stuck.extend(
            census
                .tallies
                .iter()
                .filter(|(_, t)| t.max_dwell > MAX_DWELL_TICKS)
                .map(|(&(id, frame), t)| (edition.as_str(), id, frame, t.max_dwell)),
        );
    }

    assert!(
        stuck.is_empty(),
        "objects stayed on undefined frames for more than {MAX_DWELL_TICKS} ticks \
         (edition, file id, frame, ticks): {stuck:?}"
    );
}

/// Longest wait for a frame to hand over to its undefined `next`.
const MAX_ENTRY_TICKS: u32 = 400;

/// What became of the object a replayed reference put on an undefined frame.
#[derive(Debug, PartialEq)]
enum Fate {
    /// The replay ended without the reference being used.
    Unused,
    /// Gone after `ticks`; 0 means within the tick that put it there.
    Removed {
        ticks: u32,
    },
    Recovered {
        ticks: u32,
        frame: u32,
    },
    Stuck,
}

fn is_undefined(file: &FileDef, frame: u32) -> bool {
    (frame as usize) < MAX_FRAMES && !file.frames.is_present(frame as i32)
}

/// Two computer-controlled fighters, so whoever sits in slot 0 gets input to react to.
fn duel(edition: Edition, db: &AssetDb, left: u32) -> WorldState {
    let mut world = new_world(edition, db, 1);
    world.mode = GameMode::Vs;
    let x = world.bg_width / 2;
    let right = db.roster.iter().map(|r| r.id);
    let right = right.filter(|&id| id != RANDOM_ROSTER_ID).max().unwrap();
    spawn_ai_player(&mut world, db, 0, left, 1, x - 150);
    spawn_ai_player(&mut world, db, 1, right, 2, x + 150);
    world
}

/// Puts object `id` on `frame` at height `y`, as a fighter in slot 0 or a loose object in slot 50.
fn stage_object(
    edition: Edition,
    db: &AssetDb,
    id: u32,
    frame: u32,
    y: i32,
) -> (WorldState, usize) {
    let (file_idx, file) = db.file_by_id(id).expect("known id");
    let is_fighter = file.obj_type == TYPE_CHARACTER;
    let filler = db.roster.iter().map(|r| r.id);
    let filler = filler.filter(|&id| id != RANDOM_ROSTER_ID).min().unwrap();
    let mut world = duel(edition, db, if is_fighter { id } else { filler });
    let slot = if is_fighter { 0 } else { 50 };
    let (x, z) = (world.pool.slots[0].x, world.pool.slots[0].z);
    let obj = &mut world.pool.slots[slot];
    if !is_fighter {
        obj.reset();
        obj.file_idx = file_idx;
        obj.weapon_hp = file.weapon_hp;
        obj.facing = FACING_RIGHT;
        (obj.team, obj.owner) = (1, 0);
        (obj.x, obj.z) = (x - 60, z);
        (obj.x_position, obj.z_position) = (f64::from(x - 60), f64::from(z));
        world.pool.exists[slot] = true;
    }
    (obj.y, obj.y_position) = (y, f64::from(y));
    (obj.frame_id1, obj.frame_id2) = (frame, frame);
    (obj.frame_id3, obj.frame_id4) = (frame, frame);
    (world, slot)
}

/// Counts the opoint spawns of one file.
struct SpawnCount {
    id: u32,
    spawns: u32,
}

impl SimObserver for SpawnCount {
    fn on_opoint_spawn(&mut self, _owner: i32, file_id: u32) {
        self.spawns += u32::from(file_id == self.id);
    }
}

/// Steps until an object of `id` has been on undefined frame `target` and left it again.
/// `subject` is the slot of an object that is already placed, `None` waits for an opoint.
fn follow(
    world: &mut WorldState,
    db: &AssetDb,
    id: u32,
    target: u32,
    subject: Option<usize>,
) -> Fate {
    let file_idx = db.file_idx_by_id(id);
    let file = db.file_by_id(id).expect("known id").1;
    let idle = FrameInput::default();
    let mut count = SpawnCount { id, spawns: 0 };
    let mut on: Option<(usize, u32)> = None;
    for tick in 0..MAX_ENTRY_TICKS + MAX_DWELL_TICKS {
        let is_live = |world: &WorldState, slot: usize| {
            world.pool.exists[slot] && Some(world.pool.slots[slot].file_idx) == file_idx
        };
        if on.is_none() {
            on = (0..MAX_OBJECTS)
                .find(|&i| is_live(world, i) && world.pool.slots[i].frame_id1 == target)
                .map(|slot| (slot, 0));
            let gone = match subject {
                Some(slot) => !is_live(world, slot),
                None => count.spawns > 0,
            };
            if on.is_none() && gone {
                return Fate::Removed { ticks: 0 };
            }
            if on.is_none() && tick > MAX_ENTRY_TICKS {
                break;
            }
        }
        if let Some((slot, ticks)) = on {
            let frame = world.pool.slots[slot].frame_id1;
            if !is_live(world, slot) {
                return Fate::Removed { ticks };
            }
            if !is_undefined(file, frame) {
                return Fate::Recovered { ticks, frame };
            }
            if ticks > MAX_DWELL_TICKS {
                return Fate::Stuck;
            }
            on = Some((slot, ticks + 1));
        }
        world.step_battle_frame(db, &idle, &mut count);
    }
    Fate::Unused
}

/// Replays every reference to an undefined frame in one edition's data, then puts each kind of
/// object on every frame number it leaves out. Returns the cases that leave an object parked.
fn replay_references(edition: Edition, db: &AssetDb) -> Vec<String> {
    let name = edition.as_str();
    let mut stuck = Vec::new();
    let mut placed_longest = 0;
    let mut placed_cases = 0;
    let mut record = |what: String, fate: &Fate, verbose: bool| {
        if verbose {
            println!("[{name}] {what}: {fate:?}");
        }
        if *fate == Fate::Stuck {
            stuck.push(format!("{name} {what}"));
        }
    };

    for file in &db.files {
        let path = &file.source_path;
        for frame in &file.frames.frames {
            let from = u32::from(frame.frame_id);
            let next = frame.next.unsigned_abs();
            if next != 0 && is_undefined(file, next) {
                for y in [0, -80] {
                    let (mut world, slot) = stage_object(edition, db, file.id, from, y);
                    let fate = follow(&mut world, db, file.id, next, Some(slot));
                    record(
                        format!("next {path} {from} -> {next} at y {y}"),
                        &fate,
                        true,
                    );
                }
            }
            let op = &frame.opoint;
            let spawned = db.file_by_id(op.oid).filter(|_| op.kind != 0);
            if let Some((_, target)) = spawned.filter(|(_, f)| is_undefined(f, op.action)) {
                let (mut world, caster) = stage_object(edition, db, file.id, from, 0);
                // Opoints fire when the counter reads 0, right after the frame was entered.
                world.pool.slots[caster].wait_counter = -1;
                let fate = follow(&mut world, db, op.oid, op.action, None);
                let to = &target.source_path;
                record(
                    format!("opoint {path} {from} -> {to} {}", op.action),
                    &fate,
                    true,
                );
            }
        }

        // Hits, throws and landings assign frame numbers of their own, some of them at random, so
        // every number the file leaves out has to work.
        for frame in (0..MAX_FRAMES as u32).filter(|&f| is_undefined(file, f)) {
            for y in [0, -80] {
                let (mut world, slot) = stage_object(edition, db, file.id, frame, y);
                let fate = follow(&mut world, db, file.id, frame, Some(slot));
                placed_cases += 1;
                if let Fate::Removed { ticks } | Fate::Recovered { ticks, .. } = fate {
                    placed_longest = placed_longest.max(ticks);
                }
                record(
                    format!("placed {path} {frame} at y {y}"),
                    &fate,
                    fate == Fate::Stuck,
                );
            }
        }
    }

    println!("[{name}] placed on undefined frames: {placed_cases} cases, longest {placed_longest}");

    // `act` in stage.dat. A phase cannot be cleared while one of its fighters is frozen.
    for stage in db.stages.stages.values() {
        for (number, phase) in stage.phases.iter().enumerate() {
            for enemy in &phase.enemies {
                let act = enemy.act as u32;
                let Some((_, file)) = db.file_by_id(enemy.id) else {
                    continue;
                };
                let uses_act = matches!(file.obj_type, TYPE_CHARACTER | TYPE_CRIMINAL);
                if !uses_act || !is_undefined(file, act) {
                    continue;
                }
                let mut world = duel(edition, db, db.roster[1].id);
                world.pool.slots[1].team = 1;
                world.start_stage(db, stage.id);
                world.pool.exists[8..].fill(false);
                world.stage_runtime.current_phase = number as u32;
                // Entries with a small `ratio` only show up for a full party.
                world.stage_runtime.set_human_player_count(8);
                let (pool, rng) = (&mut world.pool, &mut world.rng);
                world
                    .stage_runtime
                    .spawn_phase_enemies(pool, db, rng, phase);
                let slot = (8..MAX_OBJECTS).find(|&i| {
                    let obj = &world.pool.slots[i];
                    world.pool.exists[i]
                        && Some(obj.file_idx) == db.file_idx_by_id(enemy.id)
                        && obj.frame_id1 == act
                });
                let fate = follow(&mut world, db, enemy.id, act, slot);
                let what = format!(
                    "stage {} phase {number}: id {} act {act}",
                    stage.id, enemy.id
                );
                assert!(
                    file.obj_type != TYPE_CHARACTER || matches!(fate, Fate::Recovered { .. }),
                    "{name} {what}: {fate:?}"
                );
                record(what, &fate, true);
            }
        }
    }
    stuck
}

#[test]
#[ignore = "requires local dist/manifests/ real game assets"]
fn every_reference_to_an_undefined_frame_plays_out() {
    let stuck: Vec<_> = for_each_edition(replay_references)
        .into_iter()
        .flat_map(|(_, stuck)| stuck)
        .collect();
    assert!(
        stuck.is_empty(),
        "objects never left their frame: {stuck:#?}"
    );
}
