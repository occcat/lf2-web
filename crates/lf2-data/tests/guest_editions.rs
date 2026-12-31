//! Loading one edition with the objects of others.
//!
//! Most of it runs on made-up data. What needs `dist/` is ignored, see `dist_parity.rs`.

use lf2_core::{
    Edition, FileIdx, MemoryVfs, ObjectKey, GUEST_ID_SPAN, LOUIS_DAT, MAX_FILES, MAX_SOUND_SLOTS,
    RANDOM_ROSTER_ID, TYPE_ATTACK, TYPE_CHARACTER, TYPE_LIGHT_WEAPON,
};
use lf2_data::{
    encrypt_dat, guest_path, home_path, AssetDb, DataError, FileDef, FrameDef, PrewarmSeeds,
    PrewarmSet,
};
use lf2_lua::LuaSandbox;
use lf2_testkit::dist::{edition_db_from_vfs, DistDir, DATA_EXTENSIONS};
use std::collections::BTreeSet;

/// An object of a made-up edition: its number there, its type, the name of its file and the text of
/// that file.
type Object<'a> = (i32, u32, &'a str, &'a str);

const HERO: &str = r"<bmp_begin>
name: Hero
head: sprite\sys\hero_f.bmp
small: sprite\sys\hero_s.bmp
file(0-69): sprite\sys\hero_0.bmp w: 79 h: 79 row: 10 col: 7
file(70-139): sprite\sys\hero_1.bmp w: 79 h: 79 row: 10 col: 7
<bmp_end>
<frame> 0 standing pic: 0 state: 0 wait: 5 next: 0 sound: data\001.wav
opoint: kind: 1 x: 1 y: 1 action: 0 dvx: 0 dvy: 0 oid: 200 facing: 0 opoint_end:
<frame_end>
<frame> 1 turning pic: 0 state: 8007 wait: 1 next: 0 <frame_end>
";
const FRIEND: &str = "<bmp_begin>\nname: Friend\n<bmp_end>\n\
                      <frame> 0 standing pic: 0 state: 0 wait: 5 next: 0 <frame_end>\n";
const BALL: &str = r"<bmp_begin>
file(0-9): sprite\sys\ball.bmp w: 81 h: 82 row: 5 col: 2
weapon_hit_sound: data\002.wav
<bmp_end>
<frame> 0 flying pic: 0 state: 3000 wait: 1 next: 0 sound: data\001.wav <frame_end>
";
const CAST: [Object; 3] = [
    (LOUIS_DAT as i32, TYPE_CHARACTER, "hero", HERO),
    (7, TYPE_CHARACTER, "friend", FRIEND),
    (200, TYPE_ATTACK, "ball", BALL),
];

/// Writes an edition with an arena and a stage. `root` is empty for the one being played.
fn write_edition(vfs: &mut MemoryVfs, root: &str, objects: &[Object]) {
    let mut list = String::from("<object>\n");
    for (id, obj_type, name, text) in objects {
        list += &format!("id: {id} type: {obj_type} file: data\\{name}.dat\n");
        write(vfs, &format!("{root}data/{name}.dat"), text);
    }
    list += "<object_end>\n<background>\nid: 1 file: bg\\arena.dat\n<background_end>\n";
    write(vfs, &format!("{root}data/data.txt"), &list);
    let arena = "name: Arena\nwidth: 2400\nzboundary: 350 500\n";
    write(vfs, &format!("{root}bg/arena.dat"), arena);
    write(
        vfs,
        &format!("{root}data/stage.dat"),
        "<stage> id: 0 <stage_end>\n",
    );
}

fn write(vfs: &mut MemoryVfs, path: &str, text: &str) {
    let bytes = text.as_bytes();
    let secret = path.ends_with(".dat");
    vfs.write_file(
        path,
        if secret {
            encrypt_dat(bytes)
        } else {
            bytes.into()
        },
    );
}

fn load(edition: Edition, vfs: &MemoryVfs, guests: &[Edition]) -> Result<AssetDb, DataError> {
    let stages = Some("data/stage.dat");
    AssetDb::load_from_vfs_with_guests(edition, vfs, "data/data.txt", stages, guests)
}

/// Three editions with the same cast.
fn three_editions() -> MemoryVfs {
    let mut vfs = MemoryVfs::new();
    write_edition(&mut vfs, "", &CAST);
    write_edition(&mut vfs, "guest/ntsd/", &CAST);
    write_edition(&mut vfs, "guest/vanilla/", &CAST);
    vfs
}

fn ids_of(frame: &FrameDef, file: &FileDef) -> BTreeSet<u32> {
    let by_rule = frame.ids_by_rule(file.obj_type);
    frame.opoint_id().into_iter().chain(by_rule).collect()
}

#[test]
fn guests_come_after_the_host_with_their_own_numbers_and_files() {
    let vfs = three_editions();
    let guests = [Edition::Ntsd, Edition::Vanilla];
    let db = load(Edition::Kate3, &vfs, &guests).unwrap();
    let ids: Vec<u32> = db.files.iter().map(|file| file.id).collect();
    let expected = [
        6, 7, 200, 100_006, 100_007, 100_200, 200_006, 200_007, 200_200,
    ];
    assert_eq!(ids, expected);
    let guests: Vec<Edition> = db.guests.iter().map(|guest| guest.edition).collect();
    assert_eq!(guests, [Edition::Ntsd, Edition::Vanilla]);
    assert_eq!((db.traits.len(), db.file_id_map.len()), (9, 9));

    let keys = |n| db.object_key(FileIdx(n)).unwrap().to_string();
    assert_eq!([0, 3, 6].map(keys), ["ver3:6", "ntsd:6", "vanilla:6"]);
    for n in 0..9 {
        let key = db.object_key(FileIdx(n)).unwrap();
        assert_eq!(db.file_idx_by_key(key), Some(FileIdx(n)));
    }

    let hero = &db.files[0];
    assert_eq!(hero.source_path, r"data\hero.dat");
    assert_eq!(hero.sheets[1].path, r"sprite\sys\hero_1.bmp");
    let hero = &db.files[3];
    assert_eq!(hero.source_path, "guest/ntsd/data/hero.dat");
    assert_eq!(hero.head, "guest/ntsd/sprite/sys/hero_f.bmp");
    assert_eq!(hero.small, "guest/ntsd/sprite/sys/hero_s.bmp");
    assert_eq!(hero.sheets[0].path, "guest/ntsd/sprite/sys/hero_0.bmp");
    assert_eq!(hero.sheets[1].path, "guest/ntsd/sprite/sys/hero_1.bmp");
    assert_eq!(
        db.files[8].sheets[0].path,
        "guest/vanilla/sprite/sys/ball.bmp"
    );
    // Nobody has drawn a face for this one.
    assert_eq!((&*db.files[4].head, &*db.files[4].small), ("none", "none"));

    // The same path is another sound in another edition.
    let hero_and_ball = |hero: usize| {
        let ball = &db.files[hero + 2];
        let frames = [&db.files[hero], ball].map(|file| file.frames.get(0).unwrap().sound_id);
        assert_eq!(frames[0], frames[1]);
        [frames[0], ball.weapon_hit_sound_id].map(|id| db.sound_path(id).unwrap())
    };
    assert_eq!(hero_and_ball(0), ["data/001.wav", "data/002.wav"]);
    let ntsd = ["guest/ntsd/data/001.wav", "guest/ntsd/data/002.wav"];
    assert_eq!(hero_and_ball(3), ntsd);
    let vanilla = ["guest/vanilla/data/001.wav", "guest/vanilla/data/002.wav"];
    assert_eq!(hero_and_ball(6), vanilla);
    for paths in [ntsd, vanilla] {
        assert_eq!(paths.map(home_path), ["data/001.wav", "data/002.wav"]);
    }
    assert_eq!(home_path("data/guest/001.wav"), "data/guest/001.wav");
    assert_eq!(db.sound_paths.len(), 6);

    // Only the edition being played has arenas and stages.
    assert_eq!((db.backgrounds.len(), db.stages.stage_count()), (1, 1));
}

#[test]
fn what_a_file_says_leads_to_its_own_edition() {
    let vfs = three_editions();
    let db = load(Edition::Kate3, &vfs, &[Edition::Ntsd, Edition::Vanilla]).unwrap();
    for hero in [0, 3, 6] {
        let file = &db.files[hero as usize];
        let [spawns, turns_into] = [0, 1].map(|n| ids_of(file.frames.get(n).unwrap(), file));
        assert_eq!((spawns, turns_into), ([200].into(), [7].into()));
        assert_eq!(db.resolve_ref(FileIdx(hero), 200), Some(FileIdx(hero + 2)));
        assert_eq!(db.resolve_ref(FileIdx(hero), 7), Some(FileIdx(hero + 1)));
    }
    // Louis has 300 of life or less before he puts off his armour, but nobody of NTSD is Louis.
    let gate = |hero: usize| db.traits[hero].transform_policy.dja_hp_gate;
    assert_eq!(
        [0, 3, 6].map(gate),
        [Some((300, 178)), None, Some((300, 178))]
    );
}

/// Rudolf of Kate's editions gets stuck in a frame that is missing, and an explosive tag of NTSD
/// cannot be seen from behind. The numbers mean something else in the other edition.
#[test]
fn a_guest_is_corrected_the_way_it_is_at_home() {
    let rudolf = "<frame> 360 a next: 361 <frame_end>\n<frame> 362 b next: 999 <frame_end>\n";
    let tag = "<frame> 35 held pic: 35 <frame_end>\n";
    let cast = [
        (5, TYPE_CHARACTER, "rudolf", rudolf),
        (100, TYPE_LIGHT_WEAPON, "tag", tag),
    ];
    let mut vfs = MemoryVfs::new();
    for root in ["", "guest/ntsd/", "guest/ver3/"] {
        write_edition(&mut vfs, root, &cast);
    }
    for (host, guest) in [
        (Edition::Kate3, Edition::Ntsd),
        (Edition::Ntsd, Edition::Kate3),
    ] {
        let db = load(host, &vfs, &[guest]).unwrap();
        for (edition, goes_on, is_seen) in
            [(Edition::Kate3, 362, false), (Edition::Ntsd, 361, true)]
        {
            let file = |id| {
                db.file(db.file_idx_by_key(ObjectKey { edition, id }).unwrap())
                    .unwrap()
            };
            assert_eq!(
                file(5).frames.get(360).unwrap().next,
                goes_on,
                "{host:?} {edition:?}"
            );
            assert_eq!(
                file(100).frames.is_present(36),
                is_seen,
                "{host:?} {edition:?}"
            );
        }
    }
}

#[test]
fn an_edition_is_the_same_with_and_without_guests() {
    let vfs = three_editions();
    let mut alone = MemoryVfs::new();
    write_edition(&mut alone, "", &CAST);
    let alone = edition_db_from_vfs(Edition::Kate3, &alone);
    assert!(alone.guests.is_empty());

    // Files of guests that do not take part are only files.
    let without = load(Edition::Kate3, &vfs, &[]).unwrap();
    let with = load(Edition::Kate3, &vfs, &[Edition::Ntsd]).unwrap();
    for (db, guests) in [(&without, 0), (&with, 1)] {
        assert_eq!(db.files.len(), 3 * (1 + guests));
        assert_eq!(db.files[..3], alone.files);
        assert_eq!(db.traits[..3], alone.traits);
        assert_eq!(db.sound_paths[..2], alone.sound_paths);
        assert_eq!(db.backgrounds, alone.backgrounds);
        assert_eq!(db.stages, alone.stages);
        assert_eq!(db.roster[..3], alone.roster);
        let same = guests == 0;
        assert_eq!(db.gameplay_digest == alone.gameplay_digest, same);
        assert_eq!(db.data_crc == alone.data_crc, same);
    }
}

#[test]
fn the_gameplay_digest_counts_which_guests_there_are_and_their_objects() {
    let mut vfs = three_editions();
    write_edition(&mut vfs, "guest/ver1/", &CAST);
    let digest = |vfs: &MemoryVfs, guests: &[Edition]| {
        load(Edition::Kate3, vfs, guests).unwrap().gameplay_digest
    };
    let (ntsd, vanilla) = (Edition::Ntsd, Edition::Vanilla);
    // The data is the same, but not the rules or the numbers.
    let line_ups: [&[Edition]; 6] = [
        &[],
        &[ntsd],
        &[vanilla],
        &[Edition::Kate1],
        &[ntsd, vanilla],
        &[vanilla, ntsd],
    ];
    let digests: BTreeSet<u32> = line_ups.map(|guests| digest(&vfs, guests)).into();
    assert_eq!(digests.len(), line_ups.len());

    let before = digest(&vfs, &[ntsd]);
    for (path, text, counts) in [
        ("guest/ntsd/data/ball.dat", BALL, true),
        ("guest/vanilla/data/ball.dat", BALL, false),
        ("guest/ntsd/bg/arena.dat", "name: Arena\n", false),
        ("guest/ntsd/data/stage.dat", "", false),
        ("guest/ntsd/sprite/sys/ball.bmp", "a picture", false),
    ] {
        write(&mut vfs, path, &format!("{text}\n"));
        assert_eq!(digest(&vfs, &[ntsd]) != before, counts, "{path}");
        write(&mut vfs, path, text);
    }
}

#[test]
fn a_guest_that_cannot_take_part_is_refused() {
    let vfs = three_editions();
    let refused = |vfs: &MemoryVfs, guests: &[Edition]| {
        load(Edition::Kate3, vfs, guests).expect_err("should be refused")
    };
    for guests in [&[Edition::Kate3][..], &[Edition::Ntsd, Edition::Ntsd]] {
        assert!(matches!(refused(&vfs, guests), DataError::Guest(_)));
    }
    let absent = DataError::NotFound("guest/ver1/data/data.txt".into());
    assert_eq!(refused(&vfs, &[Edition::Kate1]), absent);

    // Its numbers have to fit in between those of the others.
    for id in [GUEST_ID_SPAN as i32, -1] {
        let mut vfs = three_editions();
        let far = [(id, TYPE_CHARACTER, "far", FRIEND)];
        write_edition(&mut vfs, "guest/ntsd/", &far);
        assert!(matches!(
            refused(&vfs, &[Edition::Ntsd]),
            DataError::Guest(_)
        ));
        write_edition(&mut vfs, "guest/ntsd/", &CAST);
        write_edition(&mut vfs, "", &far);
        assert!(matches!(
            refused(&vfs, &[Edition::Ntsd]),
            DataError::Guest(_)
        ));
        assert!(load(Edition::Kate3, &vfs, &[]).is_ok());
    }
}

#[test]
fn the_roster_goes_on_with_the_fighters_of_the_guests() {
    let unfinished = FRIEND.replace("next: 0", "next: 1000");
    let nameless = FRIEND.replace("Friend", "none");
    let cast = [
        (39, TYPE_CHARACTER, "helper", FRIEND),
        (38, TYPE_CHARACTER, "villain", HERO),
        (40, TYPE_CHARACTER, "unfinished", &unfinished),
        (99, TYPE_CHARACTER, "special", &nameless),
        (1, TYPE_CHARACTER, "hero", HERO),
        (200, TYPE_ATTACK, "ball", BALL),
    ];
    let mut vfs = MemoryVfs::new();
    for root in ["", "guest/ntsd/", "guest/ver3/"] {
        write_edition(&mut vfs, root, &cast);
    }
    let roster = |edition, guest| {
        let db = load(edition, &vfs, &[guest]).unwrap();
        let keys = db.roster.iter().map(|entry| match db.roster_key(entry) {
            Some(key) => key.to_string(),
            None => entry.name.clone(),
        });
        let candidates = db.tournament_candidates().into_iter();
        let candidates = candidates.map(|entry| db.roster_key(entry).unwrap().to_string());
        (keys.collect::<Vec<_>>(), candidates.collect::<Vec<_>>())
    };
    // 39 is a helper in NTSD, and only there. 99 is never drawn for a tournament.
    let (keys, candidates) = roster(Edition::Kate3, Edition::Ntsd);
    let all = "Random ver3:1 ver3:39 ver3:38 ver3:99 ntsd:1 ntsd:38 ntsd:99";
    assert_eq!(keys.join(" "), all);
    assert_eq!(
        candidates.join(" "),
        "ver3:1 ver3:39 ver3:38 ntsd:1 ntsd:38"
    );
    let (keys, candidates) = roster(Edition::Ntsd, Edition::Kate3);
    let all = "Random ntsd:1 ntsd:38 ntsd:99 ver3:1 ver3:39 ver3:38 ver3:99";
    assert_eq!(keys.join(" "), all);
    assert_eq!(
        candidates.join(" "),
        "ntsd:1 ntsd:38 ver3:1 ver3:39 ver3:38"
    );

    let db = load(Edition::Kate3, &vfs, &[Edition::Ntsd]).unwrap();
    assert_eq!(db.roster[0].id, RANDOM_ROSTER_ID);
    let hero = &db.roster[5];
    assert_eq!((hero.id, &*hero.name), (100_001, "Hero"));
    assert_eq!(hero.dat_file, "guest/ntsd/data/hero.dat");
    assert_eq!(hero.head_f, "guest/ntsd/sprite/sys/hero_f.bmp");
    assert_eq!(hero.head_s, "guest/ntsd/sprite/sys/hero_s.bmp");
    assert_eq!(db.roster[7].name, "ID_99");
}

#[test]
fn every_edition_has_the_limits_of_the_original_to_itself() {
    let extra = 3;
    let names: Vec<String> = (0..MAX_FILES + extra).map(|n| format!("o{n}")).collect();
    let long = "x".repeat(60);
    let texts: Vec<String> = (0..names.len())
        .map(|n| format!("<frame> 0 a sound: data\\{n}.wav <frame_end>\n"))
        .collect();
    let mut objects: Vec<Object> = names
        .iter()
        .zip(&texts)
        .enumerate()
        .map(|(n, (name, text))| (n as i32 + 1, TYPE_ATTACK, name.as_str(), text.as_str()))
        .collect();
    // One more sound than there are slots, and one with a path that is too long.
    let several = format!(
        "<frame> 0 a sound: data\\0.wav <frame_end>\n<frame> 1 b sound: data\\more.wav <frame_end>\n\
         <frame> 2 c sound: data\\{long}.wav <frame_end>\n"
    );
    objects[MAX_FILES - 1].3 = &several;
    let mut vfs = MemoryVfs::new();
    write_edition(&mut vfs, "", &objects);
    write_edition(&mut vfs, "guest/ntsd/", &objects);
    let alone = load(Edition::Vanilla, &vfs, &[]).unwrap();
    let db = load(Edition::Vanilla, &vfs, &[Edition::Ntsd]).unwrap();
    assert_eq!(alone.files.len(), MAX_FILES);
    assert_eq!(alone.sound_paths.len(), MAX_SOUND_SLOTS);
    assert_eq!(db.files.len(), 2 * MAX_FILES);
    assert_eq!(db.files[..MAX_FILES], alone.files);
    assert_eq!(db.sound_paths[..MAX_SOUND_SLOTS], alone.sound_paths);

    let sound = |file: usize, frame| db.files[file].frames.get(frame).unwrap().sound_id;
    let path = |file, frame| db.sound_path(sound(file, frame)).unwrap_or_default();
    let last = MAX_FILES - 1;
    assert_eq!(path(last - 1, 0), format!("data/{}.wav", last - 1));
    assert_eq!(path(last, 0), "data/0.wav");
    assert_eq!(path(last, 1), "data/more.wav");
    // The next one has a number but no slot, here and with the original.
    assert_eq!(sound(last, 2), MAX_SOUND_SLOTS as i32);
    assert_eq!(path(last, 2), "", "not one of the guest's");
    let root = "guest/ntsd/data";
    assert_eq!(path(MAX_FILES, 0), format!("{root}/0.wav"));
    assert_eq!(
        path(MAX_FILES + last - 1, 0),
        format!("{root}/{}.wav", last - 1)
    );
    assert_eq!(path(MAX_FILES + last, 0), format!("{root}/0.wav"));
    assert_eq!(path(MAX_FILES + last, 1), format!("{root}/more.wav"));
}

#[test]
fn scripts_join_after_the_guests() {
    let long = format!("data/{}.wav", "x".repeat(54));
    let [hero, ball] = [HERO, BALL].map(|text| text.replace(r"data\001.wav", &long));
    let mut vfs = MemoryVfs::new();
    write_edition(&mut vfs, "", &CAST);
    let mut cast = CAST;
    (cast[0].3, cast[2].3) = (&hero, &ball);
    write_edition(&mut vfs, "guest/ntsd/", &cast);
    let mut db = load(Edition::Kate3, &vfs, &[Edition::Ntsd]).unwrap();
    let before = db.clone();
    let heard = format!("guest/ntsd/{long}");
    assert!(heard.len() > 64, "longer than the original can remember");
    for n in [3, 5] {
        let sound = before.files[n].frames.get(0).unwrap().sound_id;
        assert_eq!(before.sound_path(sound), Some(&*heard));
    }
    let same = before.sound_paths.iter().filter(|path| **path == heard);
    assert_eq!(same.count(), 1);

    let mut sandbox = LuaSandbox::default();
    let script = r#"
        lf2.register_character({
          id = "newcomer", name = "Newcomer",
          frames = {
            [0] = { pic = 0, state = 0, wait = 5, next = 0, sound = "data/new.wav",
                    opoint = { kind = 1, x = 0, y = 0, oid = "100200" } },
            [1] = { pic = 0, state = 0, wait = 5, next = 0, sound = "data/001.wav" },
          }
        })"#;
    sandbox.load_script("newcomer.lua", script).unwrap();
    assert_eq!(db.sync_from_lua_sandbox(&sandbox), 1);

    assert_eq!(db.files[..6], before.files);
    assert_eq!(
        db.sound_paths[..before.sound_paths.len()],
        before.sound_paths
    );
    let newcomer = FileIdx(6);
    let file = db.file(newcomer).unwrap();
    assert_eq!((file.id, file.guest), (10_000, None));
    assert_eq!(db.home_edition(newcomer), Edition::Kate3);
    let sound = |n| db.sound_path(file.frames.get(n).unwrap().sound_id);
    assert_eq!(sound(0), Some("data/new.wav"));
    assert_eq!(sound(1), Some("data/001.wav"));
    // A script says which object it means by the number that is unique.
    let oid = file.frames.get(0).unwrap().opoint_id().unwrap();
    assert_eq!(db.resolve_ref(newcomer, oid), Some(FileIdx(5)));
    assert_eq!(db.roster.last().unwrap().id, 10_000);
}

#[test]
fn a_script_gets_none_of_the_numbers_of_guests() {
    let vfs = three_editions();
    let script = |id: u32| {
        format!(
            r#"lf2.register_character({{ id = {id}, name = "Newcomer",
                 frames = {{ [0] = {{ pic = 0, state = 0, wait = 5, next = 0 }} }} }})"#
        )
    };
    for guests in [&[][..], &[Edition::Ntsd]] {
        let before = load(Edition::Kate3, &vfs, guests).unwrap();
        // The first two would be numbers 1 and 7, the second of them that of a friend from abroad.
        for id in [1, 7, GUEST_ID_SPAN].map(|id| GUEST_ID_SPAN + id) {
            let mut sandbox = LuaSandbox::default();
            sandbox.load_script("late.lua", &script(id)).unwrap();
            let mut db = before.clone();
            assert_eq!(db.sync_from_lua_sandbox(&sandbox), 0, "{id}");
            assert_eq!(db.files, before.files);
            assert_eq!(db.roster.len(), before.roster.len());
            assert_eq!(db.lua_entity_ids, before.lua_entity_ids);
            let guest = (id == GUEST_ID_SPAN + 7 && !guests.is_empty()).then_some(id);
            assert_eq!(db.resolve_entity_numeric_id(&id.to_string()), guest);
        }

        // Below them it may still have any, also one that is taken.
        for (id, more) in [(GUEST_ID_SPAN - 1, 1), (7, 0)] {
            let mut sandbox = LuaSandbox::default();
            sandbox.load_script("late.lua", &script(id)).unwrap();
            let mut db = before.clone();
            assert_eq!(db.sync_from_lua_sandbox(&sandbox), 1, "{id}");
            assert_eq!(db.files.len(), before.files.len() + more);
            assert_eq!(db.file_by_id(id).unwrap().1.name, "Newcomer");
        }
    }
}

/// `gameplay_digest` and `data_crc` of the editions before there were guests, at 82e6c34. Two
/// builds with the same rules compare them before they play together.
const WITHOUT_GUESTS: [(Edition, u32, i32); 5] = [
    (Edition::Vanilla, 3_922_873_960, 12_239_862),
    (Edition::Kate1, 1_124_912_687, 22_014_546),
    (Edition::Kate2, 2_711_018_732, 23_655_815),
    (Edition::Kate3, 1_504_595_404, 23_920_102),
    (Edition::Ntsd, 866_174_567, 31_424_861),
];

#[test]
#[ignore = "requires local dist/manifests/ real game assets"]
fn without_guests_the_real_data_counts_as_before() {
    let dist = DistDir::locate();
    for (edition, digest, crc) in WITHOUT_GUESTS {
        let db = dist.load_edition_db(edition);
        let found = (db.gameplay_digest, db.data_crc);
        assert_eq!(found, (digest, crc), "{}", edition.as_str());
    }
}

/// Every pair of editions, so also Kate's fighters with NTSD as the host.
#[test]
#[ignore = "requires local dist/manifests/ real game assets"]
fn real_editions_take_in_every_other_one_unchanged() {
    let dist = DistDir::locate();
    let editions = Edition::ALL.map(|edition| {
        let vfs = dist.load_vfs(edition, DATA_EXTENSIONS);
        let db = edition_db_from_vfs(edition, &vfs);
        (edition, vfs, db)
    });
    for (host, host_vfs, own) in &editions {
        for (guest, guest_vfs, home) in &editions {
            if host == guest {
                continue;
            }
            let mut vfs = host_vfs.clone();
            for (path, bytes) in guest_vfs.iter() {
                vfs.write_file(&guest_path(*guest, path), bytes);
            }
            let db = load(*host, &vfs, &[*guest]).unwrap();
            check_guest(
                &db,
                own,
                home,
                &format!("{} in {}", guest.as_str(), host.as_str()),
            );
        }
    }
}

/// What the frames of a file and the rules for it name.
fn all_ids(db: &AssetDb, idx: FileIdx) -> BTreeSet<u32> {
    let file = db.file(idx).unwrap();
    let frames = file.frames.frames.iter();
    let mut ids: BTreeSet<u32> = frames.flat_map(|frame| ids_of(frame, file)).collect();
    let traits = db.traits(idx).unwrap();
    let debris = traits.shatter_debris.as_ref();
    ids.extend(debris.map(|debris| debris.debris_file_id));
    ids.extend(
        traits
            .energy_convert
            .converts_energy_balls_to
            .map(|to| to.0),
    );
    ids.extend(traits.transform_policy.revert_on_round_end_to);
    let fusion = traits.partner_fusion.as_ref();
    ids.extend(
        fusion
            .into_iter()
            .flat_map(|f| [f.partner_file_id, f.result_file_id]),
    );
    ids
}

/// `own` is the host alone, `home` the guest where it is the host.
fn check_guest(db: &AssetDb, own: &AssetDb, home: &AssetDb, pair: &str) {
    let first = own.files.len();
    assert_eq!(home.files.len(), home.manifest.objects.len(), "{pair}");
    assert_eq!(db.files.len(), first + home.files.len(), "{pair}");
    assert!(db.files[..first] == own.files, "{pair}");
    assert!(db.traits[..first] == own.traits, "{pair}");
    assert!(db.traits[first..] == home.traits, "{pair}");
    assert!(db.backgrounds == own.backgrounds && db.stages == own.stages);
    assert_ne!(db.gameplay_digest, own.gameplay_digest, "{pair}");

    let place = |path: &str| match path {
        "" | "none" => path.to_owned(),
        _ => guest_path(home.edition, path),
    };
    let sounds = home.sound_paths.iter().map(|path| place(path));
    let sounds: Vec<String> = own.sound_paths.iter().cloned().chain(sounds).collect();
    assert_eq!(db.sound_paths, sounds, "{pair}");

    let there = |idx: FileIdx| FileIdx(idx.0 + first as u16);
    for (n, file) in (0..).map(FileIdx).zip(&home.files) {
        let mut moved = file.clone();
        moved.id += GUEST_ID_SPAN;
        moved.guest = Some(0);
        let sheets = moved.sheets.iter_mut().map(|sheet| &mut sheet.path);
        let named = [&mut moved.source_path, &mut moved.head, &mut moved.small];
        sheets.chain(named).for_each(|path| *path = place(path));
        let heard = moved.frames.frames.iter_mut();
        let heard = heard.map(|frame| &mut frame.sound_id).chain([
            &mut moved.weapon_hit_sound_id,
            &mut moved.weapon_drop_sound_id,
            &mut moved.weapon_broken_sound_id,
        ]);
        heard
            .filter(|id| **id >= 0)
            .for_each(|id| *id += own.sound_paths.len() as i32);
        let path = &file.source_path;
        assert!(db.files[there(n).as_usize()] == moved, "{pair}: {path}");

        let edition = home.edition;
        let key = ObjectKey {
            edition,
            id: file.id,
        };
        assert_eq!(db.object_key(there(n)), Some(key), "{pair}");
        assert_eq!(db.file_idx_by_key(key), Some(there(n)), "{pair}");
        assert_eq!(db.home_ruleset(there(n)), &home.ruleset, "{pair}");

        // Whatever it names is the same object as at home.
        for id in all_ids(home, n) {
            let at_home = home.file_idx_by_id(id);
            assert!(at_home.is_some(), "{pair}: {path} {id}");
            let found = db.resolve_ref(there(n), id);
            assert_eq!(found, at_home.map(there), "{pair}: {path} {id}");
        }
    }
    for n in (0..first as u16).map(FileIdx) {
        for id in all_ids(own, n) {
            assert_eq!(db.resolve_ref(n, id), own.file_idx_by_id(id), "{pair} {id}");
        }
    }

    // All it takes from the host is what every battle there needs.
    let always = PrewarmSet::compute(db, &PrewarmSeeds::default());
    for (n, _) in (0..).map(FileIdx).zip(&home.files) {
        let alone = |idx| PrewarmSeeds {
            objects: vec![(idx, 0)],
            ..Default::default()
        };
        let set = PrewarmSet::compute(db, &alone(there(n)));
        let hosts = set.files.iter().filter(|idx| idx.as_usize() < first);
        assert!(hosts.eq(&always.files), "{pair} {n:?}");
        let guests = set.files.iter().filter(|idx| idx.as_usize() >= first);
        let at_home = PrewarmSet::compute(home, &alone(n)).files;
        let at_home: BTreeSet<_> = at_home.into_iter().map(there).collect();
        assert!(guests.copied().all(|idx| at_home.contains(&idx)), "{pair}");
        assert_eq!(set.missing_ids, always.missing_ids, "{pair} {n:?}");
    }

    assert_eq!(db.roster[..own.roster.len()], own.roster, "{pair}");
    let joined = db.roster[own.roster.len()..].iter();
    let joined: Vec<_> = joined
        .map(|entry| (entry.id - GUEST_ID_SPAN, &entry.name, entry.head_f.clone()))
        .collect();
    let fighters = home.roster[1..].iter();
    let fighters: Vec<_> = fighters
        .map(|entry| (entry.id, &entry.name, place(&entry.head_f)))
        .collect();
    assert_eq!(joined, fighters, "{pair}");
}
