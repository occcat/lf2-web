//! Rendering is decoupled from logic: drawing a tick zero, one or many times changes neither the
//! simulation nor any animation, and hosts are told exactly when there is a new picture.

use lf2_app::scenes::options::OptionsSubstate;
use lf2_app::{Lf2App, SceneId, VisualInterpState};
use lf2_core::{Edition, ObjSlot, VirtualKey, FACING_RIGHT, MAX_OBJECTS};
use lf2_data::encrypt_dat;
use lf2_gameplay::{spawn_projectile, HitSpark};
use lf2_render::{encode_bmp_24bpp_dims, get_spark_subrect, ReferenceGpu};

const STEP_MS: f64 = 33.0;

const FIGHTER: &[u8] = br#"
<bmp_begin>
name: Fighter
walking_frame_rate 3
walking_speed 4.0
walking_speedz 2.0
running_frame_rate 3
running_speed 8.0
running_speedz 2.0
<bmp_end>
<frame> 0 standing
  pic: 0 state: 0 wait: 5 next: 0 centerx: 40 centery: 79
  bdy: kind: 0 x: 20 y: 10 w: 40 h: 65 bdy_end:
<frame_end>
<frame> 5 walking
  pic: 1 state: 1 wait: 4 next: 5 centerx: 40 centery: 79
  bdy: kind: 0 x: 20 y: 10 w: 40 h: 65 bdy_end:
<frame_end>
"#;

/// Layer 1 is visible during phases 0..=2 of a 7-tick cycle.
const ARENA: &[u8] = br"name: Arena
width: 2400
zboundary: 350 500
layer: rect32: 4210752 transparency: 0 width: 2400 x: 0 y: 0 height: 550 layer_end
layer: rect32: 12632064 transparency: 0 width: 300 x: 100 y: 150 height: 80 cc: 7 c1: 0 c2: 2 layer_end
";

fn app() -> Lf2App {
    let mut app = Lf2App::new(Edition::Vanilla, true);
    let data_txt = r"
<object>
id: 11 type: 0 file: data\davis.dat
id: 10 type: 0 file: data\woody.dat
<object_end>
<background>
id: 5 file: bg\arena.dat
<background_end>
";
    app.vfs.write_file("data/data.txt", data_txt);
    app.vfs.write_file("data/davis.dat", encrypt_dat(FIGHTER));
    app.vfs.write_file("data/woody.dat", encrypt_dat(FIGHTER));
    app.vfs.write_file("bg/arena.dat", encrypt_dat(ARENA));
    let yellow = [240u8, 200, 40, 255].repeat(512 * 336);
    let spark = encode_bmp_24bpp_dims(512, 336, &yellow).unwrap();
    app.vfs.write_file("SPARK.bmp", spark);
    assert!(app.load_edition_internal(Edition::Vanilla, false) >= 2);
    app
}

fn battle() -> Lf2App {
    let mut app = app();
    app.quick_vs(11, 10, 5);
    assert!(app.in_battle());
    app
}

fn script(app: &mut Lf2App, tick: usize) {
    let mut hold = |vk: u8, down: bool| {
        if down {
            app.send_vk_down(vk);
        } else {
            app.send_vk_up(vk);
        }
    };
    let t = tick % 160;
    hold(b'D', t < 70 || (100..104).contains(&t));
    hold(b'A', (74..96).contains(&t));
    hold(b'J', t > 30 && t % 9 < 2);
    hold(b'K', t % 37 == 5);
}

fn tap(app: &mut Lf2App, key: VirtualKey) {
    app.send_vk_down(key as u8);
    app.send_vk_up(key as u8);
}

fn plant_sparks(app: &mut Lf2App, kinds: &[i32]) {
    let obj = &mut app.world.pool.slots[0];
    for (spark, &kind) in obj.sparks.iter_mut().zip(kinds) {
        *spark = HitSpark {
            x: obj.x,
            y: 300,
            kind,
        };
    }
    obj.spark_count = kinds.len();
}

fn sparks(app: &Lf2App) -> Vec<i32> {
    let obj = &app.world.pool.slots[0];
    obj.sparks[..obj.spark_count]
        .iter()
        .map(|spark| spark.kind)
        .collect()
}

/// Runs `action`, then one display frame that is too short for a logic tick, and tells whether
/// that frame drew a new picture.
fn draws_after(app: &mut Lf2App, action: impl FnOnce(&mut Lf2App)) -> bool {
    let serial = app.frame_serial();
    action(app);
    app.tick_with_dt_ms(0.0);
    app.frame_serial() != serial
}

/// Plays both apps with the same input. `once` draws once per logic tick; `often` splits every
/// tick into four display frames and draws a few extra times on top.
fn assert_same_match(once: &mut Lf2App, often: &mut Lf2App, ticks: usize, label: &str) {
    for tick in 0..ticks {
        script(once, tick);
        script(often, tick);
        once.tick_with_dt_ms(STEP_MS);
        for _ in 0..4 {
            often.tick_with_dt_ms(STEP_MS / 4.0);
        }
        for _ in 0..tick % 3 {
            often.render();
        }
        assert_eq!(once.world.tick_count, often.world.tick_count);
        assert_eq!(
            once.world.state_hash64(),
            often.world.state_hash64(),
            "{label}: logic at tick {tick}"
        );
        assert!(
            once.sw.as_rgba_bytes() == often.sw.as_rgba_bytes(),
            "{label}: picture at tick {tick}"
        );
    }
}

#[test]
fn extra_renders_change_neither_logic_nor_picture() {
    let (mut once, mut often) = (battle(), battle());
    for app in [&mut once, &mut often] {
        plant_sparks(app, &[0, 10, 20, 30]);
    }
    assert_same_match(&mut once, &mut often, 21, "fixture");
}

#[test]
fn background_and_sparks_advance_once_per_logic_tick_at_any_refresh_rate() {
    let run = |frames_per_tick: u32| {
        let mut app = battle();
        plant_sparks(&mut app, &[0]);
        (0..12)
            .map(|_| {
                for _ in 0..frames_per_tick {
                    app.tick_with_dt_ms(STEP_MS / f64::from(frames_per_tick));
                }
                (app.renderer.bg_anim_counter(), sparks(&app))
            })
            .collect::<Vec<_>>()
    };
    let at_30_hz = run(1);
    let counters: Vec<i32> = at_30_hz.iter().map(|(counter, _)| *counter).collect();
    assert_eq!(counters, (0..12).collect::<Vec<i32>>());
    let kinds: Vec<_> = at_30_hz.iter().take(6).map(|(_, s)| s.clone()).collect();
    assert_eq!(
        kinds,
        [vec![1], vec![2], vec![3], vec![4], vec![5], vec![]] as [Vec<i32>; 6]
    );
    for frames_per_tick in [2, 4, 8] {
        assert_eq!(run(frames_per_tick), at_30_hz, "x{frames_per_tick}");
    }
}

#[test]
fn pause_freezes_animation_and_single_step_moves_it_with_the_simulation() {
    let mut app = battle();
    for _ in 0..4 {
        app.tick_with_dt_ms(STEP_MS);
    }
    tap(&mut app, VirtualKey::F1);
    for _ in 0..4 {
        app.tick_with_dt_ms(STEP_MS);
    }
    plant_sparks(&mut app, &[20]);
    let frozen = (
        app.world.tick_count,
        app.renderer.bg_anim_counter(),
        sparks(&app),
    );
    for _ in 0..20 {
        app.tick_with_dt_ms(STEP_MS / 2.0);
        app.render();
        assert_eq!(
            frozen,
            (
                app.world.tick_count,
                app.renderer.bg_anim_counter(),
                sparks(&app)
            )
        );
    }

    tap(&mut app, VirtualKey::F2);
    for _ in 0..6 {
        app.tick_with_dt_ms(STEP_MS);
    }
    let stepped = i32::try_from(app.world.tick_count - frozen.0).unwrap();
    assert!(stepped > 0, "F2 simulates");
    assert_eq!(app.renderer.bg_anim_counter() - frozen.1, stepped);
    assert_eq!(sparks(&app), [20 + stepped]);
}

#[test]
fn a_battle_is_redrawn_only_for_ticks_and_visible_changes() {
    let mut app = battle();
    app.tick_with_dt_ms(STEP_MS);
    assert!(!draws_after(&mut app, |_| {}), "idle display frame");
    assert!(!draws_after(&mut app, |a| a.set_mouse(40, 50, 1)));
    assert!(!draws_after(&mut app, |a| a.send_vk_down(b'D')));
    assert!(!draws_after(&mut app, |a| a.send_vk_up(b'D')));

    assert!(draws_after(&mut app, |a| a.set_sprite_smoothing(false)));
    assert!(draws_after(&mut app, |a| a.set_ground_blend(false)));
    assert!(draws_after(&mut app, |a| {
        a.toggle_hitbox_debug();
    }));
    app.router.input.cheat_dev_mode = true;
    assert!(draws_after(&mut app, |a| tap(a, VirtualKey::F10)));
    assert!(draws_after(&mut app, |a| tap(a, VirtualKey::F11)));
    assert!(draws_after(&mut app, |a| a.set_subtick_interpolation(true)));
    assert!(draws_after(&mut app, |_| {}), "interpolated display frame");
    assert!(draws_after(&mut app, |a| a.set_subtick_interpolation(false)));
    assert!(draws_after(&mut app, |a| a.return_to_menu()));
}

#[test]
fn menus_answer_input_before_the_next_tick() {
    let mut app = app();
    app.tick_with_dt_ms(STEP_MS);
    assert!(!app.in_battle());
    assert!(!draws_after(&mut app, |_| {}));
    assert!(draws_after(&mut app, |a| a.set_mouse(40, 50, 0)));
    assert!(!draws_after(&mut app, |a| a.set_mouse(40, 50, 0)));
    assert!(draws_after(&mut app, |a| a.send_vk_down(b'S')));
}

#[test]
fn render_count_follows_ticks_not_the_display() {
    for hz in [60u32, 120, 240, 360] {
        let mut app = battle();
        app.frame_tick(0.0);
        let (serial, tick) = (app.frame_serial(), app.world.tick_count);
        for frame in 1..=hz {
            app.frame_tick(f64::from(frame) * 1000.0 / f64::from(hz));
        }
        let ticks = u32::try_from(app.world.tick_count - tick).unwrap();
        assert!((30..=31).contains(&ticks), "{ticks}");
        assert_eq!(app.frame_serial() - serial, ticks, "{hz} Hz");

        app.set_subtick_interpolation(true);
        let serial = app.frame_serial();
        for frame in 1..=hz / 10 {
            app.frame_tick(1_000.0 + f64::from(frame) * 1000.0 / f64::from(hz));
        }
        assert_eq!(app.frame_serial() - serial, hz / 10, "interpolated {hz} Hz");
    }
}

#[test]
fn hosts_can_sleep_until_the_next_tick() {
    let mut app = battle();
    app.tick_with_dt_ms(STEP_MS);
    assert_eq!(app.ms_until_next_step(), 33.0);
    app.tick_with_dt_ms(20.0);
    assert_eq!(app.ms_until_next_step(), 13.0);

    // Fast-forward bundles several 3 ms ticks into one wake-up.
    app.world.fast_forward = true;
    app.tick_with_dt_ms(0.0);
    let (serial, tick) = (app.frame_serial(), app.world.tick_count);
    let sleep = app.ms_until_next_step();
    assert!((13.0..=16.0).contains(&sleep), "{sleep}");
    app.tick_with_dt_ms(sleep);
    assert!(app.world.tick_count >= tick + 4);
    assert_eq!(app.frame_serial(), serial + 1);
}

#[test]
fn spark_lifetime_matches_the_sprite_sheet() {
    for kind in -5..60 {
        let spark = HitSpark { x: 0, y: 0, kind };
        assert_eq!(spark.is_visible(), get_spark_subrect(kind).is_some());
    }
}

#[test]
fn camera_scrolls_in_step_with_interpolated_fighters() {
    let mut app = battle();
    app.set_subtick_interpolation(true);
    app.visual_interp
        .capture_prev(app.db.as_ref().unwrap(), &app.world);
    app.world.camera_x += 12;
    let hash = app.world.state_hash64();
    let dx = |app: &Lf2App, alpha| app.visual_interp.camera_dx(&app.world, alpha);
    assert_eq!(
        [dx(&app, 0.0), dx(&app, 0.5), dx(&app, 1.0)],
        [-12, -6, 0],
        "from the previous camera to the current one"
    );
    assert_eq!(app.world.state_hash64(), hash);
    app.world.camera_x += 500;
    assert_eq!(dx(&app, 0.5), 0, "cuts are not scrolled through");
    assert_eq!(
        VisualInterpState::default().camera_dx(&app.world, 0.5),
        0,
        "off by default"
    );
}

/// Puts a new object into the first free slot, like the smoke of a burning fighter.
fn bear(app: &mut Lf2App, x: i32) -> usize {
    let db = app.db.as_ref().unwrap();
    let pool = &mut app.world.pool;
    let born = spawn_projectile(pool, db, ObjSlot(0), 10, x, 0, 400, 0.0, 0.0, FACING_RIGHT);
    born.expect("a free slot").as_usize()
}

fn move_by(app: &mut Lf2App, slot: usize, dx: i32) {
    let object = &mut app.world.pool.slots[slot];
    object.x += dx;
    object.x_position += f64::from(dx);
}

fn capture(app: &mut Lf2App) {
    let db = app.db.as_ref().unwrap();
    app.visual_interp.capture_prev(db, &app.world);
}

/// Where the object in `slot` is drawn at the beginning, in the middle and at the end of a tick.
fn drawn_x(app: &Lf2App, slot: usize) -> [i32; 3] {
    let db = app.db.as_ref().unwrap();
    [0.0, 0.5, 1.0].map(|alpha| {
        let places = app.visual_interp.build_overrides(db, &app.world, alpha);
        places.iter().find(|place| place.0 == slot).unwrap().1
    })
}

#[test]
fn only_the_same_object_is_drawn_between_two_places() {
    let mut app = battle();
    app.set_subtick_interpolation(true);
    let slot = bear(&mut app, 400);
    capture(&mut app);
    move_by(&mut app, slot, 30);
    assert_eq!(drawn_x(&app, slot), [400, 415, 430]);
    // Whoever turns into another fighter is still the same.
    app.world.pool.slots[slot].file_idx = app.world.pool.slots[0].file_idx;
    assert_eq!(drawn_x(&app, slot), [400, 415, 430]);

    // It goes, and within the same tick another one of its kind takes the slot.
    capture(&mut app);
    app.world.pool.exists[slot] = false;
    assert_eq!(bear(&mut app, 480), slot);
    move_by(&mut app, 0, 10);
    assert_eq!(
        drawn_x(&app, slot),
        [480; 3],
        "it slides in from the last one"
    );
    let x = app.world.pool.slots[0].x;
    assert_eq!(
        drawn_x(&app, 0),
        [x - 10, x - 5, x],
        "the others still move"
    );

    // From then on it moves like everybody else.
    capture(&mut app);
    move_by(&mut app, slot, 8);
    assert_eq!(drawn_x(&app, slot), [480, 484, 488]);
}

#[test]
fn a_correction_is_not_smoothed_from_one_object_to_another() {
    let mut app = battle();
    app.set_subtick_interpolation(true);
    let slot = bear(&mut app, 400);
    capture(&mut app);
    let (mut active, mut places) = ([false; MAX_OBJECTS], [(0, 0); MAX_OBJECTS]);
    for at in [0, slot] {
        let object = &app.world.pool.slots[at];
        (active[at], places[at]) = (true, (object.x, object.y));
    }
    // The corrected match has the fighter somewhere else, and another object in the slot.
    move_by(&mut app, 0, 20);
    app.world.pool.exists[slot] = false;
    assert_eq!(bear(&mut app, 700), slot);
    app.visual_interp
        .on_rollback_correction(&active, &places, &app.world);
    assert_eq!(app.visual_interp.smoothing_frames_remaining(0), 2);
    assert_eq!(app.visual_interp.smoothing_frames_remaining(slot), 0);
    assert_eq!(drawn_x(&app, slot), [700; 3]);
}

/// What was left to smooth of one object does not pull the next one in its slot aside.
#[test]
fn smoothing_ends_with_its_object() {
    let mut app = battle();
    app.set_subtick_interpolation(true);
    let slot = bear(&mut app, 400);
    capture(&mut app);
    let (mut active, mut places) = ([false; MAX_OBJECTS], [(0, 0); MAX_OBJECTS]);
    (active[slot], places[slot]) = (true, (400, 0));
    move_by(&mut app, slot, 20);
    app.visual_interp
        .on_rollback_correction(&active, &places, &app.world);
    assert_eq!(app.visual_interp.smoothing_frames_remaining(slot), 2);

    capture(&mut app);
    app.world.pool.exists[slot] = false;
    assert_eq!(bear(&mut app, 480), slot);
    assert_eq!(drawn_x(&app, slot), [480; 3]);
    capture(&mut app);
    assert_eq!(drawn_x(&app, slot), [480; 3]);
}

#[test]
fn lockstep_ticks_are_drawn_when_they_arrive() {
    let mut app = app();
    let slots = [11 | 1 << 16, 10 | 2 << 16, 0, 0, 0, 0, 0, 0];
    assert!(app.online_begin(0, 5, 1, 7, 0, slots));
    app.tick_with_dt_ms(0.0);
    assert!(!draws_after(&mut app, |a| {
        a.tick_with_dt_ms(100.0);
    }));
    assert!(app.ms_until_next_step() > 0.0, "never a busy loop");
    assert!(draws_after(&mut app, |a| {
        assert_eq!(a.online_step(1, [0x10, 0, 0, 0]), 1);
    }));

    app.set_subtick_interpolation(true);
    assert_eq!(app.online_step(2, [0x10, 0, 0, 0]), 1);
    let mut alphas = Vec::new();
    for _ in 0..4 {
        app.tick_with_dt_ms(11.0);
        alphas.push((app.render_subtick_alpha * 3.0).round());
    }
    assert_eq!(
        alphas,
        [1.0, 2.0, 3.0, 3.0],
        "waits at the newest tick if the next one is late"
    );
}

/// A frame of a room that waited for its time is drawn on the way that it has gone since then, not
/// since the last picture.
#[test]
fn room_frames_are_drawn_on_their_way_from_the_time_they_were_due() {
    let mut app = app();
    let slots = [11 | 1 << 16, 10 | 2 << 16, 0, 0, 0, 0, 0, 0];
    assert!(app.online_begin(0, 5, 1, 7, 0, slots));
    app.set_subtick_interpolation(true);
    app.online_pace(true);
    app.tick_with_dt_ms(0.0);
    for frame in 1..=3 {
        assert!(app.online_receive(frame, [0x10, 0, 0, 0], 100.0));
    }
    let mut seen = Vec::new();
    for now in [100.0, 122.0, 144.0, 166.0, 188.0, 210.0] {
        while app.online_play(now) == 1 {}
        app.tick_with_dt_ms(22.0);
        let part = (app.render_subtick_alpha * 3.0).round();
        seen.push((app.online.frame, part));
    }
    // The frames are due at 100, 133 and 166.
    let expected = [(1, 0.0), (1, 2.0), (2, 1.0), (3, 0.0), (3, 2.0), (3, 3.0)];
    assert_eq!(seen, expected);
}

#[test]
fn rollback_sparks_advance_with_simulated_ticks() {
    let mut app = app();
    assert!(app.rollback_begin(0, 5, 1, 0xCAFE, 0, 0b11));
    app.step_one_tick();
    let sim = &mut app.rollback.as_mut().unwrap().session.sim;
    sim.world.pool.slots[0].sparks[0] = HitSpark {
        x: 0,
        y: 0,
        kind: 10,
    };
    sim.world.pool.slots[0].spark_count = 1;
    let mut seen = Vec::new();
    for _ in 0..3 {
        app.step_one_tick();
        app.render();
        app.render();
        seen.push(sparks(&app));
    }
    assert_eq!(seen, [[11], [12], [13]]);
}

#[test]
#[ignore = "needs local dist/ with all five editions (or LF2_DIST_DIR)"]
fn real_matches_look_the_same_however_often_they_are_drawn() {
    let dist = std::env::var_os("LF2_DIST_DIR")
        .map(std::path::PathBuf::from)
        .or_else(|| {
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .ancestors()
                .map(|dir| dir.join("dist"))
                .find(|dir| dir.join("manifests").is_dir())
        })
        .expect("dist/ with manifests");
    let editions = [
        ("vanilla", Edition::Vanilla),
        ("ver1", Edition::Kate1),
        ("ver2", Edition::Kate2),
        ("ver3", Edition::Kate3),
        ("ntsd", Edition::Ntsd),
    ];
    std::thread::scope(|scope| {
        for (name, edition) in editions {
            let dist = &dist;
            scope.spawn(move || {
                let load = || {
                    let mut app = Lf2App::new(edition, true);
                    let manifest = dist.join("manifests").join(format!("{name}.json"));
                    let json: serde_json::Value =
                        serde_json::from_slice(&std::fs::read(manifest).unwrap()).unwrap();
                    for (path, entry) in json["files"].as_object().unwrap() {
                        let blob = dist.join(entry["url"].as_str().unwrap());
                        app.vfs.write_file(path, std::fs::read(blob).unwrap());
                    }
                    app.startup();
                    let ids: Vec<i32> = app.roster().iter().skip(1).map(|e| e.id as i32).collect();
                    let bg = app.backgrounds()[0].id;
                    app.quick_vs(ids[0], ids[1], bg);
                    while app.is_prewarming() {
                        app.tick_with_dt_ms(0.0);
                    }
                    app
                };
                assert_same_match(&mut load(), &mut load(), 300, name);
            });
        }
    });
}

/// What a host with a graphics card would show.
fn draw_on_gpu(app: &mut Lf2App, gpu: &mut ReferenceGpu) -> Option<Vec<u8>> {
    app.gpu_picture()?;
    while let Some(page) = app.next_gpu_page() {
        gpu.upload(&page);
    }
    app.gpu_picture().map(|picture| gpu.draw(picture))
}

#[test]
fn a_gpu_shows_the_same_game() {
    let (mut cpu, mut gpu) = (app(), app());
    let mut card = ReferenceGpu::default();
    let expected = gpu.begin_gpu_self_test().to_vec();
    assert!(draw_on_gpu(&mut gpu, &mut card).unwrap() == expected);
    gpu.set_gpu_drawing(true);

    let mut check = |label: &str, action: &dyn Fn(&mut Lf2App)| {
        for tick in 0..6 {
            for app in [&mut cpu, &mut gpu] {
                if tick == 0 {
                    action(app);
                }
                app.tick_with_dt_ms(STEP_MS / 2.0);
            }
            assert_eq!(cpu.frame_serial(), gpu.frame_serial(), "{label}");
            assert_eq!(cpu.world.state_hash64(), gpu.world.state_hash64());
            let shown = draw_on_gpu(&mut gpu, &mut card).expect(label);
            assert!(shown == cpu.sw.as_rgba_bytes(), "{label}: tick {tick}");
        }
        // Only now does the software rasterizer draw at all.
        assert!(gpu.sw.as_rgba_bytes() != cpu.sw.as_rgba_bytes(), "{label}");
        let late = gpu.software_picture().as_rgba_bytes();
        assert!(late == cpu.sw.as_rgba_bytes(), "{label}");
    };
    check("title", &|_| {});
    check("menu", &|app| app.set_mouse(400, 300, 0));
    check("controls", &|app| {
        app.router.change_scene(SceneId::Options, None);
        app.request_redraw();
    });
    check("recording profile", &|app| {
        let options = &mut app.router.options;
        options.set_substate(OptionsSubstate::ProfileSettings);
        app.request_redraw();
    });
    check("battle", &|app| app.quick_vs(11, 10, 5));
    check("sparks", &|app| plant_sparks(app, &[0, 10, 20, 30]));
    check("hitboxes", &|app| {
        app.toggle_hitbox_debug();
    });
    check("volume", &|app| tap(app, VirtualKey::F11));
    check("jagged sprites", &|app| app.set_sprite_smoothing(false));
    check("ground fill", &|app| app.set_ground_blend(false));
    check("interpolated", &|app| {
        app.send_vk_down(b'D');
        app.set_subtick_interpolation(true);
    });
    check("menu again", &|app| app.return_to_menu());
}

#[test]
fn drawing_moves_between_gpu_and_cpu_without_a_new_picture() {
    let mut app = battle();
    let mut card = ReferenceGpu::default();
    for tick in 0..12 {
        app.tick_with_dt_ms(STEP_MS);
        let serial = app.frame_serial();
        app.set_gpu_drawing(true);
        let shown = draw_on_gpu(&mut app, &mut card).expect("fits");
        app.set_gpu_drawing(false);
        assert!(app.gpu_picture().is_none() && app.next_gpu_page().is_none());
        assert!(shown == app.sw.as_rgba_bytes(), "tick {tick}");
        assert_eq!(app.frame_serial(), serial);
    }
}

#[test]
fn ending_turns_one_page_per_press_and_leads_to_the_menu() {
    const PAGES: [u8; 5] = [60, 90, 120, 150, 180];
    // Every page is a flat grey, everything outside the pages is red.
    let sheet: Vec<u8> = (0..552u32)
        .flat_map(|y| (0..419u32).map(move |x| (x, y)))
        .flat_map(|(x, y)| {
            let page = [66, 158, 315, 485, 551].iter().position(|&end| y < end);
            match page {
                Some(page) if page > 2 || x < 402 => [PAGES[page], PAGES[page], PAGES[page], 255],
                _ => [255, 0, 0, 255],
            }
        })
        .collect();
    let mut app = battle();
    let bmp = encode_bmp_24bpp_dims(419, 552, &sheet).unwrap();
    app.vfs.write_file("ENDING.bmp", bmp);
    app.world.curtain_active = true;
    app.world.survival_runtime.reset();

    let shown = |app: &Lf2App| {
        let rgb = app.sw.sample_rgb24(397, 239);
        PAGES
            .iter()
            .position(|&grey| rgb == u32::from_be_bytes([0, grey, grey, grey]))
    };
    let wait = |app: &mut Lf2App, ticks: usize| {
        for _ in 0..ticks {
            app.tick_with_dt_ms(STEP_MS);
        }
    };

    // The attack key stays down from the battle on and does not turn a page by itself.
    app.send_vk_down(b'J');
    wait(&mut app, 100);
    assert_eq!(shown(&app), Some(0));
    for page in [2, 3, 4] {
        app.send_vk_up(b'J');
        wait(&mut app, 2);
        app.send_vk_down(b'J');
        wait(&mut app, 100);
        assert_eq!(shown(&app), Some(page));
        assert!(app.in_battle() && app.world.curtain_active);
    }
    app.send_vk_up(b'J');
    wait(&mut app, 2);
    tap(&mut app, VirtualKey::Space);
    wait(&mut app, 12);
    assert!(app.in_battle(), "the last page closes first");
    wait(&mut app, 1);
    assert!(!app.in_battle() && !app.world.curtain_active);
    // The key that closed the page chooses nothing there.
    wait(&mut app, 5);
    assert_eq!(app.router.scene, SceneId::ModeSelect);
    assert_eq!(app.audio.bgm.wma_path(), "bgm/main.wma");
}
