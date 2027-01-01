//! What a host has to load for the title screen and for each match.

mod small_edition;

use lf2_app::asset_query::{
    battle_assets, AssetGroup, AssetGroupKind, AssetLayers, BattleQuery, RoomAssets,
};
use lf2_app::Lf2App;
use lf2_core::{Edition, GUEST_ID_SPAN};
use lf2_data::{guest_path, stage_chain, AssetDb, PrewarmSeeds, PrewarmSet};
use lf2_testkit::dist::{DistDir, DATA_EXTENSIONS};
use serde_json::{json, Value};
use small_edition::{app, files, start_with};
use std::collections::BTreeSet;

fn parse(json: &str) -> Value {
    serde_json::from_str(json).expect("valid JSON")
}

#[test]
fn the_title_screen_can_do_without_what_only_matches_show() {
    let app = app();
    let layers = parse(&app.asset_layers_json());
    assert_eq!(
        layers,
        json!({
            "late": [
                "bg/hall.bmp", "bg/roof.bmp", "bg/shadow.bmp", "bg/wall.bmp",
                "data/001.wav", "data/ball.wav", "data/davis.wav",
                "data/m_1.wav", "data/m_2.wav", "data/m_3.wav",
                "data/m_4.wav", "data/m_5.wav", "data/m_6.wav",
                "data/unused.wav", "data/woody.wav",
                "sprite/ball.bmp", "sprite/davis.bmp", "sprite/davis_1.bmp",
                "sprite/stick.bmp", "sprite/unused.bmp", "sprite/unused_1.bmp",
                "sprite/woody.bmp", "sprite/woody_1.bmp",
            ],
            // One is a fixed battle sound, the other can fall from the sky in any match.
            "early": ["data/001.wav", "sprite/stick.bmp"],
        })
    );

    // Portraits, data and everything else is not in `late`, so the host loads it at first.
    let late: BTreeSet<&str> = layers["late"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    let all = files();
    let boot: Vec<&str> = (all.iter().map(|(path, _)| path.as_str()))
        .filter(|path| !late.contains(path) && !path.ends_with(".dat"))
        .collect();
    let portraits = ["davis", "woody", "unused"].map(|name| {
        [
            format!("sprite/{name}_f.bmp"),
            format!("sprite/{name}_s.bmp"),
        ]
    });
    let portraits = portraits.as_flattened();
    assert_eq!(boot[0], "data/data.txt");
    assert_eq!(
        boot[1..],
        portraits.iter().map(String::as_str).collect::<Vec<_>>()
    );
}

#[test]
fn a_match_lists_its_fighters_and_its_arena() {
    let app = app();
    let groups = parse(&app.battle_assets_json("11, 10", 0, -1, 0));
    assert_eq!(
        groups,
        json!({"groups": [
            {"kind": "object", "id": 11, "paths": [
                "sprite/davis.bmp", "sprite/davis_1.bmp", "sprite/ball.bmp",
                "data/davis.wav", "data/ball.wav",
            ]},
            // Both throw the same ball.
            {"kind": "object", "id": 10, "paths": [
                "sprite/woody.bmp", "sprite/woody_1.bmp", "data/woody.wav",
            ]},
            {"kind": "arena", "id": 0, "paths": ["bg/wall.bmp", "bg/shadow.bmp"]},
        ]})
    );
    // Fighters nobody knows, "Random" and the built-in arena need nothing.
    let unknown = parse(&app.battle_assets_json("0,77,x,,-1", 99, -1, 0));
    let arena = json!({"kind": "arena", "id": 99, "paths": []});
    assert_eq!(unknown, json!({ "groups": [arena] }));
    let no_such_stage = app.battle_assets_json("", -1, 40, 0);
    assert_eq!(no_such_stage, r#"{"groups":[]}"#);
}

#[test]
fn a_stage_lists_wave_after_wave_and_the_stages_that_follow() {
    let app = app();
    let wave = |stage: u32, wave: u32, paths: &[&str]| json!({"kind": "wave", "stage": stage, "wave": wave, "paths": paths});
    let enemies = [
        "data/m_1.wav",
        "sprite/unused.bmp",
        "sprite/unused_1.bmp",
        "data/unused.wav",
    ];
    let all = json!({"groups": [
        {"kind": "object", "id": 11, "paths": [
            "sprite/davis.bmp", "sprite/davis_1.bmp", "sprite/ball.bmp",
            "data/davis.wav", "data/ball.wav",
        ]},
        {"kind": "arena", "id": 4, "paths": ["bg/hall.bmp", "bg/shadow.bmp"]},
        wave(0, 0, &enemies),
        wave(0, 1, &["data/m_2.wav"]),
        wave(1, 0, &["data/m_3.wav"]),
        {"kind": "arena", "id": 2, "paths": ["bg/roof.bmp"]},
        wave(10, 0, &["data/m_4.wav"]),
        wave(11, 0, &[]),
        wave(20, 0, &["data/m_5.wav"]),
        // Only the jukebox of an enemy plays this one.
        {"kind": "jukebox", "paths": ["data/m_6.wav"]},
    ]});
    assert_eq!(parse(&app.battle_assets_json("11", -1, 0, 0)), all);

    let rest = parse(&app.battle_assets_json("", -1, 0, 1));
    let kinds: Vec<_> = (rest["groups"].as_array().unwrap().iter())
        .map(|g| {
            (
                g["kind"].as_str().unwrap(),
                g["stage"].as_u64(),
                g["wave"].as_u64(),
            )
        })
        .collect();
    assert_eq!(
        kinds[..3],
        [
            ("arena", None, None),
            ("wave", Some(0), Some(1)),
            ("wave", Some(1), Some(0))
        ]
    );
    let first = json!([
        "data/m_2.wav",
        "sprite/unused.bmp",
        "sprite/unused_1.bmp",
        "sprite/ball.bmp",
        "data/unused.wav",
        "data/ball.wav",
    ]);
    assert_eq!(rest["groups"][1]["paths"], first);
}

#[test]
fn a_room_waits_for_the_fighters_and_for_one_chapter() {
    let app = app();
    // Of the pictures and sounds that have nothing to do with the edition, the order is not told.
    let all: Vec<String> = files().into_iter().map(|(path, _)| path).collect();
    let here = |paths: &[String]| -> Vec<String> {
        let paths = paths.iter().filter(|path| all.contains(path));
        paths.cloned().collect()
    };
    let davis = [
        "sprite/davis.bmp",
        "sprite/davis_1.bmp",
        "sprite/ball.bmp",
        "data/davis.wav",
        "data/ball.wav",
    ];
    // Every match may need these.
    let common = ["data/001.wav", "sprite/stick.bmp"];
    let versus = app.room_assets(&BattleQuery {
        objects: vec![11],
        arena: Some(0),
        ..Default::default()
    });
    assert_eq!(
        versus.page,
        [
            "data/ui/charmenu.bmp",
            "data/ui/rface.bmp",
            "sprite/davis_f.bmp",
            "sprite/woody_f.bmp",
            "sprite/unused_f.bmp",
            // That of "Random".
            "sprite/sys/davis_s.bmp",
            "sprite/davis_s.bmp",
            "sprite/woody_s.bmp",
            "sprite/unused_s.bmp",
        ]
    );
    let arena = ["bg/wall.bmp", "bg/shadow.bmp"];
    assert_eq!(
        here(&versus.opening),
        [&common[..], &davis, &arena].concat()
    );
    for needed in [
        "data/ui/bars.bmp",
        "data/ui/score_board1.bmp",
        "data/085.wav",
    ] {
        assert!(versus.opening.iter().any(|path| path == needed), "{needed}");
    }
    // The stages in the order in which they are played, and then the other fighters. The music can
    // come at any time.
    let enemies = [
        "sprite/unused.bmp",
        "sprite/unused_1.bmp",
        "data/unused.wav",
    ];
    let woody = ["sprite/woody.bmp", "sprite/woody_1.bmp", "data/woody.wav"];
    assert_eq!(
        here(&versus.later),
        [&["bg/hall.bmp"][..], &enemies, &["bg/roof.bmp"], &woody].concat()
    );

    // The next chapter has another arena.
    let stage = app.room_assets(&BattleQuery {
        objects: vec![11],
        stage: Some(0),
        ..Default::default()
    });
    let hall = ["bg/hall.bmp", "bg/shadow.bmp"];
    assert_eq!(
        here(&stage.opening),
        [&common[..], &davis, &hall, &enemies].concat()
    );
    assert_eq!(stage.later[0], "data/m_join.wav");
    assert_eq!(here(&stage.later)[0], "bg/roof.bmp");
    let empty = Lf2App::new(Edition::Vanilla, true);
    let nothing = empty.room_assets(&BattleQuery::default());
    assert_eq!(nothing, RoomAssets::default());
}

#[test]
fn survival_goes_on_after_the_waves_of_the_data() {
    let app = app();
    let groups = parse(&app.battle_assets_json("", -1, 50, 0));
    let groups = groups["groups"].as_array().unwrap();
    let waves = groups.iter().filter(|g| g["kind"] == "wave").count();
    assert_eq!(waves, 50);
    // The generated waves begin with bandits.
    let first = groups.iter().find(|g| g["kind"] == "wave").unwrap();
    let bandit = Value::from("sprite/unused.bmp");
    assert!(first["paths"].as_array().unwrap().contains(&bandit));
    let late = parse(&app.battle_assets_json("", -1, 50, 70));
    let late = late["groups"].as_array().unwrap();
    assert_eq!(
        late.iter().find(|g| g["kind"] == "wave").unwrap()["wave"],
        70
    );
}

#[test]
fn the_answers_do_not_depend_on_what_has_arrived() {
    let is_data = |path: &str| DATA_EXTENSIONS.iter().any(|ext| path.ends_with(ext));
    let (all, bare) = (app(), start_with(is_data));
    assert_eq!(all.asset_layers_json(), bare.asset_layers_json());
    let ask = |app: &Lf2App| app.battle_assets_json("11,10", 0, 0, 0);
    assert_eq!(ask(&all), ask(&bare));

    let empty = Lf2App::new(Edition::Vanilla, true);
    assert_eq!(empty.asset_layers_json(), r#"{"late":[],"early":[]}"#);
    assert_eq!(ask(&empty), r#"{"groups":[]}"#);
}

/// The walk over all seeds at once, as the Loading scene does it.
fn at_once(
    db: &AssetDb,
    layers: &AssetLayers,
    objects: &[u32],
    stages: Vec<u32>,
) -> BTreeSet<String> {
    let set = PrewarmSet::compute(
        db,
        &PrewarmSeeds {
            spawns: objects.iter().map(|&id| (id, 0)).collect(),
            stages,
            ..Default::default()
        },
    );
    let sheets = set
        .sheets
        .iter()
        .map(|&(idx, n)| &db.files[idx.as_usize()].sheets[n].path);
    let sounds = set.sounds.iter().map(|&id| &db.sound_paths[id as usize]);
    let paths = sheets
        .chain(sounds)
        .map(|path| lf2_core::to_lower_posix_path(path));
    paths.filter(|path| layers.is_on_demand(path)).collect()
}

fn paths(groups: &[AssetGroup]) -> BTreeSet<String> {
    let not_arena = |g: &&AssetGroup| !matches!(g.kind, AssetGroupKind::Arena { .. });
    groups
        .iter()
        .filter(not_arena)
        .flat_map(|g| g.paths.iter().cloned())
        .collect()
}

/// Going through a match step by step finds the same files as looking at it as a whole.
#[test]
#[ignore = "needs local dist/ with all five editions (or LF2_DIST_DIR)"]
fn the_groups_of_the_real_editions_add_up() {
    let dist = DistDir::locate();
    for edition in Edition::ALL {
        let db = dist.load_edition_db(edition);
        let manifest = dist.manifest(edition);
        let layers = AssetLayers::compute(&db);
        let shipped = |path: &&String| manifest.find(path).is_some();
        // Boot files stay out, so what the manifest calls them matters.
        let on_demand = layers
            .late
            .difference(&layers.early)
            .filter(shipped)
            .count();
        assert!(on_demand > 300, "{edition:?}: {on_demand}");
        assert!(layers.early.is_subset(&layers.late));
        for entry in &manifest.entries {
            assert_eq!(entry.logical_path, entry.logical_path.to_lowercase());
        }

        let fighters: Vec<u32> = db.roster.iter().skip(1).map(|e| e.id).collect();
        for pair in fighters.windows(2) {
            let query = BattleQuery {
                objects: pair.to_vec(),
                ..Default::default()
            };
            let groups = battle_assets(&db, &layers, &query);
            assert_eq!(
                paths(&groups),
                at_once(&db, &layers, pair, Vec::new()),
                "{edition:?} {pair:?}"
            );
        }
        for first in (0..50)
            .step_by(10)
            .filter(|&sid| db.stages.get(sid).is_some())
        {
            let query = BattleQuery {
                objects: vec![fighters[0]],
                stage: Some(first),
                ..Default::default()
            };
            let groups = battle_assets(&db, &layers, &query);
            let whole = at_once(&db, &layers, &fighters[..1], stage_chain(&db.stages, first));
            assert_eq!(paths(&groups), whole, "{edition:?} stage {first}");
            let listed: usize = groups.iter().map(|g| g.paths.len()).sum();
            let distinct: BTreeSet<&String> = groups.iter().flat_map(|g| &g.paths).collect();
            assert_eq!(listed, distinct.len(), "every file once");
        }
    }
}

/// Guests bring what they need as if they were at home, and nothing of them is missing: neither the
/// one that two of them become together, nor the ice around somebody who has none.
#[test]
#[ignore = "needs local dist/ with all five editions (or LF2_DIST_DIR)"]
fn the_groups_of_real_guests_add_up() {
    let dist = DistDir::locate();
    let (kate, ntsd) = (Edition::Kate3, Edition::Ntsd);
    for (host, guest) in [(kate, ntsd), (ntsd, kate)] {
        let mut app = Lf2App::new(host, true);
        dist.load_into(host, DATA_EXTENSIONS, &mut app.vfs);
        dist.load_guest_into(guest, DATA_EXTENSIONS, &mut app.vfs);
        app.set_guests(guest.as_str());
        assert!(app.load_edition_internal(host, false) > 0);
        let db = app.db.as_ref().unwrap();
        let layers = AssetLayers::compute(db);
        let of_kate = |path: &str| match guest {
            Edition::Kate3 => guest_path(guest, path),
            _ => path.to_string(),
        };
        let ice = ["sprite/sys/bandit_1.bmp", "sprite/sys/dennis_0.bmp"].map(of_kate);
        let files_for = |fighters: &[u32]| {
            let query = BattleQuery {
                objects: fighters.to_vec(),
                ..Default::default()
            };
            paths(&battle_assets(db, &layers, &query))
        };

        let ids: Vec<u32> = db.roster.iter().skip(1).map(|e| e.id).collect();
        let (hosts, guests): (Vec<u32>, Vec<u32>) = ids.iter().partition(|&&id| id < GUEST_ID_SPAN);
        for (n, &fighter) in guests.iter().enumerate() {
            for other in [guests[(n + 1) % guests.len()], hosts[n % hosts.len()]] {
                let pair = [fighter, other];
                let mut listed = files_for(&pair);
                let whole = at_once(db, &layers, &pair, Vec::new());
                assert!(listed.is_superset(&whole), "{pair:?} in {host:?}");
                listed.retain(|path| !whole.contains(path));
                let only_ice = listed.iter().all(|path| ice.contains(path));
                assert!(only_ice, "{pair:?} in {host:?}: {listed:?}");
            }
        }

        let has_ice = |fighters: &[u32]| {
            let files = files_for(fighters);
            ice.iter().all(|path| files.contains(path))
        };
        let kates = if host == kate { 0 } else { GUEST_ID_SPAN };
        let (freeze, davis, naruto) = (kates + 8, kates + 11, GUEST_ID_SPAN - kates + 2);
        assert!(has_ice(&[freeze, naruto]) && has_ice(&[naruto, freeze]));
        assert!(!has_ice(&[naruto, naruto + 1]));
        assert!(!has_ice(&[freeze, davis]));
        let fused = of_kate("sprite/sys/firzen_0.bmp");
        let (fire, ice) = (kates + 3, freeze);
        assert!(files_for(&[fire, ice]).contains(&fused));
        assert!(files_for(&[ice, fire]).contains(&fused));
        assert!(!files_for(&[fire, davis]).contains(&fused));
    }
}
