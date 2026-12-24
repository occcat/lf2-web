//! Real 5-edition `dist/` integration tests for `lf2-gameplay` (READ-ONLY).
//!
//! Run via: `cargo test -p lf2-gameplay --release -- --ignored`

use lf2_core::{Edition, GameMode, RANDOM_ROSTER_ID};
use lf2_gameplay::{FrameInput, WorldState};
use lf2_testkit::dist::DistDir;

#[test]
#[ignore = "requires local dist/manifests/ real game assets"]
fn five_edition_ai_battle_and_stage_rollback_determinism() {
    let dist = DistDir::locate();

    for ed in Edition::ALL {
        let db = dist.load_edition_db(ed);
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
        stage_world.start_stage(0);
        stage_world.step_frame(&db, &idle);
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
