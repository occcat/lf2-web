//! The game starts with the data files alone and takes up pictures and sounds as they arrive.

mod small_edition;

use lf2_app::{scenes::SceneId, Lf2App};
use lf2_audio::AudioMixer;
use lf2_core::Edition;
use lf2_testkit::dist::{DistDir, DATA_EXTENSIONS};
use small_edition::{bmp, files, start_with};

const TICK_MS: f64 = 33.0;

/// Pictures of the menus and of the battle screen, with sizes that hold every cell drawn from them.
const PICTURES: [(&str, u32, u32); 21] = [
    ("data/ui/menu_back1.bmp", 794, 550),
    ("data/ui/menu_back7.bmp", 794, 550),
    ("data/ui/menu_clip.bmp", 500, 900),
    ("data/ui/menu_clip3.bmp", 500, 900),
    ("data/ui/menu_clip5.bmp", 500, 900),
    ("data/ui/charmenu.bmp", 794, 550),
    ("data/ui/cma.bmp", 120, 120),
    ("data/ui/cma2.bmp", 120, 120),
    ("data/ui/cm5.bmp", 120, 120),
    ("data/ui/rface.bmp", 120, 120),
    ("data/ui/menu_wait.bmp", 300, 100),
    ("data/ui/lf2_cursor.bmp", 32, 32),
    ("data/ui/frame.bmp", 198, 54),
    ("data/ui/bars.bmp", 200, 100),
    ("data/ui/shadow1.bmp", 40, 10),
    ("data/ui/spark.bmp", 512, 336),
    ("data/ui/back99_1.bmp", 794, 200),
    ("data/ui/back99_2.bmp", 794, 200),
    ("data/ui/back99_3.bmp", 794, 200),
    ("data/ui/pause.bmp", 120, 40),
    ("data/ui/score_board1.bmp", 500, 300),
];

fn is_data(path: &str) -> bool {
    DATA_EXTENSIONS.iter().any(|ext| path.ends_with(ext))
}

fn sounds(app: &Lf2App) -> Vec<bool> {
    let standing = AudioMixer::standing_sounds();
    standing.map(|(id, _)| app.audio.has_sample(id)).collect()
}

fn go_to(app: &mut Lf2App, scene: SceneId) {
    match scene {
        SceneId::Battle => {
            app.unlock_lf2net();
            let (p1, p2) = (app.roster()[1].id as i32, app.roster()[2].id as i32);
            let map = app.backgrounds().first().map_or(99, |bg| bg.id);
            app.quick_vs(p1, p2, map);
            while app.is_prewarming() {
                app.tick_with_dt_ms(TICK_MS);
            }
        }
        _ => app.router.change_scene(scene, None),
    }
    app.tick_with_dt_ms(TICK_MS);
}

fn picture(app: &mut Lf2App) -> Vec<u8> {
    app.tick_with_dt_ms(TICK_MS);
    app.sw.as_rgba_bytes().to_vec()
}

/// Shows `scene` first and has the files arrive then. From there on the game has to look and sound
/// like one that had all of them from the start.
fn compare(mut early: Lf2App, mut late: Lf2App, scene: SceneId, arriving: Vec<(String, Vec<u8>)>) {
    for app in [&mut early, &mut late] {
        // The Loading scenes take different times, which must not move anything.
        app.set_prewarm_enabled(false);
        go_to(app, scene);
    }
    assert_eq!(early.world.state_hash64(), late.world.state_hash64());
    assert!(picture(&mut early) != picture(&mut late), "{scene:?}");
    for (path, bytes) in arriving {
        late.vfs.write_file(&path, bytes);
    }
    let serial = late.frame_serial();
    late.tick_with_dt_ms(0.0);
    assert_ne!(late.frame_serial(), serial, "shown even without a tick");
    assert!(
        picture(&mut early) == picture(&mut late),
        "{scene:?} differs"
    );
    assert_eq!(sounds(&early), sounds(&late));
    assert_eq!(early.world.state_hash64(), late.world.state_hash64());
}

const SCENES: [SceneId; 7] = [
    SceneId::Title,
    SceneId::ModeSelect,
    SceneId::CharSelect,
    SceneId::Options,
    SceneId::BattleSetup,
    SceneId::Tournament,
    SceneId::Battle,
];

#[test]
fn every_scene_completes_itself() {
    let sample = files().into_iter().find(|(path, _)| path == "data/m_1.wav");
    let sample = sample.unwrap().1;
    let pictures = (1u32..).zip(PICTURES);
    let pictures = pictures.map(|(n, (path, w, h))| (path.to_string(), bmp(w, h, n)));
    let sounds_of_every_match = AudioMixer::standing_sounds();
    let sounds_of_every_match =
        sounds_of_every_match.map(|(_, path)| (path.into(), sample.clone()));
    let mut all = files();
    all.extend(pictures.chain(sounds_of_every_match));
    in_every_scene(Edition::Vanilla, &all);
}

/// Checks all scenes at the same time.
fn in_every_scene(edition: Edition, all: &[(String, Vec<u8>)]) {
    let start = |with: fn(&str) -> bool| {
        let mut app = Lf2App::new(edition, true);
        for (path, bytes) in all.iter().filter(|(path, _)| with(path)) {
            app.vfs.write_file(path, bytes.clone());
        }
        assert!(app.load_edition_internal(edition, true) > 0);
        app
    };
    let rest = || all.iter().filter(|(path, _)| !is_data(path)).cloned();
    std::thread::scope(|scope| {
        for scene in SCENES {
            scope.spawn(move || {
                let (early, late) = (start(|_| true), start(is_data));
                assert!(sounds(&early).iter().any(|&loaded| loaded));
                assert!(!sounds(&late).iter().any(|&loaded| loaded));
                compare(early, late, scene, rest().collect());
            });
        }
    });
}

#[test]
fn sounds_are_taken_up_one_by_one_and_not_decoded_twice() {
    let mut app = start_with(is_data);
    let sample = files().into_iter().find(|(path, _)| path == "data/m_1.wav");
    let sample = sample.unwrap().1;
    app.audio.begin_stream();
    app.audio.take_stream_commands(false);
    for (n, (_, path)) in AudioMixer::standing_sounds().enumerate() {
        app.vfs.write_file(path, sample.clone());
        app.tick_with_dt_ms(TICK_MS);
        let loaded = sounds(&app).iter().filter(|&&loaded| loaded).count();
        assert_eq!(loaded, n + 1);
    }
    let commands = app.audio.take_stream_commands(false);
    let decoded =
        |c: &&lf2_audio::AudioCommand| matches!(c, lf2_audio::AudioCommand::LoadSample { .. });
    assert_eq!(commands.iter().filter(decoded).count(), sounds(&app).len());
}

#[test]
fn a_stage_gets_its_music_when_the_file_arrives() {
    let mut app = start_with(|path| !path.starts_with("data/m_"));
    app.quick_stage(11, 100);
    for _ in 0..200 {
        app.tick_with_dt_ms(TICK_MS);
    }
    assert!(app.in_battle());
    assert_eq!(app.audio.active_kate_bgm_path(), None);
    for (path, bytes) in files() {
        app.vfs.write_file(&path, bytes);
    }
    app.tick_with_dt_ms(TICK_MS);
    assert_eq!(app.audio.active_kate_bgm_path(), Some("data/m_1.wav"));
}

#[test]
#[ignore = "needs local dist/ with all five editions (or LF2_DIST_DIR)"]
fn every_scene_of_the_real_editions_completes_itself() {
    let dist = DistDir::locate();
    for edition in Edition::ALL {
        let all = dist.load_vfs(edition, &["bmp", "dat", "txt", "wav"]);
        let all: Vec<_> = (all.iter())
            .map(|(path, bytes)| (path.to_string(), bytes.to_vec()))
            .collect();
        in_every_scene(edition, &all);
    }
}
