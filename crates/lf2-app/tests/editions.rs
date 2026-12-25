//! The menus, the game data and the match belong to the same edition, however the player got there.
//!
//! The rules of an edition are looked up in all three. If they disagree, the game looks right and
//! plays by the wrong rules.

use lf2_app::Lf2App;
use lf2_core::Edition;
use lf2_testkit::synthetic::synthetic_vfs;

/// Davis against Freeze.
const FIGHTERS: [u32; 8] = [11 | 1 << 16, 8 | 2 << 16, 0, 0, 0, 0, 0, 0];

/// Like the web page: the host is there before it knows which edition the player wants.
fn open(edition: Edition) -> Lf2App {
    let mut app = Lf2App::new(Edition::Vanilla, true);
    app.vfs = synthetic_vfs();
    app.set_edition_index(edition.as_index());
    app.startup();
    app
}

fn change_to(app: &mut Lf2App, edition: Edition) {
    app.set_edition_index(edition.as_index());
    assert!(app.reload_edition_assets());
}

#[track_caller]
fn assert_plays(app: &Lf2App, edition: Edition) {
    assert_eq!(app.edition(), edition, "menus");
    assert_eq!(app.db.as_ref().unwrap().edition, edition, "game data");
    assert_eq!(app.world.edition, edition, "match");
    let json = format!("\"editionIdx\":{},", edition.as_index());
    assert!(app.build_state_json().contains(&json), "state for the page");
}

/// A short match, which has to be the same whatever was loaded before.
fn play(app: &mut Lf2App) -> u64 {
    app.quick_vs(11, 8, 0);
    for _ in 0..200 {
        app.step_one_tick();
    }
    app.world.state_hash64()
}

#[test]
fn every_edition_plays_by_its_own_rules_opened_directly_or_later() {
    let direct = Edition::ALL.map(|edition| {
        let mut app = open(edition);
        assert_plays(&app, edition);
        let result = play(&mut app);
        assert_plays(&app, edition);
        result
    });
    for first in Edition::ALL {
        for (second, expected) in Edition::ALL.into_iter().zip(direct) {
            let mut app = open(first);
            play(&mut app);
            change_to(&mut app, second);
            assert_plays(&app, second);
            assert_eq!(play(&mut app), expected, "{first:?}, then {second:?}");
        }
    }
}

#[test]
fn choosing_an_edition_changes_nothing_until_it_is_loaded() {
    let mut app = open(Edition::Kate1);
    app.set_edition_index(Edition::Ntsd.as_index());
    assert_plays(&app, Edition::Kate1);
    play(&mut app);
    assert_plays(&app, Edition::Kate1);
    assert!(app.reload_edition_assets());
    assert_plays(&app, Edition::Ntsd);
    // Files that change on the disk load the same edition again.
    assert_eq!(app.hot_reload_vfs("data/davis.dat"), Ok(1));
    assert_plays(&app, Edition::Ntsd);
}

#[test]
fn mods_without_game_files_belong_to_the_chosen_edition() {
    let mut app = open(Edition::Kate2);
    let files = std::mem::take(&mut app.vfs);
    app.set_edition_index(Edition::Ntsd.as_index());
    assert!(!app.reload_edition_assets());
    assert!(app.db.is_none(), "nothing of the previous edition is left");

    let item = r#"lf2.register_item({ id = "blade", name = "Blade", kind = "light_weapon",
        frames = { [0] = { pic = 0, state = 1004, wait = 5, next = 0 } } })"#;
    app.eval_lua_mod("blade.lua", item).unwrap();
    assert_plays(&app, Edition::Ntsd);

    app.vfs = files;
    change_to(&mut app, Edition::Kate2);
    assert_plays(&app, Edition::Kate2);
}

/// One opened the edition directly, the other played something else before.
#[test]
fn online_matches_stay_in_step_however_each_player_got_to_the_edition() {
    for edition in Edition::ALL {
        let mut players = [open(edition), open(Edition::Kate2)];
        play(&mut players[1]);
        change_to(&mut players[1], edition);
        for (slot, app) in (0..).zip(&mut players) {
            assert!(app.online_begin(0, 99, 1, 7, slot, FIGHTERS));
            assert_plays(app, edition);
            // Not during a match with others.
            app.set_edition_index(Edition::Vanilla.as_index());
            assert!(!app.reload_edition_assets());
        }
        for frame in 1..=200 {
            for app in &mut players {
                assert_eq!(app.online_step(frame, [16, 32, 0, 0]), 1);
            }
            assert_eq!(players[0].online_hash(), players[1].online_hash());
        }
        for app in &mut players {
            app.online_end();
            assert_plays(app, edition);
            assert!(app.reload_edition_assets());
            assert_plays(app, edition);
        }

        for (slot, app) in (0..).zip(&mut players) {
            assert!(app.rollback_begin(0, 99, 1, 7, slot, 0b11));
            app.step_one_tick();
            assert_plays(app, edition);
        }
    }
}
