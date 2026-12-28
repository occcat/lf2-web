//! Small hand-written assets for tests that must run without the real game files.

use lf2_core::{Edition, MemoryVfs};
use lf2_data::{encrypt_dat, AssetDb, ZSTD_MAGIC};

/// The most that a block of a Zstandard file may hold.
const ZSTD_BLOCK_BYTES: usize = 128 * 1024;

/// `content` as a Zstandard file that begins with its unpacked length, like those of the asset
/// builder and unlike those of the `ruzstd` encoder. Only repeated bytes get smaller.
pub fn zstd_frame(content: &[u8]) -> Vec<u8> {
    let len = u32::try_from(content.len()).expect("a small file");
    let mut frame = ZSTD_MAGIC.to_vec();
    // One segment, and a length of 4 bytes.
    frame.push(0b1010_0000);
    frame.extend(len.to_le_bytes());
    let runs = content.chunk_by(|a, b| a == b);
    for run in runs.flat_map(|run| run.chunks(ZSTD_BLOCK_BYTES)) {
        let run_length_block = 1 << 1;
        let header = (run.len() as u32) << 3 | run_length_block;
        frame.extend(&header.to_le_bytes()[..3]);
        frame.push(run[0]);
    }
    // An empty block that is marked as the last one.
    frame.extend([1, 0, 0]);
    frame
}

/// Builds the asset database for [`synthetic_vfs`] under the given edition's rules.
pub fn build_synthetic_db(edition: Edition) -> AssetDb {
    AssetDb::load_from_vfs(edition, &synthetic_vfs(), "data/data.txt", None)
        .expect("load synthetic db")
}

/// Files of a minimal but complete edition: six fighters sharing one frame table, two weapons,
/// three projectiles and one background, using object ids with special rules in the engine.
pub fn synthetic_vfs() -> MemoryVfs {
    let mut vfs = MemoryVfs::new();
    let data_txt = r#"
<object>
id: 5   type: 0 file: data\rudolf.dat
id: 7   type: 0 file: data\firen.dat
id: 8   type: 0 file: data\freeze.dat
id: 11  type: 0 file: data\davis.dat
id: 51  type: 0 file: data\firzen.dat
id: 52  type: 0 file: data\julian.dat
id: 101 type: 1 file: data\hoe.dat
id: 122 type: 6 file: data\milk.dat
id: 200 type: 3 file: data\john_ball.dat
id: 209 type: 3 file: data\freeze_ball.dat
id: 225 type: 3 file: data\bat_chase.dat
<object_end>
<background>
id: 0 file: bg\arena.dat
<background_end>
"#;
    vfs.write_file("data/data.txt", data_txt.as_bytes().to_vec());
    vfs.write_file(
        "bg/arena.dat",
        encrypt_dat(b"name: Arena\nwidth: 2400\nzboundary: 350 500\n"),
    );

    let fighter_dat = br#"
<bmp_begin>
name: Fighter
walking_frame_rate 3
walking_speed 4.0
walking_speedz 2.0
running_frame_rate 3
running_speed 8.0
running_speedz 2.0
jump_height -16.0
jump_distance 8.0
jump_distancez 3.0
<bmp_end>
<frame> 0 standing
  pic: 0 state: 0 wait: 5 next: 0 centerx: 40 centery: 79 hit_Fa: 240
  bdy: kind: 0 x: 20 y: 10 w: 40 h: 65 bdy_end:
<frame_end>
<frame> 9 running
  pic: 9 state: 2 wait: 3 next: 9 centerx: 40 centery: 79
  bdy: kind: 0 x: 20 y: 10 w: 40 h: 65 bdy_end:
<frame_end>
<frame> 17 drinking
  pic: 17 state: 17 wait: 10 next: 17 centerx: 40 centery: 79
  wpoint: kind: 1 x: 40 y: 50 weaponact: 0 cover: 0 wpoint_end:
<frame_end>
<frame> 60 punch
  pic: 10 state: 3 wait: 4 next: 0 centerx: 40 centery: 79
  itr: kind: 0 x: 35 y: 15 w: 45 h: 50 dvx: 6 fall: 25 bdefend: 16 injury: 30 itr_end:
  bdy: kind: 0 x: 20 y: 10 w: 40 h: 65 bdy_end:
<frame_end>
<frame> 110 defend
  pic: 11 state: 7 wait: 5 next: 0 centerx: 40 centery: 79 hit_Fa: 240
  bdy: kind: 0 x: 20 y: 10 w: 40 h: 65 bdy_end:
<frame_end>
<frame> 121 catching
  pic: 12 state: 9 wait: 10 next: 121 centerx: 40 centery: 79
  cpoint: kind: 1 x: 50 y: 40 vaction: 130 aaction: 122 throwvx: -842150451 hurtable: 1 cpoint_end:
<frame_end>
<frame> 122 copy_throw
  pic: 13 state: 9 wait: 4 next: 0 centerx: 40 centery: 79
  cpoint: kind: 1 x: 50 y: 40 vaction: 180 throwvx: 8 throwvy: -4 throwinjury: -1 cpoint_end:
<frame_end>
<frame> 130 caught
  pic: 14 state: 10 wait: 10 next: 130 centerx: 40 centery: 79
  cpoint: kind: 2 x: 40 y: 40 cpoint_end:
<frame_end>
<frame> 135 dizzy
  pic: 15 state: 16 wait: 10 next: 135 centerx: 40 centery: 79
  bdy: kind: 0 x: 20 y: 10 w: 40 h: 65 bdy_end:
<frame_end>
<frame> 180 falling
  pic: 16 state: 12 wait: 4 next: 180 centerx: 40 centery: 79
  bdy: kind: 0 x: 20 y: 10 w: 40 h: 65 bdy_end:
<frame_end>
<frame> 212 jump_air
  pic: 18 state: 4 wait: 4 next: 212 centerx: 40 centery: 79
  bdy: kind: 0 x: 20 y: 10 w: 40 h: 65 bdy_end:
<frame_end>
<frame> 240 fireball_cast
  pic: 20 state: 3 wait: 4 next: 999 mp: 50 centerx: 40 centery: 79
  bdy: kind: 0 x: 20 y: 10 w: 40 h: 65 bdy_end:
<frame_end>
<frame> 290 fused
  pic: 21 state: 3 wait: 5 next: 0 centerx: 40 centery: 79
  bdy: kind: 0 x: 20 y: 10 w: 40 h: 65 bdy_end:
<frame_end>
"#;
    for p in [
        "data/rudolf.dat",
        "data/firen.dat",
        "data/freeze.dat",
        "data/davis.dat",
        "data/firzen.dat",
        "data/julian.dat",
    ] {
        vfs.write_file(p, encrypt_dat(fighter_dat));
    }

    let weapon_dat = br#"
<bmp_begin>
name: Item
weapon_hp: 200
weapon_drop_hurt: 10
<bmp_end>
<frame> 0 idle pic: 0 state: 1004 wait: 5 next: 0 centerx: 20 centery: 20 wpoint: kind: 2 x: 10 y: 10 wpoint_end: <frame_end>
<frame> 40 thrown pic: 1 state: 1002 wait: 5 next: 40 centerx: 20 centery: 20 <frame_end>
"#;
    vfs.write_file("data/hoe.dat", encrypt_dat(weapon_dat));
    vfs.write_file("data/milk.dat", encrypt_dat(weapon_dat));

    let ball_dat = br#"
<bmp_begin>
name: Ball
<bmp_end>
<frame> 0 fly
  pic: 0 state: 3000 wait: 5 next: 0 centerx: 20 centery: 20
  itr: kind: 0 x: 5 y: 5 w: 30 h: 30 dvx: 8 injury: 40 itr_end:
  bdy: kind: 0 x: 5 y: 5 w: 30 h: 30 bdy_end:
<frame_end>
<frame> 10 hit pic: 1 state: 3000 wait: 5 next: 999 centerx: 20 centery: 20 <frame_end>
<frame> 30 reflected pic: 2 state: 3000 wait: 5 next: 0 centerx: 20 centery: 20 <frame_end>
"#;
    vfs.write_file("data/john_ball.dat", encrypt_dat(ball_dat));
    vfs.write_file("data/freeze_ball.dat", encrypt_dat(ball_dat));

    let bat_dat = br#"
<bmp_begin>
name: BatChase
<bmp_end>
<frame> 0 launch
  pic: 0 state: 3000 wait: 2 next: 1 hit_Fa: 8 centerx: 20 centery: 20
  itr: kind: 3 x: 0 y: 0 w: 40 h: 40 catchingact: 1 1 caughtact: 130 130 itr_end:
<frame_end>
<frame> 1 chase
  pic: 1 state: 3000 wait: 2 next: 1 hit_Fa: 2 centerx: 20 centery: 20
  cpoint: kind: 1 x: 20 y: 20 vaction: 130 cpoint_end:
  itr: kind: 3 x: 0 y: 0 w: 40 h: 40 catchingact: 1 1 caughtact: 130 130 itr_end:
<frame_end>
"#;
    vfs.write_file("data/bat_chase.dat", encrypt_dat(bat_dat));

    vfs
}
