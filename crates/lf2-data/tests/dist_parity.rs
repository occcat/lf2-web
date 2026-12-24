//! Local 5-edition real-asset parity tests against `dist/` (READ-ONLY).
//!
//! Run via: `cargo test --workspace --release -- --ignored`
//!
//! The committed C++ hash tables are always compared. Set `LF2_ORACLE_DIR` to also compare against
//! the reference dumps that are derived from game data and therefore kept outside the repository.

use lf2_core::{
    decode_lfr_v2, encode_lfr_v2, fnv1a64, Edition, ReplayFormat, ReplayPlayer,
    AUTHENTIC_LFR_BLOCK_SIZE,
};
use lf2_data::{decrypt_dat, parse_dat_content, parse_stage_dat_bytes};
use lf2_testkit::dist::DistDir;
use lf2_testkit::oracle::{self, CppDat, CppLfr, ExternalOracle};
use serde_json::Value;
use std::fs;

/// Files that define a frame twice or forget an `itr_end:`. The C++ port lost what only the first
/// definition says, and it took whatever follows an unclosed `itr` for a part of it.
const FRAMES_CPP_LOST_PARTS_OF: [&str; 8] = [
    "00d2ef4999f6ff335dcf.dat", // heart0.dat of NTSD
    "06abb76ab4281e70da80.dat", // heart3.dat of NTSD
    "0facf1d1c91553da96f3.dat", // heart2.dat of NTSD
    "6b18dc50dc2e2cffef4f.dat", // deep.dat of ver1 to ver3
    "7d24cbda651bec7aa63e.dat", // heart.dat of NTSD
    "d625e9267ca102273fe7.dat", // bacon.dat of NTSD, which is not in its data.txt
    "e0815548a7e741c313a7.dat", // weapon4.dat of NTSD
    "f3d3562adde2faada7ab.dat", // etc.dat of ver3
];

#[test]
#[ignore = "requires local dist/cas/ real game assets"]
fn parity_all_380_dat_files_against_cpp_oracle() {
    let dats = DistDir::locate().cas_files("dat");
    assert_eq!(dats.len(), 380, "expected 380 .dat files in dist/cas/");

    let oracle = oracle::cpp_dats();
    assert_eq!(oracle.len(), dats.len(), "C++ oracle row count");

    let mut total_present_frames = 0usize;
    let mut read_differently = Vec::new();

    for path in &dats {
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let raw = fs::read(path).expect("read .dat");
        let dec = decrypt_dat(&raw);
        let parsed = parse_dat_content(&dec, 0, 0);
        let present = parsed.frames.present_count();
        total_present_frames += present;

        let expected = oracle
            .get(name.as_str())
            .unwrap_or_else(|| panic!("missing {name} in C++ oracle"));
        let mut actual = CppDat {
            decrypted_len: dec.len(),
            decrypted_hash: fnv1a64(&dec),
            present_frames: present,
            data_crc: parsed.data_crc,
            parsed_hash: parsed.hash_parity(),
        };
        if actual.parsed_hash != expected.parsed_hash {
            actual.parsed_hash = expected.parsed_hash;
            read_differently.push(name.clone());
        }
        assert_eq!(&actual, expected, "{name}: mismatch against C++ dat_loader");
    }

    assert!(total_present_frames > 39_000);
    read_differently.sort();
    assert_eq!(read_differently, FRAMES_CPP_LOST_PARTS_OF);
}

#[test]
#[ignore = "requires local dist/cas/ real game assets"]
fn parity_all_80_lfr_files_streaming_and_roundtrip() {
    let lfrs = DistDir::locate().cas_files("lfr");
    assert_eq!(lfrs.len(), 80, "expected 80 .lfr files in dist/cas/");

    let oracle = oracle::cpp_lfrs();
    assert_eq!(oracle.len(), lfrs.len(), "C++ LFR oracle row count");

    for (idx, path) in lfrs.iter().enumerate() {
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let raw_file = fs::read(path).expect("read .lfr");
        let dec = decode_lfr_v2(&raw_file).unwrap_or_else(|e| panic!("decode {name}: {e}"));
        assert_eq!(dec.len(), AUTHENTIC_LFR_BLOCK_SIZE, "{name} raw block size");
        let expected = oracle
            .get(name.as_str())
            .unwrap_or_else(|| panic!("missing {name} in C++ LFR oracle"));
        let actual = CppLfr {
            payload_len: dec.len(),
            payload_hash: fnv1a64(&dec),
        };
        assert_eq!(&actual, expected, "{name}: LFR payload mismatch vs C++");

        // Verify low-memory streaming ReplayPlayer opens and streams frames cleanly
        let mut player = ReplayPlayer::new();
        player
            .open_bytes(&raw_file)
            .unwrap_or_else(|e| panic!("streaming open {name}: {e}"));
        assert_eq!(player.format(), ReplayFormat::AuthenticV2Raw);
        assert!(player.initial_state().is_some());
        for _ in 0..16 {
            assert!(player.read_frame_10(0).is_some(), "{name}: read_frame_10");
        }

        // Verify full encode -> decode round-trip on the first 5 replays
        if idx < 5 {
            let reencoded = encode_lfr_v2(&dec).expect("encode_lfr_v2");
            let redecoded = decode_lfr_v2(&reencoded).expect("decode_lfr_v2");
            assert_eq!(redecoded, dec, "{name}: round-trip byte mismatch");
        }
    }
}

#[test]
#[ignore = "requires local dist/manifests/ real game assets"]
fn parity_five_edition_stage_dat_zero_field_diffs() {
    let dist = DistDir::locate();
    let editions = [
        Edition::Vanilla,
        Edition::Kate1,
        Edition::Kate2,
        Edition::Kate3,
        Edition::Ntsd,
    ];

    // Game-derived JSON dumps cannot be committed, so this part needs LF2_ORACLE_DIR.
    let cpp_stages = ExternalOracle::open("field-by-field stage.dat comparison against C++ JSON");
    let mut total_stages = 0usize;
    let mut total_phases = 0usize;
    let mut total_entries = 0usize;

    for ed in editions {
        let ed_name = ed.as_str();
        let raw = dist.read_logical(ed, "data/stage.dat");
        let dec = decrypt_dat(&raw);
        let catalog = parse_stage_dat_bytes(&dec);

        assert!(
            catalog.unmapped_grammar_tokens.is_empty(),
            "[{ed_name}] unmapped tokens: {:?}",
            catalog.unmapped_grammar_tokens
        );

        total_stages += catalog.stage_count();
        total_phases += catalog.phase_count();
        total_entries += catalog.entry_count();

        // Compare EVERY single field against the C++ stage.cpp JSON oracle when available
        if let Some(cpp_stages) = &cpp_stages {
            let cpp_json_path =
                cpp_stages.file(&format!("spike-stage-lua/generated/{ed_name}_cpp.json"));
            let cpp_obj: Value = serde_json::from_str(
                &fs::read_to_string(&cpp_json_path).expect("read cpp stage json"),
            )
            .expect("parse cpp stage json");
            let cpp_map = cpp_obj.as_object().expect("root map");
            assert_eq!(
                catalog.stage_count(),
                cpp_map.len(),
                "[{ed_name}] stage count mismatch vs C++ oracle"
            );
            for (sid_str, cs) in cpp_map {
                let sid: u32 = sid_str.parse().unwrap();
                let rs = catalog
                    .get(sid)
                    .unwrap_or_else(|| panic!("[{ed_name}] missing stage {sid}"));
                assert_eq!(rs.id, cs["id"].as_u64().unwrap() as u32);
                let c_phases = cs["phases"].as_array().unwrap();
                assert_eq!(rs.phases.len(), c_phases.len(), "[{ed_name}] s{sid} phases");
                for (pi, (rp, cp)) in rs.phases.iter().zip(c_phases.iter()).enumerate() {
                    assert_eq!(
                        rp.bound,
                        cp["bound"].as_i64().unwrap() as i32,
                        "[{ed_name}] s{sid}.p{pi}.bound"
                    );
                    assert_eq!(
                        rp.when_clear_goto_phase,
                        cp["when_clear_goto_phase"].as_i64().unwrap() as i32,
                        "[{ed_name}] s{sid}.p{pi}.goto"
                    );
                    assert_eq!(
                        rp.music,
                        cp["music"].as_str().unwrap(),
                        "[{ed_name}] s{sid}.p{pi}.music"
                    );
                    let c_enemies = cp["enemies"].as_array().unwrap();
                    assert_eq!(
                        rp.enemies.len(),
                        c_enemies.len(),
                        "[{ed_name}] s{sid}.p{pi} enemies"
                    );
                    for (ei, (re, ce)) in rp.enemies.iter().zip(c_enemies.iter()).enumerate() {
                        assert_eq!(
                            re.id,
                            ce["id"].as_u64().unwrap() as u32,
                            "[{ed_name}] s{sid}.p{pi}.e{ei}.id"
                        );
                        assert_eq!(
                            re.hp,
                            ce["hp"].as_i64().unwrap() as i32,
                            "[{ed_name}] s{sid}.p{pi}.e{ei}.hp"
                        );
                        assert_eq!(
                            re.times,
                            ce["times"].as_u64().unwrap() as u32,
                            "[{ed_name}] s{sid}.p{pi}.e{ei}.times"
                        );
                        assert!(
                            (re.ratio - ce["ratio"].as_f64().unwrap()).abs() <= 1e-12,
                            "[{ed_name}] s{sid}.p{pi}.e{ei}.ratio"
                        );
                        assert_eq!(
                            re.is_boss,
                            ce["is_boss"].as_bool().unwrap(),
                            "[{ed_name}] s{sid}.p{pi}.e{ei}.is_boss"
                        );
                        assert_eq!(
                            re.is_soldier,
                            ce["is_soldier"].as_bool().unwrap(),
                            "[{ed_name}] s{sid}.p{pi}.e{ei}.is_soldier"
                        );
                        assert_eq!(
                            re.role,
                            ce["role"].as_u64().unwrap() as u8,
                            "[{ed_name}] s{sid}.p{pi}.e{ei}.role"
                        );
                        assert_eq!(
                            re.spawn_x,
                            ce["spawn_x"].as_i64().unwrap() as i32,
                            "[{ed_name}] s{sid}.p{pi}.e{ei}.spawn_x"
                        );
                        assert_eq!(
                            re.spawn_y,
                            ce["spawn_y"].as_i64().unwrap() as i32,
                            "[{ed_name}] s{sid}.p{pi}.e{ei}.spawn_y"
                        );
                        assert_eq!(
                            re.act,
                            ce["act"].as_i64().unwrap() as i32,
                            "[{ed_name}] s{sid}.p{pi}.e{ei}.act"
                        );
                        assert_eq!(
                            re.reserve,
                            ce["reserve"].as_i64().unwrap() as i32,
                            "[{ed_name}] s{sid}.p{pi}.e{ei}.reserve"
                        );
                        assert_eq!(
                            re.join,
                            ce["join"].as_i64().unwrap() as i32,
                            "[{ed_name}] s{sid}.p{pi}.e{ei}.join"
                        );
                        assert_eq!(
                            re.join_reserve,
                            ce["join_reserve"].as_i64().unwrap() as i32,
                            "[{ed_name}] s{sid}.p{pi}.e{ei}.join_reserve"
                        );
                    }
                }
            }
        }
    }

    assert_eq!(total_stages, 132, "5-edition total stages");
    assert_eq!(total_phases, 756, "5-edition total phases");
    assert_eq!(total_entries, 4920, "5-edition total spawn entries");
}

#[test]
#[ignore = "requires local dist/manifests/ real game assets"]
fn full_five_edition_asset_db_load_and_repairs() {
    let dist = DistDir::locate();

    for ed in Edition::ALL {
        let ed_name = ed.as_str();
        let db = dist.load_edition_db(ed);

        assert!(!db.files.is_empty(), "[{ed_name}] loaded files non-empty");
        assert!(
            !db.backgrounds.is_empty(),
            "[{ed_name}] loaded backgrounds non-empty"
        );
        assert!(
            db.stages.stage_count() > 0,
            "[{ed_name}] loaded stages non-empty"
        );
        assert!(db.roster.len() > 1, "[{ed_name}] dynamic roster built");
        assert_eq!(db.background_by_id(99).unwrap().name, "Lee On Road");

        if matches!(ed, Edition::Kate2 | Edition::Kate3) {
            let (_, bandit) = db.file_by_id(30).expect("bandit 30 in Kate2/3");
            assert!(
                bandit.frames.is_present(350),
                "[{ed_name}] bandit frame 350 should be synthesized by repair_missing_skill_links"
            );
        }

        if ed == Edition::Ntsd {
            for hidden in [33u32, 39, 55] {
                assert!(
                    !db.roster.iter().any(|r| r.id == hidden),
                    "NTSD roster must exclude helper summon {hidden}"
                );
            }
        }
    }
}
