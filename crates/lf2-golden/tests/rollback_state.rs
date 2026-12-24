//! What rollback matches need from the simulation: both sides stay identical, whichever of them had
//! to roll back.

use lf2_core::Edition;
use lf2_data::AssetDb;
use lf2_gameplay::digest::digest_outside_the_pool;
use lf2_gameplay::{WorldRollbackSim, WorldState};
use lf2_golden::assets::synthetic_db;
use lf2_golden::battle::{Match, Scenario, SCENARIOS};
use lf2_golden::digest::{world_differences, Hasher};
use lf2_net::{RollbackSim, MAX_ROLLBACK_FRAMES};
use std::sync::Arc;

/// Runs `check` on every scenario under every edition's rules and fails with all it reports.
fn check_all(check: impl Fn(&Scenario, &Arc<AssetDb>) -> Result<(), String> + Sync) {
    let reports: Vec<String> = std::thread::scope(|scope| {
        let workers: Vec<_> = Edition::ALL
            .into_iter()
            .map(|edition| {
                let check = &check;
                scope.spawn(move || {
                    let db = Arc::new(synthetic_db(edition));
                    SCENARIOS
                        .iter()
                        .filter_map(|scenario| {
                            let report = check(scenario, &db).err()?;
                            Some(format!("{}/{}: {report}", edition.as_str(), scenario.name))
                        })
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        workers
            .into_iter()
            .flat_map(|worker| worker.join().expect("edition thread"))
            .collect()
    });
    assert!(reports.is_empty(), "\n{}", reports.join("\n"));
}

/// Compares every field. Much faster than two `WorldDigest`s in a debug build.
fn identical(left: &WorldState, right: &WorldState) -> bool {
    let outside_the_pool = |world: &WorldState| {
        let mut hasher = Hasher::default();
        digest_outside_the_pool(world, &mut hasher);
        hasher.finish()
    };
    left.pool == right.pool && outside_the_pool(left) == outside_the_pool(right)
}

/// Names the first few differences, for a failure message.
fn describe(want: &WorldState, got: &WorldState) -> String {
    let differences = world_differences(want, got);
    let shown = differences.len().min(12);
    format!(
        "{} differences\n  {}",
        differences.len(),
        differences[..shown].join("\n  ")
    )
}

/// Rolls back the deepest possible distance over and over, so that every frame of every scenario
/// gets replayed. A restored world must equal a full clone in every field, the leftovers in
/// unoccupied slots included, and the replay must reproduce the original timeline.
#[test]
fn rolling_back_leaves_no_trace() {
    check_all(|scenario, db| {
        let mut game = Match::new(scenario, db);
        // The first restore overwrites a world from an unrelated match, the later ones overwrite
        // the abandoned timeline as in a real rollback.
        let mut stranger = Match::new(&SCENARIOS[1], db);
        for _ in 0..200 {
            stranger.step();
        }
        let mut sim = WorldRollbackSim::new(stranger.world, Arc::clone(db));
        let mut snapshot = sim.alloc_snapshot();
        while game.frame() < scenario.frames {
            let base = game.clone();
            std::mem::swap(&mut sim.world, &mut game.world);
            sim.capture_snapshot(&mut snapshot);
            std::mem::swap(&mut sim.world, &mut game.world);

            let traces: [u64; MAX_ROLLBACK_FRAMES] = std::array::from_fn(|_| {
                game.step();
                game.trace()
            });

            sim.restore_snapshot(&snapshot);
            let mut replay = base.clone();
            std::mem::swap(&mut replay.world, &mut sim.world);
            if !identical(&replay.world, &base.world) {
                let differences = describe(&base.world, &replay.world);
                return Err(format!("restoring frame {}: {differences}", base.frame()));
            }
            for trace in traces {
                replay.step();
                if replay.trace() != trace {
                    return Err(format!(
                        "replaying frame {} after restoring frame {}",
                        replay.frame(),
                        base.frame()
                    ));
                }
            }
            sim.world = replay.world;
        }
        Ok(())
    });
}
