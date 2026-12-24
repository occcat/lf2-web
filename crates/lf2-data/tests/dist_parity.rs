//! Local 5-edition real-asset parity tests against `dist/` (READ-ONLY).
//!
//! Run via: `cargo test --workspace --release -- --ignored`

use lf2_core::{
    decode_lfr_v2, encode_lfr_v2, fnv1a64, Edition, MemoryVfs, ReplayFormat, ReplayPlayer,
    AUTHENTIC_LFR_BLOCK_SIZE,
};
use lf2_data::{decrypt_dat, parse_dat_content, parse_stage_dat_bytes, AssetDb};
use serde_json::Value;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

fn locate_dist_dir() -> PathBuf {
    if let Ok(env_dir) = std::env::var("LF2_DIST_DIR") {
        let p = PathBuf::from(env_dir);
        if p.join("cas").is_dir() && p.join("manifests").is_dir() {
            return p;
        }
    }
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    for ancestor in manifest_dir.ancestors() {
        let candidate = ancestor.join("dist");
        if candidate.join("cas").is_dir() && candidate.join("manifests").is_dir() {
            return candidate;
        }
    }
    panic!(
        "Could not locate dist/ directory with cas/ and manifests/ (set LF2_DIST_DIR to override)"
    );
}

fn oracle_path(rel: &str) -> Option<PathBuf> {
    let base = Path::new(
        "/Users/huiliu/.gemini/antigravity/brain/86211e86-0406-4736-8cdc-5ecc97165e47/scratch",
    );
    let p = base.join(rel);
    p.exists().then_some(p)
}

#[test]
#[ignore = "requires local dist/cas/ real game assets"]
fn parity_all_380_dat_files_against_cpp_oracle() {
    let cas_dir = locate_dist_dir().join("cas");
    let mut dats: Vec<PathBuf> = fs::read_dir(&cas_dir)
        .expect("read dist/cas")
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("dat"))
        .collect();
    dats.sort();
    assert_eq!(dats.len(), 380, "expected 380 .dat files in dist/cas/");

    type DatOracleRow = (usize, u64, usize, i32, u64);
    let oracle_rows: Option<HashMap<String, DatOracleRow>> =
        oracle_path("spike-layout-parity/exp3_cpp_dats.tsv").map(|p| {
            let text = fs::read_to_string(p).expect("read exp3_cpp_dats.tsv");
            let mut map = HashMap::new();
            for line in text.lines() {
                let cols: Vec<&str> = line.split('\t').collect();
                if cols.len() == 6 {
                    map.insert(
                        cols[0].to_string(),
                        (
                            cols[1].parse::<usize>().unwrap(),
                            u64::from_str_radix(cols[2], 16).unwrap(),
                            cols[3].parse::<usize>().unwrap(),
                            cols[4].parse::<i32>().unwrap(),
                            u64::from_str_radix(cols[5], 16).unwrap(),
                        ),
                    );
                }
            }
            map
        });

    let mut total_present_frames = 0usize;
    let mut oracle_checked = 0usize;

    for path in &dats {
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let raw = fs::read(path).expect("read .dat");
        let dec = decrypt_dat(&raw);
        let dec_hash = fnv1a64(&dec);
        let parsed = parse_dat_content(&dec, 0, 0);
        let parsed_hash = parsed.hash_parity();
        let present = parsed.frames.present_count();
        total_present_frames += present;

        if let Some(ref map) = oracle_rows {
            let &(exp_len, exp_dec_hash, exp_present, exp_crc, exp_parsed_hash) = map
                .get(&name)
                .unwrap_or_else(|| panic!("missing {name} in C++ oracle"));
            assert_eq!(dec.len(), exp_len, "{name}: decrypted length mismatch");
            assert_eq!(dec_hash, exp_dec_hash, "{name}: decrypted hash mismatch");
            assert_eq!(present, exp_present, "{name}: present frame count mismatch");
            assert_eq!(parsed.data_crc, exp_crc, "{name}: data_crc mismatch");
            assert_eq!(
                parsed_hash, exp_parsed_hash,
                "{name}: parsed field hash mismatch against C++ dat_loader"
            );
            oracle_checked += 1;
        }
    }

    assert!(total_present_frames > 39_000);
    if oracle_rows.is_some() {
        assert_eq!(oracle_checked, 380);
    }
}

#[test]
#[ignore = "requires local dist/cas/ real game assets"]
fn parity_all_80_lfr_files_streaming_and_roundtrip() {
    let cas_dir = locate_dist_dir().join("cas");
    let mut lfrs: Vec<PathBuf> = fs::read_dir(&cas_dir)
        .expect("read dist/cas")
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("lfr"))
        .collect();
    lfrs.sort();
    assert_eq!(lfrs.len(), 80, "expected 80 .lfr files in dist/cas/");

    let oracle_rows: Option<HashMap<String, (usize, u64)>> =
        oracle_path("spike-layout-parity/exp3_cpp_lfrs.tsv").map(|p| {
            let text = fs::read_to_string(p).expect("read exp3_cpp_lfrs.tsv");
            let mut map = HashMap::new();
            for line in text.lines() {
                let cols: Vec<&str> = line.split('\t').collect();
                if cols.len() == 3 {
                    map.insert(
                        cols[0].to_string(),
                        (
                            cols[1].parse::<usize>().unwrap(),
                            u64::from_str_radix(cols[2], 16).unwrap(),
                        ),
                    );
                }
            }
            map
        });

    for (idx, path) in lfrs.iter().enumerate() {
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let raw_file = fs::read(path).expect("read .lfr");
        let dec = decode_lfr_v2(&raw_file).unwrap_or_else(|e| panic!("decode {name}: {e}"));
        assert_eq!(dec.len(), AUTHENTIC_LFR_BLOCK_SIZE, "{name} raw block size");
        let h = fnv1a64(&dec);

        if let Some(ref map) = oracle_rows {
            let &(exp_len, exp_hash) = map
                .get(&name)
                .unwrap_or_else(|| panic!("missing {name} in C++ LFR oracle"));
            assert_eq!(dec.len(), exp_len);
            assert_eq!(h, exp_hash, "{name}: LFR payload hash mismatch vs C++");
        }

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
    let dist_dir = locate_dist_dir();
    let editions = [
        Edition::Vanilla,
        Edition::Kate1,
        Edition::Kate2,
        Edition::Kate3,
        Edition::Ntsd,
    ];

    let mut total_stages = 0usize;
    let mut total_phases = 0usize;
    let mut total_entries = 0usize;

    for ed in editions {
        let ed_name = ed.as_str();
        let manifest_path = dist_dir.join("manifests").join(format!("{ed_name}.json"));
        let manifest: Value =
            serde_json::from_str(&fs::read_to_string(&manifest_path).expect("read manifest"))
                .expect("parse manifest json");
        let files = manifest["files"].as_object().expect("files object");
        let stage_url = files
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case("data/stage.dat"))
            .map(|(_, v)| v["url"].as_str().unwrap())
            .expect("data/stage.dat in manifest");

        let raw = fs::read(dist_dir.join(stage_url)).expect("read stage.dat");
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
        if let Some(cpp_json_path) =
            oracle_path(&format!("spike-stage-lua/generated/{ed_name}_cpp.json"))
        {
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
    let dist_dir = locate_dist_dir();

    for ed in Edition::ALL {
        let ed_name = ed.as_str();
        let manifest_path = dist_dir.join("manifests").join(format!("{ed_name}.json"));
        let manifest: Value =
            serde_json::from_str(&fs::read_to_string(&manifest_path).expect("read manifest"))
                .expect("parse manifest");
        let files = manifest["files"].as_object().expect("files map");

        let mut vfs = MemoryVfs::new();
        for (logical_path, meta) in files {
            if logical_path.ends_with(".dat") || logical_path.ends_with(".txt") {
                let url = meta["url"].as_str().unwrap();
                let bytes = fs::read(dist_dir.join(url)).expect("read cas file");
                vfs.write_file(logical_path, bytes);
            }
        }

        let db = AssetDb::load_from_vfs(ed, &vfs, "data/data.txt", Some("data/stage.dat"))
            .unwrap_or_else(|e| panic!("[{ed_name}] AssetDb::load_from_vfs failed: {e}"));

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
