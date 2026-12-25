//! Timing rules of the original that apply to every object. Three of them decide between them on which
//! tick each move hits, so all of its data is balanced around them. The last is about whose turn it is. The expected values were taken
//! from the original's own battle loop, see `docs/original-parity.md`.

use lf2_core::{Edition, GameMode, MemoryVfs, MAX_OBJECTS};
use lf2_data::{encrypt_dat, AssetDb};
use lf2_gameplay::{starting_slot, FrameInput, InputState, SimObserver, WorldState};

const FIGHTER: u32 = 1;
const STAR: u32 = 219;
/// Lead to the frame after them within one tick.
const WINDUP: u32 = 59;
const PUNCH_WINDUP: u32 = 64;
/// Releases a star, stays for `wait: 2` and goes on to `RECOVERY`.
const CAST: u32 = 60;
/// Releases a star while it hits whoever stands in front.
const PUNCH: u32 = 65;
const RECOVERY: u32 = 70;
/// A star is born on the first of these and goes on to the second after `wait: 0`.
const STAR_BORN: u32 = 40;
const STAR_FLIES: u32 = 41;
const STAR_WINDUP: u32 = 49;

fn synthetic_db() -> AssetDb {
    let mut vfs = MemoryVfs::new();
    vfs.write_file(
        "data/data.txt",
        b"<object>\nid: 1 type: 0 file: data\\fighter.dat\nid: 219 type: 3 file: data\\star.dat\n\
          <object_end>\n<background>\nid: 0 file: bg\\arena.dat\n<background_end>\n"
            .to_vec(),
    );
    vfs.write_file(
        "bg/arena.dat",
        encrypt_dat(b"name: Arena\nwidth: 2400\nzboundary: 350 500\n"),
    );
    let frame = |id: u32, state: u32, wait: u32, next: u32, extra: &str| {
        format!(
            "<frame> {id} f pic: 0 state: {state} wait: {wait} next: {next} \
             centerx: 40 centery: 79 {extra} <frame_end>\n"
        )
    };
    let body = "bdy: kind: 0 x: 20 y: 10 w: 40 h: 65 bdy_end:";
    let release = format!(
        "opoint: kind: 1 x: 40 y: 40 action: {STAR_BORN} dvx: 0 dvy: 0 oid: {STAR} facing: 0 opoint_end:"
    );
    let hit = "itr: kind: 0 x: 40 y: 15 w: 60 h: 50 dvx: 6 injury: 30 itr_end:";
    let fighter = [
        frame(0, 0, 3, 0, body),
        frame(WINDUP, 3, 0, CAST, body),
        frame(CAST, 3, 2, RECOVERY, &format!("{release} {body}")),
        frame(PUNCH_WINDUP, 3, 0, PUNCH, body),
        frame(PUNCH, 3, 2, RECOVERY, &format!("{release} {hit} {body}")),
        frame(RECOVERY, 3, 90, 999, body),
    ];
    let star = [
        frame(STAR_BORN, 3005, 0, STAR_FLIES, ""),
        frame(STAR_FLIES, 3005, 90, 1000, ""),
        frame(STAR_WINDUP, 3005, 0, STAR_WINDUP + 1, ""),
        frame(STAR_WINDUP + 1, 3005, 90, 1000, &release),
    ];
    for (file, name, frames) in [
        ("data/fighter.dat", "Fighter", fighter.concat()),
        ("data/star.dat", "Star", star.concat()),
    ] {
        let dat = format!("<bmp_begin>\nname: {name}\n<bmp_end>\n{frames}");
        vfs.write_file(file, encrypt_dat(dat.as_bytes()));
    }
    AssetDb::load_from_vfs(Edition::Vanilla, &vfs, "data/data.txt", None).expect("synthetic db")
}

fn world_with_fighter(db: &AssetDb, frame: u32) -> WorldState {
    let mut world = WorldState::new(Edition::Vanilla);
    world.mode = GameMode::Vs;
    world.set_background(&db.backgrounds[0], 0);
    assert!(world.spawn_fighter(db, 0, FIGHTER, 1, 600, 400, true));
    world.pool.slots[0].frame_id1 = frame;
    world
}

fn step(world: &mut WorldState, db: &AssetDb) {
    world.step_frame(db, &FrameInput::default());
}

/// Slot and frame of every star.
fn stars(world: &WorldState, db: &AssetDb) -> Vec<(usize, u32)> {
    let star = db.file_idx_by_id(STAR).expect("known id");
    (0..MAX_OBJECTS)
        .filter(|&i| world.pool.exists[i] && world.pool.slots[i].file_idx == star)
        .map(|i| (i, world.pool.slots[i].frame_id1))
        .collect()
}

/// `0x0040D960` counts the tick on which a frame is set from outside towards its `wait`, but not the
/// one on which `next` leads there. An `opoint` fires while that count is zero (`0x0041BC90`), so a
/// move whose very first frame has one releases nothing.
#[test]
fn a_frame_set_from_outside_counts_its_first_tick() {
    let db = synthetic_db();
    let play = |frame| {
        let mut world = world_with_fighter(&db, frame);
        [(); 5].map(|()| {
            step(&mut world, &db);
            (world.pool.slots[0].frame_id1, stars(&world, &db).len())
        })
    };
    let (cast, done) = (CAST, RECOVERY);
    assert_eq!(
        play(CAST),
        [(cast, 0), (cast, 0), (done, 0), (done, 0), (done, 0)]
    );
    assert_eq!(
        play(WINDUP),
        [(cast, 1), (cast, 1), (cast, 1), (done, 1), (done, 1)]
    );
}

/// The loop of `0x0041BC90` walks the slots upwards and picks up what was released on the way.
#[test]
fn a_released_object_runs_at_once_in_a_later_slot() {
    let db = synthetic_db();
    let mut world = world_with_fighter(&db, WINDUP);
    step(&mut world, &db);
    assert_eq!(stars(&world, &db), [(50, STAR_FLIES)]);

    // The first free slot comes before that of the star which releases the other one.
    let mut world = world_with_fighter(&db, 0);
    let star = &mut world.pool.slots[60];
    star.reset();
    star.file_idx = db.file_idx_by_id(STAR).expect("known id");
    star.team = 1;
    star.hp = 500;
    (star.x, star.z) = (600, 400);
    (star.x_position, star.z_position) = (600.0, 400.0);
    star.frame_id1 = STAR_WINDUP;
    world.pool.exists[60] = true;
    step(&mut world, &db);
    assert_eq!(stars(&world, &db), [(50, STAR_BORN), (60, STAR_WINDUP + 1)]);
    step(&mut world, &db);
    assert_eq!(
        stars(&world, &db),
        [(50, STAR_FLIES), (60, STAR_WINDUP + 1)]
    );
}

/// A hit stops the attacker on its frame for three ticks. `0x0041BC90` lets no fighter release
/// anything meanwhile, or the same `opoint` would fire again on each of them.
#[test]
fn a_fighter_in_hit_stop_releases_nothing() {
    let db = synthetic_db();
    let mut world = world_with_fighter(&db, PUNCH_WINDUP);
    assert!(world.spawn_fighter(&db, 1, FIGHTER, 2, 640, 400, true));
    let played: Vec<_> = (0..7)
        .map(|_| {
            step(&mut world, &db);
            let fighter = &world.pool.slots[0];
            (fighter.frame_id1, fighter.shaking, stars(&world, &db).len())
        })
        .collect();
    assert_eq!(world.pool.slots[1].hp, 470);
    assert_eq!(
        played,
        [
            (PUNCH, 0, 1),
            (PUNCH, 3, 1),
            (PUNCH, 2, 1),
            (PUNCH, 1, 1),
            (PUNCH, 0, 1),
            (PUNCH, 0, 1),
            (RECOVERY, 0, 1),
        ]
    );
}

/// Lets a test press the keys of the computers.
struct NoDecisions;

impl SimObserver for NoDecisions {
    fn computers_decide(&self) -> bool {
        false
    }
}

/// `0x00419A60` lets every computer decide first. What the keys do comes later and goes by slot
/// (`0x00413080` in `0x0041BC90`), so the human in slot 0 draws the first punch.
#[test]
fn everybody_acts_by_slot_once_all_computers_have_decided() {
    let computer = starting_slot(1, false);
    let db = synthetic_db();
    let mut different = 0;
    for seed in 0..20 {
        let mut world = world_with_fighter(&db, 0);
        assert!(world.spawn_fighter(&db, 1, FIGHTER, 2, 900, 400, false));
        world.rng.reseed(seed);
        let mut draws = world.rng.clone();
        world.pool.slots[computer].click_attack = true;
        let mut input = FrameInput::default();
        input.slot_inputs[0] = Some(InputState {
            attack: true,
            ..Default::default()
        });
        world.step_battle_frame(&db, &input, &mut NoDecisions);
        let punches = [0, computer].map(|slot| world.pool.slots[slot].frame_id1);
        assert_eq!(
            punches,
            [(); 2].map(|()| draws.next(0, 2) as u32 * 5 + CAST),
            "{seed}"
        );
        different += u32::from(punches[0] != punches[1]);
    }
    assert!(different > 0, "no seed tells the two apart");
}
