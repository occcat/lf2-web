//! Matches that begin before all of their files are there.

mod small_edition;

use lf2_app::{scenes::SceneId, Lf2App};
use lf2_core::{CtrlAction, Edition, GameMode, VirtualKey};
use lf2_data::encrypt_dat;
use serde_json::Value;
use small_edition::{app, bmp, files, start_with};
use std::collections::{BTreeMap, BTreeSet};

const TICK_MS: f64 = 33.0;

/// A page that has started with the files of the title screen and can deliver the others.
struct Page {
    app: Lf2App,
    server: BTreeMap<String, Vec<u8>>,
}

impl Page {
    fn new() -> Self {
        let all = app();
        let layers: Value = serde_json::from_str(&all.asset_layers_json()).unwrap();
        let (late, early) = (texts(&layers["late"]), texts(&layers["early"]));
        let is_late =
            |path: &str| late.iter().any(|p| p == path) && !early.iter().any(|p| p == path);
        let mut app = start_with(|path| !is_late(path));
        let server: BTreeMap<_, _> = files().into_iter().collect();
        let names: Vec<&str> = server.keys().map(String::as_str).collect();
        assert_eq!(
            app.expect_files(&names.join("\n")),
            late.len() - early.len()
        );
        Self { app, server }
    }

    fn wanted(&self) -> Value {
        serde_json::from_str(&self.app.wanted_files_json()).unwrap()
    }

    fn missing(&self) -> Vec<String> {
        texts(&self.wanted()["missing"])
    }

    fn next(&self) -> Vec<String> {
        let wanted = self.wanted();
        let groups = wanted["next"].as_array().unwrap();
        groups.iter().flat_map(|g| texts(&g["paths"])).collect()
    }

    fn deliver(&mut self, paths: &[String]) {
        for path in paths {
            self.app.vfs.write_file(path, self.server[path].clone());
        }
    }

    fn state(&self) -> Value {
        serde_json::from_str(&self.app.build_state_json()).unwrap()
    }

    fn tick(&mut self) {
        self.app.tick_with_dt_ms(TICK_MS);
    }

    /// Lets the Loading scene finish once nothing is missing.
    fn load(&mut self) {
        assert_eq!(self.missing(), [""; 0]);
        for _ in 0..200 {
            if !self.app.is_prewarming() {
                return;
            }
            self.tick();
        }
        panic!("loading never ends");
    }
}

fn texts(list: &Value) -> Vec<String> {
    let list = list.as_array().unwrap().iter();
    list.map(|text| text.as_str().unwrap().to_string())
        .collect()
}

/// The same match in an app that has had every file from the beginning.
fn complete(start: impl Fn(&mut Lf2App)) -> Lf2App {
    let mut app = app();
    start(&mut app);
    while app.is_prewarming() {
        app.tick_with_dt_ms(TICK_MS);
    }
    app
}

/// Plays until `app` stands before another stage, and returns that stage.
fn play_to_next_stage(app: &mut Lf2App) -> u32 {
    let before = app.world.stage_runtime.current_stage_id;
    let attack = app.router.control_cfg.players[0].keys[CtrlAction::Attack as usize] as u8;
    for tick in 0..3000 {
        // Everyone who came with the running phase.
        if app.world.stage_runtime.phase_spawned {
            app.world.pool.exists[20..].fill(false);
        }
        let player = &mut app.world.pool.slots[0];
        (player.hp, player.x, player.x_position) = (500, 950, 950.0);
        // The scores at the end of a chapter wait for a key.
        if app.world.stage_runtime.cleared {
            match tick % 4 {
                0 => app.send_vk_down(attack),
                2 => app.send_vk_up(attack),
                _ => {}
            }
        }
        app.tick_with_dt_ms(TICK_MS);
        if app.world.stage_runtime.current_stage_id != before {
            return app.world.stage_runtime.current_stage_id;
        }
    }
    let (runtime, fighter) = (&app.world.stage_runtime, &app.world.pool.slots[0]);
    panic!("stage {before} never ends: {runtime:?} {}", fighter.x);
}

#[test]
fn a_match_waits_for_its_fighters_and_its_arena_and_for_nothing_else() {
    let mut page = Page::new();
    let nothing: Value =
        serde_json::from_str(r#"{"waiting":false,"missing":[],"next":[]}"#).unwrap();
    assert_eq!(page.wanted(), nothing);
    page.app.quick_vs(11, 10, 0);
    let missing = [
        "sprite/davis.bmp",
        "sprite/davis_1.bmp",
        "sprite/ball.bmp",
        "data/davis.wav",
        "data/ball.wav",
        "sprite/woody.bmp",
        "sprite/woody_1.bmp",
        "data/woody.wav",
        "bg/wall.bmp",
        "bg/shadow.bmp",
    ];
    assert_eq!(page.missing(), missing);
    assert_eq!(page.next(), [""; 0]);

    let world = page.app.world.state_hash64();
    for (n, path) in missing.iter().enumerate() {
        for _ in 0..20 {
            page.tick();
        }
        let state = page.state();
        assert_eq!(state["scene"], 3);
        assert_eq!(state["waitingForFiles"], true);
        assert_eq!(state["missingFiles"], missing.len() - n);
        assert_eq!(page.wanted()["waiting"], true);
        assert_eq!(page.app.world.state_hash64(), world, "nothing moves");
        assert!(page
            .app
            .loading_state
            .filename
            .ends_with(&path[path.find('/').unwrap() + 1..]));
        page.deliver(&[path.to_string()]);
    }
    page.load();
    let state = page.state();
    assert_eq!(
        (&state["waitingForFiles"], &state["missingFiles"]),
        (&false.into(), &0.into())
    );

    // From here on it is the match that everybody else has.
    let mut plain = complete(|app| app.quick_vs(11, 10, 0));
    assert_eq!(page.app.router.scene, SceneId::Battle);
    for tick in 0..60 {
        for app in [&mut page.app, &mut plain] {
            if tick % 20 == 5 {
                app.trigger_p1_frame(60, -1);
            }
            app.tick_with_dt_ms(TICK_MS);
        }
        assert_eq!(page.app.world.state_hash64(), plain.world.state_hash64());
        assert!(
            page.app.sw.as_rgba_bytes() == plain.sw.as_rgba_bytes(),
            "tick {tick}"
        );
    }
}

#[test]
fn an_army_waits_for_its_soldiers_too() {
    let mut page = Page::new();
    page.app.quick_vs(11, 10, 0);
    page.app.return_to_menu();
    page.app.router.char_select.selected_mode = GameMode::Battle;
    page.app.enter_battle_from_loading(false);
    let missing = page.missing();
    // Of all the soldiers this edition only has the bandits.
    let expected = ["sprite/woody.bmp", "sprite/unused.bmp", "bg/wall.bmp"];
    let has = |path: &&str| missing.iter().any(|p| p == path);
    assert!(expected.iter().all(has), "{missing:?}");
    page.deliver(&missing);
    page.load();
    assert!(page.app.in_battle());
    page.app.send_vk_down(VirtualKey::F4.as_u8());
    page.tick();
    page.app.return_to_menu();

    // Championship matches wait like any other.
    let mut page = Page::new();
    page.app.quick_vs(11, 10, 0);
    page.app.return_to_menu();
    page.app.router.char_select.selected_mode = GameMode::OneOnOne;
    page.app.enter_battle_from_loading(false);
    assert_eq!(page.state()["waitingForFiles"], true);
    page.app.send_vk_down(VirtualKey::F4.as_u8());
    assert_eq!(page.app.router.scene, SceneId::ModeSelect);
}

#[test]
fn without_a_list_of_files_nothing_waits() {
    let mut app = start_with(|path| path.ends_with(".dat") || path.ends_with(".txt"));
    app.quick_vs(11, 10, 0);
    while app.is_prewarming() {
        app.tick_with_dt_ms(TICK_MS);
    }
    assert!(app.in_battle());
    assert_eq!(app.missing_files().count(), 0);
    let state: Value = serde_json::from_str(&app.build_state_json()).unwrap();
    assert_eq!(
        (&state["waitingForFiles"], &state["missingFiles"]),
        (&false.into(), &0.into())
    );

    // Loading an edition switches the mode off again.
    let mut page = Page::new();
    page.app
        .load_edition_internal(lf2_core::Edition::Vanilla, true);
    page.app.quick_vs(11, 10, 0);
    assert_eq!(page.missing(), [""; 0]);
}

#[test]
fn a_file_that_cannot_be_fetched_does_not_hold_the_match_up() {
    let mut page = Page::new();
    page.app.quick_vs(11, 10, 0);
    let (broken, rest): (Vec<_>, Vec<_>) =
        page.missing().into_iter().partition(|p| p.contains("ball"));
    page.deliver(&rest);
    page.tick();
    assert_eq!(page.missing(), broken);
    let names: Vec<&String> = page.server.keys().filter(|p| !broken.contains(p)).collect();
    let names: Vec<&str> = names.into_iter().map(String::as_str).collect();
    page.app.expect_files(&names.join("\n"));
    page.load();
    assert!(page.app.in_battle());
    // If it does arrive after all, it is shown.
    page.deliver(&broken);
    page.app.trigger_p1_frame(60, -1);
    for _ in 0..10 {
        page.tick();
    }
    let cache = &page.app.renderer.cache;
    assert!(cache
        .get_texture(&page.app.vfs, "sprite/ball.bmp")
        .is_some());
}

#[test]
fn leaving_is_possible_while_files_are_missing() {
    for key in [VirtualKey::F4, VirtualKey::Escape] {
        let mut page = Page::new();
        page.app.quick_stage(11, 100);
        page.tick();
        page.app.send_vk_down(key.as_u8());
        assert_eq!(page.app.router.scene, SceneId::CharSelect);
        assert!(!page.app.is_prewarming());
        assert_eq!(page.wanted()["missing"], Value::Array(Vec::new()));
        page.tick();
        assert_eq!(page.app.router.scene, SceneId::CharSelect);
    }
}

#[test]
fn a_stage_waits_for_its_first_wave_and_the_next_one_for_its_own() {
    let mut page = Page::new();
    page.app.quick_stage(11, 100);
    let mut plain = complete(|app| app.quick_stage(11, 100));
    let first = page.missing();
    let has = |paths: &[String], path: &str| paths.iter().any(|p| p == path);
    assert!(has(&first, "bg/hall.bmp") && has(&first, "sprite/unused.bmp"));
    assert!(
        !has(&first, "data/m_1.wav"),
        "music does not hold anything up"
    );
    // Later waves, stages and arenas follow in the order in which they come.
    let next = [
        "data/m_1.wav",
        "data/m_2.wav",
        "data/m_3.wav",
        "bg/roof.bmp",
        "data/m_4.wav",
        "data/m_5.wav",
        "data/m_6.wav",
    ];
    assert_eq!(page.next(), next);
    page.deliver(&first);
    page.load();
    assert!(page.app.in_battle());

    // Within a chapter there is nothing new, so the game goes on without a stop.
    for stage in [1, 10] {
        assert_eq!(play_to_next_stage(&mut page.app), stage);
        assert_eq!(play_to_next_stage(&mut plain), stage);
        if stage == 1 {
            assert!(page.app.in_battle());
        }
    }
    assert_eq!(page.missing(), ["bg/roof.bmp"]);
    assert_eq!(page.state()["waitingForFiles"], true);
    while plain.is_prewarming() {
        plain.tick_with_dt_ms(TICK_MS);
    }
    let world = page.app.world.state_hash64();
    for _ in 0..50 {
        page.tick();
    }
    assert_eq!(page.app.world.state_hash64(), world, "the next stage waits");
    page.deliver(&["bg/roof.bmp".to_string()]);
    page.load();
    assert_eq!(page.app.router.scene, SceneId::Battle);
    assert_eq!(page.app.active_bg_id, 2);
}

/// Some stages begin with a board that shows the rules and is gone at once.
#[test]
fn a_wave_without_enemies_is_not_worth_opening_with() {
    let mut page = Page::new();
    let stage = b"<stage> id: 0\n<phase> bound: 900\n id: 301 hp: 500 act: 1\n<phase_end>\n\
        <phase> bound: 900\n id: 30 hp: 500\n<phase_end>\n\
        <phase> bound: 900\n id: 10 hp: 500\n<phase_end>\n<stage_end>\n";
    page.app
        .vfs
        .write_file("data/stage.dat", encrypt_dat(stage));
    assert!(page.app.load_edition_internal(Edition::Vanilla, true) > 0);
    let names: Vec<&str> = page.server.keys().map(String::as_str).collect();
    page.app.expect_files(&names.join("\n"));
    page.app.quick_stage(11, 100);
    let missing = page.missing();
    let has = |path: &str| missing.iter().any(|p| p == path);
    assert!(has("sprite/unused.bmp"), "{missing:?}");
    assert!(!has("sprite/woody.bmp"), "that wave comes later");
    assert!(page.next().iter().any(|path| path == "sprite/woody.bmp"));
}

#[test]
fn a_stage_of_the_same_chapter_waits_as_well() {
    let mut page = Page::new();
    page.app.quick_stage(11, 100);
    let first = page.missing();
    page.deliver(&first);
    page.load();
    // As if the enemies of the next stage were not the ones of this one.
    for path in ["sprite/unused.bmp", "sprite/unused_1.bmp"] {
        page.app.vfs.unlink(path);
    }
    assert_eq!(play_to_next_stage(&mut page.app), 1);
    assert_eq!(page.missing(), ["sprite/unused.bmp", "sprite/unused_1.bmp"]);
    assert_eq!(page.app.router.scene, SceneId::Loading);
    assert!(
        !page.app.world.stage_runtime.phase_spawned,
        "before anybody comes on"
    );
    let missing = page.missing();
    page.deliver(&missing);
    page.load();
    page.tick();
    assert!(page.app.in_battle() && page.app.world.stage_runtime.phase_spawned);
}

#[test]
fn pictures_that_arrive_during_a_match_are_decoded_in_slices() {
    let mut page = Page::new();
    let huge = "sprite/davis_1.bmp".to_string();
    page.server.insert(huge.clone(), bmp(800, 5600, 2));
    let slots = [11 | 1 << 16, 10 | 2 << 16, 0, 0, 0, 0, 0, 0];
    // Online nothing waits, so the match runs without it.
    assert!(page.app.online_begin(0, 0, 1, 7, 0, slots));
    let mut rest = page.missing();
    rest.retain(|path| *path != huge);
    page.deliver(&rest);
    let mut frame = 0;
    let mut step = |page: &mut Page| {
        frame += 1;
        assert_eq!(page.app.online_step(frame, [0; 4]), 1);
        page.tick();
    };
    while page.app.is_prewarming() || page.app.renderer.cache.has_requests() {
        step(&mut page);
    }
    page.deliver(std::slice::from_ref(&huge));
    let shows = |page: &Page| {
        page.app
            .renderer
            .cache
            .get_texture(&page.app.vfs, &huge)
            .is_some()
    };
    let mut ticks = 0;
    while !shows(&page) {
        // The punch uses the sheet, so drawing asks for it all the time.
        page.app.trigger_p1_frame(60, -1);
        step(&mut page);
        ticks += 1;
        assert!(ticks < 100, "never ready");
    }
    // 800 x 5600 pixels at 256 K a tick.
    assert!((10..40).contains(&ticks), "{ticks}");
}

#[test]
fn online_nothing_waits_and_the_match_is_the_same() {
    let slots = [11 | 1 << 16, 10 | 1 << 16, 0, 0, 0, 0, 0, 0];
    let mut page = Page::new();
    let mut plain = app();
    for app in [&mut page.app, &mut plain] {
        assert!(app.online_begin(1, 0, 1, 7, 0, slots));
    }
    let state = page.state();
    assert_eq!(state["waitingForFiles"], false);
    assert!(state["missingFiles"].as_u64().unwrap() > 0);
    for frame in 1..=200 {
        let keys = [if frame % 7 == 0 { 16 } else { 8 }, 32, 0, 0];
        for app in [&mut page.app, &mut plain] {
            assert_eq!(app.online_step(frame, keys), 1);
            app.tick_with_dt_ms(TICK_MS);
        }
        assert_eq!(page.app.online_hash(), plain.online_hash());
        if frame == 50 {
            assert!(page.app.in_battle(), "the picture does not wait either");
        }
        if frame == 100 {
            let missing = page.missing();
            page.deliver(&missing);
        }
    }
    while page.app.renderer.cache.has_requests() {
        page.app.tick_with_dt_ms(TICK_MS);
        page.app.online_step(page.app.online.frame + 1, [0; 4]);
        plain.online_step(plain.online.frame + 1, [0; 4]);
        plain.tick_with_dt_ms(TICK_MS);
    }
    page.app.render();
    plain.render();
    assert!(page.app.sw.as_rgba_bytes() == plain.sw.as_rgba_bytes());
}

#[test]
fn a_rollback_match_does_not_wait_either() {
    let mut page = Page::new();
    assert!(page.app.rollback_begin(0, 0, 1, 7, 0, 0b11));
    assert!(page.app.missing_files().count() > 0);
    for _ in 0..20 {
        page.tick();
    }
    assert!(page.app.in_battle() && page.app.is_rollback_active());
}

#[test]
fn objects_that_nobody_announced_are_listed_when_they_come_on() {
    let mut page = Page::new();
    page.app.quick_vs(11, 10, 0);
    let first = page.missing();
    page.deliver(&first);
    page.load();
    assert_eq!(page.next(), [""; 0]);
    let db = page.app.db.clone().unwrap();
    let guest = db.file_idx_by_id(30).unwrap();
    let slot = page
        .app
        .world
        .pool
        .exists
        .iter()
        .rposition(|used| !used)
        .unwrap();
    let object = &mut page.app.world.pool.slots[slot];
    object.reset();
    object.file_idx = guest;
    (object.hp, object.max_hp, object.dark_hp) = (500, 500, 500);
    page.app.world.pool.exists[slot] = true;
    page.tick();
    assert!(page.app.in_battle(), "nobody waits for a guest");
    let expected = [
        "sprite/unused.bmp",
        "sprite/unused_1.bmp",
        "data/unused.wav",
    ];
    assert_eq!(page.next(), expected);
    let wanted = page.wanted();
    assert_eq!(
        (&wanted["next"][0]["kind"], &wanted["next"][0]["id"]),
        (&"object".into(), &30.into())
    );
    let next = page.next();
    page.deliver(&next);
    for _ in 0..20 {
        page.tick();
    }
    assert_eq!(page.next(), [""; 0]);
    let cache = &page.app.renderer.cache;
    assert!(cache
        .get_texture(&page.app.vfs, "sprite/unused_1.bmp")
        .is_some());
}

/// The page may name everything it has, and what the title screen needs is never waited for.
#[test]
fn only_files_of_matches_count() {
    let mut app = app();
    let layers: Value = serde_json::from_str(&app.asset_layers_json()).unwrap();
    let late: BTreeSet<_> = texts(&layers["late"]).into_iter().collect();
    let on_demand = late.len() - texts(&layers["early"]).len();
    let mut names: Vec<String> = files().into_iter().map(|(path, _)| path).collect();
    names.push("SPRITE\\Davis.bmp".into());
    names.push("  sprite/nobody.bmp ".into());
    assert_eq!(app.expect_files(&names.join("\r\n")), on_demand);
    assert_eq!(app.expect_files(""), 0);
    assert_eq!(
        Lf2App::new(lf2_core::Edition::Vanilla, true).expect_files("sprite/davis.bmp"),
        0
    );
}
