#![forbid(unsafe_code)]

//! 100% pure-Rust, zero-unsafe, zero-mutable-static deterministic LF2 gameplay kernel.
//!
//! Milestone M2 provides the 400-slot `ObjectPool`, active-slot insertion-sorted X-sweep
//! broadphase, physics, 9-combo recognizers, combat hit/armor/special-ITR resolution,
//! grapple/cpoint & Firzen fusion, weapon sync & drinking, and teleport mechanics.

pub mod attack;
pub mod broadphase;
pub mod entity;
pub mod events;
pub mod grapple;
pub mod object;
pub mod teleport;
pub mod weapon;

pub use attack::{attack_process, does_attack_success, process_all_attacks, spawn_projectile};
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
pub use object::{Object, ObjectPool};
pub use teleport::teleport_entity;
pub use weapon::{
    drop_weapon, throw_weapon, try_pickup_weapon, world_process_weapons,
    world_validate_weapon_holders, wpoint_sync_single,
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
        vfs.write_file("bg/arena.dat", encrypt_dat(b"name: Arena\nwidth: 2400\nzboundary: 350 500\n"));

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
        object_handle_input(&mut obj, file, traits, &mut rng, &mut audio, InputState { defend: true, ..Default::default() }, true, 0);
        // Tick 2: press Right
        object_handle_input(&mut obj, file, traits, &mut rng, &mut audio, InputState { right: true, ..Default::default() }, true, 0);
        // Tick 3: press Attack -> triggers hit_Fa (frame 240, cost 50 MP)
        object_handle_input(&mut obj, file, traits, &mut rng, &mut audio, InputState { attack: true, ..Default::default() }, true, 0);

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

        assert_eq!(db.file(firen_idx).unwrap().frames.get(9).unwrap().state, STATE_RUNNING);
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
        assert_eq!(launch_vxs[0], -launch_vxs[1], "Vanilla bat launch X velocity must mirror");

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
        assert_eq!(bat_r.x - 100, -(bat_l.x - 100), "Vanilla bat displacement rounds symmetrically");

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
        object_physics_tick(&mut hv, hoe_v_file, db_van.traits(hoe_v_idx), Edition::Vanilla, &mut audio, 0);
        object_physics_tick(&mut hn, hoe_n_file, db_ntsd.traits(hoe_n_idx), Edition::Ntsd, &mut audio, 0);
        assert!((hv.x_position - 8.0).abs() < 1e-9, "Vanilla Hoe applies -0.2*vx drag");
        assert!((hn.x_position - 10.0).abs() < 1e-9, "NTSD Hoe disables drag");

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

        assert_eq!(db_van.file(davis_idx).unwrap().frames.get(17).unwrap().state, STATE_DRINKING);
        for _ in 0..5 {
            world_process_weapons(&mut pool, &db_van, &mut rng);
        }
        assert!(pool.slots[0].hp > 300, "Milk drinking heals HP every 5 ticks");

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
            &mut obj, ObjSlot(2), file, traits, &mut rng, &mut audio,
            InputState { defend: true, ..Default::default() }, true, 0, &mut obs,
        );
        object_handle_input_observed(
            &mut obj, ObjSlot(2), file, traits, &mut rng, &mut audio,
            InputState { right: true, ..Default::default() }, true, 0, &mut obs,
        );
        object_handle_input_observed(
            &mut obj, ObjSlot(2), file, traits, &mut rng, &mut audio,
            InputState { attack: true, ..Default::default() }, true, 0, &mut obs,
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
        vfs.write_file("bg/arena.dat", encrypt_dat(b"name: Arena\nwidth: 2400\nzboundary: 350 500\n"));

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
        attack_process(&mut pool, &db, &mut rng, &mut vrng, &mut audio, ObjSlot(0), 0);
        assert_eq!(pool.slots[1].frame_id1, 112, "bdefend >= 31 breaks guard into frame 112");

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
        attack_process(&mut pool2, &db, &mut rng, &mut vrng, &mut audio, ObjSlot(0), 0);
        assert!(pool2.slots[1].hp < 500);
        assert_eq!(pool2.slots[1].frame_id1, 0, "Stunless DoT (fall < 0) + SuperArmor keeps standing");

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
        assert_eq!(pool3.slots[1].y, -120, "cpoint y <= -500 must preserve victim altitude");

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
}
