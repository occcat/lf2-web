//! How a match in stage mode goes on, by the rules of `0x00437860` and `0x00436FC0`. The
//! `original_parity` example compares the same rules with the original tick by tick.

use lf2_core::{Edition, GameMode, MemoryVfs, UiSoundId, VirtualKey};
use lf2_data::{encrypt_dat, AssetDb};
use lf2_gameplay::{
    FrameInput, InputState, WorldEvent, WorldState, IDLE_COMPUTER_TICKS, LATE_COMPUTER_TICKS,
};

const FIGHTER: u32 = 1;
const ENEMY: usize = 20;
const STICK: u32 = 100;
const WIDTH: i32 = 3000;

// Frames. The first two never end.
const WITHOUT_BODY: u32 = 102;
const WITH_BODY: u32 = 100;
const SOON_OVER: u32 = 101;
const HITTING: u32 = 103;
const LYING: u32 = 230;
/// The computer of the second seat.
const COMPUTER: usize = 11;

/// Two stages in the first chapter, one in each of the next two, and the last chapter.
const STAGES: &str = "
<stage> id: 0
<phase> bound: 900
  id: 30 hp: 50 x: 700
<phase_end>
<phase> bound: 900
  id: 30 hp: 0 x: 700
<phase_end>
<phase> bound: 1200
  id: 30 hp: 50 x: 700
<phase_end>
<stage_end>
<stage> id: 1
<phase> bound: 5000 music: bgm\\boss.wma
  id: 30 hp: 50 x: 700
<phase_end>
<stage_end>
<stage> id: 10
<phase> bound: 900 id: 30 hp: 50 x: 700 <phase_end>
<stage_end>
<stage> id: 20
<phase> bound: 900
  id: 30 hp: 50 x: 700 <boss>
  id: 30 hp: 50 x: 700 times: 9 <soldier>
<phase_end>
<stage_end>
<stage> id: 40
<phase> bound: 900 id: 30 hp: 50 x: 700 <phase_end>
<stage_end>
<stage> id: 50
<phase> bound: 1500 id: 30 hp: 50 x: 700 <phase_end>
<phase> bound: 1500 when_clear_goto_phase: 0 id: 30 hp: 50 x: 700 <phase_end>
<stage_end>
";

fn synthetic_db() -> AssetDb {
    let mut vfs = MemoryVfs::new();
    let backgrounds: String = (0..6)
        .map(|n| format!("id: {n} file: bg\\{n}.dat\n"))
        .collect();
    let list = format!(
        "<object>\nid: 1 type: 0 file: data\\f.dat\nid: 30 type: 0 file: data\\f.dat\n\
         id: 100 type: 1 file: data\\stick.dat\n<object_end>\n\
         <background>\n{backgrounds}<background_end>\n"
    );
    vfs.write_file("data/data.txt", list.into_bytes());
    for n in 0..6 {
        let background = format!("name: {n}\nwidth: {WIDTH}\nzboundary: 350 450\n");
        vfs.write_file(&format!("bg/{n}.dat"), encrypt_dat(background.as_bytes()));
    }
    let frames: String = [
        (0, 0),
        (WITHOUT_BODY, 3),
        (9, 2),
        (12, 1),
        (16, 2),
        (WITH_BODY, 3),
        (SOON_OVER, 3),
        (HITTING, 3),
        (LYING, 14),
    ]
    .map(|(frame, state)| {
        let next = if frame == SOON_OVER { 0 } else { frame };
        let body = match frame {
            WITH_BODY => "bdy: kind: 0 x: 20 y: 18 w: 43 h: 62 bdy_end:",
            HITTING => "itr: kind: 0 x: 20 y: 18 w: 80 h: 62 injury: 1 vrest: 90 itr_end:",
            _ => "",
        };
        format!(
            "<frame> {frame} f pic: 0 state: {state} wait: 3 next: {next} \
                 centerx: 40 centery: 79 {body} <frame_end>\n"
        )
    })
    .concat();
    let object = format!(
        "<bmp_begin>\nname: X\nwalking_speed 4\nwalking_speedz 2\nrunning_speed 8\n\
         running_speedz 1\n<bmp_end>\n{frames}"
    );
    for file in ["data/f.dat", "data/stick.dat"] {
        vfs.write_file(file, encrypt_dat(object.as_bytes()));
    }
    vfs.write_file("data/stage.dat", encrypt_dat(STAGES.as_bytes()));
    AssetDb::load_from_vfs(
        Edition::Vanilla,
        &vfs,
        "data/data.txt",
        Some("data/stage.dat"),
    )
    .expect("synthetic db")
}

struct Match {
    db: AssetDb,
    world: WorldState,
}

impl Match {
    /// One player in the first slot.
    fn start(stage: u32) -> Self {
        let db = synthetic_db();
        let mut world = WorldState::new(Edition::Vanilla);
        world.set_background(&db.backgrounds[1], 1);
        assert!(world.spawn_fighter(&db, 0, FIGHTER, 1, 300, 400, true));
        (world.slots[0].joined, world.slots[0].is_human) = (true, true);
        world.start_stage(stage);
        Self { db, world }
    }

    /// The same with a computer next to the player.
    fn start_with_computer(stage: u32) -> Self {
        let mut game = Self::start(stage);
        let (db, world) = (&game.db, &mut game.world);
        assert!(world.spawn_fighter(db, 1, FIGHTER, 1, 300, 400, false));
        world.slots[1].joined = true;
        game
    }

    fn tick(&mut self) {
        self.world.step_frame(&self.db, &FrameInput::default());
    }

    fn press(&mut self, key: VirtualKey) {
        let input = FrameInput {
            fkeys: vec![key as u8],
            ..Default::default()
        };
        self.world.step_frame(&self.db, &input);
    }

    fn ticks(&mut self, count: usize) {
        (0..count).for_each(|_| self.tick());
    }

    /// Runs until `done` and returns the ticks it took.
    fn until(&mut self, done: impl Fn(&WorldState) -> bool) -> usize {
        (0..2000)
            .find(|_| {
                let done = done(&self.world);
                if !done {
                    self.tick();
                }
                done
            })
            .expect("the stage goes on")
    }

    /// The enemies are gone, as they are once their bodies have faded.
    fn win(&mut self) {
        for slot in ENEMY..400 {
            if self.world.pool.slots[slot].team == 5 {
                self.world.pool.exists[slot] = false;
            }
        }
    }

    /// Wins phase after phase until the stage or its chapter is over.
    fn win_stage(&mut self) {
        while !self.world.stage_exit_open && !self.world.stage_runtime.cleared {
            self.win();
            self.tick();
        }
    }

    /// The sounds of the next `count` ticks, each with the tick it is played in.
    fn sounds(&mut self, count: usize) -> Vec<(usize, UiSoundId)> {
        let mut sounds = Vec::new();
        for tick in 0..count {
            self.world.world_events.clear();
            self.tick();
            let events = self.world.world_events.iter();
            sounds.extend(events.filter_map(|event| match event {
                WorldEvent::UiSound(id) => Some((tick, *id)),
                _ => None,
            }));
        }
        sounds
    }

    fn move_to(&mut self, slot: usize, x: i32) {
        let object = &mut self.world.pool.slots[slot];
        (object.x, object.x_position) = (x, f64::from(x));
    }

    fn place(&self) -> (u32, i32) {
        let stage = &self.world.stage_runtime;
        let phase = if stage.phase_spawned {
            stage.current_phase as i32
        } else {
            -1
        };
        (stage.current_stage_id, phase)
    }
}

#[test]
fn the_first_units_come_on_with_the_first_tick() {
    let mut game = Match::start(0);
    assert_eq!(game.place(), (0, -1));
    game.tick();
    assert_eq!(game.place(), (0, 0));
    assert!(game.world.pool.exists[ENEMY]);
    assert_eq!(game.world.stage_player_x_bound, 900);
    assert_eq!(game.world.stage_camera_bound, 900 - 794);
    let titled = game.until(|world| !world.stage_overlay.title);
    assert_eq!(titled, 70);
}

/// The stage is directed before the frames advance (`0x0041BC90`), so newcomers do not lose a tick.
#[test]
fn whoever_comes_on_takes_part_in_the_same_tick() {
    let mut game = Match::start(0);
    game.tick();
    assert_eq!(game.world.pool.slots[ENEMY].wait_counter, 1);
}

/// The edge of the arena holds a flying fighter back, but does not take the speed.
#[test]
fn the_edge_of_the_arena_leaves_a_fighter_the_speed() {
    let mut game = Match::start(0);
    for (edge, speed) in [(0, -12.0), (WIDTH, 12.0)] {
        game.world.stage_player_x_bound = 0;
        game.world.mode = GameMode::Vs;
        game.move_to(0, edge - speed as i32 / 4);
        let fighter = &mut game.world.pool.slots[0];
        (fighter.y, fighter.y_position) = (-200, -200.0);
        fighter.x_velocity = speed;
        game.tick();
        let fighter = &game.world.pool.slots[0];
        assert_eq!((fighter.x, fighter.x_velocity), (edge, speed));
    }
}

#[test]
fn a_phase_lasts_until_no_enemy_exists_whatever_their_hp() {
    let mut game = Match::start(0);
    game.tick();
    game.world.pool.slots[ENEMY].hp = 0;
    game.ticks(200);
    assert_eq!(game.place(), (0, 0), "the body is still there");

    game.win();
    game.tick();
    assert_eq!(game.place(), (0, 0));
    assert!(game.world.stage_runtime.phase_clear);
    game.tick();
    assert_eq!(game.place(), (0, 1), "a tick later, and nobody walked");
    game.ticks(300);
    assert_eq!(game.place(), (0, 1), "0 HP from the start times a scene");
}

/// F9 takes the HP of the enemies, which makes them fall. It has to take those away who cannot.
#[test]
fn f9_removes_only_enemies_who_can_never_fall() {
    for (frame, gone) in [(WITHOUT_BODY, true), (WITH_BODY, false), (SOON_OVER, false)] {
        let mut game = Match::start(0);
        game.world.cheat_herofighter = true;
        // Function keys are read in every other tick.
        game.ticks(1);
        game.world.pool.slots[ENEMY].frame_id1 = frame;
        game.press(VirtualKey::F9);
        assert_eq!(game.world.pool.slots[ENEMY].hp, 0);
        assert_eq!(game.world.pool.exists[ENEMY], !gone, "{frame}");
    }
}

/// Two of the nine soldiers fall while their boss lives, and are replaced. Then nobody comes any more.
#[test]
fn soldiers_come_as_long_as_their_boss_lives() {
    let mut game = Match::start(20);
    let boss = ENEMY;
    let soldier = ENEMY + 1;
    game.tick();
    for _ in 0..2 {
        assert!(game.world.pool.exists[soldier]);
        game.world.pool.exists[soldier] = false;
        game.tick();
    }
    assert!(game.world.pool.exists[soldier], "in the same tick");
    game.world.pool.exists[boss] = false;
    game.ticks(30);
    assert!(!game.world.stage_runtime.phase_clear, "one is still here");
    game.world.pool.exists[soldier] = false;
    game.ticks(2);
    assert!(!game.world.pool.exists[soldier]);
    assert!(game.world.stage_runtime.phase_clear);
}

/// The arrow only appears when the players have to go somewhere.
#[test]
fn the_arrow_blinks_when_the_bound_moves() {
    let mut game = Match::start(0);
    game.ticks(100);
    let mut lit = [const { Vec::new() }; 3];
    for lit in &mut lit {
        game.win();
        for tick in 0..100 {
            game.tick();
            if game.world.stage_overlay.go {
                lit.push(tick);
            }
        }
    }
    assert_eq!(lit[0], [], "0 -> 1 keeps the bound");
    let blinks: Vec<i32> = [10..20, 30..40, 50..60].into_iter().flatten().collect();
    assert_eq!(lit[1], blinks);
    // At the exit of a stage it goes on, a tick early after the first round.
    let more: Vec<i32> = blinks.into_iter().chain(69..79).chain(89..99).collect();
    assert_eq!(lit[2], more);
    assert!(game.world.stage_exit_open);
}

/// The arrow ticks with the sound of the menus, and the fanfare is kept for "STAGE CLEAR!". The
/// decompiled code does not say which sound it is, the original has that in ECX.
#[test]
fn the_fanfare_waits_for_the_end_of_the_chapter() {
    let mut game = Match::start(0);
    assert_eq!(game.sounds(200), [], "nothing is won yet");
    let arrow = [19, 39, 59].map(|tick| (tick, UiSoundId::Ok));
    game.win();
    assert_eq!(game.sounds(200), [], "0 -> 1 keeps the bound");
    game.win();
    assert_eq!(game.sounds(200), arrow);
    game.win();
    assert_eq!(game.sounds(400), arrow, "the exit of 1-1");

    let bound = game.world.stage_runtime.bound;
    game.move_to(0, bound);
    assert_eq!(game.sounds(200), [], "the way to 1-2");
    assert_eq!(game.place(), (1, 0));
    game.win();
    let ids = game.sounds(400).into_iter().map(|(_, id)| id);
    assert_eq!(ids.collect::<Vec<_>>(), [UiSoundId::Pass]);
}

#[test]
fn everybody_alive_has_to_walk_out_on_the_right() {
    let mut game = Match::start(0);
    let db = synthetic_db();
    // Computers of the seats 1 to 3.
    let allies = [11, 12, 13];
    for (seat, slot) in (1..).zip(allies) {
        assert!(game
            .world
            .spawn_fighter(&db, seat, FIGHTER, 1, 300, 400, false));
        game.world.pool.slots[slot].hp = 100;
    }
    game.world.pool.slots[13].hp = 0;
    game.win_stage();
    assert_eq!(game.world.stage_player_x_bound, 0, "the way is free");
    for x in [1199, 1200] {
        for slot in [0, 11, 12] {
            game.move_to(slot, if slot == 11 { x } else { 1300 });
        }
        // The computer's fighters would walk on by themselves.
        game.world.step_stage(&db);
        assert_eq!(game.world.stage_shutter > 0, x == 1200, "{x}");
    }

    let mut heights = Vec::new();
    while game.world.stage_overlay.shutter > 0 {
        heights.push(game.world.stage_overlay.shutter);
        assert_eq!(game.place().0, u32::from(heights.len() >= 10));
        game.tick();
    }
    assert_eq!(heights[..3], [4, 8, 12]);
    assert_eq!(heights[8..12], [38, 43, 43, 38]);
    assert_eq!(heights.len(), 20);
    assert_eq!(game.place(), (1, 0), "a bound beyond the background");
}

#[test]
fn the_next_stage_starts_at_the_left_with_some_hp_back() {
    let mut game = Match::start(0);
    game.tick();
    let db = synthetic_db();
    let [fighter, stick] = [FIGHTER, STICK].map(|id| db.file_idx_by_id(id).unwrap());
    // Slots 30 to 32: clones of the player. 33: a recruit. 34 and 35: a stick, and one in a hand.
    for slot in 30..36 {
        let object = &mut game.world.pool.slots[slot];
        object.reset();
        object.team = 1;
        object.file_idx = if slot < 34 { fighter } else { stick };
        object.clone = if slot < 33 { 0 } else { -1 };
        object.weapon_type = if slot == 35 { -1 } else { 0 };
        game.world.pool.exists[slot] = true;
    }
    game.world.world_events.clear();
    game.world.difficulty = 1;
    game.world.stage_runtime.enter_stage(0);
    game.world.stage_runtime.phase_spawned = true;
    game.world.stage_runtime.current_phase = 2;
    game.world.stage_runtime.bound = 1200;
    game.world.stage_banner_counter = 0;
    game.win();
    let player = &mut game.world.pool.slots[0];
    (player.hp, player.dark_hp, player.mp, player.frame_id1) = (20, 90, 3, 9);
    for slot in [0, 30, 31, 32, 33] {
        game.move_to(slot, 1250);
    }
    while game.place().0 == 0 {
        game.world.step_stage(&db);
    }

    let player = &game.world.pool.slots[0];
    let vitals = (player.hp, player.dark_hp, player.mp, player.frame_id1);
    assert_eq!(vitals, (240, 240, 500, 0), "150 HP on Normal");
    assert!((50..80).contains(&player.x) && (350..450).contains(&player.z));
    let here: Vec<usize> = (30..36).filter(|&n| game.world.pool.exists[n]).collect();
    assert_eq!(here, [30, 31, 33, 35]);
    assert!((50..80).contains(&game.world.pool.slots[33].x));

    game.world.step_stage(&db);
    let music = WorldEvent::BgmPlay("bgm\\boss.wma".into());
    let events = &game.world.world_events;
    assert!(events.contains(&music), "{events:?}");
}

/// Goes from the last stage of a chapter to "STAGE CLEAR!".
fn clear_chapter(stage: u32) -> Match {
    let mut game = Match::start(stage);
    game.ticks(100);
    game.world.pool.slots[0].hp = 100;
    game.win_stage();
    game
}

#[test]
fn a_chapter_ends_with_a_key_and_the_next_one_begins_afresh() {
    let mut game = clear_chapter(1);
    assert!(game.world.stage_overlay.stage_clear);
    let shown = game.until(|world| !world.stage_overlay.stage_clear);
    assert_eq!(shown, 90);
    game.ticks(300);
    assert_eq!(game.world.round_counter, 144, "it waits");
    assert_eq!(game.place().0, 1);

    let mut input = FrameInput::default();
    input.slot_inputs[0] = Some(InputState {
        attack: true,
        ..Default::default()
    });
    game.world.step_frame(&game.db, &input);
    let dark = game.until(|world| world.stage_overlay.blackout);
    let next = game.until(|world| world.stage_runtime.current_stage_id == 10);
    assert_eq!(dark + next, 20);
    let events = &game.world.world_events;
    assert!(events.contains(&WorldEvent::BackgroundChanged { bg_index: 2 }));
    assert!(events.contains(&WorldEvent::BgmStageDefault(2)));
    let player = &game.world.pool.slots[0];
    assert_eq!((player.hp, player.mp, player.blink_time), (500, 500, 74));
    game.tick();
    assert_eq!(game.place(), (10, 0));
    assert!(game.world.stage_overlay.title);
}

#[test]
fn computers_go_on_by_themselves() {
    let mut game = clear_chapter(1);
    game.world.slots[0].is_human = false;
    let ticks = game.until(|world| world.stage_runtime.current_stage_id == 10);
    assert_eq!(ticks, 144 + 20);
}

#[test]
fn the_last_chapter_leads_to_the_ending() {
    let mut game = clear_chapter(40);
    game.world.slots[0].is_human = false;
    game.until(|world| world.curtain_active);
    assert!(game.world.stage_runtime.cleared);
}

/// The original ignores F1 and F2 there (`0x00416dd0`, `0x00416df0`).
#[test]
fn the_ending_cannot_be_paused() {
    let leaving = |phase: i32| {
        let mut game = clear_chapter(40);
        game.world.slots[0].is_human = false;
        game.world.input_phase = phase;
        game.until(|world| world.stage_fade > 0);
        game
    };
    for phase in 0..2 {
        let start = leaving(phase).until(|world| world.curtain_active);
        // `None` presses nothing. A key pressed in the last two ticks before the ending would take
        // effect in it.
        let views = [None, Some(VirtualKey::F1), Some(VirtualKey::F2)].map(|key| {
            (start - 2..start + 4).map(move |pressed| {
                let mut game = leaving(phase);
                let mut silent = false;
                for tick in 0..start + 30 {
                    match key {
                        Some(key) if tick == pressed => game.press(key),
                        _ => game.tick(),
                    }
                    for event in &game.world.world_events {
                        if let WorldEvent::BgmPause(paused) = event {
                            silent = *paused;
                        }
                    }
                }
                assert!(game.world.curtain_active && !game.world.battle_paused && !silent);
                game.world.survival_runtime.curtain_view()
            })
        });
        let views: Vec<_> = views.into_iter().flatten().collect();
        assert!(views.iter().all(|view| *view == views[0]), "{views:?}");
    }
}

#[test]
fn survival_revives_the_fallen_and_heals_nobody() {
    let mut game = Match::start(50);
    let db = synthetic_db();
    assert!(game.world.spawn_fighter(&db, 1, FIGHTER, 1, 500, 400, true));
    game.tick();
    for (slot, hp) in [(0, 0), (1, 70)] {
        let fighter = &mut game.world.pool.slots[slot];
        (fighter.hp, fighter.dark_hp) = (hp, 0);
    }
    for (wave, phase) in [(2, 1), (3, 0), (4, 1)] {
        game.win();
        game.world.step_stage(&db);
        game.world.step_stage(&db);
        assert_eq!(game.place(), (50, phase));
        assert_eq!(game.world.survival_runtime.current_wave, wave);
    }
    let vitals = [0, 1].map(|slot| {
        let fighter = &game.world.pool.slots[slot];
        (fighter.hp, fighter.dark_hp, fighter.x)
    });
    assert_eq!(vitals, [(5, 5, 100), (70, 0, 500)]);
    assert_eq!(game.world.mode, GameMode::Stage);
}

/// The way out is open, the player has reached it, and the computer is in a move that never ends.
fn computer_stays_behind() -> Match {
    let mut game = Match::start_with_computer(0);
    game.win_stage();
    game.move_to(0, 1300);
    game.move_to(COMPUTER, 500);
    game.world.pool.slots[COMPUTER].frame_id1 = WITH_BODY;
    game
}

#[test]
fn the_players_leave_a_computer_behind_who_never_comes() {
    let limit = usize::from(LATE_COMPUTER_TICKS);
    let mut game = computer_stays_behind();
    game.ticks(limit - 1);
    assert_eq!(game.world.stage_shutter, 0, "too early");
    assert_eq!(game.world.pool.slots[COMPUTER].x, 500);
    game.tick();
    assert!(game.world.stage_shutter > 0);
    game.until(|world| world.stage_runtime.current_stage_id == 1);
    let fighters = [0, COMPUTER].map(|slot| &game.world.pool.slots[slot]);
    assert!(fighters.iter().all(|f| f.hp > 0 && (50..80).contains(&f.x)));
    assert_eq!(game.world.computer_team.late, 0, "for the next exit");

    // The wait starts over when a player walks back in.
    let mut game = computer_stays_behind();
    game.ticks(limit - 1);
    game.move_to(0, 1000);
    game.tick();
    game.move_to(0, 1300);
    game.ticks(limit - 1);
    assert_eq!(game.world.stage_shutter, 0);
}

#[test]
fn nobody_goes_on_without_a_player_who_is_still_on_the_way() {
    let mut game = computer_stays_behind();
    assert!(game
        .world
        .spawn_fighter(&game.db, 2, FIGHTER, 1, 700, 400, true));
    game.ticks(2 * usize::from(LATE_COMPUTER_TICKS));
    assert_eq!(game.world.stage_shutter, 0);
    assert_eq!(game.place(), (0, 2));
}

/// The player has fallen, and the computer faces an enemy with `hp` in `frame`.
fn computer_alone(hp: i32, frame: u32) -> Match {
    let mut game = Match::start_with_computer(0);
    game.ticks(100);
    game.world.pool.slots[0].hp = 0;
    let enemy = &mut game.world.pool.slots[ENEMY];
    (enemy.hp, enemy.dark_hp, enemy.frame_id1) = (hp, hp, frame);
    game
}

/// Nobody does anything until the limit is reached. Then the match ends like any other that is lost.
fn is_lost_in_the_end(mut game: Match) {
    let limit = usize::from(IDLE_COMPUTER_TICKS);
    game.ticks(limit);
    assert_eq!(game.world.round_counter, 0, "too early");
    game.ticks(79);
    game.world.world_events.clear();
    game.tick();
    assert_eq!(game.world.round_counter, 80);
    let music_stops = WorldEvent::BgmPause(true);
    assert!(game.world.world_events.contains(&music_stops));
    // A late hit changes nothing any more.
    game.world.pool.slots[ENEMY].hp_lost += 10;
    game.ticks(200);
    assert_eq!(game.world.round_counter, 144, "it waits for a key");
    assert!(game.world.pool.slots[COMPUTER].hp > 0);

    let mut input = FrameInput::default();
    input.slot_inputs[0] = Some(InputState {
        attack: true,
        ..Default::default()
    });
    game.world.step_frame(&game.db, &input);
    game.tick();
    let events = &game.world.world_events;
    assert!(events.contains(&WorldEvent::ReturnToMenu), "{events:?}");
}

#[test]
fn a_computer_who_leaves_an_enemy_without_hp_alone_loses_the_match() {
    is_lost_in_the_end(computer_alone(0, WITHOUT_BODY));
}

#[test]
fn a_computer_who_waits_for_an_enemy_to_get_up_loses_the_match() {
    is_lost_in_the_end(computer_alone(50, LYING));
}

#[test]
fn computers_go_on_as_long_as_somebody_gets_hurt_or_a_player_stands() {
    let limit = usize::from(IDLE_COMPUTER_TICKS);
    let mut game = computer_alone(50, WITH_BODY);
    game.world.pool.slots[COMPUTER].frame_id1 = WITHOUT_BODY;
    game.ticks(limit - 1);
    assert_eq!(usize::from(game.world.computer_team.idle), limit - 1);
    game.move_to(COMPUTER, 500);
    game.move_to(ENEMY, 520);
    game.world.pool.slots[ENEMY].z = game.world.pool.slots[COMPUTER].z;
    game.world.pool.slots[ENEMY].z_position = game.world.pool.slots[COMPUTER].z_position;
    game.world.pool.slots[COMPUTER].frame_id1 = HITTING;
    game.tick();
    assert_eq!(game.world.pool.slots[ENEMY].hp_lost, 1);
    assert_eq!(game.world.computer_team.idle, 0);

    let mut game = computer_alone(50, LYING);
    game.ticks(limit - 1);
    game.world.pool.slots[0].hp = 1;
    game.ticks(2 * limit);
    assert_eq!(game.world.round_counter, 0);
}

#[test]
fn the_end_of_the_match_is_off_once_the_fallen_get_up() {
    let mut game = Match::start(0);
    game.ticks(100);
    game.world.pool.slots[0].hp = 0;
    game.until(|world| world.round_counter == 120);
    // Somebody who joined on the way stands up, and wins the stage behind the score board.
    let fighter = game.db.file_idx_by_id(FIGHTER).unwrap();
    let recruit = &mut game.world.pool.slots[33];
    recruit.reset();
    (recruit.team, recruit.file_idx, recruit.hp) = (1, fighter, 100);
    game.world.pool.exists[33] = true;
    game.ticks(50);
    assert_eq!(game.world.round_counter, 120, "it stands still");
    game.win_stage();
    let mut events = Vec::new();
    while game.place().0 == 0 {
        game.tick();
        events.extend(game.world.world_events.clone());
    }
    assert!(game.world.pool.slots[0].hp > 0);
    assert_eq!(game.world.round_counter, 0);
    assert!(events.contains(&WorldEvent::BgmPause(false)));
    game.ticks(200);
    assert_eq!(game.world.round_counter, 0);
}
