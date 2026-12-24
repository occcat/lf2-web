//! Real 5-edition `dist/` integration tests for `lf2-gameplay` (READ-ONLY).
//!
//! Run via: `cargo test -p lf2-gameplay --release -- --ignored`

use lf2_core::{Edition, GameMode, MemoryVfs, RANDOM_ROSTER_ID};
use lf2_data::AssetDb;
use lf2_gameplay::{FrameInput, WorldState};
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
    panic!("Could not locate dist/ directory with cas/ and manifests/ (set LF2_DIST_DIR)");
}

/// Minimal zero-dependency scanner for `dist/manifests/<edition>.json` `"files"` map entries.
fn load_edition_db(dist_dir: &Path, ed: Edition) -> AssetDb {
    let manifest_path = dist_dir
        .join("manifests")
        .join(format!("{}.json", ed.as_str()));
    let text = fs::read_to_string(&manifest_path).expect("read edition manifest");
    let files_pos = text.find("\"files\"").expect("find files key");
    let rest = &text[files_pos..];
    let bytes = rest.as_bytes();

    let mut vfs = MemoryVfs::new();
    let mut i = 0usize;
    let mut current_key: Option<String> = None;

    while i < bytes.len() {
        if bytes[i] == b'"' {
            let start = i + 1;
            i += 1;
            let mut s = String::new();
            while i < bytes.len() && bytes[i] != b'"' {
                if bytes[i] == b'\\' && i + 1 < bytes.len() {
                    i += 1;
                }
                s.push(bytes[i] as char);
                i += 1;
            }
            let _ = start;
            i += 1;
            while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            if i < bytes.len() && bytes[i] == b':' {
                i += 1;
                while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                    i += 1;
                }
                if i < bytes.len() && bytes[i] == b'{' {
                    if s != "files" {
                        current_key = Some(s);
                    }
                } else if s == "url" && i < bytes.len() && bytes[i] == b'"' {
                    i += 1;
                    let mut url = String::new();
                    while i < bytes.len() && bytes[i] != b'"' {
                        if bytes[i] == b'\\' && i + 1 < bytes.len() {
                            i += 1;
                        }
                        url.push(bytes[i] as char);
                        i += 1;
                    }
                    i += 1;
                    if let Some(ref logical_path) = current_key {
                        if logical_path.ends_with(".dat") || logical_path.ends_with(".txt") {
                            let raw = fs::read(dist_dir.join(&url)).expect("read cas blob");
                            vfs.write_file(logical_path, raw);
                        }
                    }
                }
            }
        } else {
            i += 1;
        }
    }

    AssetDb::load_from_vfs(ed, &vfs, "data/data.txt", Some("data/stage.dat"))
        .unwrap_or_else(|e| panic!("[{}] AssetDb::load_from_vfs failed: {e}", ed.as_str()))
}

#[test]
#[ignore = "requires local dist/manifests/ real game assets"]
fn five_edition_ai_battle_and_stage_rollback_determinism() {
    let dist_dir = locate_dist_dir();

    for ed in Edition::ALL {
        let db = load_edition_db(&dist_dir, ed);
        let playable: Vec<u32> = db
            .roster
            .iter()
            .filter(|r| r.id != RANDOM_ROSTER_ID)
            .map(|r| r.id)
            .collect();
        assert!(
            playable.len() >= 2,
            "[{}] expected >= 2 playable fighters",
            ed.as_str()
        );

        // 1. 60-tick AI-vs-AI VS battle + snapshot/rollback bit-exact parity
        let mut world = WorldState::new(ed);
        world.mode = GameMode::Vs;
        if let Some(bg) = db.backgrounds.first() {
            world.set_background(bg, 0);
        }
        assert!(world.spawn_fighter(&db, 0, playable[0], 1, 400, 400, false));
        assert!(world.spawn_fighter(&db, 1, playable[1], 2, 700, 400, false));

        let idle = FrameInput::default();
        for _ in 0..10 {
            world.step_frame(&db, &idle);
        }
        let snap = world.clone();
        for _ in 0..50 {
            world.step_frame(&db, &idle);
        }
        let h64 = world.state_hash64();

        let mut replay_world = snap;
        for _ in 0..50 {
            replay_world.step_frame(&db, &idle);
        }
        assert_eq!(
            replay_world.state_hash64(),
            h64,
            "[{}] 50-tick AI battle rollback hash mismatch",
            ed.as_str()
        );

        // 2. 60-tick Stage 1-1 director + snapshot/rollback parity
        let mut stage_world = WorldState::new(ed);
        if let Some(bg) = db.backgrounds.first() {
            stage_world.set_background(bg, 0);
        }
        assert!(stage_world.spawn_fighter(&db, 0, playable[0], 1, 200, 400, false));
        stage_world.start_stage(&db, 0);
        assert!(
            !stage_world.stage_runtime.active_queue.is_empty(),
            "[{}] Stage 1-1 must spawn enemies",
            ed.as_str()
        );

        let stage_snap = stage_world.clone();
        for _ in 0..60 {
            stage_world.step_frame(&db, &idle);
        }
        let sh64 = stage_world.state_hash64();

        let mut stage_rb = stage_snap;
        for _ in 0..60 {
            stage_rb.step_frame(&db, &idle);
        }
        assert_eq!(
            stage_rb.state_hash64(),
            sh64,
            "[{}] 60-tick Stage 1-1 rollback hash mismatch",
            ed.as_str()
        );
    }
}
