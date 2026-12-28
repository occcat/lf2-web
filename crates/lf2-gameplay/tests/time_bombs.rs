//! NTSD: the time bombs of stage 1-1 are called off once the impostors they came on with are beaten
//! (`WorldState::call_off_time_bombs`). The original lets them tick on, and so do the other editions.

use lf2_core::{Edition, MemoryVfs, MAX_OBJECTS};
use lf2_data::{encrypt_dat, AssetDb};
use lf2_gameplay::{FrameInput, WorldState};
use lf2_testkit::dist::DistDir;

const FIGHTER: u32 = 1;
const CREATURE: u32 = 39;
const BIRD: u32 = 206;
/// The first enemy of the phase. The one that sets the bomb is gone after two ticks.
const IMPOSTOR: usize = 20;
/// Frames of the hidden character that the bird leaves behind.
const KILLER_FRAMES: [u32; 2] = [323, 324];
/// The bird waits for so long here. In the game it is 780 ticks.
const FUSE: usize = 200;
const BOUND: i32 = 900;

/// An impostor and a time bomb, as in the last phase of 1-1, and a stage to go on to.
const STAGES: &str = "
<stage> id: 0
<phase> bound: 900
  id: 39 hp: 180 x: 500
  id: 39 hp: 500 act: 307 x: 500
<phase_end>
<stage_end>
<stage> id: 1
<phase> bound: 900 id: 39 hp: 50 x: 500 <phase_end>
<stage_end>
";

fn frame(number: u32, state: u32, wait: usize, next: u32, extra: &str) -> String {
    format!(
        "<frame> {number} f pic: 0 state: {state} wait: {wait} next: {next} \
         centerx: 40 centery: 79 {extra} <frame_end>\n"
    )
}

fn object(frames: &[String]) -> Vec<u8> {
    let text = format!("<bmp_begin>\nname: X\n<bmp_end>\n{}", frames.concat());
    encrypt_dat(text.as_bytes())
}

/// The same chain as in the game: a unit of the stage leaves a bird, the bird waits and leaves a
/// character without a body, and that one hits everybody for 999 again and again.
fn synthetic_db(edition: Edition) -> AssetDb {
    let mut vfs = MemoryVfs::new();
    let backgrounds: String = (0..2)
        .map(|n| format!("id: {n} file: bg\\{n}.dat\n"))
        .collect();
    let list = format!(
        "<object>\nid: 1 type: 0 file: data\\fighter.dat\nid: 39 type: 0 file: data\\creature.dat\n\
         id: 206 type: 3 file: data\\bird.dat\nid: 224 type: 3 file: data\\blast.dat\n<object_end>\n\
         <background>\n{backgrounds}<background_end>\n"
    );
    vfs.write_file("data/data.txt", list.into_bytes());
    for n in 0..2 {
        let background = format!("name: {n}\nwidth: 3000\nzboundary: 350 450\n");
        vfs.write_file(&format!("bg/{n}.dat"), encrypt_dat(background.as_bytes()));
    }
    let body = "bdy: kind: 0 x: 20 y: 18 w: 43 h: 62 bdy_end:";
    let leaves = |id: u32, action: u32| {
        format!("opoint: kind: 1 x: 40 y: 79 action: {action} oid: {id} facing: 0 opoint_end:")
    };
    let stands = frame(0, 0, 3, 0, body);
    // Whoever was knocked off the ground comes down in 212 and gets up from 215.
    let fighter = [
        stands.clone(),
        frame(212, 4, 1, 212, body),
        frame(215, 15, 2, 999, body),
    ];
    vfs.write_file("data/fighter.dat", object(&fighter));
    let creature = [
        stands,
        frame(307, 15, 0, 308, ""),
        frame(308, 15, 0, 1000, &leaves(BIRD, 145)),
        frame(323, 15, 0, 324, ""),
        frame(324, 15, 20, 323, &leaves(224, 105)),
    ];
    vfs.write_file("data/creature.dat", object(&creature));
    let bird = [
        frame(145, 3003, FUSE, 146, ""),
        frame(146, 3003, 0, 147, &leaves(CREATURE, 323)),
        frame(147, 3003, 0, 1000, ""),
    ];
    vfs.write_file("data/bird.dat", object(&bird));
    let everywhere = "itr: kind: 0 x: -5000 y: -200 w: 10000 h: 400 zwidth: 999 \
                      vrest: 20 bdefend: 100 injury: 999 itr_end:";
    let blast = [frame(105, 18, 1, 1000, everywhere)];
    vfs.write_file("data/blast.dat", object(&blast));
    vfs.write_file("data/stage.dat", encrypt_dat(STAGES.as_bytes()));
    AssetDb::load_from_vfs(edition, &vfs, "data/data.txt", Some("data/stage.dat"))
        .expect("synthetic db")
}

struct Match {
    db: AssetDb,
    world: WorldState,
}

impl Match {
    /// One player at the start of the stage with the bomb.
    fn start(edition: Edition) -> Self {
        let db = synthetic_db(edition);
        let mut world = WorldState::new(edition);
        world.set_background(&db.backgrounds[1], 1);
        assert!(world.spawn_fighter(&db, 0, FIGHTER, 1, 300, 400, true));
        (world.slots[0].joined, world.slots[0].is_human) = (true, true);
        world.start_stage(0);
        let mut game = Self { db, world };
        game.ticks(5);
        assert_eq!(game.count(BIRD, &[145]), 1, "the bomb is set");
        assert!(game.world.pool.slots[IMPOSTOR].hp > 0);
        game
    }

    fn ticks(&mut self, count: usize) {
        for _ in 0..count {
            self.world.step_frame(&self.db, &FrameInput::default());
        }
    }

    /// How many objects `id` are in one of `frames`.
    fn count(&self, id: u32, frames: &[u32]) -> usize {
        count(&self.world, &self.db, id, frames)
    }

    fn player_hp(&self) -> i32 {
        self.world.pool.slots[0].hp
    }

    /// The impostor loses its last HP. Its body is still there.
    fn beat_the_impostor(&mut self) {
        self.world.pool.slots[IMPOSTOR].hp = 0;
    }

    /// Its body has faded, which ends the phase and opens the exit once the title is gone.
    fn body_fades(&mut self) {
        self.world.pool.exists[IMPOSTOR] = false;
        self.until("the exit opens", FUSE / 2, |world| world.stage_exit_open);
    }

    /// Plays until `done`, which has to come within `limit` ticks.
    fn until(&mut self, what: &str, limit: usize, done: impl Fn(&WorldState) -> bool) {
        let reached = (0..limit).any(|_| {
            self.ticks(1);
            done(&self.world)
        });
        assert!(reached, "{what} within {limit} ticks");
    }

    /// The player passes the bound, and the next stage begins behind the shutters.
    fn leave(&mut self) {
        let player = &mut self.world.pool.slots[0];
        (player.x, player.x_position) = (BOUND, f64::from(BOUND));
        self.ticks(15);
        assert_eq!(self.world.stage_runtime.current_stage_id, 1);
    }
}

fn count(world: &WorldState, db: &AssetDb, id: u32, frames: &[u32]) -> usize {
    (0..MAX_OBJECTS)
        .filter(|&slot| {
            let object = &world.pool.slots[slot];
            world.pool.exists[slot]
                && frames.contains(&object.frame_id1)
                && db.file(object.file_idx).is_some_and(|file| file.id == id)
        })
        .count()
}

#[test]
fn the_bombs_go_off_while_the_impostor_stands() {
    let mut game = Match::start(Edition::Ntsd);
    game.ticks(FUSE + 30);
    assert_eq!(game.count(CREATURE, &KILLER_FRAMES), 1);
    assert!(game.player_hp() <= 0, "too late, as in the original");
}

#[test]
fn the_bombs_are_called_off_once_the_impostor_is_beaten() {
    let mut game = Match::start(Edition::Ntsd);
    game.beat_the_impostor();
    game.ticks(1);
    assert_eq!(
        game.count(BIRD, &[145, 146]),
        0,
        "its body still lies there"
    );
    assert!(game.world.pool.exists[IMPOSTOR]);

    game.ticks(FUSE + 200);
    assert_eq!(game.count(CREATURE, &KILLER_FRAMES), 0);
    assert_eq!(game.player_hp(), 500);
}

#[test]
fn nothing_follows_the_winner_into_the_next_stage() {
    let mut game = Match::start(Edition::Ntsd);
    game.beat_the_impostor();
    game.ticks(1);
    game.body_fades();
    // Still on the way to the exit when the bomb would have gone off.
    game.ticks(FUSE + 30);
    assert_eq!(game.player_hp(), 500);

    game.leave();
    game.ticks(200);
    assert_eq!(game.count(CREATURE, &KILLER_FRAMES), 0);
    assert_eq!(game.player_hp(), 500);
}

#[test]
fn a_bomb_that_went_off_is_left_alone() {
    let mut game = Match::start(Edition::Ntsd);
    game.ticks(FUSE + 30);
    // The blast took the impostor too. That does not undo it.
    game.beat_the_impostor();
    game.ticks(60);
    assert_eq!(game.count(CREATURE, &KILLER_FRAMES), 1);
    assert!(game.player_hp() <= 0);
}

/// `0x00437860` and `0x00436FC0`: the bird waits on, the fallen player counts as gone through the
/// exit, and the character the bird left comes along to the next stage like every character.
#[test]
fn the_other_editions_keep_the_bombs_of_the_original() {
    let mut game = Match::start(Edition::Vanilla);
    game.beat_the_impostor();
    game.ticks(1);
    assert_eq!(game.count(BIRD, &[145]), 1);
    game.body_fades();

    game.until("the next stage begins", FUSE + 30, |world| {
        world.stage_runtime.current_stage_id == 1
    });
    assert_eq!(game.count(CREATURE, &KILLER_FRAMES), 1);
    assert!(
        game.player_hp() > 0,
        "the fallen get up at the start of a stage"
    );
    game.ticks(60);
    assert!(game.player_hp() <= 0, "and the player fell again");
}

const NARUTO: u32 = 2;
/// The impostors can be hit from tick 186 on, and the first bird goes off after tick 780.
const IN_TIME: usize = 600;

/// The last phase of 1-1 with the data of the game.
fn last_phase_of_the_first_stage() -> Match {
    let edition = Edition::Ntsd;
    let db = DistDir::locate().load_edition_db(edition);
    let mut world = WorldState::new(edition);
    world.set_background(&db.backgrounds[1], 1);
    assert!(world.spawn_fighter(&db, 0, NARUTO, 1, 75, 420, true));
    (world.slots[0].joined, world.slots[0].is_human) = (true, true);
    world.start_stage(0);
    let phases = db.stages.get(0).expect("stage 1-1").phases.len();
    world.stage_runtime.current_phase = phases as u32 - 2;
    world.stage_runtime.phase_spawned = true;
    let mut game = Match { db, world };
    game.ticks(5);
    assert_eq!(game.world.stage_runtime.current_phase as usize, phases - 1);
    assert_eq!(game.count(BIRD, &[135]), 4, "four bombs that blow up");
    assert_eq!(
        game.count(BIRD, &[145]),
        1,
        "and one that leaves the killer"
    );
    game
}

/// Every enemy who stands loses its HP, as after the last blow of the player.
fn beat_everybody(game: &mut Match) {
    for slot in IMPOSTOR..MAX_OBJECTS {
        let object = &mut game.world.pool.slots[slot];
        if game.world.pool.exists[slot] && object.team == 5 && object.hp > 0 {
            object.hp = 0;
        }
    }
}

#[test]
#[ignore = "needs the real game data in dist/"]
fn whoever_beats_the_impostors_in_time_starts_the_next_stage_alive() {
    let mut game = last_phase_of_the_first_stage();
    // The player holds out, however hard the impostors hit.
    for _ in 0..IN_TIME {
        game.ticks(1);
        let player = &mut game.world.pool.slots[0];
        (player.hp, player.dark_hp) = (500, 500);
    }
    beat_everybody(&mut game);
    game.ticks(1);
    assert_eq!(game.count(BIRD, &[135, 136, 145, 146]), 0);

    // Before, the player fell at tick 784 on the way to the exit, and again 79 ticks into 1-2.
    game.until("the exit opens", 300, |world| world.stage_exit_open);
    game.ticks(300);
    assert_eq!(game.world.stage_runtime.current_stage_id, 0);
    assert!(game.player_hp() > 0);
    let bound = game.world.stage_runtime.bound;
    let player = &mut game.world.pool.slots[0];
    (player.x, player.x_position) = (bound, f64::from(bound));
    game.ticks(15);
    assert_eq!(game.world.stage_runtime.current_stage_id, 1);

    let arrived = game.player_hp();
    game.ticks(150);
    assert_eq!(game.count(CREATURE, &KILLER_FRAMES), 0);
    assert!(game.player_hp() >= arrived, "nobody stands near the mines");
}

#[test]
#[ignore = "needs the real game data in dist/"]
fn whoever_is_too_slow_loses_the_first_stage_as_in_the_original() {
    let mut game = last_phase_of_the_first_stage();
    game.ticks(781);
    assert_eq!(game.count(CREATURE, &KILLER_FRAMES), 1);
    game.ticks(120);
    assert!(game.player_hp() <= 0);
    assert_eq!(game.world.stage_runtime.current_stage_id, 0);
    assert!(!game.world.stage_exit_open);
}
