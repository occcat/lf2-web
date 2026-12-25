//! Some moves of the mods hurl a fighter at 500 pixels a tick. The original has no limit for that
//! (`0x0041B5D0`), see `docs/original-parity.md`.

use lf2_core::{Edition, GameMode, MemoryVfs};
use lf2_data::{encrypt_dat, AssetDb};
use lf2_gameplay::{FrameInput, WorldState};

const WIDTH: i32 = 3000;
const PUNCH: u32 = 60;
const FACING_LEFT: u8 = 1;

/// A fighter whose punch takes `itr`.
fn synthetic_db(itr: &str) -> AssetDb {
    let mut vfs = MemoryVfs::new();
    vfs.write_file(
        "data/data.txt",
        b"<object>\nid: 1 type: 0 file: data\\f.dat\n<object_end>\n\
          <background>\nid: 0 file: bg\\arena.dat\n<background_end>\n"
            .to_vec(),
    );
    let arena = format!("name: Arena\nwidth: {WIDTH}\nzboundary: 350 450\n");
    vfs.write_file("bg/arena.dat", encrypt_dat(arena.as_bytes()));
    let body = "bdy: kind: 0 x: 20 y: 10 w: 40 h: 65 bdy_end:";
    let hit = format!("itr: kind: 0 x: 40 y: 15 w: 60 h: 50 {itr} itr_end:");
    let mut frames = vec![(0, 0, 3, 0, body), (PUNCH, 3, 2, 999, hit.as_str())];
    frames.extend((180..=191).map(|falling| (falling, 12, 3, 0, "")));
    frames.extend([(230, 14, 9, 0, ""), (231, 14, 9, 0, "")]);
    let frames: String = frames
        .into_iter()
        .map(|(id, state, wait, next, extra)| {
            format!(
                "<frame> {id} f pic: 0 state: {state} wait: {wait} next: {next} \
                 centerx: 40 centery: 79 {extra} <frame_end>\n"
            )
        })
        .collect();
    let dat = format!("<bmp_begin>\nname: F\n<bmp_end>\n{frames}");
    vfs.write_file("data/f.dat", encrypt_dat(dat.as_bytes()));
    AssetDb::load_from_vfs(Edition::Vanilla, &vfs, "data/data.txt", None).expect("synthetic db")
}

/// They fly to the edge, stay there without swinging back and forth, and lose the speed on landing.
#[test]
fn a_fighter_hurled_at_any_speed_ends_at_the_edge() {
    for speed in [130, 500, 100_000_000] {
        let db = synthetic_db(&format!("dvx: {speed} dvy: -12 fall: 70 injury: 30"));
        for (facing, edge) in [(0, WIDTH), (FACING_LEFT, 0)] {
            let mut world = WorldState::new(Edition::Vanilla);
            world.mode = GameMode::Vs;
            world.set_background(&db.backgrounds[0], 0);
            let side = if facing == FACING_LEFT { -1 } else { 1 };
            let middle = WIDTH / 2;
            assert!(world.spawn_fighter(&db, 0, 1, 1, middle, 400, true));
            assert!(world.spawn_fighter(&db, 1, 1, 2, middle + side * 50, 400, true));
            (world.pool.slots[0].frame_id1, world.pool.slots[0].facing) = (PUNCH, facing);

            let (mut left, mut fastest) = (middle, 0.0_f64);
            for tick in 1..=120 {
                world.step_frame(&db, &FrameInput::default());
                let hurled = &world.pool.slots[1];
                let now = (edge - hurled.x) * side;
                assert!(
                    (0..=left).contains(&now),
                    "{speed}, tick {tick}: {now} after {left}"
                );
                (left, fastest) = (now, fastest.max(hurled.x_velocity.abs()));
            }
            let hurled = &world.pool.slots[1];
            assert_eq!(fastest, f64::from(speed));
            assert_eq!((left, hurled.x_velocity, hurled.y), (0, 0.0, 0), "{speed}");
        }
    }
}
