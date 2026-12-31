//! What rollback matches need from the simulation: both sides stay identical, whichever of them had
//! to roll back, and all eight seats belong to humans.

use lf2_core::{Edition, ObjSlot, VisualRng, MAX_OBJECTS};
use lf2_data::AssetDb;
use lf2_gameplay::digest::digest_outside_the_pool;
use lf2_gameplay::{AudioEvent, HitSpark, Object, WorldRollbackSim, WorldState};
use lf2_golden::assets::{db_with_guests, synthetic_db, synthetic_db_with_guests};
use lf2_golden::battle::{Match, Scenario, CROSSOVERS, CROSSOVER_CLASSIC, SCENARIOS};
use lf2_golden::digest::{world_differences, Hasher};
use lf2_net::{AudioRollbackTracker, RollbackSim, MAX_PLAYERS, MAX_ROLLBACK_FRAMES};
use lf2_testkit::dist::{DistDir, DATA_EXTENSIONS};
use std::sync::Arc;

/// The assets of an edition with guests from all the others.
fn db_with_all_guests(edition: Edition) -> AssetDb {
    let others = Edition::ALL.into_iter().filter(|&guest| guest != edition);
    synthetic_db_with_guests(edition, &others.collect::<Vec<_>>())
}

/// Runs `check` on every scenario under every edition's rules, with and without guests from the other
/// editions, and fails with all it reports.
fn check_all(check: impl Fn(&Scenario, &Arc<AssetDb>) -> Result<(), String> + Sync) {
    let reports: Vec<String> = std::thread::scope(|scope| {
        let workers: Vec<_> = Edition::ALL
            .into_iter()
            .flat_map(|edition| {
                let alone: fn(Edition) -> AssetDb = synthetic_db;
                [
                    (edition, alone, SCENARIOS),
                    (edition, db_with_all_guests, CROSSOVERS),
                ]
            })
            .map(|(edition, load, scenarios)| {
                let check = &check;
                scope.spawn(move || {
                    let db = Arc::new(load(edition));
                    scenarios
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
fn replay_every_frame(scenario: &Scenario, db: &Arc<AssetDb>) -> Result<(), String> {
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
}

#[test]
fn rolling_back_leaves_no_trace() {
    check_all(replay_every_frame);
}

/// Assigns noise to the listed fields.
macro_rules! scramble {
    ($object:ident, $noise:ident, $ty:ident: $($field:ident),+ $(,)?) => {
        $($object.$field = scramble!(@$ty $noise);)+
    };
    (@int $noise:ident) => { $noise.next_range(400) as _ };
    (@float $noise:ident) => { f64::from($noise.next_range(400)) - 200.0 };
    (@bool $noise:ident) => { $noise.next_range(2) == 1 };
    (@slot $noise:ident) => { Some(ObjSlot($noise.next_range(400) as u16)) };
}

/// Replaces everything that `state_hash64` does not cover in a slot without an object.
fn scramble_vacant_slot(object: &mut Object, noise: &mut VisualRng) {
    scramble!(object, noise, int:
        move_counter, dash_counter, blink_time, attacks, frame_id2, frame_id3, facing, cpoint_hurt,
        wait_counter, cpoint_caught, cpoint_hold_timer, weapon_id, fall, shaking, bdefend,
        attack_press, jump_press, defend_press, defend_lock, right_press, left_press, up_press,
        down_press, click_dra, click_dla, click_dua, click_dda, click_drj, click_dlj, click_duj,
        click_ddj, click_dja, curing_hp, heal_timer, flag_e8, has_arest, can_hit_flag, flag_eb,
        arest, successful_attacks, attackable_distance, vulnerable_distance, clone, dark_hp,
        max_hp, mp, reserve, join_reserve, join_hp, pic_no_gain, weapon_hp, thrown_injury, uid,
        fusion_state, fusion_self_id, fusion_partner_id, firen_counter, transformed_to_id,
        armor_multiplier, player_index, total_attack, hp_lost, mp_used, owner, kills,
        get_weapon_counter, enemy, team, chase_target, ai_target_x, ai_target_z, follow_order,
        lua_last_frame_notified,
    );
    scramble!(object, noise, float:
        pic_x_gain, y_accl, z_accl, x_velocity, y_velocity, z_velocity, x_position, z_position,
    );
    scramble!(object, noise, bool:
        holding_up, holding_down, holding_left, holding_right, holding_attack, holding_jump,
        holding_defend, click_up, click_down, click_left, click_right, click_defend, blocked_up,
        blocked_down, blocked_left, blocked_right, lua_spawn_notified,
    );
    object.vrest_of_objects.fill(noise.next_range(256) as u8);
    object.itr_of_attack.fill(noise.next_range(256) as u8);
    scramble!(object, noise, slot: thrower_slot, fusion_partner);
    object.injured_of_attack = std::array::from_fn(|_| noise.next_range(400) as i32);
    object.input_history = std::array::from_fn(|_| noise.next_range(10) as i32);
    scramble_sparks(object, noise);
}

fn scramble_sparks(object: &mut Object, noise: &mut VisualRng) {
    object.spark_count = noise.next_range(11) as usize;
    object.sparks = std::array::from_fn(|_| HitSpark {
        x: noise.next_range(2000) as i32,
        y: noise.next_range(600) as i32,
        kind: noise.next_range(40) as i32,
    });
}

/// Replaces what `state_hash64` leaves out: output of the simulation, and in a slot without an
/// object everything but the few fields that the engine still looks at.
fn scramble_unhashed_state(
    world: &mut WorldState,
    was_occupied: &[bool; MAX_OBJECTS],
    frame: u32,
    noise: &mut VisualRng,
) {
    world.visual_rng = VisualRng::new(noise.next_u64());
    world.hud_visible = !world.hud_visible;
    world.audio_events.push(AudioEvent::FixedSound {
        world_x: 0,
        fixed_id: 0,
    });
    world.world_events.clear();
    world.pool.spawned_this_tick = std::array::from_fn(|_| noise.next_range(2) == 1);
    world.pool.active_attackers.push(ObjSlot(0));
    world.pool.active_targets.clear();
    // The hash covers who controls a fighter that is part of a fusion.
    let hidden: Vec<(usize, i32)> = (0..MAX_OBJECTS)
        .filter(|&slot| world.pool.exists[slot])
        .filter_map(|slot| world.pool.slots[slot].hidden_partner())
        .map(|partner| (partner, world.pool.slots[partner].owner))
        .collect();
    // The births of an object only matter as far as a clone tells its master from who came later.
    let masters: Vec<(usize, usize, bool)> = (0..MAX_OBJECTS)
        .filter(|&slot| world.pool.exists[slot])
        .filter_map(|slot| {
            let clone = &world.pool.slots[slot];
            let master = usize::try_from(clone.clone).ok()?;
            let births = world.pool.slots.get(master)?.births;
            Some((slot, master, births == clone.master_births))
        })
        .collect();
    for (slot, object) in world.pool.slots.iter_mut().enumerate() {
        // The walking cycle and the frames that a fighter without input is on.
        object.walk_frame = noise.next_range(20);
        if world.pool.exists[slot] {
            scramble_sparks(object, noise);
        // Slots just vacated, as others still refer to them, and to save time a few of the rest.
        } else if was_occupied[slot] || slot % 16 == frame as usize % 16 {
            scramble_vacant_slot(object, noise);
        }
        object.births = noise.next_range(1000);
    }
    for (partner, owner) in hidden {
        world.pool.slots[partner].owner = owner;
    }
    for (slot, master, still_there) in masters {
        let births = world.pool.slots[master].births;
        world.pool.slots[slot].master_births = births + u32::from(!still_there);
    }
}

/// If the simulation read anything that the hash leaves out, two peers could drift apart without
/// either of them noticing where it began.
fn play_with_scrambled_state(scenario: &Scenario, db: &Arc<AssetDb>) -> Result<(), String> {
    let mut game = Match::new(scenario, db);
    let mut scrambled = game.clone();
    let mut noise = VisualRng::new(1);
    let mut was_occupied = [true; MAX_OBJECTS];
    while game.frame() < scenario.frames {
        scramble_unhashed_state(
            &mut scrambled.world,
            &was_occupied,
            game.frame(),
            &mut noise,
        );
        was_occupied = game.world.pool.exists;
        if game.frame() % 16 == 0 && scrambled.world.state_hash64() != game.world.state_hash64() {
            return Err(format!(
                "the hash covers scrambled state, frame {}",
                game.frame()
            ));
        }
        game.step();
        scrambled.step();
        if scrambled.trace() != game.trace() {
            return Err(format!("the match changes at frame {}", game.frame()));
        }
    }
    Ok(())
}

#[test]
fn state_outside_the_hash_does_not_influence_the_match() {
    check_all(play_with_scrambled_state);
}

/// Both of the above for every edition with every other one as its guest.
#[test]
#[ignore = "needs the real game data in dist/"]
fn real_guests_can_be_rolled_back() {
    let dist = DistDir::locate();
    let vfs = Edition::ALL.map(|edition| (edition, dist.load_vfs(edition, DATA_EXTENSIONS)));
    let pairs = vfs
        .iter()
        .flat_map(|host| vfs.iter().map(move |guest| (host, guest)));
    let reports: Vec<String> = std::thread::scope(|scope| {
        let workers: Vec<_> = pairs
            .filter(|(host, guest)| host.0 != guest.0)
            .map(|((host, own), (guest, other))| {
                scope.spawn(move || {
                    let db = Arc::new(db_with_guests(*host, own, [(*guest, other)]));
                    let checks = [replay_every_frame, play_with_scrambled_state];
                    let reports = checks.map(|check| check(&CROSSOVER_CLASSIC, &db).err());
                    let reports = reports.into_iter().flatten();
                    let named = reports.map(|report| format!("{guest:?} in {host:?}: {report}"));
                    named.collect::<Vec<_>>()
                })
            })
            .collect();
        let reports = workers.into_iter();
        let reports = reports.flat_map(|worker| worker.join().expect("a match"));
        reports.collect()
    });
    assert!(reports.is_empty(), "\n{}", reports.join("\n"));
}

/// Pressing defend, jump, defend, jump calls the whole team over. Only humans can do that.
#[test]
fn every_seat_can_give_team_orders() {
    const DEFEND: u8 = 0x02;
    const JUMP: u8 = 0x04;
    let db = Arc::new(synthetic_db(Edition::Vanilla));
    for seat in 0..MAX_PLAYERS {
        let mut world = WorldState::new(Edition::Vanilla);
        for fighter in 0..MAX_PLAYERS {
            let team = fighter as u32 % 2 + 1;
            let x = 300 + 200 * fighter as i32;
            assert!(world.spawn_fighter(&db, fighter, 11, team, x, 400, true));
        }
        let mut sim = WorldRollbackSim::new(world, Arc::clone(&db));
        let mut audio = AudioRollbackTracker::new();
        for button in [DEFEND, 0, JUMP, 0, DEFEND, 0, JUMP, 0] {
            let mut inputs = [0; MAX_PLAYERS];
            inputs[seat] = button;
            let tick = sim.tick() + 1;
            sim.step(&inputs, tick, &mut audio);
        }
        let called: [bool; MAX_PLAYERS] =
            std::array::from_fn(|fighter| sim.world.pool.slots[fighter].ai_target_x != -1000);
        let team: [bool; MAX_PLAYERS] = std::array::from_fn(|fighter| fighter % 2 == seat % 2);
        assert_eq!(called, team, "called from seat {seat}");
    }
}
