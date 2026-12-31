//! A hand-written edition with pictures, sounds, music and stages, for the tests of loading.

// Not every test needs all of it.
#![allow(dead_code)]

use lf2_app::Lf2App;
use lf2_core::{CtrlAction, Edition};
use lf2_data::encrypt_dat;
use lf2_render::encode_bmp_24bpp_dims;

pub fn bmp(w: u32, h: u32, seed: u32) -> Vec<u8> {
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
pub const TRACKS: u32 = 6;

/// The tracks each stage plays, one per phase. Every ten ids are a chapter.
const STAGE_TRACKS: [(u32, &[u32]); 5] =
    [(0, &[1, 2]), (1, &[3]), (10, &[4]), (11, &[4]), (20, &[5])];

/// Every file of the edition. Davis throws a ball that is only reachable through `opoint`.
pub fn files() -> Vec<(String, Vec<u8>)> {
    let mut files = Vec::new();
    let mut write = |path: &str, bytes: Vec<u8>| files.push((path.to_string(), bytes));
    write(
        "data/data.txt",
        br"<object>
id: 11 type: 0 file: data\davis.dat
id: 10 type: 0 file: data\woody.dat
id: 207 type: 3 file: data\ball.dat
id: 30 type: 0 file: data\unused.dat
id: 301 type: 5 file: data\music.dat
id: 36 type: 0 file: data\host.dat
id: 100 type: 1 file: data\stick.dat
<object_end>
<background>
id: 0 file: bg\arena.dat
id: 4 file: BG\hall.dat
id: 2 file: bg\roof.dat
<background_end>
"
        .to_vec(),
    );
    for name in ["davis", "woody", "unused"] {
        let dat = format!(
            r"
<bmp_begin>
name: {name}
head: Sprite\{name}_f.bmp
small: Sprite\{name}_s.bmp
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
        write(&format!("sprite/{name}_f.bmp"), bmp(120, 120, 3));
        write(&format!("sprite/{name}_s.bmp"), bmp(40, 45, 4));
        write(&format!("data/{name}.wav"), wav());
    }
    // Falls from the sky in any battle, and sounds like one of the fixed battle sounds.
    let stick = br"
<bmp_begin>
name: stick
weapon_hp: 200
weapon_drop_sound: data\001.wav
file(0-9): sprite\stick.bmp w: 48 h: 48 row: 10 col: 1
<bmp_end>
<frame> 0 in_the_sky
  pic: 0 state: 1000 wait: 1 next: 0 centerx: 24 centery: 24
<frame_end>
";
    write("data/stick.dat", encrypt_dat(stick));
    write("sprite/stick.bmp", bmp(490, 49, 1));
    write("data/001.wav", wav());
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
    // The first two chapters are played in these, the third one stays in the second.
    for name in ["hall", "roof"] {
        let dat = format!(
            "name: {name}\nwidth: 1000\nzboundary: 350 500\nshadow: bg\\shadow.bmp\nshadowsize: 37 9\n\
             layer: BG\\{name}.bmp\ntransparency: 0 width: 1000 x: 0 y: 128 height: 200\nlayer_end\n"
        );
        write(&format!("bg/{name}.dat"), encrypt_dat(dat.as_bytes()));
        write(&format!("bg/{name}.bmp"), bmp(800, 200, 2));
    }
    write("bg/shadow.bmp", bmp(37, 9, 4));
    write("bg/wall.bmp", bmp(800, 200, 5));
    files
}

/// The game on its title screen, with those of the [`files`] that `at_first` picks.
pub fn start_with(at_first: impl Fn(&str) -> bool) -> Lf2App {
    let mut app = Lf2App::new(Edition::Vanilla, true);
    for (path, bytes) in files().into_iter().filter(|(path, _)| at_first(path)) {
        app.vfs.write_file(&path, bytes);
    }
    assert!(app.load_edition_internal(Edition::Vanilla, true) >= 4);
    app
}

pub fn app() -> Lf2App {
    start_with(|_| true)
}

/// Plays until `app` stands before another stage, and returns that stage.
pub fn play_to_next_stage(app: &mut Lf2App) -> u32 {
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
        app.tick_with_dt_ms(33.0);
        if app.world.stage_runtime.current_stage_id != before {
            return app.world.stage_runtime.current_stage_id;
        }
    }
    let (runtime, fighter) = (&app.world.stage_runtime, &app.world.pool.slots[0]);
    panic!("stage {before} never ends: {runtime:?} {}", fighter.x);
}
