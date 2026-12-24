//! Long headless census of objects parked on undefined frames, using the real five-edition
//! `dist/` assets (READ-ONLY).
//!
//! Run via: `cargo test -p lf2-gameplay --release --test missing_frame_census -- --ignored --nocapture`

use lf2_core::{Edition, GameMode, MemoryVfs, ObjSlot, MAX_FRAMES, MAX_OBJECTS, RANDOM_ROSTER_ID};
use lf2_data::AssetDb;
use lf2_gameplay::{FrameInput, WorldState};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::thread;

const BATTLE_TICKS: u32 = 4500;
const STAGE_TICKS: u32 = 6000;
/// First phase of each of the first four stages.
const STAGES: [u32; 4] = [0, 10, 20, 30];
/// Full heal interval that keeps all eight fighters casting for the whole battle.
const HEAL_TICKS: u32 = 300;
/// A stone dropped from the sky lands within about 60 ticks, bounces included.
const MAX_DWELL_TICKS: u32 = 150;

fn locate_dist_dir() -> PathBuf {
    if let Ok(env_dir) = std::env::var("LF2_DIST_DIR") {
        return PathBuf::from(env_dir);
    }
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .map(|dir| dir.join("dist"))
        .find(|dir| dir.join("cas").is_dir() && dir.join("manifests").is_dir())
        .expect("no dist/ with cas/ and manifests/ found (set LF2_DIST_DIR)")
}

/// Loads every `.dat`/`.txt` blob named in the manifest's `"files"` table.
fn load_edition_db(dist: &Path, edition: Edition) -> AssetDb {
    let path = dist
        .join("manifests")
        .join(format!("{}.json", edition.as_str()));
    let text = fs::read_to_string(&path).expect("read edition manifest");
    let files = &text[text.find("\"files\"").expect("files table") + 7..];
    // Splitting on quotes leaves every string at an odd index; none of the paths contain escapes.
    let strings: Vec<&str> = files.split('"').skip(1).step_by(2).collect();
    let mut vfs = MemoryVfs::new();
    let mut logical = "";
    for (i, &s) in strings.iter().enumerate() {
        let lower = s.to_ascii_lowercase();
        let is_data = lower.ends_with(".dat") || lower.ends_with(".txt");
        if s == "url" {
            if !logical.is_empty() {
                let raw = fs::read(dist.join(strings[i + 1])).expect("read cas blob");
                vfs.write_file(logical, raw);
                logical = "";
            }
        } else if is_data && !s.starts_with("cas/") {
            logical = s;
        }
    }
    AssetDb::load_from_vfs(edition, &vfs, "data/data.txt", Some("data/stage.dat"))
        .unwrap_or_else(|e| panic!("[{}] load failed: {e}", edition.as_str()))
}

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
        for slot in 0..8 {
            let id = roster[(start + slot) % roster.len()];
            let x = width * (slot as i32 + 1) / 9;
            assert!(world.spawn_fighter(db, slot, id, slot as u32 % 2 + 1, x, z, false));
        }
        play(&mut world, BATTLE_TICKS);
    }

    for (n, stage) in STAGES.into_iter().enumerate() {
        let mut world = new_world(edition, db, n as u32 + 101);
        let z = (world.bg_zmin + world.bg_zmax) / 2;
        for slot in 0..2 {
            let id = roster[(n * 2 + slot) % roster.len()];
            assert!(world.spawn_fighter(db, slot, id, 1, 200 + 80 * slot as i32, z, false));
        }
        world.start_stage(db, stage);
        play(&mut world, STAGE_TICKS);
    }
    census
}

#[test]
#[ignore = "requires local dist/manifests/ real game assets"]
fn no_object_stays_on_an_undefined_frame() {
    let dist = locate_dist_dir();
    // Editions share nothing, so run them side by side.
    let surveys: Vec<_> = thread::scope(|scope| {
        let handles = Edition::ALL.map(|edition| {
            let dist = &dist;
            scope.spawn(move || {
                let db = load_edition_db(dist, edition);
                let census = survey(edition, &db);
                (edition, db, census)
            })
        });
        handles.map(|h| h.join().expect("survey thread")).into()
    });

    let mut stuck = Vec::new();
    for (edition, db, census) in &surveys {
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
