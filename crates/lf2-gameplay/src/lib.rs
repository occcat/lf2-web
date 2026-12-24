#![forbid(unsafe_code)]

//! 100% pure-Rust, zero-unsafe, zero-mutable-static deterministic LF2 gameplay kernel.
//!
//! Provides the 400-slot `ObjectPool`, active-slot insertion-sorted X-sweep broadphase,
//! physics, 9-combo recognizers, combat hit/armor/special-ITR resolution, grapple/cpoint &
//! Firzen fusion, weapon sync & drinking, teleport, 5-edition full-roster AI, Stage/Survival/
//! Battle/Tournament mode directors, and the 12-step `WorldState::step_battle_frame` pipeline.

pub mod ai;
pub mod attack;
pub mod battle;
pub mod broadphase;
pub mod entity;
pub mod events;
pub mod grapple;
pub mod lua_host;
pub mod object;
pub mod presentation;
pub mod rollback_sim;
pub mod stage;
pub mod survival;
pub mod teleport;
pub mod tournament;
pub mod weapon;
pub mod world;

pub use ai::{
    ai_control_object, ai_evaluate_behavior, ai_evaluate_character_special, ai_evaluate_dodge,
    ai_evaluate_weapon_decision, ai_find_nearest_target, ai_tick, ai_tick_observed,
    clicks_to_input_state, is_between, AiDifficulty, AiWorldParams,
};
pub use attack::{attack_process, does_attack_success, process_all_attacks, spawn_projectile};
pub use battle::{
    apply_archetype_preset, apply_authentic_battle_preset, battle_team1_pic_no_gain,
    calculate_squad_quota, cycle_battle_multiplier_next, cycle_battle_multiplier_prev,
    format_battle_formation, format_battle_multiplier, format_battle_replay_filename,
    format_battle_status_hud, format_stage_hud, format_survival_stage_hud,
    step_battle_mode_spawner_and_hud, BattleArchetype, BattleArmy, BattleHudContext,
    BattleHudResult, BattleSkirmishRuntime, BattleUnitSlot, BATTLE_MULTIPLIER_MAX,
    BATTLE_MULTIPLIER_MIN, BATTLE_MULTIPLIER_STEP,
};
pub use broadphase::{is_broadphase_overlap, sweep_broadphase_pairs};
pub use entity::{
    compute_opoint_spread_vx, object_combo_dja, object_combo_dja_observed,
    object_combo_interrupted, object_frame_advance, object_frame_transition,
    object_frame_transition_observed, object_handle_input, object_handle_input_observed,
    object_input_history_push, object_input_tick, object_input_tick_observed, object_physics_tick,
    object_process_hit_fa, object_spawn_opoint, slot_unpack_network_inputs,
    world_average_velocities, world_step_collisions,
};
pub use events::{AudioEvent, HitSpark, InputState, NoopObserver, SimObserver};
pub use grapple::{
    cpoint_chain_single, cpoint_chain_single_observed, cpoint_sync_single, initiate_grapple,
    release_grapple, world_process_cpoint_chain, world_process_cpoint_chain_observed,
    world_process_cpoint_sync, world_process_firzen_fusion,
};
pub use lua_host::{step_lua_hooks_after_tick, LuaTickSnapshot, WorldLuaBridge};
pub use object::{Object, ObjectPool};
pub use rollback_sim::{
    RollbackAudioTrigger, WorldAuxSnapshot, WorldCompactSnapshot, WorldRollbackSim,
};
pub use stage::{
    StageActiveQueueSlot, StageRuntime, StageSpawnEnv, StageUnitSpawnState, DEFAULT_HERO_BAG,
};
pub use survival::{SurvivalDifficulty, SurvivalRuntime, SurvivalWaveSpec};
pub use teleport::teleport_entity;
pub use tournament::{
    TournamentContestant, TournamentController, TournamentDifficulty, TournamentManager,
    TournamentMatch, TournamentMatchType, TournamentRound, TournamentState,
};
pub use weapon::{
    drop_weapon, throw_weapon, try_pickup_weapon, world_process_weapons,
    world_validate_weapon_holders, wpoint_sync_single,
};
pub use world::{
    FrameInput, LuaDialogueBanner, PlayerSlotConfig, WorldEvent, WorldState,
    FKEY_SECRET_HEROFIGHTER, FKEY_SECRET_LF2NET,
};

#[cfg(test)]
mod tests {
    use super::*;
    use lf2_core::{
        Edition, FileIdx, Lf2Prng, MemoryVfs, ObjSlot, VisualRng, BAT_CHASE_DAT, FACING_LEFT,
        FACING_RIGHT, FIREN_DAT, FIRZEN_DAT, FREEZE_DAT, HOE_DAT, MILK_DAT, STATE_DIZZY,
        STATE_DRINKING, STATE_RUNNING, TELEPORT_TO_ENEMY,
    };
    use lf2_data::{encrypt_dat, AssetDb};

    fn build_synthetic_db(edition: Edition) -> AssetDb {
        let mut vfs = MemoryVfs::new();
        let data_txt = r#"
<object>
id: 5   type: 0 file: data\rudolf.dat
id: 7   type: 0 file: data\firen.dat
id: 8   type: 0 file: data\freeze.dat
id: 11  type: 0 file: data\davis.dat
id: 51  type: 0 file: data\firzen.dat
id: 52  type: 0 file: data\julian.dat
id: 101 type: 1 file: data\hoe.dat
id: 122 type: 6 file: data\milk.dat
id: 200 type: 3 file: data\john_ball.dat
id: 209 type: 3 file: data\freeze_ball.dat
id: 225 type: 3 file: data\bat_chase.dat
<object_end>
<background>
id: 0 file: bg\arena.dat
<background_end>
"#;
        vfs.write_file("data/data.txt", data_txt.as_bytes().to_vec());
        vfs.write_file(
            "bg/arena.dat",
            encrypt_dat(b"name: Arena\nwidth: 2400\nzboundary: 350 500\n"),
        );

        let fighter_dat = br#"
<bmp_begin>
name: Fighter
walking_frame_rate 3
walking_speed 4.0
walking_speedz 2.0
running_frame_rate 3
running_speed 8.0
running_speedz 2.0
jump_height -16.0
jump_distance 8.0
jump_distancez 3.0
<bmp_end>
<frame> 0 standing
  pic: 0 state: 0 wait: 5 next: 0 centerx: 40 centery: 79 hit_Fa: 240
  bdy: kind: 0 x: 20 y: 10 w: 40 h: 65 bdy_end:
<frame_end>
<frame> 9 running
  pic: 9 state: 2 wait: 3 next: 9 centerx: 40 centery: 79
  bdy: kind: 0 x: 20 y: 10 w: 40 h: 65 bdy_end:
<frame_end>
<frame> 17 drinking
  pic: 17 state: 17 wait: 10 next: 17 centerx: 40 centery: 79
  wpoint: kind: 1 x: 40 y: 50 weaponact: 0 cover: 0 wpoint_end:
<frame_end>
<frame> 60 punch
  pic: 10 state: 3 wait: 4 next: 0 centerx: 40 centery: 79
  itr: kind: 0 x: 35 y: 15 w: 45 h: 50 dvx: 6 fall: 25 bdefend: 16 injury: 30 itr_end:
  bdy: kind: 0 x: 20 y: 10 w: 40 h: 65 bdy_end:
<frame_end>
<frame> 110 defend
  pic: 11 state: 7 wait: 5 next: 0 centerx: 40 centery: 79 hit_Fa: 240
  bdy: kind: 0 x: 20 y: 10 w: 40 h: 65 bdy_end:
<frame_end>
<frame> 121 catching
  pic: 12 state: 9 wait: 10 next: 121 centerx: 40 centery: 79
  cpoint: kind: 1 x: 50 y: 40 vaction: 130 aaction: 122 throwvx: -842150451 hurtable: 1 cpoint_end:
<frame_end>
<frame> 122 copy_throw
  pic: 13 state: 9 wait: 4 next: 0 centerx: 40 centery: 79
  cpoint: kind: 1 x: 50 y: 40 vaction: 180 throwvx: 8 throwvy: -4 throwinjury: -1 cpoint_end:
<frame_end>
<frame> 130 caught
  pic: 14 state: 10 wait: 10 next: 130 centerx: 40 centery: 79
  cpoint: kind: 2 x: 40 y: 40 cpoint_end:
<frame_end>
<frame> 135 dizzy
  pic: 15 state: 16 wait: 10 next: 135 centerx: 40 centery: 79
  bdy: kind: 0 x: 20 y: 10 w: 40 h: 65 bdy_end:
<frame_end>
<frame> 180 falling
  pic: 16 state: 12 wait: 4 next: 180 centerx: 40 centery: 79
  bdy: kind: 0 x: 20 y: 10 w: 40 h: 65 bdy_end:
<frame_end>
<frame> 212 jump_air
  pic: 18 state: 4 wait: 4 next: 212 centerx: 40 centery: 79
  bdy: kind: 0 x: 20 y: 10 w: 40 h: 65 bdy_end:
<frame_end>
<frame> 240 fireball_cast
  pic: 20 state: 3 wait: 4 next: 999 mp: 50 centerx: 40 centery: 79
  bdy: kind: 0 x: 20 y: 10 w: 40 h: 65 bdy_end:
<frame_end>
<frame> 290 fused
  pic: 21 state: 3 wait: 5 next: 0 centerx: 40 centery: 79
  bdy: kind: 0 x: 20 y: 10 w: 40 h: 65 bdy_end:
<frame_end>
"#;
        for p in [
            "data/rudolf.dat",
            "data/firen.dat",
            "data/freeze.dat",
            "data/davis.dat",
            "data/firzen.dat",
            "data/julian.dat",
        ] {
            vfs.write_file(p, encrypt_dat(fighter_dat));
        }

        let weapon_dat = br#"
<bmp_begin>
name: Item
weapon_hp: 200
weapon_drop_hurt: 10
<bmp_end>
<frame> 0 idle pic: 0 state: 1004 wait: 5 next: 0 centerx: 20 centery: 20 wpoint: kind: 2 x: 10 y: 10 wpoint_end: <frame_end>
<frame> 40 thrown pic: 1 state: 1002 wait: 5 next: 40 centerx: 20 centery: 20 <frame_end>
"#;
        vfs.write_file("data/hoe.dat", encrypt_dat(weapon_dat));
        vfs.write_file("data/milk.dat", encrypt_dat(weapon_dat));

        let ball_dat = br#"
<bmp_begin>
name: Ball
<bmp_end>
<frame> 0 fly
  pic: 0 state: 3000 wait: 5 next: 0 centerx: 20 centery: 20
  itr: kind: 0 x: 5 y: 5 w: 30 h: 30 dvx: 8 injury: 40 itr_end:
  bdy: kind: 0 x: 5 y: 5 w: 30 h: 30 bdy_end:
<frame_end>
<frame> 10 hit pic: 1 state: 3000 wait: 5 next: 999 centerx: 20 centery: 20 <frame_end>
<frame> 30 reflected pic: 2 state: 3000 wait: 5 next: 0 centerx: 20 centery: 20 <frame_end>
"#;
        vfs.write_file("data/john_ball.dat", encrypt_dat(ball_dat));
        vfs.write_file("data/freeze_ball.dat", encrypt_dat(ball_dat));

        let bat_dat = br#"
<bmp_begin>
name: BatChase
<bmp_end>
<frame> 0 launch
  pic: 0 state: 3000 wait: 2 next: 1 hit_Fa: 8 centerx: 20 centery: 20
  itr: kind: 3 x: 0 y: 0 w: 40 h: 40 catchingact: 1 1 caughtact: 130 130 itr_end:
<frame_end>
<frame> 1 chase
  pic: 1 state: 3000 wait: 2 next: 1 hit_Fa: 2 centerx: 20 centery: 20
  cpoint: kind: 1 x: 20 y: 20 vaction: 130 cpoint_end:
  itr: kind: 3 x: 0 y: 0 w: 40 h: 40 catchingact: 1 1 caughtact: 130 130 itr_end:
<frame_end>
"#;
        vfs.write_file("data/bat_chase.dat", encrypt_dat(bat_dat));

        AssetDb::load_from_vfs(edition, &vfs, "data/data.txt", None).expect("load synthetic db")
    }

    #[test]
    fn combo_dra_triggers_mp_deduction_and_frame_transition() {
        let db = build_synthetic_db(Edition::Vanilla);
        let (fidx, file) = db.file_by_id(11).unwrap();
        let traits = db.traits(fidx);
        let mut rng = Lf2Prng::new();
        let mut audio = Vec::new();

        let mut obj = Object::new();
        obj.file_idx = fidx;
        obj.hp = 500;
        obj.mp = 200;

        // Tick 1: press Defend
        object_handle_input(
            &mut obj,
            file,
            traits,
            &mut rng,
            &mut audio,
            InputState {
                defend: true,
                ..Default::default()
            },
            true,
            0,
        );
        // Tick 2: press Right
        object_handle_input(
            &mut obj,
            file,
            traits,
            &mut rng,
            &mut audio,
            InputState {
                right: true,
                ..Default::default()
            },
            true,
            0,
        );
        // Tick 3: press Attack -> triggers hit_Fa (frame 240, cost 50 MP)
        object_handle_input(
            &mut obj,
            file,
            traits,
            &mut rng,
            &mut audio,
            InputState {
                attack: true,
                ..Default::default()
            },
            true,
            0,
        );

        assert_eq!(obj.frame_id1, 240);
        assert_eq!(obj.mp, 150);
        assert_eq!(obj.facing, FACING_RIGHT);
    }

    #[test]
    fn attack_damage_defend_freeze_convert_and_broadphase_equivalence() {
        let db = build_synthetic_db(Edition::Vanilla);
        let mut pool = ObjectPool::new();
        let mut rng = Lf2Prng::new();
        let mut vrng = VisualRng::new(99);
        let mut audio = Vec::new();

        let freeze_idx = db.file_idx_by_id(FREEZE_DAT).unwrap();
        let davis_idx = db.file_idx_by_id(11).unwrap();
        let ball_idx = db.file_idx_by_id(200).unwrap();

        // Slot 0: Freeze punching at x=100
        pool.slots[0].file_idx = freeze_idx;
        pool.slots[0].team = 1;
        pool.slots[0].x = 100;
        pool.slots[0].z = 400;
        pool.slots[0].frame_id1 = 60;
        pool.slots[0].frame_id4 = 60;
        pool.exists[0] = true;

        // Slot 1: Davis standing at x=125
        pool.slots[1].file_idx = davis_idx;
        pool.slots[1].team = 2;
        pool.slots[1].x = 125;
        pool.slots[1].z = 400;
        pool.slots[1].frame_id1 = 0;
        pool.slots[1].frame_id4 = 0;
        pool.exists[1] = true;

        // Slot 10: enemy John Ball at x=120 -> Freeze punch should convert to Freeze Ball (209)!
        pool.slots[10].file_idx = ball_idx;
        pool.slots[10].team = 2;
        pool.slots[10].x = 120;
        pool.slots[10].z = 400;
        pool.slots[10].frame_id1 = 0;
        pool.slots[10].frame_id4 = 0;
        pool.exists[10] = true;

        // Verify X-sweep broadphase produces EXACT same pair set as O(N^2) pairwise check
        let mut brute = Vec::new();
        for i in 0..20usize {
            for j in (i + 1)..20usize {
                let si = ObjSlot(i as u16);
                let sj = ObjSlot(j as u16);
                if is_broadphase_overlap(&pool, &db, si, sj) {
                    brute.push((si, sj));
                }
                if is_broadphase_overlap(&pool, &db, sj, si) {
                    brute.push((sj, si));
                }
            }
        }
        let swept = attack::collect_broadphase_pairs_for_test(&mut pool, &db);
        assert_eq!(swept, brute);

        // Execute full attack cycle
        process_all_attacks(&mut pool, &db, &mut rng, &mut vrng, &mut audio, 0, 0);
        // Freeze punched John Ball (closest to x=100 at x=120) -> converted to FREEZE_BALL_DAT (209)
        assert_eq!(
            db.file(pool.slots[10].file_idx).unwrap().id,
            lf2_core::FREEZE_BALL_DAT
        );
        assert_eq!(pool.slots[10].frame_id1, 30);
        assert_eq!(pool.slots[10].team, 1);

        // Now move Davis closer and verify normal punch damage & spark
        pool.exists[10] = false;
        pool.slots[0].arest = 0;
        pool.slots[0].shaking = 0;
        pool.slots[1].shaking = 0;
        pool.slots[1].vrest_of_objects[0] = 0;
        let hp_before = pool.slots[1].hp;
        process_all_attacks(&mut pool, &db, &mut rng, &mut vrng, &mut audio, 0, 0);
        assert_eq!(pool.slots[1].hp, hp_before - 30);
        assert_eq!(pool.slots[1].dark_hp, 500 - 10);
        assert!(pool.slots[0].spark_count + pool.slots[1].spark_count >= 1);
    }

    #[test]
    fn rudolf_defaults_copy_transform_and_firzen_fusion() {
        let db = build_synthetic_db(Edition::Vanilla);
        let mut pool = ObjectPool::new();

        // a7a3cc7 / b2e6307: transformed_to_id MUST default to -1 (not 0!)
        assert_eq!(pool.slots[0].transformed_to_id, -1);
        assert_eq!(pool.slots[0].thrower_slot, None);
        assert_eq!(pool.slots[0].fusion_state, -1);

        // Rudolf (slot 0) executes copy_throw (frame 122, throwinjury: -1) on Julian (slot 1)
        let rudolf_idx = db.file_idx_by_id(5).unwrap();
        let julian_idx = db.file_idx_by_id(52).unwrap();
        pool.slots[0].file_idx = rudolf_idx;
        pool.slots[0].frame_id1 = 122;
        pool.slots[0].frame_id4 = 122;
        pool.slots[0].cpoint_catcher = 1;
        pool.exists[0] = true;

        pool.slots[1].file_idx = julian_idx;
        pool.slots[1].frame_id1 = 130;
        pool.slots[1].frame_id4 = 130;
        pool.slots[1].cpoint_caught = 0;
        pool.exists[1] = true;

        // Rudolf's clone (slot 20) should also copy Julian's file_idx!
        pool.slots[20].file_idx = rudolf_idx;
        pool.slots[20].clone = 0;
        pool.exists[20] = true;

        world_process_cpoint_chain(&mut pool, &db);
        assert_eq!(pool.slots[0].transformed_to_id, 52);
        assert_eq!(pool.slots[0].uid, 5);
        assert_eq!(pool.slots[0].file_idx, julian_idx);
        assert_eq!(pool.slots[20].file_idx, julian_idx);
        assert_eq!(pool.slots[1].cpoint_caught, -1);

        // Firzen fusion: Firen (slot 2) + Freeze (slot 3) running close at low HP -> Firzen (51)
        let firen_idx = db.file_idx_by_id(FIREN_DAT).unwrap();
        let freeze_idx = db.file_idx_by_id(FREEZE_DAT).unwrap();
        let firzen_idx = db.file_idx_by_id(FIRZEN_DAT).unwrap();
        pool.slots[2].file_idx = firen_idx;
        pool.slots[2].team = 1;
        pool.slots[2].hp = 150;
        pool.slots[2].x = 220;
        pool.slots[2].z = 400;
        pool.slots[2].frame_id1 = 9; // STATE_RUNNING
        pool.exists[2] = true;

        pool.slots[3].file_idx = freeze_idx;
        pool.slots[3].team = 1;
        pool.slots[3].hp = 140;
        pool.slots[3].x = 200;
        pool.slots[3].z = 400;
        pool.slots[3].frame_id1 = 9; // STATE_RUNNING
        pool.exists[3] = true;

        assert_eq!(
            db.file(firen_idx).unwrap().frames.get(9).unwrap().state,
            STATE_RUNNING
        );
        world_process_firzen_fusion(&mut pool, &db, 0);
        assert_eq!(pool.slots[2].file_idx, firzen_idx);
        assert_eq!(pool.slots[2].fusion_state, 1);
        assert_eq!(pool.slots[2].frame_id1, 290);
        assert!(!pool.exists[3]);
    }

    #[test]
    fn a7a3cc7_bat_symmetry_zero_speed_spread_hoe_drag_milk_and_teleport() {
        // 1. Zero-speed fan spread symmetry
        assert_eq!(compute_opoint_spread_vx(0.0, 3.5, FACING_RIGHT), 3.5);
        assert_eq!(compute_opoint_spread_vx(0.0, 3.5, FACING_LEFT), -3.5);
        assert_eq!(compute_opoint_spread_vx(10.0, 3.5, FACING_RIGHT), 6.5);

        // 2. Vanilla Bat launch velocity mirrors identically between right & left facing
        let db_van = build_synthetic_db(Edition::Vanilla);
        let bat_idx = db_van.file_idx_by_id(BAT_CHASE_DAT).unwrap();
        let mut launch_vxs = [0.0f64; 2];
        for (idx, facing) in [FACING_RIGHT, FACING_LEFT].into_iter().enumerate() {
            let mut pool = ObjectPool::new();
            let mut rng = Lf2Prng::new();
            pool.slots[10].file_idx = bat_idx;
            pool.slots[10].team = 1;
            pool.slots[10].x = 300;
            pool.slots[10].z = 400;
            pool.slots[10].facing = facing;
            pool.slots[10].frame_id1 = 0; // hit_Fa = 8
            pool.exists[10] = true;
            object_process_hit_fa(&mut pool, &db_van, &mut rng, ObjSlot(10));
            launch_vxs[idx] = pool.slots[50].x_velocity;
        }
        assert_eq!(
            launch_vxs[0], -launch_vxs[1],
            "Vanilla bat launch X velocity must mirror"
        );

        // 3. Vanilla Bat relative rounding vs truncation symmetry
        let mut audio = Vec::new();
        let bat_file = db_van.file(bat_idx).unwrap();
        let mut bat_r = Object::new();
        bat_r.file_idx = bat_idx;
        bat_r.frame_id1 = 1;
        bat_r.x = 100;
        bat_r.x_position = 100.0;
        bat_r.x_velocity = 1.6;
        let mut bat_l = bat_r.clone();
        bat_l.x_velocity = -1.6;
        object_physics_tick(&mut bat_r, bat_file, None, Edition::Vanilla, &mut audio, 0);
        object_physics_tick(&mut bat_l, bat_file, None, Edition::Vanilla, &mut audio, 0);
        assert_eq!(
            bat_r.x - 100,
            -(bat_l.x - 100),
            "Vanilla bat displacement rounds symmetrically"
        );

        // 4. Hoe air drag active in Vanilla, disabled in NTSD
        let db_ntsd = build_synthetic_db(Edition::Ntsd);
        let (hoe_v_idx, hoe_v_file) = db_van.file_by_id(HOE_DAT).unwrap();
        let (hoe_n_idx, hoe_n_file) = db_ntsd.file_by_id(HOE_DAT).unwrap();
        let mut hv = Object::new();
        hv.file_idx = hoe_v_idx;
        hv.frame_id1 = 40;
        hv.x_velocity = 10.0;
        let mut hn = hv.clone();
        hn.file_idx = hoe_n_idx;
        object_physics_tick(
            &mut hv,
            hoe_v_file,
            db_van.traits(hoe_v_idx),
            Edition::Vanilla,
            &mut audio,
            0,
        );
        object_physics_tick(
            &mut hn,
            hoe_n_file,
            db_ntsd.traits(hoe_n_idx),
            Edition::Ntsd,
            &mut audio,
            0,
        );
        assert!(
            (hv.x_position - 8.0).abs() < 1e-9,
            "Vanilla Hoe applies -0.2*vx drag"
        );
        assert!(
            (hn.x_position - 10.0).abs() < 1e-9,
            "NTSD Hoe disables drag"
        );

        // 5. Milk drinking restores HP/MP & Teleport finds nearest enemy
        let mut pool = ObjectPool::new();
        let mut rng = Lf2Prng::new();
        let davis_idx = db_van.file_idx_by_id(11).unwrap();
        let milk_idx = db_van.file_idx_by_id(MILK_DAT).unwrap();
        pool.slots[0].file_idx = davis_idx;
        pool.slots[0].team = 1;
        pool.slots[0].hp = 300;
        pool.slots[0].dark_hp = 320;
        pool.slots[0].frame_id1 = 17; // STATE_DRINKING
        pool.slots[0].weapon_type = 6;
        pool.slots[0].weapon_id = 10;
        pool.exists[0] = true;

        pool.slots[10].file_idx = milk_idx;
        pool.slots[10].hp = 200;
        pool.slots[10].weapon_type = -6;
        pool.slots[10].holder_id = 0;
        pool.exists[10] = true;

        assert_eq!(
            db_van
                .file(davis_idx)
                .unwrap()
                .frames
                .get(17)
                .unwrap()
                .state,
            STATE_DRINKING
        );
        for _ in 0..5 {
            world_process_weapons(&mut pool, &db_van, &mut rng);
        }
        assert!(
            pool.slots[0].hp > 300,
            "Milk drinking heals HP every 5 ticks"
        );

        // Teleport to nearest enemy (slot 1 at x=500, z=410)
        pool.slots[1].file_idx = davis_idx;
        pool.slots[1].team = 2;
        pool.slots[1].x = 500;
        pool.slots[1].z = 410;
        pool.slots[1].hp = 500;
        pool.exists[1] = true;
        pool.slots[0].facing = FACING_RIGHT;
        teleport_entity(&mut pool, &db_van, ObjSlot(0), TELEPORT_TO_ENEMY);
        assert_eq!(pool.slots[0].x, 380);
        assert_eq!(pool.slots[0].z, 411);
        assert_eq!(STATE_DIZZY, 16);
        let _ = FileIdx::NONE;
    }

    #[test]
    fn spread_sign_symmetry_and_sim_observer_hooks() {
        // Complete sign table for compute_opoint_spread_vx (a2b142b)
        assert_eq!(compute_opoint_spread_vx(0.0, 5.0, FACING_RIGHT), 5.0);
        assert_eq!(compute_opoint_spread_vx(0.0, 5.0, FACING_LEFT), -5.0);
        assert_eq!(compute_opoint_spread_vx(0.0, -5.0, FACING_RIGHT), -5.0);
        assert_eq!(compute_opoint_spread_vx(0.0, -5.0, FACING_LEFT), 5.0);
        assert_eq!(compute_opoint_spread_vx(10.0, 3.0, FACING_RIGHT), 7.0);
        assert_eq!(compute_opoint_spread_vx(10.0, -3.0, FACING_RIGHT), 7.0);
        assert_eq!(compute_opoint_spread_vx(-10.0, -3.0, FACING_LEFT), -7.0);
        assert_eq!(compute_opoint_spread_vx(-10.0, 3.0, FACING_LEFT), -7.0);

        // SimObserver records frame_enter on combo transition AND cpoint chain
        struct RecObs {
            enters: Vec<(u16, u32)>,
        }
        impl SimObserver for RecObs {
            fn on_frame_enter(&mut self, slot: ObjSlot, frame: u32) {
                self.enters.push((slot.0, frame));
            }
        }

        let db = build_synthetic_db(Edition::Vanilla);
        let (fidx, file) = db.file_by_id(11).unwrap();
        let traits = db.traits(fidx);
        let mut rng = Lf2Prng::new();
        let mut audio = Vec::new();
        let mut obs = RecObs { enters: Vec::new() };

        let mut obj = Object::new();
        obj.file_idx = fidx;
        obj.hp = 500;
        obj.mp = 200;
        object_handle_input_observed(
            &mut obj,
            ObjSlot(2),
            file,
            traits,
            &mut rng,
            &mut audio,
            InputState {
                defend: true,
                ..Default::default()
            },
            true,
            0,
            &mut obs,
        );
        object_handle_input_observed(
            &mut obj,
            ObjSlot(2),
            file,
            traits,
            &mut rng,
            &mut audio,
            InputState {
                right: true,
                ..Default::default()
            },
            true,
            0,
            &mut obs,
        );
        object_handle_input_observed(
            &mut obj,
            ObjSlot(2),
            file,
            traits,
            &mut rng,
            &mut audio,
            InputState {
                attack: true,
                ..Default::default()
            },
            true,
            0,
            &mut obs,
        );
        assert!(obs.enters.contains(&(2, 240)));

        // Cpoint chain hook (#4)
        let mut pool = ObjectPool::new();
        pool.slots[0].file_idx = fidx;
        pool.slots[0].frame_id1 = 121;
        pool.slots[0].frame_id4 = 121;
        pool.slots[0].cpoint_catcher = 1;
        pool.slots[0].cpoint_hold_timer = 100;
        pool.slots[0].click_attack = true;
        pool.slots[0].attack_press = 5;
        pool.exists[0] = true;

        pool.slots[1].file_idx = fidx;
        pool.slots[1].frame_id1 = 130;
        pool.slots[1].frame_id4 = 130;
        pool.slots[1].cpoint_caught = 0;
        pool.exists[1] = true;

        world_process_cpoint_chain_observed(&mut pool, &db, &mut obs);
        assert!(obs.enters.contains(&(0, 122)));
    }

    #[test]
    fn super_armor_guard_break_stunless_dot_and_weapon_despawn() {
        use lf2_core::JULIAN_DAT;

        let mut vfs = MemoryVfs::new();
        vfs.write_file(
            "data/data.txt",
            br#"
<object>
id: 11  type: 0 file: data\davis.dat
id: 52  type: 0 file: data\julian.dat
id: 101 type: 1 file: data\hoe.dat
id: 208 type: 3 file: data\pierce.dat
<object_end>
<background>
id: 0 file: bg\arena.dat
<background_end>
"#
            .to_vec(),
        );
        vfs.write_file(
            "bg/arena.dat",
            encrypt_dat(b"name: Arena\nwidth: 2400\nzboundary: 350 500\n"),
        );

        let fighter_dat = br#"
<bmp_begin>
name: Fighter
<bmp_end>
<frame> 0 standing
  pic: 0 state: 0 wait: 5 next: 0 centerx: 40 centery: 79
  bdy: kind: 0 x: 20 y: 10 w: 40 h: 65 bdy_end:
<frame_end>
<frame> 60 heavy_hit
  pic: 1 state: 3 wait: 4 next: 0 centerx: 40 centery: 79
  itr: kind: 0 x: 20 y: 10 w: 60 h: 65 dvx: 6 fall: 20 bdefend: 35 injury: 40 itr_end:
  bdy: kind: 0 x: 20 y: 10 w: 40 h: 65 bdy_end:
<frame_end>
<frame> 61 dot_hit
  pic: 1 state: 3 wait: 4 next: 0 centerx: 40 centery: 79
  itr: kind: 0 x: 20 y: 10 w: 60 h: 65 fall: -5 injury: 12 itr_end:
  bdy: kind: 0 x: 20 y: 10 w: 40 h: 65 bdy_end:
<frame_end>
<frame> 110 defend
  pic: 2 state: 7 wait: 5 next: 0 centerx: 40 centery: 79
  bdy: kind: 0 x: 20 y: 10 w: 40 h: 65 bdy_end:
<frame_end>
<frame> 112 broken
  pic: 3 state: 8 wait: 5 next: 0 centerx: 40 centery: 79
  bdy: kind: 0 x: 20 y: 10 w: 40 h: 65 bdy_end:
<frame_end>
<frame> 121 vortex_catch
  pic: 4 state: 9 wait: 5 next: 121 centerx: 40 centery: 79
  cpoint: kind: 1 x: 40 y: -999 vaction: 130 cpoint_end:
<frame_end>
<frame> 130 caught
  pic: 5 state: 10 wait: 5 next: 130 centerx: 40 centery: 79
  cpoint: kind: 2 x: 40 y: 40 cpoint_end:
<frame_end>
<frame> 190 weapon_despawn_frame
  pic: 6 state: 0 wait: 5 next: 0 centerx: 40 centery: 79
  wpoint: kind: 1 x: 40 y: 50 weaponact: 400 wpoint_end:
<frame_end>
"#;
        vfs.write_file("data/davis.dat", encrypt_dat(fighter_dat));
        vfs.write_file("data/julian.dat", encrypt_dat(fighter_dat));
        vfs.write_file(
            "data/hoe.dat",
            encrypt_dat(b"<bmp_begin>\nname: Hoe\nweapon_hp: 100\n<bmp_end>\n<frame> 0 i pic: 0 state: 1004 wait: 5 next: 0 centerx: 10 centery: 10 wpoint: kind: 2 x: 5 y: 5 wpoint_end: <frame_end>\n"),
        );
        vfs.write_file(
            "data/pierce.dat",
            encrypt_dat(b"<bmp_begin>\nname: Pierce\n<bmp_end>\n<frame> 0 fly pic: 0 state: 3000 wait: 5 next: 0 centerx: 20 centery: 20 itr: kind: 0 x: 0 y: 0 w: 60 h: 60 injury: 30 fall: 20 itr_end: <frame_end>\n"),
        );

        let db = AssetDb::load_from_vfs(Edition::Vanilla, &vfs, "data/data.txt", None).unwrap();
        let davis_idx = db.file_idx_by_id(11).unwrap();
        let julian_idx = db.file_idx_by_id(JULIAN_DAT).unwrap();
        let hoe_idx = db.file_idx_by_id(HOE_DAT).unwrap();

        // 1. Guard break: bdefend >= 31 forces frame 112 when defending (110)
        let mut pool = ObjectPool::new();
        let mut rng = Lf2Prng::new();
        let mut vrng = VisualRng::new(7);
        let mut audio = Vec::new();
        pool.slots[0].file_idx = davis_idx;
        pool.slots[0].team = 1;
        pool.slots[0].x = 100;
        pool.slots[0].z = 400;
        pool.slots[0].frame_id1 = 60;
        pool.slots[0].frame_id4 = 60;
        pool.exists[0] = true;

        pool.slots[1].file_idx = davis_idx;
        pool.slots[1].team = 2;
        pool.slots[1].x = 110;
        pool.slots[1].z = 400;
        pool.slots[1].facing = FACING_LEFT;
        pool.slots[1].frame_id1 = 110;
        pool.slots[1].frame_id4 = 110;
        pool.slots[1].bdefend = 10;
        pool.exists[1] = true;

        does_attack_success(&mut pool, &db, &mut rng, ObjSlot(0), ObjSlot(1), 0);
        assert!(pool.slots[0].successful_attacks > 0);
        attack_process(
            &mut pool,
            &db,
            &mut rng,
            &mut vrng,
            &mut audio,
            ObjSlot(0),
            0,
        );
        assert_eq!(
            pool.slots[1].frame_id1, 112,
            "bdefend >= 31 breaks guard into frame 112"
        );

        // 2. SuperArmor (Julian) absorbs light hit (hp reduced, stays standing frame 0)
        //    AND negative itr.fall < 0 deals stunless DoT
        let mut pool2 = ObjectPool::new();
        pool2.slots[0].file_idx = davis_idx;
        pool2.slots[0].team = 1;
        pool2.slots[0].x = 100;
        pool2.slots[0].z = 400;
        pool2.slots[0].frame_id1 = 61;
        pool2.slots[0].frame_id4 = 61;
        pool2.exists[0] = true;

        pool2.slots[1].file_idx = julian_idx;
        pool2.slots[1].team = 2;
        pool2.slots[1].x = 110;
        pool2.slots[1].z = 400;
        pool2.slots[1].hp = 500;
        pool2.slots[1].frame_id1 = 0;
        pool2.slots[1].frame_id4 = 0;
        pool2.exists[1] = true;

        does_attack_success(&mut pool2, &db, &mut rng, ObjSlot(0), ObjSlot(1), 0);
        assert!(pool2.slots[0].successful_attacks > 0);
        attack_process(
            &mut pool2,
            &db,
            &mut rng,
            &mut vrng,
            &mut audio,
            ObjSlot(0),
            0,
        );
        assert!(pool2.slots[1].hp < 500);
        assert_eq!(
            pool2.slots[1].frame_id1, 0,
            "Stunless DoT (fall < 0) + SuperArmor keeps standing"
        );

        // 3. cpoint y: -999 preserves victim altitude
        let mut pool3 = ObjectPool::new();
        pool3.slots[0].file_idx = davis_idx;
        pool3.slots[0].frame_id1 = 121;
        pool3.slots[0].cpoint_catcher = 1;
        pool3.slots[0].x = 200;
        pool3.slots[0].y = 0;
        pool3.slots[0].z = 400;
        pool3.exists[0] = true;

        pool3.slots[1].file_idx = davis_idx;
        pool3.slots[1].frame_id1 = 130;
        pool3.slots[1].cpoint_caught = 0;
        pool3.slots[1].x = 220;
        pool3.slots[1].y = -120;
        pool3.slots[1].z = 400;
        pool3.exists[1] = true;

        world_process_cpoint_sync(&mut pool3, &db);
        assert_eq!(
            pool3.slots[1].y, -120,
            "cpoint y <= -500 must preserve victim altitude"
        );

        // 4. weaponact >= 400 despawns held weapon cleanly
        pool3.slots[0].frame_id1 = 190;
        pool3.slots[0].weapon_type = 1;
        pool3.slots[0].weapon_id = 10;
        pool3.slots[10].file_idx = hoe_idx;
        pool3.slots[10].weapon_type = -1;
        pool3.slots[10].holder_id = 0;
        pool3.exists[10] = true;
        world_process_weapons(&mut pool3, &db, &mut rng);
        assert!(!pool3.exists[10], "weaponact >= 400 despawns held weapon");
        assert_eq!(pool3.slots[0].weapon_type, 0);
    }

    #[test]
    fn ai_vanilla_kate_ntsd_specials_and_jan_fallthrough() {
        use lf2_core::{GameMode, HENRY_DAT, JAN_DAT, JULIAN_DAT, MAX_OBJECTS};

        let mut vfs = MemoryVfs::new();
        vfs.write_file(
            "data/data.txt",
            br#"
<object>
id: 3   type: 0 file: data\firen_kate.dat
id: 4   type: 0 file: data\henry_or_sai.dat
id: 7   type: 0 file: data\kate_or_firen.dat
id: 11  type: 0 file: data\davis.dat
id: 36  type: 0 file: data\jan.dat
id: 52  type: 0 file: data\julian.dat
<object_end>
<background>
id: 0 file: bg\arena.dat
<background_end>
"#
            .to_vec(),
        );
        vfs.write_file(
            "bg/arena.dat",
            encrypt_dat(b"name: Arena\nwidth: 20000\nzboundary: 300 500\n"),
        );

        let generic_fighter = br#"
<bmp_begin>
name: Fighter
<bmp_end>
<frame> 0 standing
  pic: 0 state: 0 wait: 5 next: 0 centerx: 40 centery: 79 hit_Fa: 240 hit_Ua: 250 hit_ja: 260
  bdy: kind: 0 x: 20 y: 10 w: 40 h: 65 bdy_end:
<frame_end>
<frame> 120 stance
  pic: 1 state: 3 wait: 5 next: 0 centerx: 40 centery: 79 hit_a: 150
  bdy: kind: 0 x: 20 y: 10 w: 40 h: 65 bdy_end:
<frame_end>
<frame> 150 followup
  pic: 2 state: 3 wait: 5 next: 0 mp: 20 centerx: 40 centery: 79
<frame_end>
<frame> 170 charge
  pic: 3 state: 17 wait: 5 next: 170 centerx: 40 centery: 79
<frame_end>
<frame> 240 special_fa
  pic: 4 state: 3 wait: 5 next: 0 mp: 50 centerx: 40 centery: 79
<frame_end>
<frame> 250 special_ua
  pic: 5 state: 3 wait: 5 next: 0 mp: 50 centerx: 40 centery: 79
<frame_end>
<frame> 260 chakra_start
  pic: 6 state: 17 wait: 5 next: 170 mp: 0 centerx: 40 centery: 79
<frame_end>
"#;
        for p in [
            "data/firen_kate.dat",
            "data/henry_or_sai.dat",
            "data/kate_or_firen.dat",
            "data/davis.dat",
            "data/jan.dat",
            "data/julian.dat",
        ] {
            vfs.write_file(p, encrypt_dat(generic_fighter));
        }

        // 1. 100,000 unbounded nearest target search
        let db_van = AssetDb::load_from_vfs(Edition::Vanilla, &vfs, "data/data.txt", None).unwrap();
        let mut pool = ObjectPool::new();
        let davis_idx = db_van.file_idx_by_id(11).unwrap();
        pool.slots[0].file_idx = davis_idx;
        pool.slots[0].team = 1;
        pool.slots[0].x = 100;
        pool.slots[0].z = 400;
        pool.exists[0] = true;

        pool.slots[1].file_idx = davis_idx;
        pool.slots[1].team = 2;
        pool.slots[1].x = 12_000; // Far beyond old 3000px cap!
        pool.slots[1].z = 400;
        pool.exists[1] = true;
        assert_eq!(
            ai_find_nearest_target(&pool, &db_van, ObjSlot(0)),
            Some(ObjSlot(1))
        );

        // 2. Vanilla Jan heal fallthrough: when all allies are full HP, Jan does NOT freeze;
        //    she can trigger DUA when RNG hits 0x72 % 10 == 0
        let jan_idx = db_van.file_idx_by_id(JAN_DAT).unwrap();
        pool.slots[0].file_idx = jan_idx;
        pool.slots[0].mp = 400;
        pool.slots[1].x = 300;
        let mut jan_used_dua = false;
        let mut rng = Lf2Prng::new();
        for _ in 0..80 {
            pool.slots[0].click_dua = 0;
            pool.slots[0].click_duj = 0;
            if ai_evaluate_character_special(
                &mut pool, &db_van, &mut rng, 1, 0, 0, 0, 0, 200, 1, 2000, 0, 0,
            ) && pool.slots[0].click_dua == 3
            {
                jan_used_dua = true;
                break;
            }
        }
        assert!(
            jan_used_dua,
            "Jan must fall through heal check when no ally is injured"
        );

        // 3. NTSD AI: chakra release (state 17), multi-stage stance follow-up (frame 120 -> hit_a 150),
        //    and melee approach for ID 4 (Sai) instead of Henry 170px standoff kiting!
        let db_ntsd = AssetDb::load_from_vfs(Edition::Ntsd, &vfs, "data/data.txt", None).unwrap();
        let sai_idx = db_ntsd.file_idx_by_id(HENRY_DAT).unwrap();
        let mut npool = ObjectPool::new();
        npool.slots[0].file_idx = sai_idx;
        npool.slots[0].team = 1;
        npool.slots[0].x = 200;
        npool.slots[0].z = 400;
        npool.slots[0].mp = 350;
        npool.slots[0].frame_id1 = 170; // state 17 chakra charge
        npool.exists[0] = true;

        npool.slots[1].file_idx = sai_idx;
        npool.slots[1].team = 2;
        npool.slots[1].x = 500;
        npool.slots[1].z = 400;
        npool.exists[1] = true;

        let mut rng_n = Lf2Prng::new();
        rng_n.reseed(42);
        let released = ai_evaluate_character_special(
            &mut npool, &db_ntsd, &mut rng_n, 1, 0, 17, 0, 0, 300, 1, 2000, 0, 0,
        );
        assert!(
            released && npool.slots[0].click_attack,
            "NTSD releases state 17 charge at MP >= 320"
        );

        // Multi-stage stance follow-up on frame 120 (state 3) -> click_attack
        npool.slots[0].frame_id1 = 120;
        npool.slots[0].click_attack = false;
        let followed = ai_evaluate_character_special(
            &mut npool, &db_ntsd, &mut rng_n, 1, 0, 3, 0, 0, 300, 1, 2000, 0, 0,
        );
        assert!(
            followed && npool.slots[0].click_attack,
            "NTSD executes multi-stage jutsu follow-up"
        );

        // Sai at dx = 120 (< 170px Henry standoff, > 60px melee threshold) walks RIGHT to close in!
        npool.slots[0].frame_id1 = 0;
        npool.slots[0].mp = 0;
        npool.slots[1].x = 320;
        let params = AiWorldParams {
            mode: GameMode::Vs as i32,
            difficulty: -1,
            stage_width: 2000,
            zboundary_min: 300,
            zboundary_max: 500,
            stage_bound: 2000,
            ..Default::default()
        };
        ai_control_object(&mut npool, &db_ntsd, &mut rng_n, ObjSlot(0), &params);
        assert!(
            npool.slots[0].click_right,
            "NTSD ID 4 approaches melee instead of 170px archer kiting"
        );

        // 4. Kate edition ID 7 uses generic hit_Fa without Firen frame collision
        let db_kate = AssetDb::load_from_vfs(Edition::Kate2, &vfs, "data/data.txt", None).unwrap();
        let kate_idx = db_kate.file_idx_by_id(7).unwrap();
        let mut kpool = ObjectPool::new();
        kpool.slots[0].file_idx = kate_idx;
        kpool.slots[0].team = 1;
        kpool.slots[0].x = 100;
        kpool.slots[0].z = 400;
        kpool.slots[0].mp = 300;
        kpool.exists[0] = true;
        kpool.slots[1].file_idx = kate_idx;
        kpool.slots[1].team = 2;
        kpool.slots[1].x = 350;
        kpool.slots[1].z = 400;
        kpool.exists[1] = true;
        let mut kate_fired = false;
        for _ in 0..80 {
            kpool.slots[0].click_dra = 0;
            if ai_evaluate_character_special(
                &mut kpool, &db_kate, &mut rng_n, 1, 0, 0, 0, 0, 250, 1, 2000, 0, 0,
            ) && kpool.slots[0].click_dra == 3
            {
                kate_fired = true;
                break;
            }
        }
        assert!(kate_fired, "Kate ID 7 casts frame-verified hit_Fa special");
        let _ = (JULIAN_DAT, MAX_OBJECTS);
    }

    #[test]
    fn stage_nine_invariants_hero_bag_rollback_and_380_slot_eviction() {
        use lf2_core::{CRIMINAL_DAT, MAX_OBJECTS, STAGE_META_HERO_ID};

        let mut vfs = MemoryVfs::new();
        vfs.write_file(
            "data/data.txt",
            br#"
<object>
id: 1   type: 0 file: data\f.dat
id: 2   type: 0 file: data\f.dat
id: 4   type: 0 file: data\f.dat
id: 5   type: 0 file: data\f.dat
id: 6   type: 0 file: data\f.dat
id: 7   type: 0 file: data\f.dat
id: 8   type: 0 file: data\f.dat
id: 9   type: 0 file: data\f.dat
id: 10  type: 0 file: data\f.dat
id: 11  type: 0 file: data\f.dat
id: 30  type: 0 file: data\f.dat
id: 31  type: 0 file: data\f.dat
id: 32  type: 0 file: data\f.dat
id: 300 type: 5 file: data\crim.dat
<object_end>
<background>
id: 0 file: bg\arena.dat
<background_end>
"#
            .to_vec(),
        );
        vfs.write_file(
            "bg/arena.dat",
            encrypt_dat(b"name: A\nwidth: 2400\nzboundary: 350 470\n"),
        );
        vfs.write_file(
            "data/f.dat",
            encrypt_dat(b"<bmp_begin>\nname: F\n<bmp_end>\n<frame> 0 i pic: 0 state: 0 wait: 5 next: 0 centerx: 40 centery: 79 <frame_end>\n<frame> 9 r pic: 0 state: 2 wait: 5 next: 9 centerx: 40 centery: 79 <frame_end>\n"),
        );
        vfs.write_file(
            "data/crim.dat",
            encrypt_dat(b"<bmp_begin>\nname: Crim\n<bmp_end>\n<frame> 0 i pic: 0 state: 0 wait: 5 next: 0 centerx: 40 centery: 79 <frame_end>\n"),
        );
        let stage_dat = br#"
<stage>
id: 0
<phase> bound: 1200 when_clear_goto_phase: 2
  id: 300 hp: 100 times: 1 x: 800
  id: 30 hp: 100 times: 2 ratio: 1.5 x: 900 <boss>
  id: 31 hp: 80 x: 950 <soldier>
<phase_end>
<phase> bound: 1500
  id: 30 hp: 50 times: 1
<phase_end>
<phase> bound: 1800
  id: 1000 hp: 200 times: 1 x: 1600
<phase_end>
<stage_end>
"#;
        vfs.write_file("data/stage.dat", encrypt_dat(stage_dat));
        let db = AssetDb::load_from_vfs(
            Edition::Vanilla,
            &vfs,
            "data/data.txt",
            Some("data/stage.dat"),
        )
        .unwrap();

        // 1. Difficulty HP scaling (-1 -> 1.5x) exempts CRIMINAL_DAT (300), ratio*H scaling,
        //    15-tick dwell, boss-kill soldier clear, when_clear_goto_phase -> 2!
        let mut pool = ObjectPool::new();
        let mut rng = Lf2Prng::new();
        let mut st = StageRuntime::new();
        st.set_difficulty(-1); // CRAZY: 1.5x HP
        st.set_human_player_count(2); // floor(2 * 1.5 * 2) = 6 total_times -> 1 active + 5 remaining
        st.start_stage(0, &mut pool, &db, &mut rng);

        assert_eq!(st.active_queue.len(), 3);
        let crim_slot = st.active_queue[0].active_obj_slot as usize;
        assert_eq!(
            db.file(pool.slots[crim_slot].file_idx).unwrap().id,
            CRIMINAL_DAT
        );
        assert_eq!(
            pool.slots[crim_slot].hp, 100,
            "id 300 exempt from difficulty HP scaling"
        );

        let boss_slot = st.active_queue[1].active_obj_slot as usize;
        assert_eq!(
            pool.slots[boss_slot].hp, 150,
            "CRAZY scales regular enemy HP by 1.5x"
        );
        assert_eq!(
            st.active_queue[1].remaining_times, 5,
            "floor(2 * 1.5 * 2) - 1 = 5"
        );
        assert_eq!(
            st.active_queue[2].remaining_times, 49,
            "<soldier> sets times = 50 -> 49 remaining"
        );

        // 15-tick minimum dwell
        for _ in 0..14 {
            st.tick_active_spawns(&mut pool, &db, &mut rng);
            assert!(st.has_pending_required_enemies(&db));
        }

        // Kill boss & exhaust its remaining_times -> soldier remaining_times drops to 0!
        st.active_queue[1].remaining_times = 0;
        pool.slots[boss_slot].hp = 0;
        st.tick_active_spawns(&mut pool, &db, &mut rng);
        assert_eq!(
            st.active_queue[2].remaining_times, 0,
            "Boss death clears soldier respawn queue"
        );

        // when_clear_goto_phase: 2 skips phase 1 and jumps straight to phase 2!
        let (advanced, _) = st.advance_phase_and_spawn(&mut pool, &db, &mut rng);
        assert!(advanced);
        assert_eq!(
            st.current_phase, 2,
            "when_clear_goto_phase jumps to phase 2"
        );

        // 2. Hero-bag rollback determinism (zero static leakage!)
        let mut st_a = StageRuntime::new();
        let mut st_b = st_a.clone();
        let mut rng_a = Lf2Prng::new();
        let mut rng_b = rng_a.clone();
        let mut pool_a = ObjectPool::new();
        let mut pool_b = ObjectPool::new();
        let mut ids_a = Vec::new();
        let mut ids_b = Vec::new();
        for _ in 0..12 {
            let mut u_a = StageUnitSpawnState {
                id: STAGE_META_HERO_ID as i32,
                ..Default::default()
            };
            let mut u_b = StageUnitSpawnState {
                id: STAGE_META_HERO_ID as i32,
                ..Default::default()
            };
            let sa = st_a.spawn_unit(
                &mut pool_a,
                &db,
                &mut rng_a,
                &mut u_a,
                0,
                StageSpawnEnv::default(),
            ) as usize;
            let sb = st_b.spawn_unit(
                &mut pool_b,
                &db,
                &mut rng_b,
                &mut u_b,
                0,
                StageSpawnEnv::default(),
            ) as usize;
            ids_a.push(db.file(pool_a.slots[sa].file_idx).unwrap().id);
            ids_b.push(db.file(pool_b.slots[sb].file_idx).unwrap().id);
        }
        assert_eq!(
            ids_a, ids_b,
            "Instance-owned hero_bag is 100% rollback deterministic"
        );

        // 3. 380-slot (20..400) dynamic eviction when pool is completely full of team-1 recruits
        let mut full_pool = ObjectPool::new();
        let bandit_idx = db.file_idx_by_id(30).unwrap();
        for s in 20..MAX_OBJECTS {
            full_pool.slots[s].file_idx = bandit_idx;
            full_pool.slots[s].team = 1;
            full_pool.slots[s].owner = s as i32;
            full_pool.slots[s].hp = 180;
            full_pool.slots[s].max_hp = if s == 250 { 120 } else { 180 };
            full_pool.exists[s] = true;
        }
        let mut st_evict = StageRuntime::new();
        st_evict.active_queue.push(StageActiveQueueSlot {
            unit_state: StageUnitSpawnState {
                id: 31,
                hp: 100,
                ..Default::default()
            },
            remaining_times: 0,
            active_obj_slot: -1,
            cooldown: 0,
            is_boss: false,
            is_soldier: false,
            is_ambient_loop: false,
        });
        let evicted = st_evict.spawn_queued_unit(
            &mut full_pool,
            &db,
            &mut rng_a,
            0,
            0,
            StageSpawnEnv::default(),
        );
        assert_eq!(
            evicted, 250,
            "Must evict the weakest ordinary recruit (slot 250, max_hp=120)"
        );
        assert_eq!(db.file(full_pool.slots[250].file_idx).unwrap().id, 31);
    }

    #[test]
    fn survival_battle_and_tournament_directors() {
        use lf2_core::JULIAN_DAT;

        // 1. Survival: Kate1 wave 50 boss fallback (38) vs Vanilla (52) + vitals + curtain
        let mut surv = SurvivalRuntime::new(SurvivalDifficulty::Normal);
        assert_eq!(surv.calculate_heal_amount(), 150);
        let w50_k1 = surv.generate_wave(Edition::Kate1, 50);
        let w50_van = surv.generate_wave(Edition::Vanilla, 50);
        assert_eq!(w50_k1.spawns.last().unwrap().id, 38);
        assert_eq!(w50_van.spawns.last().unwrap().id, JULIAN_DAT);

        let mut pool = ObjectPool::new();
        pool.slots[0].hp = 0;
        pool.slots[0].max_hp = 500;
        pool.exists[0] = true;
        pool.slots[1].hp = 200;
        pool.slots[1].max_hp = 500;
        pool.exists[1] = true;
        surv.apply_wave_clear_vitals(&mut pool, &[ObjSlot(0), ObjSlot(1)]);
        assert_eq!(pool.slots[0].hp, 5);
        assert_eq!(pool.slots[0].mp, 500);
        assert_eq!(pool.slots[1].hp, 350);

        for _ in 0..200 {
            if surv.is_curtain_finished() {
                break;
            }
            surv.update_curtain_step(true);
        }
        assert!(surv.is_curtain_finished());

        // 2. Battle mode edition pic_no_gain & NTSD skip {33, 39, 122, 123}
        assert_eq!(battle_team1_pic_no_gain(Edition::Vanilla, 30), 140);
        assert_eq!(battle_team1_pic_no_gain(Edition::Vanilla, 0x25), 0x72);
        assert_eq!(battle_team1_pic_no_gain(Edition::Kate2, 30), 280);
        assert_eq!(battle_team1_pic_no_gain(Edition::Ntsd, 30), 140);
        assert_eq!(battle_team1_pic_no_gain(Edition::Ntsd, 31), 0);

        let mut army1 = BattleArmy {
            team_id: 1,
            ..Default::default()
        };
        apply_authentic_battle_preset(&mut army1, 2, 3);
        let mut army2 = BattleArmy {
            team_id: 2,
            ..Default::default()
        };
        apply_archetype_preset(&mut army2, BattleArchetype::None, 10);
        let mut bsim = BattleSkirmishRuntime::new();
        bsim.add_army(army1);
        bsim.add_army(army2);
        bsim.step_simulation();
        assert!(bsim.battle_over);
        assert_eq!(bsim.winning_team, 1);

        // 3. Tournament: excludes id 99 & NTSD {33,39,55}, completes 8-player CPU bracket,
        //    preserves authentic "Prelminar" filename spelling
        let mut rng = Lf2Prng::new();
        let mut tm = TournamentManager::new();
        tm.init(TournamentMatchType::Match1On1, 8);
        tm.shuffle_bracket(&mut rng);
        tm.autofill_randoms(&[1, 2, 33, 39, 55, 99], Edition::Ntsd, &mut rng);
        for c in &tm.contestants {
            assert!(
                c.char_id == 1 || c.char_id == 2,
                "Must exclude 99 and NTSD summons 33/39/55"
            );
        }
        assert!(tm
            .format_replay_filename(TournamentRound::Preliminar, 2026, 1, 1, 0, 0, 0)
            .ends_with("_1on1_Prelminar.lfr"));

        let mut matches_played = 0;
        while let Some(mut m) = tm.find_next_match() {
            assert!(tm.simulate_cpu_match(&mut m, &mut rng));
            matches_played += 1;
        }
        assert_eq!(matches_played, 7);
        assert!(tm.is_tournament_finished());
        assert!(tm.champion_slot().is_some());
    }

    #[test]
    fn world_state_12_step_pipeline_hooks_double_fusion_and_rollback_equivalence() {
        use lf2_core::VirtualKey;

        let mut vfs = MemoryVfs::new();
        vfs.write_file(
            "data/data.txt",
            br#"
<object>
id: 7   type: 0 file: data\firen.dat
id: 8   type: 0 file: data\freeze.dat
id: 11  type: 0 file: data\davis.dat
id: 51  type: 0 file: data\firzen.dat
id: 101 type: 1 file: data\hoe.dat
id: 122 type: 6 file: data\milk.dat
id: 200 type: 3 file: data\ball.dat
id: 998 type: 3 file: data\etc.dat
id: 999 type: 3 file: data\broken.dat
<object_end>
<background>
id: 0 file: bg\arena.dat
<background_end>
"#
            .to_vec(),
        );
        vfs.write_file(
            "bg/arena.dat",
            encrypt_dat(b"name: Arena\nwidth: 2400\nzboundary: 350 470\n"),
        );

        let fighter_dat = br#"
<bmp_begin>
name: Fighter
walking_frame_rate 3
walking_speed 4.0
walking_speedz 2.0
running_frame_rate 3
running_speed 8.0
running_speedz 2.0
jump_height -16.0
jump_distance 8.0
jump_distancez 3.0
<bmp_end>
<frame> 0 standing
  pic: 0 state: 0 wait: 5 next: 0 centerx: 40 centery: 79 hit_Fa: 240
  bdy: kind: 0 x: 20 y: 10 w: 40 h: 65 bdy_end:
<frame_end>
<frame> 110 defend
  pic: 1 state: 7 wait: 5 next: 0 centerx: 40 centery: 79 hit_Fa: 240
  bdy: kind: 0 x: 20 y: 10 w: 40 h: 65 bdy_end:
<frame_end>
<frame> 240 fan_cast
  pic: 2 state: 3 wait: 2 next: 0 mp: 20 centerx: 40 centery: 79
  opoint: kind: 1 x: 50 y: 40 action: 0 dvx: 0 dvy: 0 oid: 200 facing: 30 opoint_end:
  bdy: kind: 0 x: 20 y: 10 w: 40 h: 65 bdy_end:
<frame_end>
"#;
        for p in [
            "data/firen.dat",
            "data/freeze.dat",
            "data/davis.dat",
            "data/firzen.dat",
        ] {
            vfs.write_file(p, encrypt_dat(fighter_dat));
        }
        vfs.write_file(
            "data/ball.dat",
            encrypt_dat(b"<bmp_begin>\nname: Ball\n<bmp_end>\n<frame> 0 fly pic: 0 state: 3000 wait: 5 next: 0 centerx: 10 centery: 10 <frame_end>\n"),
        );
        vfs.write_file(
            "data/hoe.dat",
            encrypt_dat(b"<bmp_begin>\nname: Hoe\nweapon_hp: 100\n<bmp_end>\n<frame> 0 idle pic: 0 state: 1004 wait: 5 next: 0 centerx: 10 centery: 10 <frame_end>\n"),
        );
        vfs.write_file(
            "data/milk.dat",
            encrypt_dat(b"<bmp_begin>\nname: Milk\nweapon_hp: 100\n<bmp_end>\n<frame> 0 idle pic: 0 state: 1004 wait: 5 next: 0 centerx: 10 centery: 10 <frame_end>\n"),
        );
        vfs.write_file(
            "data/etc.dat",
            encrypt_dat(b"<bmp_begin>\nname: Etc\n<bmp_end>\n<frame> 0 f0 pic: 0 state: 0 wait: 5 next: 999 centerx: 10 centery: 10 <frame_end>\n<frame> 2 stay pic: 0 state: 0 wait: 5 next: 999 centerx: 10 centery: 10 <frame_end>\n"),
        );
        vfs.write_file(
            "data/broken.dat",
            encrypt_dat(b"<bmp_begin>\nname: Broken\n<bmp_end>\n<frame> 0 b pic: 0 state: 0 wait: 5 next: 999 centerx: 10 centery: 10 <frame_end>\n"),
        );

        let db = AssetDb::load_from_vfs(Edition::Vanilla, &vfs, "data/data.txt", None).unwrap();

        struct FullObs {
            enters: Vec<(u16, u32)>,
            spawns: Vec<(i32, u32)>,
        }
        impl SimObserver for FullObs {
            fn on_frame_enter(&mut self, slot: ObjSlot, frame: u32) {
                self.enters.push((slot.0, frame));
            }
            fn on_opoint_spawn(&mut self, owner: i32, file_id: u32) {
                self.spawns.push((owner, file_id));
            }
        }

        let mut world = WorldState::new(Edition::Vanilla);
        world.spawn_fighter(&db, 0, 11, 1, 400, 400, true);
        world.spawn_fighter(&db, 1, 7, 2, 700, 400, false);
        world.pool.slots[1].firen_counter = 10;
        world.pool.slots[0].x_velocity = 500.0; // Runaway velocity test (|v| > 120 clamped!)

        // Tick 1: verify double firzen_fusion decrement (10 -> 8) & runaway velocity clamp
        let mut obs = FullObs {
            enters: Vec::new(),
            spawns: Vec::new(),
        };
        world.step_battle_frame(&db, &FrameInput::default(), &mut obs);
        assert_eq!(
            world.pool.slots[1].firen_counter, 8,
            "firen_counter decrements twice per tick"
        );
        assert_eq!(
            world.pool.slots[0].x_velocity, 0.0,
            "|v| > 120 velocity clamped to 0"
        );

        // Trigger Loop 3 opoint fanout (facing: 30 -> 3 spawns with zero-speed spread!) + QA hook #5
        world.pool.slots[0].frame_id1 = 240;
        world.pool.slots[0].wait_counter = 0;
        world.pool.slots[0].facing = FACING_LEFT;
        world.step_battle_frame(&db, &FrameInput::default(), &mut obs);
        assert_eq!(
            obs.spawns.len(),
            3,
            "QA hook #5 observes all 3 Loop-3 opoint spawns"
        );
        assert!(obs.spawns.iter().all(|&(o, fid)| o == 0 && fid == 200));
        // Zero-speed left-facing spread: k=0 -> spread=-5 -> vx=+5; k=2 -> spread=+5 -> vx=-5
        let ball_vxs: Vec<f64> = (50..60)
            .filter(|&s| {
                world.pool.exists[s] && db.file(world.pool.slots[s].file_idx).unwrap().id == 200
            })
            .map(|s| world.pool.slots[s].x_velocity)
            .collect();
        assert_eq!(
            ball_vxs,
            vec![5.0, 0.0, -5.0],
            "Loop 3 uses a2b142b mirror_zero_speed_spread"
        );

        // F6 unlimited MP toggle in phase 0 (note input_phase alternates 0 <-> 1)
        world.pool.slots[0].mp = 100;
        let f6_in = FrameInput {
            fkeys: vec![VirtualKey::F6 as u8],
            ..Default::default()
        };
        world.step_battle_frame(&db, &f6_in, &mut obs);
        world.step_battle_frame(&db, &f6_in, &mut obs);
        assert!(world.unlimited_mp);
        assert_eq!(world.pool.slots[0].mp, 500);

        // Snapshot / Rollback 100% deterministic equivalence over 25 ticks!
        let snapshot = world.clone();
        let scripted: Vec<FrameInput> = (0..25)
            .map(|t| {
                let mut inp = FrameInput::default();
                inp.slot_inputs[0] = Some(InputState {
                    right: t % 3 == 0,
                    up: t % 5 == 0,
                    attack: t % 7 == 0,
                    defend: t % 11 == 0,
                    ..Default::default()
                });
                inp
            })
            .collect();

        for inp in &scripted {
            world.step_frame(&db, inp);
        }
        let hash_forward = world.state_hash64();
        let hash32_forward = world.state_hash32();

        let mut rolled_back = snapshot;
        for inp in &scripted {
            rolled_back.step_frame(&db, inp);
        }
        assert_eq!(
            rolled_back.state_hash64(),
            hash_forward,
            "Rollback 64-bit hash must match bit-for-bit"
        );
        assert_eq!(
            rolled_back.state_hash32(),
            hash32_forward,
            "Rollback 32-bit hash must match bit-for-bit"
        );
    }
}
