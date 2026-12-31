//! The asset set behind the synthetic scenarios.
//!
//! `lf2_testkit::synthetic` keeps only the frames its unit tests need, so a running match would
//! spend its time in undefined frames. The fighters here define the standard LF2 frame layout
//! (walking, attacks, grabbing, falling, ice, fire, ...) and use the object ids that the edition
//! rules single out. Nothing is taken from the real game files.

use lf2_core::{Edition, MemoryVfs, GUEST_ID_SPAN};
use lf2_data::{encrypt_dat, guest_path, AssetDb};
use lf2_render::encode_bmp_24bpp_dims;
use lf2_testkit::dist::edition_db_from_vfs;
use std::fmt::Write as _;

/// Every fighter: `(id, name, projectile, attack effect, state of the D+J+A move)`.
const FIGHTERS: &[(u32, &str, u32, u32, u32)] = &[
    (1, "Deep", 203, 1, 3),
    (2, "John", 200, 0, 1700),
    (3, "Blaze", 210, 2, 19),
    (4, "Henry", 201, 0, 3),
    (5, "Rudolf", 202, 1, 500),
    (6, "Louis", 204, 0, 9995),
    (7, "Firen", 210, 2, 19),
    (8, "Freeze", 209, 3, 3),
    (9, "Dennis", 205, 0, 301),
    (10, "Woody", 206, 0, 401),
    (11, "Davis", 207, 1, 3),
    (30, "Bandit", 200, 0, 3),
    (31, "Hunter", 201, 0, 3),
    (32, "Mark", 207, 0, 3),
    (33, "Jack", 216, 0, 3),
    (34, "Sorcerer", 209, 3, 1700),
    (35, "Monk", 227, 0, 3),
    (36, "Jan", 219, 0, 1700),
    (37, "Knight", 203, 1, 3),
    (38, "Bat", 224, 0, 400),
    (39, "Justin", 226, 0, 3),
    (50, "LouisEX", 204, 1, 100),
    (51, "Firzen", 221, 23, 3),
    (52, "Julian", 228, 0, 400),
    (55, "Fused", 222, 23, 3),
    (56, "Wing", 225, 0, 400),
];

/// Every weapon: `(id, type, name)`.
const WEAPONS: &[(u32, u32, &str)] = &[
    (100, 1, "Stick"),
    (101, 1, "Hoe"),
    (120, 1, "Knife"),
    (121, 4, "Baseball"),
    (122, 6, "Milk"),
    (123, 6, "Beer"),
    (124, 4, "Boomerang"),
    (150, 2, "Stone"),
    (151, 2, "Box"),
    (201, 1, "Arrow"),
    (202, 1, "Star"),
    (213, 1, "IceSword"),
    (217, 2, "Wrister"),
];

/// Every projectile: `(id, name, flight state, hit_Fa steering, itr effect)`.
const PROJECTILES: &[(u32, &str, u32, u32, u32)] = &[
    (200, "Ball", 3000, 0, 0),
    (203, "Slash", 3000, 0, 1),
    (204, "Wind", 3005, 0, 0),
    (205, "Disc", 3000, 1, 0),
    (206, "Wave", 3000, 0, 0),
    (207, "Bolt", 3000, 0, 1),
    (208, "Angels", 3000, 5, 0),
    (209, "Frost", 3000, 0, 3),
    (210, "Flame", 3000, 0, 2),
    (211, "Fire", 3000, 0, 2),
    (212, "Column", 3000, 0, 3),
    (214, "Disaster", 3000, 11, 0),
    (215, "Seeker", 3000, 2, 0),
    (216, "Beam", 3006, 0, 23),
    (219, "Healer", 3000, 4, 0),
    (220, "Hunter", 3000, 7, 0),
    (221, "FireChaser", 3000, 7, 2),
    (222, "IceChaser", 3000, 7, 3),
    (223, "Chasers", 3000, 9, 0),
    (224, "Bats", 3000, 8, 0),
    (225, "BatChaser", 3000, 12, 0),
    (226, "Claw", 3000, 3, 1),
    (228, "Skull", 3000, 10, 0),
    (227, "Swarm", 3000, 14, 0),
    (229, "Skulls", 3005, 13, 0),
    (230, "Devils", 3000, 6, 0),
];

const CELL: u32 = 79;
const SHEET_COLUMNS: u32 = 10;
const SHEET_ROWS: u32 = 7;
const SHEET_CELLS: u32 = SHEET_COLUMNS * SHEET_ROWS;

/// All files of the synthetic edition. Rule differences come from the edition alone.
pub fn synthetic_vfs() -> MemoryVfs {
    vfs_with_fighters(|text| text)
}

/// The same with the frames that fighters only have in this edition, and grabs that lead there.
fn synthetic_vfs_of(edition: Edition) -> MemoryVfs {
    vfs_with_fighters(|text| with_own_frames(edition, &text))
}

fn vfs_with_fighters(adapt: impl Fn(String) -> String) -> MemoryVfs {
    let mut vfs = MemoryVfs::new();
    let mut index = String::from("<object>\n");
    let mut object = |id: u32, kind: u32, text: String| {
        let _ = writeln!(index, "id: {id} type: {kind} file: data\\o{id}.dat");
        vfs.write_file(&format!("data/o{id}.dat"), encrypt_dat(text.as_bytes()));
    };
    for &(id, name, ball, effect, special) in FIGHTERS {
        object(id, 0, adapt(fighter(id, name, ball, effect, special)));
    }
    for &(id, kind, name) in WEAPONS {
        object(id, kind, weapon(kind, name));
    }
    for &(id, name, state, steering, effect) in PROJECTILES {
        object(id, 3, projectile(name, state, steering, effect));
    }
    object(300, 5, criminal());
    object(998, 5, looping_effects("Etc", 400));
    object(999, 5, looping_effects("Broken", 180));
    index.push_str("<object_end>\n<background>\n");
    for id in 0..7 {
        let _ = writeln!(index, "id: {id} file: bg\\b{id}.dat");
        vfs.write_file(
            &format!("bg/b{id}.dat"),
            encrypt_dat(background(id).as_bytes()),
        );
    }
    index.push_str("<background_end>\n");
    vfs.write_file("data/data.txt", index.into_bytes());
    vfs.write_file("data/stage.dat", encrypt_dat(STAGES.as_bytes()));
    write_bitmaps(&mut vfs);
    vfs
}

/// The synthetic asset database under one edition's rules.
pub fn synthetic_db(edition: Edition) -> AssetDb {
    edition_db_from_vfs(edition, &synthetic_vfs())
}

/// The synthetic asset database under the rules of `edition`, with the same objects once more for each
/// of `guests` under the rules of that edition. Fighters have the frames that go with their edition.
///
/// Fighters bring their clones and swords on one frame later than in [`synthetic_db`], where they never
/// do: a frame that keys lead to releases nothing. The golden files depend on that.
pub fn synthetic_db_with_guests(edition: Edition, guests: &[Edition]) -> AssetDb {
    let files: Vec<_> = (guests.iter())
        .map(|&guest| (guest, synthetic_vfs_of(guest)))
        .collect();
    let guests = files.iter().map(|(guest, files)| (*guest, files));
    let mut db = db_with_guests(edition, &synthetic_vfs_of(edition), guests);
    for file in &mut db.files {
        let brings = file.frames.get(270).map(|frame| frame.opoint.clone());
        if let (Some(brings), Some(next)) = (brings, file.frames.get_mut(271)) {
            next.opoint = brings;
        }
    }
    db
}

/// An edition with the objects of others, given the files that each of them has at home.
pub fn db_with_guests<'a>(
    edition: Edition,
    own: &MemoryVfs,
    guests: impl IntoIterator<Item = (Edition, &'a MemoryVfs)>,
) -> AssetDb {
    let mut vfs = own.clone();
    let mut editions = Vec::new();
    for (guest, files) in guests {
        let data = files.iter().filter(|(path, _)| !path.ends_with(".bmp"));
        for (path, bytes) in data {
            vfs.write_file(&guest_path(guest, path), bytes);
        }
        editions.push(guest);
    }
    let stages = Some("data/stage.dat");
    AssetDb::load_from_vfs_with_guests(edition, &vfs, "data/data.txt", stages, &editions)
        .expect("an edition with guests")
}

/// The number of an object that takes part as a guest. `guest` is the place of its edition in
/// [`AssetDb::guests`].
pub const fn guest_id(guest: u8, original_id: u32) -> u32 {
    GUEST_ID_SPAN * (guest as u32 + 1) + original_id
}

/// Frames on which a fighter of [`synthetic_db_with_guests`] grabs whoever is in front, in the way of
/// their edition: Kate's fighters set them on fire. In NTSD somebody is held out of sight, loses all
/// MP, or disappears.
pub const BURNING_GRAB: u32 = 310;
pub const HIDDEN_GRAB: u32 = 310;
pub const DRAINING_GRAB: u32 = 311;
pub const DEADLY_GRAB: u32 = 312;

/// Frames on which any of those fighters reaches for the hidden bodies of NTSD and for nothing else,
/// with a grab, a blow and a wall.
pub const FAR_GRAB: u32 = 313;
pub const FAR_BLOW: u32 = 314;
pub const FAR_WALL: u32 = 315;

/// A fighter whose numbers mean what they do in the files of the edition.
fn with_own_frames(edition: Edition, fighter: &str) -> String {
    let anchor = "centerx: 39 centery: 79";
    let grab = |catching: u32, caught: u32| {
        let acts =
            format!("catchingact: {catching} {catching} caughtact: {caught} {caught} vrest: 1");
        format!("{anchor} {BODY} {}", itr(3, &acts))
    };
    let mut f = Frames(String::new());
    let far = |kind, attributes: &str| {
        let itr = itr(kind, attributes).replace("y: 12", "y: 80000");
        format!("{anchor} {BODY} {itr}")
    };
    let grab_far = far(3, "catchingact: 120 120 caughtact: 130 130 vrest: 1");
    f.add(FAR_GRAB, "far_grab", 3, 3, 999, &grab_far);
    f.add(
        FAR_BLOW,
        "far_blow",
        3,
        3,
        999,
        &far(0, "vrest: 20 injury: 40 fall: 70"),
    );
    f.add(FAR_WALL, "far_wall", 3, 3, FAR_WALL, &far(14, "vrest: 1"));
    let replaced: &[u32] = if edition.is_ntsd() {
        f.add(200, "mpdrain", 15, 0, 201, anchor);
        f.add(201, "mpdrain", 15, 0, 999, &format!("{anchor} mp: -45"));
        f.add(HIDDEN_GRAB, "grab", 3, 3, 999, &grab(394, 396));
        f.add(DRAINING_GRAB, "grab", 3, 3, 999, &grab(245, 390));
        f.add(DEADLY_GRAB, "grab", 3, 3, 999, &grab(245, 397));
        f.add(390, "injured_mp", 15, 2, 391, anchor);
        f.add(391, "injured_mp", 15, 2, 999, &format!("{anchor} mp: -500"));
        let hold = |injury: &str| {
            format!(
                "{anchor} cpoint: kind: 1 x: 100 y: -60 vaction: 396 hurtable: 0 decrease: -7 {injury} cpoint_end:"
            )
        };
        f.add(392, "catching2", 9, 1, 393, &hold(""));
        f.add(393, "catching2", 9, 1, 392, &hold("injury: 15"));
        f.add(394, "catching2", 9, 0, 395, &hold(""));
        f.add(395, "catching2", 9, 1, 392, &hold(""));
        let held = "cpoint: kind: 2 x: 41 y: 39 fronthurtact: 396 backhurtact: 396 cpoint_end:";
        f.add(396, "caught2", 10, 3, 0, &format!("{anchor} {held}"));
        f.add(397, "injured", 3, 1, 398, anchor);
        f.add(398, "injured", 15, 0, 1000, anchor);
        f.add(399, "dummy", 15, 3, 1000, anchor);
        // They have nothing to drink at home.
        &[55, 56, 57, 58, 200, 201, 202, 399]
    } else if edition.is_kate() {
        f.add(BURNING_GRAB, "grab", 3, 3, 999, &grab(245, 393));
        f.run(393, 398, "bfire", 18, 1, 999, &format!("{anchor} {BODY}"));
        &[]
    } else {
        &[]
    };
    let mut text = String::new();
    for line in fighter.lines() {
        let mut words = line.split_whitespace();
        let frame = (words.next() == Some("<frame>")).then(|| words.next()?.parse().ok());
        if frame.flatten().is_none_or(|id| !replaced.contains(&id)) {
            text.push_str(line);
            text.push('\n');
        }
    }
    if edition.is_ntsd() {
        // What their running fighters do.
        text = text.replace(
            "itr: kind: 3 x: 34 y: 12 w: 50 h: 60 catchingact: 120 120 caughtact: 130 130",
            "itr: kind: 3 x: 34 y: 12 w: 50 h: 60 catchingact: 394 394 caughtact: 396 396",
        );
        text = with_hidden_bodies(&text);
    }
    text + &f.0
}

/// Gives fighters the second body that most of them have in NTSD, unless they are hurt or lie down.
fn with_hidden_bodies(fighter: &str) -> String {
    const STATES: [&str; 9] = [
        "state: 0 ",
        "state: 1 ",
        "state: 2 ",
        "state: 3 ",
        "state: 4 ",
        "state: 5 ",
        "state: 7 ",
        "state: 10 ",
        "state: 17 ",
    ];
    let bodies = format!("{BODY} {}", BODY.replace("y: 18", "y: 80000"));
    let mut text = String::new();
    for line in fighter.lines() {
        if STATES.iter().any(|state| line.contains(state)) {
            text.push_str(&line.replace(BODY, &bodies));
        } else {
            text.push_str(line);
        }
        text.push('\n');
    }
    text
}

const STAGES: &str = "
<stage> id: 0
<phase> bound: 900 music: bgm\\stage1.wma
  id: 30 hp: 20 times: 2 x: 600
  id: 3000 hp: 20 times: 2 ratio: 1 x: 760
  id: 122 x: 400 #milk
<phase_end>
<phase> bound: 1400 when_clear_goto_phase: 2
  id: 34 hp: 30 x: 1000 <boss>
  id: 31 hp: 20 x: 1000 <soldier>
  id: 300 hp: 40 x: 900 act: 0 join: 60
  id: 150 x: 900
<phase_end>
<phase> bound: 1900
  id: 3001 hp: 20 times: 2 x: 1300
  id: 1000 hp: 30 x: -1000 reserve: 2
<phase_end>
<stage_end>
<stage> id: 1
<phase> bound: 1100 music: bgm\\stage2.wma
  id: 37 hp: 60 x: 700 <boss>
  id: 39 hp: 40 x: 800 y: -200 act: 212 join: 80 join_reserve: 2
<phase_end>
<stage_end>
<stage> id: 10
<phase> bound: 1000
  id: 38 hp: 150 x: 800 <boss>
<phase_end>
<stage_end>
<stage> id: 50
<phase> bound: 1500
  id: 30 hp: 40 times: 2 x: 600
<phase_end>
<phase> bound: 1500
  id: 3000 hp: 50 times: 3 x: 700
  id: 123 x: 500
<phase_end>
<phase> bound: 1500
  id: 36 hp: 80 x: 700 <boss>
  id: 1000 hp: 60 x: -1000
<phase_end>
<phase> bound: 1500
  id: 52 hp: 200 x: 800 <boss>
<phase_end>
<stage_end>
";

const BODY: &str = "bdy: kind: 0 x: 21 y: 18 w: 43 h: 62 bdy_end:";

/// Collects `<frame>` blocks. Pictures follow the frame number, so every frame looks different.
struct Frames(String);

impl Frames {
    /// Writes one frame. `rest` holds the remaining attributes and sub-blocks.
    fn add(&mut self, id: u32, name: &str, state: u32, wait: u32, next: u32, rest: &str) {
        let _ = writeln!(
            self.0,
            "<frame> {id} {name} pic: {} state: {state} wait: {wait} next: {next} {rest} <frame_end>",
            id % SHEET_CELLS
        );
    }

    /// Writes frames `first..=last`, each leading to the following one and the last one to `next`.
    #[allow(clippy::too_many_arguments)]
    fn run(
        &mut self,
        first: u32,
        last: u32,
        name: &str,
        state: u32,
        wait: u32,
        next: u32,
        rest: &str,
    ) {
        for id in first..=last {
            let next = if id == last { next } else { id + 1 };
            self.add(id, name, state, wait, next, rest);
        }
    }
}

fn itr(kind: u32, attributes: &str) -> String {
    format!("itr: kind: {kind} x: 34 y: 12 w: 50 h: 60 {attributes} itr_end:")
}

fn fighter(id: u32, name: &str, ball: u32, effect: u32, special: u32) -> String {
    let anchor = "centerx: 39 centery: 79";
    let stand = format!("{anchor} {BODY}");
    let combos =
        "hit_Fa: 235 hit_Ua: 240 hit_Da: 250 hit_Fj: 255 hit_Uj: 265 hit_Dj: 270 hit_ja: 300";
    let held = |x: i32, y: i32, act: u32, extra: &str| {
        format!("wpoint: kind: 1 x: {x} y: {y} weaponact: {act} {extra} wpoint_end:")
    };
    let hold = held(26, 58, 23, "attacking: 0 cover: 0");
    let swing = held(60, 44, 21, "attacking: 1 cover: 0");
    let throw = held(60, 40, 40, "attacking: 0 cover: 0 dvx: 14 dvy: -4 dvz: 2");
    let heavy = held(39, 20, 10, "attacking: 0 cover: 1");
    let opoint = |oid: u32, action: u32, dvx: i32, dvy: i32, facing: u32| {
        format!(
            "opoint: kind: 1 x: 70 y: 44 action: {action} dvx: {dvx} dvy: {dvy} oid: {oid} facing: {facing} opoint_end:"
        )
    };

    let mut f = Frames(format!(
        "<bmp_begin>\nname: {name}\nhead: sprite\\face.bmp\nsmall: sprite\\small.bmp\n\
         file(0-69): sprite\\fighter.bmp w: {CELL} h: {CELL} row: {SHEET_COLUMNS} col: {SHEET_ROWS}\n\
         walking_frame_rate 3\nwalking_speed {}\nwalking_speedz 2.5\n\
         running_frame_rate 3\nrunning_speed {}\nrunning_speedz 1.6\n\
         heavy_walking_speed 3.7\nheavy_walking_speedz 1.85\n\
         heavy_running_speed 6.2\nheavy_running_speedz 1\n\
         jump_height -16.299999\njump_distance 10\njump_distancez 3.75\n\
         dash_height -10\ndash_distance 18\ndash_distancez 5\n\
         rowing_height -2\nrowing_distance 5\n<bmp_end>\n",
        // Speeds differ per fighter and are not exact in binary, so rounding shows up quickly.
        4.0 + f64::from(id % 5) / 10.0,
        9.0 + f64::from(id % 7) / 10.0,
    ));

    f.run(
        0,
        3,
        "standing",
        0,
        5,
        999,
        &format!("{stand} {hold} {combos}"),
    );
    f.run(
        5,
        8,
        "walking",
        1,
        3,
        999,
        &format!(
            "{stand} {hold} {combos} {}",
            itr(1, "catchingact: 120 120 caughtact: 130 130")
        ),
    );
    f.run(
        9,
        11,
        "running",
        2,
        3,
        0,
        &format!(
            "{stand} {hold} hit_Fa: 235 hit_Fj: 255 {}",
            if id.is_multiple_of(2) {
                itr(3, "catchingact: 120 120 caughtact: 130 130 vrest: 1")
            } else {
                String::new()
            }
        ),
    );
    f.run(12, 15, "heavy_walk", 1, 3, 999, &format!("{stand} {heavy}"));
    f.run(16, 18, "heavy_run", 2, 3, 0, &format!("{stand} {heavy}"));
    f.add(19, "heavy_stop", 15, 5, 999, &format!("{stand} {heavy}"));
    f.run(
        20,
        24,
        "weapon_attack",
        3,
        1,
        999,
        &format!("{stand} {swing} dvx: 2"),
    );
    f.run(
        25,
        29,
        "weapon_attack",
        3,
        1,
        999,
        &format!("{stand} {swing} dvx: 3"),
    );
    f.run(
        30,
        33,
        "jump_weapon",
        3,
        1,
        999,
        &format!("{stand} {swing}"),
    );
    f.run(
        35,
        38,
        "run_weapon",
        3,
        1,
        999,
        &format!("{stand} {swing} dvx: 7"),
    );
    f.run(
        40,
        43,
        "dash_weapon",
        3,
        1,
        216,
        &format!("{stand} {swing}"),
    );
    f.add(45, "throw_light", 15, 2, 46, &format!("{stand} {hold}"));
    f.add(46, "throw_light", 15, 1, 47, &format!("{stand} {throw}"));
    f.add(47, "throw_light", 15, 3, 999, &stand);
    f.add(50, "throw_heavy", 15, 3, 51, &format!("{stand} {heavy}"));
    f.add(
        51,
        "throw_heavy",
        15,
        5,
        999,
        &format!("{stand} {}", held(60, 20, 0, "dvx: 10 dvy: -6 dvz: 2")),
    );
    f.add(52, "sky_throw", 15, 2, 53, &format!("{stand} {hold}"));
    f.add(53, "sky_throw", 15, 1, 54, &format!("{stand} {throw}"));
    f.add(54, "sky_throw", 15, 3, 999, &stand);
    f.run(
        55,
        58,
        "drinking",
        17,
        3,
        55,
        &format!("{stand} {}", held(45, 40, 31, "attacking: 0")),
    );

    let pick = "itr: kind: 2 x: 26 y: 58 w: 40 h: 23 vrest: 1 itr_end:";
    let punch = itr(0, "dvx: 2 bdefend: 16 injury: 20 arest: 12");
    f.add(
        60,
        "punch",
        3,
        1,
        61,
        &format!("{stand} {pick} hit_a: 70 hit_d: 110 hit_j: 210"),
    );
    f.add(
        61,
        "punch",
        3,
        1,
        62,
        &format!("{stand} {punch} sound: data\\001.wav"),
    );
    f.run(62, 63, "punch", 3, 1, 999, &stand);
    f.add(65, "punch", 3, 1, 66, &format!("{stand} {pick}"));
    f.add(
        66,
        "punch",
        3,
        1,
        67,
        &format!(
            "{stand} {}",
            itr(
                0,
                &format!("dvx: 4 fall: 25 bdefend: 16 injury: 25 arest: 15 effect: {effect}")
            )
        ),
    );
    f.run(67, 68, "punch", 3, 1, 999, &stand);
    let blow = itr(
        0,
        "dvx: 12 dvy: -7 fall: 70 bdefend: 60 injury: 60 arest: 15 zwidth: 20",
    );
    f.run(
        70,
        74,
        "super_punch",
        3,
        1,
        999,
        &format!("{stand} {blow} dvx: 5 sound: data\\002.wav"),
    );
    f.run(
        80,
        83,
        "jump_attack",
        3,
        2,
        999,
        &format!(
            "{stand} {}",
            itr(0, "dvx: 7 fall: 70 bdefend: 16 injury: 35 vrest: 15")
        ),
    );
    f.run(
        85,
        88,
        "run_attack",
        3,
        2,
        999,
        &format!(
            "{stand} dvx: 10 {}",
            itr(0, "dvx: 10 fall: 70 bdefend: 60 injury: 45 vrest: 20")
        ),
    );
    f.run(
        90,
        93,
        "dash_attack",
        3,
        2,
        216,
        &format!(
            "{stand} {}",
            itr(
                0,
                "dvx: 11 dvy: -5 fall: 70 bdefend: 60 injury: 55 vrest: 20 effect: 1"
            )
        ),
    );
    f.run(95, 97, "dash_defend", 7, 2, 999, &stand);

    f.run(
        100,
        101,
        "rowing",
        6,
        3,
        999,
        &format!("{stand} {}", itr(7, "vrest: 1")),
    );
    f.run(
        102,
        107,
        "rolling",
        6,
        1,
        999,
        &format!("{anchor} dvx: 9 {}", itr(7, "vrest: 1")),
    );
    f.run(108, 109, "rowing", 6, 3, 999, &stand);
    f.add(
        110,
        "defend",
        7,
        12,
        999,
        &format!("{stand} {combos} hit_a: 60"),
    );
    f.add(111, "defend", 7, 0, 110, &stand);
    f.run(112, 114, "broken_defend", 8, 2, 999, &stand);
    f.add(115, "pick_light", 15, 4, 999, &format!("{stand} {hold}"));
    f.run(
        116,
        117,
        "pick_heavy",
        15,
        2,
        999,
        &format!("{stand} {heavy}"),
    );

    let grab = |vaction: u32, extra: &str| {
        format!("cpoint: kind: 1 x: 54 y: 52 vaction: {vaction} {extra} cpoint_end:")
    };
    let choices = "aaction: 122 taction: 232 jaction: 125 throwvx: -842150451 throwinjury: -1 hurtable: 1 decrease: 7 dircontrol: 1";
    f.add(
        120,
        "catching",
        9,
        2,
        121,
        &format!("{stand} {}", grab(131, "hurtable: 1")),
    );
    f.add(
        121,
        "catching",
        9,
        2,
        121,
        &format!("{stand} {}", grab(130, choices)),
    );
    f.add(
        122,
        "catch_hit",
        9,
        2,
        123,
        &format!("{stand} {}", grab(132, "injury: 15 hurtable: 0 cover: 11")),
    );
    f.add(
        123,
        "catch_hit",
        9,
        3,
        121,
        &format!("{stand} {}", grab(133, "hurtable: 0 cover: 1")),
    );
    f.add(
        125,
        "copy",
        9,
        2,
        126,
        &format!(
            "{stand} {}",
            grab(130, "hurtable: 1 throwvx: 3 throwvy: -2 throwinjury: -1")
        ),
    );
    f.add(126, "copy", 15, 2, 999, &stand);
    f.run(
        130,
        144,
        "caught",
        10,
        3,
        130,
        &format!(
            "{anchor} cpoint: kind: 2 x: 39 y: 50 fronthurtact: 131 backhurtact: 132 cpoint_end:"
        ),
    );

    let thrown = itr(4, "dvx: 2 fall: 70 injury: 30 bdefend: 60 vrest: 20");
    for (first, last) in [(180, 184), (186, 190)] {
        f.run(
            first,
            last,
            "falling",
            12,
            3,
            0,
            &format!("{stand} bpoint: x: 38 y: 40 bpoint_end: {thrown}"),
        );
        f.add(last + 1, "falling", 12, 3, 0, &stand);
    }
    f.add(200, "ice", 15, 2, 201, &stand);
    f.add(
        201,
        "ice",
        13,
        45,
        202,
        &format!("{stand} {}", itr(14, "vrest: 1")),
    );
    f.add(202, "ice", 15, 1, 182, &stand);
    f.run(
        203,
        206,
        "fire",
        18,
        2,
        203,
        &format!(
            "{stand} {}",
            itr(
                0,
                "dvx: 3 fall: 70 injury: 30 bdefend: 60 vrest: 20 effect: 20"
            )
        ),
    );
    f.add(207, "tired", 15, 2, 999, &stand);
    f.add(210, "jump", 4, 1, 211, &stand);
    f.add(
        211,
        "jump",
        4,
        1,
        212,
        &format!("{stand} sound: data\\017.wav"),
    );
    f.add(212, "jump", 4, 1, 0, &format!("{stand} {hold} hit_Fa: 235"));
    f.add(
        213,
        "dash",
        5,
        8,
        216,
        &format!("{stand} {hold} hit_Fj: 255"),
    );
    f.add(214, "dash", 5, 8, 217, &format!("{stand} {hold}"));
    f.add(215, "crouch", 15, 2, 219, &stand);
    f.add(216, "dash", 5, 15, 0, &stand);
    f.add(217, "dash", 5, 15, 0, &stand);
    f.add(218, "stop_running", 15, 5, 999, &stand);
    f.add(219, "crouch", 15, 1, 999, &stand);
    let wounded = format!("{stand} bpoint: x: 40 y: 34 bpoint_end:");
    f.run(220, 225, "injured", 11, 2, 999, &wounded);
    f.run(
        226,
        229,
        "dizzy",
        16,
        5,
        999,
        &format!("{wounded} {}", itr(6, "vrest: 1")),
    );
    f.run(
        230,
        231,
        "lying",
        14,
        30,
        219,
        &format!("{anchor} bpoint: x: 40 y: 70 bpoint_end:"),
    );
    f.add(
        232,
        "throw_man",
        9,
        4,
        233,
        &format!("{stand} {}", grab(135, "hurtable: 0")),
    );
    f.add(
        233,
        "throw_man",
        9,
        2,
        234,
        &format!(
            "{stand} {}",
            grab(
                135,
                "throwvx: 10 throwvy: -7 throwvz: 3 throwinjury: 30 hurtable: 0"
            )
        ),
    );
    f.add(234, "throw_man", 15, 4, 999, &stand);

    // D>A: a projectile that can be repeated with attack.
    f.add(235, "ball", 3, 2, 236, &format!("{stand} mp: 40"));
    f.add(
        236,
        "ball",
        3,
        1,
        237,
        &format!("{stand} {} sound: data\\003.wav", opoint(ball, 0, 9, 0, 0)),
    );
    f.add(237, "ball", 3, 4, 999, &format!("{stand} hit_a: 236"));
    // D^A: an uppercut with this fighter's elemental effect.
    f.run(
        240,
        244,
        "uppercut",
        3,
        2,
        999,
        &format!(
            "{stand} mp: 10 dvx: 4 dvy: -2 {}",
            itr(
                0,
                &format!(
                    "dvx: 5 dvy: -12 fall: 70 bdefend: 60 injury: 40 vrest: 12 effect: {effect}"
                )
            )
        ),
    );
    // Frame 245 doubles as the engine's teleport arrival frame. DvA: a fan of five projectiles.
    f.add(245, "arrive", 15, 3, 999, &stand);
    f.add(250, "fan", 3, 2, 251, &format!("{stand} mp: 75"));
    f.add(
        251,
        "fan",
        3,
        3,
        999,
        &format!("{stand} {}", opoint(ball, 0, 7, 1, 50)),
    );
    // D>J: a forcefield, a wind and a flute, depending on the fighter.
    let field_kind = [10, 11, 15, 16, 8, 9][(id % 6) as usize];
    f.run(255, 259, "field", 3, 3, 999, &format!(
        "{stand} mp: 12 itr: kind: {field_kind} x: -120 y: -40 w: 320 h: 130 dvy: 2 injury: 20 vrest: 8 zwidth: 40 itr_end:"
    ));
    // D^J: homing helpers.
    f.add(265, "summon", 3, 3, 266, &format!("{stand} mp: 60"));
    f.add(
        266,
        "summon",
        3,
        2,
        267,
        &format!(
            "{stand} {}",
            opoint(
                [208, 214, 223, 224, 229, 230][(id % 6) as usize],
                0,
                5,
                -4,
                20
            )
        ),
    );
    f.add(267, "summon", 3, 4, 999, &stand);
    // DvJ: two copies of the fighter, or a weapon placed in the hand.
    if id % 3 == 2 {
        f.add(
            270,
            "clone",
            15,
            4,
            271,
            &format!("{stand} mp: 90 {}", opoint(id, 212, 6, -3, 20)),
        );
    } else {
        f.add(
            270,
            "armed",
            15,
            4,
            271,
            &format!(
            "{stand} mp: 90 opoint: kind: 2 x: 50 y: 50 action: 0 oid: 213 facing: 0 opoint_end:"
        ),
        );
    }
    f.add(271, "clone", 15, 4, 999, &format!("{stand} {hold}"));
    f.run(290, 293, "fused", 3, 3, 999, &stand);
    // D+J+A: the state that carries the fighter's special rule.
    f.run(
        300,
        303,
        "special",
        special,
        3,
        999,
        &format!("{stand} mp: 30 dvx: 3"),
    );
    f.add(399, "dummy", 0, 1, 0, &stand);
    f.0
}

fn weapon(kind: u32, name: &str) -> String {
    let heavy = kind == 2;
    let base = if heavy { 2000 } else { 1000 };
    let size = if heavy {
        "x: 5 y: 5 w: 48 h: 40"
    } else {
        "x: 6 y: 14 w: 36 h: 20"
    };
    let hit =
        format!("itr: kind: 0 {size} dvx: 4 fall: 60 vrest: 10 bdefend: 60 injury: 35 itr_end:");
    let body = format!("bdy: kind: 0 {size} bdy_end:");
    let hand = "wpoint: kind: 2 x: 24 y: 24 wpoint_end:";
    let anchor = "centerx: 24 centery: 40";
    let mut f = Frames(format!(
        "<bmp_begin>\nname: {name}\nfile(0-69): sprite\\weapon.bmp w: 48 h: 48 row: 10 col: 7\n\
         weapon_hp: 120\nweapon_drop_hurt: 25\nweapon_hit_sound: data\\021.wav\n\
         weapon_drop_sound: data\\022.wav\nweapon_broken_sound: data\\023.wav\n<bmp_end>\n\
         <weapon_strength_list>\n\
         entry: 1 normal dvx: 3 fall: 40 vrest: 10 bdefend: 16 injury: 30\n\
         entry: 2 jump dvx: 7 fall: 70 vrest: 12 bdefend: 16 injury: 35\n\
         entry: 3 run dvx: 9 fall: 70 vrest: 12 bdefend: 60 injury: 40 effect: 1\n\
         entry: 4 dash dvx: 12 dvy: -5 fall: 70 vrest: 15 bdefend: 60 injury: 50\n\
         <weapon_strength_list_end>\n"
    ));
    if heavy {
        f.run(
            0,
            5,
            "in_the_sky",
            base,
            2,
            0,
            &format!("{anchor} {body} {hit}"),
        );
        f.run(10, 17, "on_hand", 2001, 2, 10, &format!("{anchor} {hand}"));
        f.add(20, "on_ground", 2004, 1, 20, &format!("{anchor} {body}"));
        f.add(21, "bounce", 2000, 2, 20, &format!("{anchor} {body}"));
    } else {
        f.run(0, 15, "in_the_sky", base, 1, 0, &format!("{anchor} {body}"));
        f.run(
            20,
            35,
            "on_hand",
            1001,
            1,
            20,
            &format!("{anchor} {hand} itr: kind: 5 {size} itr_end:"),
        );
        f.run(
            40,
            55,
            "throwing",
            1002,
            1,
            40,
            &format!("{anchor} {body} {hit}"),
        );
        f.add(60, "on_ground", 1003, 1, 61, &format!("{anchor} {body}"));
        f.run(
            61,
            64,
            "on_ground",
            1004,
            3,
            64,
            &format!("{anchor} {body}"),
        );
        f.run(
            70,
            72,
            "just_on_ground",
            1003,
            2,
            60,
            &format!("{anchor} {body}"),
        );
    }
    f.0
}

fn projectile(name: &str, state: u32, steering: u32, effect: u32) -> String {
    let anchor = "centerx: 24 centery: 24";
    let body = "bdy: kind: 0 x: 6 y: 6 w: 36 h: 36 bdy_end:";
    let hit = format!(
        "itr: kind: 0 x: 6 y: 6 w: 40 h: 36 dvx: 8 fall: 70 vrest: 20 bdefend: 16 injury: 40 effect: {effect} itr_end:"
    );
    let mut f = Frames(format!(
        "<bmp_begin>\nname: {name}\nfile(0-69): sprite\\ball.bmp w: 48 h: 48 row: 10 col: 7\n\
         weapon_hit_sound: data\\031.wav\nweapon_drop_sound: data\\032.wav\n<bmp_end>\n"
    ));
    f.run(
        0,
        3,
        "flying",
        state,
        2,
        0,
        &format!("{anchor} {body} {hit} hit_a: 8 hit_d: 10 hit_Fa: {steering}"),
    );
    f.run(5, 7, "fading", state, 2, 1000, anchor);
    f.run(10, 13, "hitting", 3001, 2, 1000, anchor);
    f.run(20, 23, "hit", 3002, 2, 1000, anchor);
    f.run(
        30,
        33,
        "rebounding",
        3003,
        2,
        0,
        &format!("{anchor} {body} {hit}"),
    );
    // Frames where the engine starts trails, landings and the parts of a larger effect. They end by
    // themselves and do not steer, or every trail would leave trails of its own.
    f.run(40, 43, "trail", 3000, 2, 1000, anchor);
    f.run(50, 55, "flame", 3000, 2, 1000, &format!("{anchor} {hit}"));
    f.run(60, 63, "landing", 3000, 2, 1000, &format!("{anchor} {hit}"));
    f.run(
        81,
        84,
        "falling",
        3000,
        2,
        1000,
        &format!("{anchor} {hit} dvy: 9"),
    );
    for first in [100, 109, 150] {
        f.run(
            first,
            first + 3,
            "column",
            3000,
            2,
            1000,
            &format!("{anchor} {hit}"),
        );
    }
    f.0
}

fn criminal() -> String {
    let mut f = Frames(String::from(
        "<bmp_begin>\nname: Criminal\nfile(0-69): sprite\\fighter.bmp w: 79 h: 79 row: 10 col: 7\n<bmp_end>\n",
    ));
    let stand = format!("centerx: 39 centery: 79 {BODY}");
    f.run(0, 3, "standing", 0, 5, 0, &stand);
    f.run(180, 191, "falling", 12, 3, 0, &stand);
    f.run(200, 206, "stuck", 15, 5, 0, &stand);
    f.run(212, 215, "airborne", 4, 2, 0, &stand);
    f.run(220, 231, "injured", 11, 2, 0, &stand);
    f.0
}

/// Shards and visual effects, which the engine spawns at hard-coded frame numbers.
fn looping_effects(name: &str, frames: u32) -> String {
    let mut f = Frames(format!(
        "<bmp_begin>\nname: {name}\nfile(0-69): sprite\\ball.bmp w: 48 h: 48 row: 10 col: 7\n<bmp_end>\n"
    ));
    for id in 0..frames {
        let next = if id % 4 == 3 { 1000 } else { id + 1 };
        f.add(
            id,
            "effect",
            9998 * u32::from(id % 40 == 39),
            3,
            next,
            "centerx: 24 centery: 40",
        );
    }
    f.0
}

/// Seven arenas of different size. Arena 0 has every kind of layer for the rendering scenes.
fn background(id: u32) -> String {
    let width = 2400 - 200 * id;
    let mut text = format!(
        "name: Arena_{id}\nwidth: {width}\nzboundary: {} {}\nshadow: bg\\shadow.bmp\nshadowsize: 37 9\n",
        330 + 5 * id,
        470 + 5 * id
    );
    text.push_str(
        "layer: rect32: 3166320\n transparency: 0 width: 800 x: 0 y: 0 height: 230\nlayer_end\n\
         layer: bg\\hills.bmp\n transparency: 1 width: 1200 x: 0 y: 160\nlayer_end\n\
         layer: bg\\lamp.bmp\n transparency: 1 width: 1500 x: 120 y: 190 loop: 230 cc: 8 c1: 0 c2: 3\nlayer_end\n\
         layer: rect: 21162\n transparency: 0 width: 2400 x: 0 y: 230 height: 320\nlayer_end\n\
         layer: bg\\tile.bmp\n transparency: 0 width: 2400 x: 0 y: 300 loop: 160\nlayer_end\n\
         layer: bg\\missing.bmp\n transparency: 0 width: 2400 x: 0 y: 0\nlayer_end\n",
    );
    text
}

/// Writes a 24-bit bitmap whose pixels come from `color(x, y)`.
fn write_bmp(vfs: &mut MemoryVfs, path: &str, w: u32, h: u32, color: impl Fn(u32, u32) -> [u8; 3]) {
    let rgba: Vec<u8> = (0..h)
        .flat_map(|y| (0..w).map(move |x| (x, y)))
        .flat_map(|(x, y)| {
            let [r, g, b] = color(x, y);
            [r, g, b, 255]
        })
        .collect();
    let bmp = encode_bmp_24bpp_dims(w, h, &rgba).expect("bitmap size matches its pixels");
    vfs.write_file(path, bmp);
}

/// A sheet of round, asymmetric figures on the black colour key. The cells are separated by the
/// usual one-pixel gutter, and the curved outline gives edge smoothing plenty to work on.
fn write_sheet(vfs: &mut MemoryVfs, path: &str, cell: u32, tint: u32) {
    let pitch = cell + 1;
    write_bmp(
        vfs,
        path,
        SHEET_COLUMNS * pitch,
        SHEET_ROWS * pitch,
        |x, y| {
            let index = (y / pitch) * SHEET_COLUMNS + x / pitch;
            let (px, py) = ((x % pitch) as i32, (y % pitch) as i32);
            let c = cell as i32;
            if px == c || py == c {
                return [0, 0, 0];
            }
            let (dx, dy) = (px - c / 2, py - c / 2);
            let radius = c * 2 / 5 - (index % 7) as i32;
            let inside = dx * dx + dy * dy < radius * radius;
            // An arm on the right shows which way the figure faces.
            let arm = dx > 0 && dy.abs() < 4 && px < c - 4;
            // Near-black must survive the colour key.
            let eye = (dx - 8).abs() < 3 && (dy + 8).abs() < 3;
            match (inside, arm, eye) {
                (true, _, true) => [4, 4, 4],
                (true, ..) => [
                    (40 + index * 3 + tint) as u8,
                    (200 - index * 2) as u8,
                    (px * 3) as u8,
                ],
                (false, true, _) => [250, (py * 5) as u8, (60 + tint) as u8],
                _ => [0, 0, 0],
            }
        },
    );
}

fn write_bitmaps(vfs: &mut MemoryVfs) {
    write_sheet(vfs, "sprite/fighter.bmp", CELL, 0);
    write_sheet(vfs, "sprite/weapon.bmp", 48, 30);
    write_sheet(vfs, "sprite/ball.bmp", 48, 55);
    let gradient = |x: u32, y: u32| [(x * 5) as u8, (y * 5) as u8, ((x ^ y) * 4) as u8];
    write_bmp(vfs, "sprite/face.bmp", 120, 120, gradient);
    write_bmp(vfs, "sprite/small.bmp", 40, 45, gradient);
    write_bmp(vfs, "bg/shadow.bmp", 37, 9, |x, y| {
        let (dx, dy) = (x as i32 - 18, (y as i32 - 4) * 4);
        if dx * dx + dy * dy < 18 * 18 {
            [8, 8, 8]
        } else {
            [0, 0, 0]
        }
    });
    write_bmp(vfs, "bg/hills.bmp", 700, 80, |x, y| {
        let ridge = 40 + (x % 200).abs_diff(100) / 3;
        if y > ridge {
            [30, (90 + y) as u8, 50]
        } else {
            [0, 0, 0]
        }
    });
    write_bmp(vfs, "bg/lamp.bmp", 20, 60, |x, y| {
        if x.abs_diff(10) + y / 8 < 8 {
            [250, 220, (y * 3) as u8]
        } else {
            [0, 0, 0]
        }
    });
    // The border quantises to the RGB565 value of the `rect:` layer, which triggers ground blending.
    write_bmp(vfs, "bg/tile.bmp", 160, 90, |x, y| {
        if x == 0 || y == 0 || x == 159 || y == 89 {
            [84, 85, 82]
        } else {
            [70, (80 + x / 8) as u8, 66]
        }
    });
    write_bmp(vfs, "data/ui/frame.bmp", 198, 54, |x, y| {
        if x == 0 || y == 0 || x == 197 || y == 53 {
            [100, 130, 190]
        } else {
            [18, 28, 72]
        }
    });
    write_bmp(vfs, "data/ui/bars.bmp", 124, 50, |x, y| match y / 10 {
        0 => [20, 70, (130 + x) as u8],
        1 => [10, 20, 60],
        2 => [(130 + x) as u8, 20, 20],
        3 => [90, 10, 10],
        _ => [250, 160, 160],
    });
    write_bmp(vfs, "data/ui/spark.bmp", 510, 260, |x, y| {
        if (x + 2 * y) % 17 < 5 {
            [250, 240, (x / 2) as u8]
        } else {
            [0, 0, 0]
        }
    });
    write_bmp(vfs, "data/ui/ending.bmp", 419, 552, gradient);
}
