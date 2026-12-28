//! Loading a battle's textures and sounds ahead of its first tick.

mod small_edition;

use lf2_app::{scenes::SceneId, Lf2App};
use lf2_audio::{build_pcm_wav, encode_dp1_wav};
use lf2_core::VirtualKey;
use lf2_stream::security::compress_zstd_pure;
use lf2_testkit::synthetic::zstd_frame;
use small_edition::{app, bmp, files, start_with, TRACKS};

const TICK_MS: f64 = 33.0;

/// Everything decoded so far.
fn decoded(app: &Lf2App) -> (u64, usize) {
    (app.renderer.cache.last_serial(), app.audio.loaded_count())
}

fn load(app: &mut Lf2App) -> usize {
    let mut frames = 0;
    while app.is_prewarming() {
        app.tick_with_dt_ms(TICK_MS);
        frames += 1;
        assert!(frames < 1000, "loading never ends");
    }
    frames
}

/// Runs a fight in which player 1 keeps punching and returns the picture of every tick.
fn fight(app: &mut Lf2App, ticks: usize) -> Vec<Vec<u8>> {
    let pictures = (0..ticks).map(|tick| {
        if tick % 20 == 5 {
            app.trigger_p1_frame(60, -1);
        }
        app.tick_with_dt_ms(TICK_MS);
        app.sw.as_rgba_bytes().to_vec()
    });
    pictures.collect()
}

#[test]
fn a_battle_waits_until_everything_it_may_show_is_decoded() {
    let mut app = app();
    app.quick_vs(11, 10, 0);
    assert!(app.is_prewarming());
    assert_eq!(app.router.scene, SceneId::Loading);
    let json: serde_json::Value = serde_json::from_str(&app.build_state_json()).unwrap();
    assert_eq!(
        (&json["scene"], &json["inBattle"]),
        (&3.into(), &false.into())
    );

    let world = app.world.state_hash64();
    app.tick_with_dt_ms(TICK_MS);
    assert!(app.loading_state.filename.contains('%'));
    assert!(load(&mut app) > 0, "one frame is not enough");
    assert_eq!(app.router.scene, SceneId::Battle);

    // The frame that finished loading already belongs to the battle.
    assert_ne!(app.world.state_hash64(), world);
    let ready = decoded(&app);
    fight(&mut app, 30);
    // Everyone who started the match is in front of slot 20.
    let balls = app
        .world
        .pool
        .exists
        .iter()
        .skip(20)
        .filter(|&&e| e)
        .count();
    assert!(balls > 0, "the ball was thrown");
    assert_eq!(decoded(&app), ready, "nothing is decoded during the battle");
    let unused = |path: &str| app.renderer.cache.get_texture(&app.vfs, path).is_none();
    assert!(unused("sprite/unused.bmp"));
}

#[test]
fn pictures_are_the_same_as_when_decoding_on_first_use() {
    let (mut early, mut lazy) = (app(), app());
    lazy.set_prewarm_enabled(false);
    early.quick_vs(11, 10, 0);
    lazy.quick_vs(11, 10, 0);
    assert!(!lazy.is_prewarming());
    load(&mut early);
    // Loading ends within a frame that also runs the first tick.
    lazy.tick_with_dt_ms(TICK_MS);
    assert!(early.sw.as_rgba_bytes() == lazy.sw.as_rgba_bytes());
    assert!(fight(&mut early, 40) == fight(&mut lazy, 40));
    assert_eq!(early.world.state_hash64(), lazy.world.state_hash64());
}

#[test]
fn hosts_keep_calling_while_loading_but_draw_only_when_the_picture_moves() {
    let mut app = app();
    let large = bmp(800, 5600, 1);
    app.vfs.write_file("sprite/davis.bmp", large);
    app.quick_vs(11, 10, 0);
    app.tick_with_dt_ms(1.0);
    assert_eq!(app.ms_until_next_step(), 0.0);
    let serial = app.frame_serial();
    app.tick_with_dt_ms(1.0);
    assert!(app.is_prewarming());
    assert_eq!(app.frame_serial(), serial, "nothing new yet");
    load(&mut app);
    assert_ne!(app.frame_serial(), serial);
    assert!(app.ms_until_next_step() > 0.0);
}

#[test]
fn a_rematch_starts_at_once() {
    let mut app = app();
    app.quick_vs(11, 10, 0);
    load(&mut app);
    fight(&mut app, 5);
    app.enter_battle_from_loading(true);
    assert!(app.in_battle() && !app.is_prewarming());
    // Different fighters do need loading.
    app.quick_vs(30, 10, 0);
    assert!(app.is_prewarming());
}

#[test]
fn stepping_ticks_directly_skips_loading() {
    let mut app = app();
    app.quick_vs(11, 10, 0);
    let world = app.world.state_hash64();
    app.step_one_tick();
    assert!(app.in_battle() && !app.is_prewarming());
    assert_ne!(app.world.state_hash64(), world);
}

#[test]
fn leaving_the_match_stops_loading() {
    let mut app = app();
    app.quick_vs(11, 10, 0);
    app.tick_with_dt_ms(TICK_MS);
    app.return_to_menu();
    assert!(!app.is_prewarming());
    let ready = decoded(&app).1;
    app.tick_with_dt_ms(TICK_MS);
    assert!(!app.in_battle());
    assert_eq!(decoded(&app).1, ready);
    assert!(!app.renderer.cache.has_requests());
}

#[test]
fn switching_smoothing_rebuilds_the_sheets_while_the_battle_goes_on() {
    let mut app = app();
    app.quick_vs(11, 10, 0);
    load(&mut app);
    app.set_sprite_smoothing(false);
    assert!(app.in_battle() && !app.is_prewarming());
    let mut frames = 0;
    while app.renderer.cache.has_requests() {
        let before = decoded(&app).0;
        app.tick_with_dt_ms(TICK_MS);
        assert!(decoded(&app).0 - before <= 2, "not all in one frame");
        frames += 1;
        assert!(frames < 1000);
    }
    assert!(frames > 4, "{frames}");
    // From here on it looks like a battle that never had smoothing.
    let mut plain = self::app();
    plain.set_sprite_smoothing(false);
    plain.quick_vs(11, 10, 0);
    load(&mut plain);
    for _ in 0..frames {
        plain.tick_with_dt_ms(TICK_MS);
    }
    assert!(fight(&mut app, 30) == fight(&mut plain, 30));
}

/// The music tracks that can be played without decoding them first.
fn tracks(app: &Lf2App) -> Vec<u32> {
    let is_ready = |track: &u32| {
        let path = format!("data/m_{track}.wav");
        let id = (0..100).find(|&id| app.audio.sound_path(id) == Some(&path));
        id.is_some_and(|id| app.audio.has_sample(id))
    };
    (1..=TRACKS).filter(is_ready).collect()
}

#[test]
fn a_stage_chapter_loads_the_music_it_plays_by_itself() {
    let mut app = app();
    app.quick_stage(11, 100);
    assert!(load(&mut app) > 0);
    assert_eq!(app.router.scene, SceneId::Battle);
    assert_eq!(
        tracks(&app),
        [1, 2, 3],
        "neither later chapters nor the jukebox"
    );
}

#[test]
fn online_the_music_of_the_next_chapter_is_decoded_on_the_way_there() {
    let mut app = app();
    let slots = [11 | 1 << 16, 10 | 1 << 16, 0, 0, 0, 0, 0, 0];
    assert!(app.online_begin(1, 0, 1, 7, 0, slots));
    load(&mut app);
    assert_eq!(tracks(&app), [1, 2, 3, 4]);
    // Nobody waits for a single player here, so the rest follows during the battle.
    app.world.stage_runtime.current_stage_id = 10;
    for frame in 1..=3 {
        assert_eq!(app.online_step(frame, [0; 4]), 1);
        app.tick_with_dt_ms(TICK_MS);
        assert_eq!(app.router.scene, SceneId::Battle, "no second Loading");
    }
    assert_eq!(tracks(&app), [1, 2, 3, 4, 5]);
}

#[test]
fn online_ticks_do_not_wait_for_the_local_page() {
    let (mut loading, mut ready) = (app(), app());
    ready.set_prewarm_enabled(false);
    for app in [&mut loading, &mut ready] {
        let slots = [11 | 1 << 16, 10 | 2 << 16, 0, 0, 0, 0, 0, 0];
        assert!(app.online_begin(0, 0, 1, 7, 0, slots));
    }
    assert!(loading.is_prewarming() && ready.in_battle());
    for frame in 1..=20 {
        assert_eq!(loading.online_step(frame, [16, 32, 0, 0]), 1);
        assert_eq!(ready.online_step(frame, [16, 32, 0, 0]), 1);
    }
    assert_eq!(loading.online_hash(), ready.online_hash());
    load(&mut loading);
    assert!(loading.in_battle());
    // Sheets are rebuilt once per tick, however often the display refreshes in between.
    loading.set_sprite_smoothing(false);
    loading.tick_with_dt_ms(4.0);
    let start = decoded(&loading).0;
    loading.tick_with_dt_ms(4.0);
    assert_eq!(decoded(&loading).0, start, "no tick, no work");
    for frame in 21..=60 {
        assert_eq!(loading.online_step(frame, [0; 4]), 1);
        loading.tick_with_dt_ms(4.0);
    }
    assert!(decoded(&loading).0 >= start + 5, "every sheet of the match");
    loading.online_end();
    assert!(!loading.is_prewarming());
}

#[test]
fn a_rollback_match_loads_before_its_first_tick() {
    let mut app = app();
    assert!(app.rollback_begin(0, 0, 1, 7, 0, 0b11));
    assert!(app.is_prewarming());
    load(&mut app);
    assert!(app.in_battle() && app.is_rollback_active());
    app.send_vk_down(VirtualKey::Return.as_u8());
    app.tick_with_dt_ms(TICK_MS);
    app.rollback_end();
    assert!(!app.in_battle());
}

/// Sounds count on their own, so without them only the pictures can make the battle wait.
#[test]
fn compressed_pictures_are_waited_for_like_plain_ones() {
    let without_sounds = |path: &str| !path.ends_with(".wav");
    let (mut plain, mut packed) = (start_with(without_sounds), start_with(without_sounds));
    for (path, bytes) in files() {
        if path.ends_with(".bmp") {
            packed.vfs.write_file(&path, compress_zstd_pure(&bytes));
        }
    }
    for app in [&mut plain, &mut packed] {
        app.quick_vs(11, 10, 0);
        assert!(app.is_prewarming());
        assert_eq!(app.router.scene, SceneId::Loading);
    }
    while plain.is_prewarming() {
        let left = plain.renderer.cache.requested_pixels();
        assert_eq!(packed.renderer.cache.requested_pixels(), left);
        assert_eq!(packed.loading_state.filename, plain.loading_state.filename);
        plain.tick_with_dt_ms(TICK_MS);
        packed.tick_with_dt_ms(TICK_MS);
        assert_eq!(packed.is_prewarming(), plain.is_prewarming());
    }
    let ready = decoded(&packed);
    assert!(fight(&mut packed, 30) == fight(&mut plain, 30));
    assert_eq!(
        decoded(&packed),
        ready,
        "nothing is decoded during the battle"
    );
}

/// The file of a quiet sound is tiny, but there is as much to decode as in any other of its length.
#[test]
fn a_packed_sound_counts_like_the_plain_one() {
    let sounds = ["data/davis.wav", "data/woody.wav", "data/ball.wav"];
    let plain = build_pcm_wav(1, 22050, 16, 16, &vec![0; 4 << 20], &[]);
    let packed = zstd_frame(&encode_dp1_wav(&plain));
    assert!(packed.len() * 1000 < plain.len());
    let progress = |sound: &[u8]| {
        let mut app = start_with(|path| !path.ends_with(".wav") && !path.ends_with(".bmp"));
        for path in sounds {
            app.vfs.write_file(path, sound.to_vec());
        }
        app.quick_vs(11, 10, 0);
        let mut shown = Vec::new();
        while app.is_prewarming() {
            shown.push(app.loading_state.filename.clone());
            app.tick_with_dt_ms(TICK_MS);
        }
        shown
    };
    let shown = progress(&packed);
    assert_eq!(shown.len(), sounds.len(), "one a frame: {shown:?}");
    assert_eq!(shown, progress(&plain));
}
