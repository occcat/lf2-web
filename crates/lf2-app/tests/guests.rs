//! Fighters of another edition who play along. The host is a small made-up edition and the guest is
//! the same one again, so every number and every path is there twice. The pictures of the guest are
//! all blue.

mod small_edition;

use lf2_app::{Lf2App, SceneId};
use lf2_core::{CtrlAction, Edition, GUEST_ID_SPAN, MAX_OBJECTS};
use lf2_data::{guest_path, DataError};
use lf2_render::encode_bmp_24bpp_dims;
use serde_json::Value;
use small_edition::files;
use std::collections::BTreeSet;

const TICK_MS: f64 = 33.0;
/// Davis of the guest. The host has one with the number 11 as well.
const GUEST_DAVIS: i32 = GUEST_ID_SPAN as i32 + 11;

fn all_blue(bmp: &[u8]) -> Vec<u8> {
    let size = |at: usize| u32::from_le_bytes(bmp[at..at + 4].try_into().unwrap());
    let (w, h) = (size(18), size(22));
    let blue = [0, 0, 255, 255].repeat((w * h) as usize);
    encode_bmp_24bpp_dims(w, h, &blue).unwrap()
}

/// All files of the host and of the guest.
fn server() -> Vec<(String, Vec<u8>)> {
    let guest = files().into_iter().map(|(path, bytes)| {
        let is_picture = path.ends_with(".bmp");
        let bytes = if is_picture { all_blue(&bytes) } else { bytes };
        (guest_path(Edition::Ntsd, &path), bytes)
    });
    files().into_iter().chain(guest).collect()
}

/// The host on its title screen with those of the files that `at_first` picks.
fn open_with(guests: &str, at_first: impl Fn(&str) -> bool) -> Lf2App {
    let mut app = Lf2App::new(Edition::Vanilla, true);
    for (path, bytes) in server().into_iter().filter(|(path, _)| at_first(path)) {
        app.vfs.write_file(&path, bytes);
    }
    app.set_guests(guests);
    assert!(app.load_edition_internal(Edition::Vanilla, true) > 0);
    app
}

fn open(guests: &str) -> Lf2App {
    open_with(guests, |_| true)
}

fn json(text: &str) -> Value {
    serde_json::from_str(text).unwrap()
}

fn texts(list: &Value) -> Vec<&str> {
    let list = list.as_array().unwrap().iter();
    list.filter_map(Value::as_str).collect()
}

fn state(app: &Lf2App) -> Value {
    json(&app.build_state_json())
}

fn load(app: &mut Lf2App) {
    for _ in 0..200 {
        if !app.is_prewarming() {
            return;
        }
        app.tick_with_dt_ms(TICK_MS);
    }
    panic!("loading never ends");
}

fn shows_blue(app: &mut Lf2App) -> bool {
    app.request_redraw();
    app.tick_with_dt_ms(0.0);
    app.render();
    let pixels = app.software_picture().as_rgba_bytes().chunks_exact(4);
    pixels.filter(|pixel| pixel[..3] == [0, 0, 255]).count() > 500
}

#[test]
fn guests_come_and_go_when_an_edition_is_loaded() {
    let sight = |app: &Lf2App| {
        let db = app.db.as_ref().unwrap();
        (db.gameplay_digest, db.data_crc, db.roster.clone())
    };
    let mut app = open("");
    let alone = sight(&app);
    assert_eq!(app.guests().count(), 0);

    assert_eq!(app.set_guests("ntsd, somebody"), 1);
    assert_eq!(app.guests().count(), 0, "nothing was loaded yet");
    assert!(app.reload_edition_assets());
    assert_eq!(app.guests().collect::<Vec<_>>(), [Edition::Ntsd]);
    let (digest, crc, roster) = sight(&app);
    assert!(digest != alone.0 && crc != alone.1);
    assert_eq!(roster[..alone.2.len()], alone.2);
    assert_eq!(
        roster.len(),
        2 * alone.2.len() - 1,
        "\"Random\" is there once"
    );
    // Loading it once more, for example because a file has changed, keeps them.
    assert!(app.reload_edition_assets());
    assert_eq!(sight(&app), (digest, crc, roster));

    // The game does not start with half of what was asked for.
    let table = guest_path(Edition::Ntsd, "data/data.txt");
    app.vfs.unlink(&table);
    assert!(!app.reload_edition_assets());
    assert!(!app.manifest_loaded && app.db.is_none());
    assert_eq!(app.load_error, Some(DataError::NotFound(table)));

    assert_eq!(app.set_guests(""), 0);
    assert!(app.reload_edition_assets());
    assert_eq!(app.load_error, None);
    assert_eq!(sight(&app), alone);
}

/// Steps through the fighters of the first seat, up to "Random" again.
fn choices(app: &mut Lf2App) -> Vec<i64> {
    let tap = |app: &mut Lf2App, action: CtrlAction| {
        let key = app.router.control_cfg.players[0].keys[action as usize] as u8;
        app.send_vk_down(key);
        app.send_vk_up(key);
        app.step_one_tick();
    };
    app.router.change_scene(SceneId::CharSelect, None);
    tap(app, CtrlAction::Attack);
    let mut ids = Vec::new();
    for _ in 0..20 {
        tap(app, CtrlAction::Right);
        let player = &state(app)["humanPlayers"][0];
        if player["isRandom"] == true {
            return ids;
        }
        let id = player["charId"].as_i64().unwrap();
        // One of them has no portrait.
        if id % i64::from(GUEST_ID_SPAN) != 36 {
            assert_eq!(shows_blue(app), id >= i64::from(GUEST_ID_SPAN), "{id}");
        }
        ids.push(id);
    }
    panic!("never back to the start: {ids:?}");
}

#[test]
fn the_selection_offers_the_heroes_of_both_editions() {
    let guest = i64::from(GUEST_ID_SPAN);
    assert_eq!(choices(&mut open("")), [11, 10]);
    let mut app = open("ntsd");
    assert_eq!(choices(&mut app), [11, 10, guest + 11, guest + 10]);
    // The others are as hidden as they are at home.
    app.unlock_lf2net();
    app.router.change_scene(SceneId::ModeSelect, None);
    let everybody = [11, 10, 30, 36].map(|id| [id, guest + id]);
    let everybody: BTreeSet<i64> = everybody.into_iter().flatten().collect();
    assert_eq!(BTreeSet::from_iter(choices(&mut app)), everybody);
}

#[test]
fn a_guest_and_a_host_with_the_same_number_fight_each_other() {
    let mut app = open("ntsd");
    app.quick_vs(GUEST_DAVIS, 11, 0);
    load(&mut app);
    assert!(app.in_battle());
    let state = state(&app);
    assert_eq!(state["humanPlayers"][0]["charId"], GUEST_DAVIS);
    let fighters = state["fighters"].as_array().unwrap().iter();
    let ids: Vec<_> = fighters.map(|fighter| fighter["id"].clone()).collect();
    assert_eq!(ids, [GUEST_DAVIS, 11]);

    assert!(shows_blue(&mut app));
    let drawn = app.renderer.cache.ready_since(0);
    let drawn: BTreeSet<&str> = drawn.iter().map(|(_, entry)| entry.path.as_str()).collect();
    for path in ["sprite/davis.bmp", "sprite/davis_s.bmp"] {
        let theirs = guest_path(Edition::Ntsd, path);
        assert!(drawn.contains(path) && drawn.contains(theirs.as_str()));
    }
}

#[test]
fn the_files_of_a_guest_come_when_a_match_needs_them() {
    let everything = open("ntsd");
    let layers = json(&everything.asset_layers_json());
    let (late, early) = (texts(&layers["late"]), texts(&layers["early"]));
    let folder = guest_path(Edition::Ntsd, "");
    assert!(early.iter().all(|path| !path.starts_with(&folder)));
    // Portraits are needed for the selection, as those of the host are.
    let server = server();
    let paths = server.iter().map(|(path, _)| path.as_str());
    let first: Vec<&str> = paths
        .filter(|path| path.starts_with(&folder) && !late.contains(path))
        .filter(|path| !path.ends_with(".dat") && !path.ends_with(".txt"))
        .filter(|path| !path.contains("/bg/"))
        .collect();
    let faces = ["davis", "woody", "unused"].map(|name| {
        ["f", "s"].map(|size| guest_path(Edition::Ntsd, &format!("sprite/{name}_{size}.bmp")))
    });
    assert_eq!(first, faces.as_flattened());

    let is_late = |path: &str| late.contains(&path) && !early.contains(&path);
    let mut app = open_with("ntsd", |path| !is_late(path));
    let names: Vec<&str> = server.iter().map(|(path, _)| path.as_str()).collect();
    assert_eq!(
        app.expect_files(&names.join("\n")),
        late.len() - early.len()
    );
    app.quick_vs(GUEST_DAVIS, 10, 0);
    assert!(app.waits_for_files());
    let missing: Vec<String> = app.missing_files().map(str::to_string).collect();
    let theirs = [
        "sprite/davis.bmp",
        "sprite/davis_1.bmp",
        "sprite/ball.bmp",
        "data/davis.wav",
        "data/ball.wav",
    ];
    assert_eq!(
        missing[..5],
        theirs.map(|path| guest_path(Edition::Ntsd, path))
    );
    assert!(missing[5..].iter().all(|path| !path.starts_with(&folder)));
    for path in missing {
        let (_, bytes) = server.iter().find(|(name, _)| *name == path).unwrap();
        app.vfs.write_file(&path, bytes.clone());
    }
    load(&mut app);
    assert!(app.in_battle() && shows_blue(&mut app));
}

/// What a guest brings is read-only for the match, so going back and playing it again gives the same.
#[test]
fn a_match_with_a_guest_survives_rollbacks() {
    // The seats take the fighters of the roster in turn: Davis of the host and Woody of the guest.
    const SEATS: [i32; 2] = [0, 5];
    const BALL: u32 = GUEST_ID_SPAN + 207;
    let mut apps = SEATS.map(|seat| {
        let mut app = open("ntsd");
        app.set_prewarm_enabled(false);
        assert!(app.rollback_begin(0, 99, 1, 0xCAFE, seat, 0b10_0001));
        app
    });
    let mut wire: [Vec<(usize, Vec<u8>)>; 2] = [Vec::new(), Vec::new()];
    let mut seen = [BTreeSet::new(), BTreeSet::new()];
    for tick in 0..240 {
        for (seat, app) in apps.iter_mut().enumerate() {
            let arrived = wire[seat].extract_if(.., |(due, _)| *due <= tick);
            for (_, datagram) in arrived {
                assert_eq!(app.rollback_push_datagram(&datagram), 1);
            }
            let keys = [CtrlAction::Attack, CtrlAction::Right, CtrlAction::Left];
            for (n, action) in keys.into_iter().enumerate() {
                let key = app.router.control_cfg.players[0].keys[action as usize] as u8;
                match (tick + 3 * seat) % (7 + 4 * n) {
                    0 => app.send_vk_down(key),
                    3 => app.send_vk_up(key),
                    _ => {}
                }
            }
            app.step_one_tick();
            let world = &app.rollback.as_ref().unwrap().session.sim.world;
            let there = (0..MAX_OBJECTS).filter(|&slot| world.pool.exists[slot]);
            let files = there.map(|slot| world.pool.slots[slot].file_idx);
            let db = app.db.as_ref().unwrap();
            seen[seat].extend(files.map(|file| db.file(file).unwrap().id));
        }
        for (seat, app) in apps.iter_mut().enumerate() {
            let mut datagram = [0; 64];
            while let Ok(size @ 1..) = usize::try_from(app.rollback_pop_datagram(&mut datagram)) {
                // Every third one is lost.
                if tick % 3 != seat {
                    wire[1 - seat].push((tick + 3, datagram[..size].to_vec()));
                }
            }
        }
    }
    for (app, seen) in apps.iter().zip(seen) {
        let session = &app.rollback.as_ref().unwrap().session;
        assert!(session.total_rollbacks > 0 && session.last_desync.is_none());
        assert!(session.confirmed_tick() > 200);
        // What a guest throws is his own as well.
        assert_eq!(seen, [11, 207, GUEST_ID_SPAN + 10, BALL].into());
    }
}
