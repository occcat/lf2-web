//! Loading a battle's textures and sounds ahead of its first tick.

use lf2_app::{scenes::SceneId, Lf2App};
use lf2_core::{Edition, VirtualKey};
use lf2_data::encrypt_dat;
use lf2_render::encode_bmp_24bpp_dims;
use lf2_stream::security::compress_zstd_pure;

const TICK_MS: f64 = 33.0;

fn bmp(w: u32, h: u32, seed: u32) -> Vec<u8> {
    let mut rgba = Vec::new();
    for i in 0..w * h {
        let (x, y) = (i % w % 80, i / w % 80);
        let shade = if x.abs_diff(40) + y.abs_diff(45) < 34 {
            200
        } else {
            0
        };
        rgba.extend([shade, (shade / 200) * (seed * 40) as u8, 0, 255]);
    }
    encode_bmp_24bpp_dims(w, h, &rgba).unwrap()
}

fn wav() -> Vec<u8> {
    let pcm = [0u8, 32].repeat(4000);
    let mut out = b"RIFF".to_vec();
    out.extend((36 + pcm.len() as u32).to_le_bytes());
    out.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
    out.extend(22050u32.to_le_bytes());
    out.extend(44100u32.to_le_bytes());
    out.extend(b"\x02\0\x10\0data");
    out.extend((pcm.len() as u32).to_le_bytes());
    out.extend(pcm);
    out
}

/// Music tracks. The last one is only played by a fighter's jukebox.
const TRACKS: u32 = 6;

/// The tracks each stage plays, one per phase. Every ten ids are a chapter.
const STAGE_TRACKS: [(u32, &[u32]); 5] =
    [(0, &[1, 2]), (1, &[3]), (10, &[4]), (11, &[4]), (20, &[5])];

/// Davis throws a ball that is only reachable through `opoint`.
fn app() -> Lf2App {
    let mut app = Lf2App::new(Edition::Vanilla, true);
    let mut write = |path: &str, bytes: Vec<u8>| app.vfs.write_file(path, bytes);
    write(
        "data/data.txt",
        br"<object>
id: 11 type: 0 file: data\davis.dat
id: 10 type: 0 file: data\woody.dat
id: 207 type: 3 file: data\ball.dat
id: 30 type: 0 file: data\unused.dat
id: 301 type: 5 file: data\music.dat
id: 36 type: 0 file: data\host.dat
<object_end>
<background>
id: 0 file: bg\arena.dat
<background_end>
"
        .to_vec(),
    );
    for name in ["davis", "woody", "unused"] {
        let dat = format!(
            r"
<bmp_begin>
name: {name}
file(0-69): sprite\{name}.bmp w: 79 h: 79 row: 10 col: 7
file(70-139): sprite\{name}_1.bmp w: 79 h: 79 row: 10 col: 7
walking_speed 4.0
<bmp_end>
<frame> 0 standing
  pic: 0 state: 0 wait: 5 next: 0 centerx: 40 centery: 79
  bdy: kind: 0 x: 20 y: 10 w: 40 h: 65 bdy_end:
<frame_end>
<frame> 60 punch
  pic: 71 state: 3 wait: 2 next: 61 centerx: 40 centery: 79 sound: data\{name}.wav
<frame_end>
<frame> 61 punch
  pic: 72 state: 3 wait: 4 next: 999 centerx: 40 centery: 79
  opoint: kind: 1 x: 60 y: 40 action: 0 dvx: 5 dvy: 0 oid: 207 facing: 0 opoint_end:
<frame_end>
"
        );
        write(&format!("data/{name}.dat"), encrypt_dat(dat.as_bytes()));
        write(&format!("sprite/{name}.bmp"), bmp(800, 560, 1));
        write(&format!("sprite/{name}_1.bmp"), bmp(800, 560, 2));
        write(&format!("data/{name}.wav"), wav());
    }
    let ball = br"
<bmp_begin>
name: ball
file(0-3): sprite\ball.bmp w: 79 h: 79 row: 4 col: 1
<bmp_end>
<frame> 0 flying
  pic: 1 state: 3000 wait: 5 next: 0 dvx: 6 centerx: 40 centery: 40 sound: data\ball.wav
<frame_end>
";
    write("data/ball.dat", encrypt_dat(ball));
    write("sprite/ball.bmp", bmp(320, 80, 3));
    write("data/ball.wav", wav());
    let mut music = String::from("<bmp_begin>\nname: music\n<bmp_end>\n");
    let mut stage = String::new();
    for track in 1..=TRACKS {
        music += &format!(
            "<frame> {track} playing\n pic: 0 state: 0 wait: 9 next: {track} centerx: 0 centery: 0 \
             sound: data\\m_{track}.wav\n<frame_end>\n"
        );
        write(&format!("data/m_{track}.wav"), wav());
    }
    for (id, tracks) in STAGE_TRACKS {
        stage += &format!("<stage> id: {id}\n");
        for track in tracks {
            stage += &format!(
                "<phase> bound: 900\n id: 301 hp: 500 act: {track}\n id: 30 hp: 500\n id: 36 hp: 500\n\
                 <phase_end>\n"
            );
        }
        stage += "<stage_end>\n";
    }
    // A fighter that brings a jukebox, here with a single track.
    let host = format!(
        "<bmp_begin>\nname: host\n<bmp_end>\n<frame> 0 standing\n pic: 0 state: 0 wait: 5 next: 0 \
         centerx: 40 centery: 79\n opoint: kind: 1 x: 60 y: 40 action: {TRACKS} oid: 301 facing: 0 \
         opoint_end:\n<frame_end>\n"
    );
    write("data/host.dat", encrypt_dat(host.as_bytes()));
    write("data/music.dat", encrypt_dat(music.as_bytes()));
    write("data/stage.dat", encrypt_dat(stage.as_bytes()));
    let arena = br"name: Arena
width: 1600
zboundary: 350 500
shadow: bg\shadow.bmp
shadowsize: 37 9
layer: bg\wall.bmp
transparency: 0 width: 1600 x: 0 y: 128 height: 200
layer_end
";
    write("bg/arena.dat", encrypt_dat(arena));
    write("bg/shadow.bmp", bmp(37, 9, 4));
    write("bg/wall.bmp", bmp(800, 200, 5));
    assert!(app.load_edition_internal(Edition::Vanilla, true) >= 4);
    app
}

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
    let without_sounds = |compress: bool| {
        let mut app = app();
        let files: Vec<(String, Vec<u8>)> = app
            .vfs
            .iter()
            .map(|(path, bytes)| (path.to_string(), bytes.to_vec()))
            .collect();
        for (path, bytes) in files {
            if path.ends_with(".wav") {
                assert!(app.vfs.unlink(&path));
            } else if compress && path.ends_with(".bmp") {
                app.vfs.write_file(&path, compress_zstd_pure(&bytes));
            }
        }
        app
    };
    let (mut plain, mut packed) = (without_sounds(false), without_sounds(true));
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
