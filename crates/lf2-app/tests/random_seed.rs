//! `Lf2App::set_random_seed` decides what a player gets who leaves the choice to chance.

use lf2_app::{Lf2App, SceneId, VISIBLE_MODES};
use lf2_core::{CtrlAction, Edition, GameMode, Lf2Prng, VirtualKey};
use lf2_testkit::synthetic::synthetic_vfs;

/// Davis against Freeze.
const FIGHTERS: [u32; 8] = [11 | 1 << 16, 8 | 2 << 16, 0, 0, 0, 0, 0, 0];

fn app(seed: Option<u32>) -> Lf2App {
    let mut app = Lf2App::new(Edition::Vanilla, true);
    if let Some(seed) = seed {
        app.set_random_seed(seed);
    }
    app.vfs = synthetic_vfs();
    assert!(app.load_edition_internal(Edition::Vanilla, false) > 0);
    app
}

fn press(app: &mut Lf2App, vk: u8) {
    app.send_vk_down(vk);
    app.send_vk_up(vk);
    app.step_one_tick();
}

fn game_start(app: &mut Lf2App) {
    assert_eq!(app.router.scene, SceneId::Title);
    press(app, VirtualKey::Return.as_u8());
    assert_eq!(app.router.scene, SceneId::ModeSelect);
}

/// The random table, and what the first demonstration shows: the characters, their teams and the map.
fn demonstration(seed: Option<u32>) -> (Lf2Prng, Vec<(usize, i32)>, i32) {
    let mut app = app(seed);
    game_start(&mut app);
    let row = VISIBLE_MODES.iter().position(|&m| m == GameMode::Demo);
    let keys = app.router.control_cfg.players[0].keys;
    for _ in 0..row.unwrap() {
        press(&mut app, keys[CtrlAction::Down as usize] as u8);
    }
    let table = app.world.rng.clone();
    press(&mut app, keys[CtrlAction::Attack as usize] as u8);
    assert!(app.in_battle());
    let fighters = &app.router.char_select.slots;
    let fighters = fighters.iter().filter(|slot| slot.joined);
    let fighters = fighters.map(|slot| (slot.roster_idx, slot.team)).collect();
    (table, fighters, app.round_bg_id)
}

#[test]
fn a_seed_decides_the_random_players_and_maps() {
    for seed in [None, Some(0), Some(7)] {
        assert_eq!(demonstration(seed), demonstration(seed), "{seed:?}");
    }
    let mut seen = Vec::new();
    for seed in 0..8 {
        let (_, fighters, map) = demonstration(Some(seed));
        if !seen.contains(&(fighters.clone(), map)) {
            seen.push((fighters, map));
        }
    }
    assert!(seen.len() >= 6, "{seen:?}");
}

/// Tests, the golden files and the tools that drive the engine rely on this.
#[test]
fn without_a_seed_the_table_of_the_original_stays() {
    let mut app = app(None);
    game_start(&mut app);
    assert_eq!(app.world.rng, Lf2Prng::new());
}

#[test]
fn every_game_start_and_every_new_world_draws_other_numbers() {
    let mut app = app(Some(7));
    let mut tables = vec![*Lf2Prng::new().table(), *app.world.rng.table()];
    let mut note = |app: &Lf2App| {
        let table = *app.world.rng.table();
        assert!(!tables.contains(&table));
        tables.push(table);
    };

    app.world.rng.next(0, 10);
    game_start(&mut app);
    // The original leaves the cursors alone.
    assert_eq!(app.world.rng.index_j(), 1);
    note(&app);

    assert!(app.load_edition_internal(Edition::Vanilla, false) > 0);
    note(&app);

    // Without game files it is up to the mods, which fight in a new world too.
    let files = std::mem::take(&mut app.vfs);
    assert_eq!(app.load_edition_internal(Edition::Vanilla, false), 0);
    note(&app);
    app.vfs = files;
    assert!(app.load_edition_internal(Edition::Vanilla, false) > 0);
    note(&app);

    assert!(app.online_begin(0, 99, 1, 5, 0, FIGHTERS));
    app.online_end();
    note(&app);

    assert!(app.rollback_begin(0, 99, 1, 5, 0, 0b11));
    app.rollback_end();
    note(&app);
}

/// Both sides have to start from the seed of the room.
#[test]
fn an_online_match_keeps_the_seed_of_the_room() {
    let start = |seed: Option<u32>, late: bool| {
        let mut app = app(seed);
        assert!(app.online_begin(0, 99, 1, 5, 0, FIGHTERS));
        if late {
            app.set_random_seed(99);
        }
        app.world.rng.clone()
    };
    assert_eq!(start(Some(1), false), start(None, false));
    assert_eq!(start(Some(2), true), start(None, false));

    let start = |seed| {
        let mut app = app(seed);
        assert!(app.rollback_begin(0, 99, 1, 5, 0, 0b11));
        app.rollback.unwrap().session.sim.world.rng.clone()
    };
    assert_eq!(start(Some(1)), start(None));
}

#[test]
fn the_picture_behind_the_menus_changes_from_run_to_run() {
    let picture = |seed| app(Some(seed)).router.title.menu_bg_idx;
    assert_eq!(picture(3), picture(3));
    let first = picture(0);
    assert!((1..8).any(|seed| picture(seed) != first));

    // The desktop program has shown the title screen before it brings the seed.
    let mut late = app(None);
    let shown = late.router.title.menu_bg_idx;
    assert!((0..8).any(|seed| {
        late.set_random_seed(seed);
        late.router.title.menu_bg_idx != shown
    }));
}
