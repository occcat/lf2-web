//! The prewarm set checked against the real editions: a battle that has loaded must not decode
//! anything any more, whatever the fighters do.
//!
//! Needs `dist/`; run with `cargo test -p lf2-app --release -- --ignored`.

use lf2_app::Lf2App;
use lf2_audio::is_kate_music_track_path;
use lf2_audio::{FIXED_SOUND_BASE, NUM_FIXED_SOUNDS};
use lf2_core::{CtrlAction, Edition, GUEST_ID_SPAN};
use lf2_data::guest_path;
use lf2_testkit::dist::DistDir;
use serde_json::Value;

const TICK_MS: f64 = 33.0;
const TICKS: usize = 900;

/// Taps player 1's special moves in turn and walks back and forth between them.
fn drive(app: &mut Lf2App, tick: usize) {
    use CtrlAction::{Attack, Defend, Down, Jump, Left, Right, Up};
    const MOVES: [[CtrlAction; 3]; 7] = [
        [Defend, Right, Attack],
        [Defend, Up, Attack],
        [Defend, Down, Attack],
        [Defend, Right, Jump],
        [Defend, Up, Jump],
        [Defend, Down, Jump],
        [Defend, Jump, Attack],
    ];
    let (round, step) = (tick / 40, tick % 40);
    let held = match step {
        0..=5 => Some(MOVES[round % MOVES.len()][step / 2]),
        12..=24 if round % 3 == 2 => Some(Left),
        12..=24 => Some(Right),
        28..=30 => Some(Attack),
        _ => None,
    };
    let keys = app.router.control_cfg.players[0].keys;
    for action in [Up, Down, Left, Right, Attack, Jump, Defend] {
        let key = keys[action as usize] as u8;
        if held.is_some_and(|h| h as usize == action as usize) {
            app.send_vk_down(key);
        } else {
            app.send_vk_up(key);
        }
    }
    if tick.is_multiple_of(30) {
        let fighters: Vec<usize> = app.world.starters().collect();
        for slot in fighters {
            let fighter = &mut app.world.pool.slots[slot];
            (fighter.hp, fighter.dark_hp, fighter.mp) = (500, 500, 500);
        }
    }
}

/// Clears the running stage phase now and then so that every wave gets its turn.
fn advance_stage(app: &mut Lf2App) {
    for enemy in app.world.pool.slots.iter_mut().skip(20) {
        if enemy.team == 5 {
            (enemy.hp, enemy.reserve) = (0, 0);
        }
    }
    let goal = app.world.bg_width - 100;
    let player = &mut app.world.pool.slots[0];
    (player.x, player.x_position) = (goal, f64::from(goal));
}

fn sounds(app: &Lf2App) -> Vec<u32> {
    let items = 0..app.db.as_ref().unwrap().sound_paths.len() as u32;
    let ids = items.chain((FIXED_SOUND_BASE..).take(NUM_FIXED_SOUNDS));
    ids.filter(|&id| app.audio.has_sample(id)).collect()
}

/// What had to be decoded since `serial` and `known` because it was drawn or played.
fn late(app: &Lf2App, serial: u64, known: &[u32]) -> Vec<String> {
    let textures = app.renderer.cache.ready_since(serial);
    let paths = textures.iter().map(|(_, texture)| texture.path.clone());
    // Those in ice are put together from what is there already.
    let mut late: Vec<String> = paths.filter(|path| !path.starts_with("ice/")).collect();
    for id in sounds(app).into_iter().filter(|id| !known.contains(id)) {
        let path = app.audio.sound_path(id).unwrap_or_default();
        // The music of the next chapter becomes ready in the background, before it plays.
        let ahead = app.audio.is_kate_music_track_id(id);
        if !ahead || app.audio.active_kate_bgm_path() == Some(path) {
            late.push(path.to_string());
        }
    }
    late
}

fn check(edition: Edition, battles: &[(&str, i32, i32, i32)]) {
    let mut app = Lf2App::new(edition, true);
    DistDir::locate().load_into(edition, &["bmp", "dat", "txt", "wav"], &mut app.vfs);
    assert!(app.load_edition_internal(edition, true) > 0);
    fight(&mut app, battles);
}

fn fight(app: &mut Lf2App, battles: &[(&str, i32, i32, i32)]) {
    let edition = app.edition();
    for (battle, &(mode, p1, p2, map)) in battles.iter().enumerate() {
        match mode {
            "stage" => assert!(app.quick_stage(p1, map)),
            _ => app.quick_vs(p1, p2, map),
        }
        let name = format!("{edition:?} {mode} {p1} {p2} {map}");
        // Later battles may find everything decoded by the earlier ones.
        assert!(battle > 0 || app.is_prewarming(), "{name}");
        let mut spikes = Vec::new();
        let mut tick = 0;
        while tick < TICKS {
            if app.is_prewarming() {
                app.tick_with_dt_ms(TICK_MS);
                continue;
            }
            drive(app, tick);
            if mode == "stage" && tick % 150 == 149 {
                advance_stage(app);
            }
            let (serial, known) = (app.renderer.cache.last_serial(), sounds(app));
            app.tick_with_dt_ms(TICK_MS);
            // A stage chapter that just ended goes through Loading again.
            let late = late(app, serial, &known);
            if !app.is_prewarming() && !late.is_empty() {
                spikes.push((tick, late));
            }
            tick += 1;
        }
        assert!(
            spikes.is_empty(),
            "{name} decoded during the battle: {spikes:?}"
        );
        app.return_to_menu();
    }
}

#[test]
#[ignore = "requires dist/"]
fn vanilla_battles_decode_nothing() {
    let battles = [("vs", 11, 51, 2), ("vs", 50, 52, 7), ("stage", 11, 0, 0)];
    check(Edition::Vanilla, &battles);
}

#[test]
#[ignore = "requires dist/"]
fn kate_battles_decode_nothing() {
    check(Edition::Kate1, &[("vs", 7, 51, 2), ("stage", 7, 0, 100)]);
    // Stage 20 opens with the longest track of all, stage 46 plays several within a minute.
    let battles = [("stage", 7, 0, 120), ("vs", 34, 8, 2), ("stage", 7, 0, 146)];
    check(Edition::Kate2, &battles);
    // Here the opening phases are over in a second, music included.
    let battles = [
        ("stage", 7, 0, 100),
        ("stage", 7, 0, 110),
        ("stage", 7, 0, 120),
        ("vs", 34, 8, 2),
        ("stage", 7, 0, 150),
    ];
    check(Edition::Kate3, &battles);
}

#[test]
#[ignore = "requires dist/"]
fn ntsd_battles_decode_nothing() {
    let battles = [
        ("vs", 2, 11, 14),
        ("vs", 9, 50, 5),
        ("vs", 52, 38, 14),
        ("stage", 2, 0, 0),
    ];
    check(Edition::Ntsd, &battles);
}

/// A host with guests, who have no more of their files than the page has.
fn with_guests(host: Edition, guest: Edition) -> Lf2App {
    let dist = DistDir::locate();
    let mut app = Lf2App::new(host, true);
    dist.load_into(host, &["bmp", "dat", "txt", "wav"], &mut app.vfs);
    let list = dist.root().join(format!("guests/{}.json", guest.as_str()));
    let list = std::fs::read_to_string(&list).unwrap_or_else(|err| {
        let make = "python tools/build_assets.py --guests-only";
        panic!("read {}: {err}. Make it with {make}", list.display())
    });
    let list: Value = serde_json::from_str(&list).unwrap();
    let home = dist.manifest(guest);
    for path in list["paths"].as_array().unwrap() {
        let path = path.as_str().unwrap();
        let bytes = dist.read(home.find(path).unwrap());
        app.vfs.write_file(&guest_path(guest, path), bytes);
    }
    app.set_guests(guest.as_str());
    assert!(app.load_edition_internal(host, true) > 0);

    // A few files that their data names do not exist at home either, and their music stays there.
    let layers: Value = serde_json::from_str(&app.asset_layers_json()).unwrap();
    let late = layers["late"].as_array().unwrap().iter();
    let folder = guest_path(guest, "");
    let theirs = late.filter_map(|path| path.as_str()?.strip_prefix(&folder));
    let theirs: Vec<&str> = theirs.collect();
    assert!(theirs.len() > 300, "{}", theirs.len());
    for path in theirs {
        let is_there = app.vfs.exists(&guest_path(guest, path));
        let is_left_out = home.find(path).is_none() || is_kate_music_track_path(path);
        assert!(is_there || is_left_out, "{path} is not listed");
    }
    app
}

const fn guest(id: i32) -> i32 {
    GUEST_ID_SPAN as i32 + id
}

#[test]
#[ignore = "requires dist/"]
fn guests_from_ntsd_decode_nothing_either() {
    let mut app = with_guests(Edition::Kate3, Edition::Ntsd);
    let battles = [
        ("vs", guest(2), 7, 2),
        ("vs", 34, guest(9), 2),
        ("vs", guest(38), guest(52), 5),
        ("stage", guest(11), 0, 100),
    ];
    fight(&mut app, &battles);
}

/// Freeze against somebody who needs his ice, the two who fuse, and guests on the road.
#[test]
#[ignore = "requires dist/"]
fn guests_of_ntsd_decode_nothing_either() {
    let mut app = with_guests(Edition::Ntsd, Edition::Kate3);
    let battles = [
        ("vs", guest(8), 2, 14),
        ("vs", 9, guest(34), 5),
        ("vs", guest(3), guest(8), 14),
        ("stage", guest(11), 0, 0),
        ("stage", guest(8), 0, 10),
    ];
    fight(&mut app, &battles);
}
