//! The captions that open some stages of ver3 are set on `etc.dat` 70, which that file defines twice.
//! The original (`0x0040EF70`) keeps the `opoint` of the first definition, a row of lightning pillars
//! that hurts everybody in its way. It stays harmless only because a stage sets the frame from
//! outside, and the first tick of such a frame releases nothing (`0x0040D960`).

use lf2_core::{Edition, GameMode, MemoryVfs};
use lf2_data::{encrypt_dat, AssetDb};
use lf2_gameplay::{FrameInput, WorldState};
use lf2_testkit::dist::DistDir;

const FIGHTER: u32 = 1;
const PILLAR: u32 = 322;
const ETC: u32 = 998;
/// Leads to the caption by `next`.
const BEFORE_CAPTION: usize = 63;
const CAPTION: usize = 70;

fn synthetic_db() -> AssetDb {
    let mut vfs = MemoryVfs::new();
    vfs.write_file(
        "data/data.txt",
        b"<object>\nid: 1 type: 0 file: data\\fighter.dat\nid: 322 type: 3 file: data\\pillar.dat\n\
          id: 998 type: 5 file: data\\etc.dat\n<object_end>\n\
          <background>\nid: 0 file: bg\\arena.dat\n<background_end>\n"
            .to_vec(),
    );
    let mut write = |file: &str, text: &str| vfs.write_file(file, encrypt_dat(text.as_bytes()));
    write(
        "bg/arena.dat",
        "name: Arena\nwidth: 2400\nzboundary: 350 500\n",
    );
    write(
        "data/fighter.dat",
        "<frame> 0 stand pic: 0 state: 0 wait: 3 next: 0 centerx: 40 centery: 79 \
         bdy: kind: 0 x: 20 y: 10 w: 40 h: 65 bdy_end: <frame_end>\n",
    );
    write(
        "data/pillar.dat",
        "<frame> 298 pillar pic: 0 state: 3005 wait: 9 next: 298 <frame_end>\n",
    );
    write(
        "data/etc.dat",
        "<frame> 63 before pic: 999 wait: 0 next: 70 <frame_end>\n\
         <frame> 70 pillars pic: 999 wait: 1 next: 1000 opoint: kind: 1 x: -400 y: 199 \
         action: 298 dvx: 0 dvy: 0 oid: 322 facing: 0 opoint_end: <frame_end>\n\
         <frame> 70 caption pic: 102 wait: 30 next: 1000 <frame_end>\n",
    );
    // Clearing a stage leads on to the next one, so the one without pillars comes last.
    write(
        "data/stage.dat",
        "<stage> id: 0\n<phase> bound: 1500\nid: 998 hp: 1 act: 63 x: 340\n<phase_end>\n<stage_end>\n\
         <stage> id: 10\n<phase> bound: 1500\nid: 998 hp: 1 act: 70 x: 340\n<phase_end>\n<stage_end>\n",
    );
    AssetDb::load_from_vfs(
        Edition::Kate3,
        &vfs,
        "data/data.txt",
        Some("data/stage.dat"),
    )
    .expect("synthetic db")
}

/// Opens the stage and tells the most captions and pillars that were there at once.
fn open_stage(db: &AssetDb, stage: u32) -> (usize, usize) {
    let mut world = WorldState::new(db.edition);
    world.reset_match();
    world.mode = GameMode::Stage;
    world.set_background(&db.backgrounds[0], 0);
    assert!(world.spawn_fighter(db, 0, FIGHTER, 1, 200, 400, true));
    world.start_stage(db, stage);
    let mut most = (0, 0);
    for _ in 0..200 {
        world.step_frame(db, &FrameInput::default());
        let count = |id: u32| {
            let file = db.file_idx_by_id(id).expect("known id");
            let slots = world.pool.slots.iter().zip(&world.pool.exists);
            slots
                .filter(|(o, &here)| here && o.file_idx == file)
                .count()
        };
        most = (most.0.max(count(ETC)), most.1.max(count(PILLAR)));
    }
    most
}

fn assert_caption_keeps_pillars(db: &AssetDb) {
    let caption = db.file_by_id(ETC).and_then(|(_, f)| f.frames.get(CAPTION));
    let spawn = &caption.expect("the caption").opoint;
    assert_eq!((spawn.oid, spawn.action), (PILLAR, 298));
}

#[test]
fn a_caption_set_by_the_stage_releases_no_pillars() {
    let db = synthetic_db();
    assert_caption_keeps_pillars(&db);
    assert_eq!(open_stage(&db, 10), (1, 0));
    // The same frame does release them when it is reached by `next`.
    let before = db.file_by_id(ETC).unwrap().1.frames.get(BEFORE_CAPTION);
    assert_eq!(before.unwrap().next, CAPTION as i32);
    assert!(open_stage(&db, 0).1 > 0);
}

#[test]
#[ignore = "needs the real game data in dist/"]
fn no_stage_of_ver3_opens_with_pillars() {
    let db = DistDir::locate().load_edition_db(Edition::Kate3);
    assert_caption_keeps_pillars(&db);
    for stage in [0, 10, 20] {
        let (captions, pillars) = open_stage(&db, stage);
        assert!(captions > 0, "stage {stage} shows no caption");
        assert_eq!(pillars, 0, "stage {stage}");
    }
}
