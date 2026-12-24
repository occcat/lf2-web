//! End-to-end Milestone M4 integration tests for `lf2-lua` inside `Lf2App`:
//! 1. 100% `.dat`-free pure-Lua custom character + projectile + item combat & rollback determinism.
//! 2. Mid-battle tick-boundary hot-reload preserving live HP/MP/kinematics/`EntityVars`/`StageVars`.
//! 3. Lua stage cutscene (`lf2.stage.sequence`) execution + rollback hash equivalence.
//! 4. 5-edition real `stage.dat -> StageIr -> Lua -> StageScriptDef -> StageIr` lossless parity (`#[ignore]`).

use lf2_app::{Lf2App, SceneId};
use lf2_core::{Edition, GameMode};
use lf2_data::{
    decode_dat_blob, parse_stage_dat_bytes, stage_ir_to_lua_source, stage_script_to_stage_ir,
};
use lf2_lua::{LuaSandbox, VarValue};

const PURE_LUA_MOD_V1: &str = r#"
lf2.register_projectile({
  id = "void_orb",
  name = "Void Orb",
  frames = {
    [0] = {
      pic = 0, state = 3000, wait = 5, next = 0, dvx = 10, centerx = 20, centery = 20,
      itr = { { kind = 0, x = 0, y = 0, w = 40, h = 40, injury = 60, fall = 20 } },
      bdy = { { kind = 0, x = 0, y = 0, w = 40, h = 40 } },
    },
  },
  hooks = {
    on_tick = function(ctx, self)
      self.vars.age = (self.vars.age or 0) + 1
    end,
  },
})

lf2.register_item({
  id = "rune_blade",
  name = "Rune Blade",
  kind = "light_weapon",
  weapon_hp = 150,
  frames = {
    [0] = { pic = 0, state = 1004, wait = 5, next = 0, centerx = 15, centery = 15 },
  },
})

lf2.register_character({
  id = "shadow_blade",
  name = "Shadow Blade",
  head = { walking_speed = 5.0, running_speed = 9.0, jump_height = -16.0 },
  combos = { { seq = "D>A", mp = 25, frame = 235 } },
  frames = {
    [0] = {
      pic = 0, state = 0, wait = 5, next = 0, centerx = 40, centery = 79,
      bdy = { { kind = 0, x = 20, y = 10, w = 40, h = 65 } },
    },
    [235] = {
      pic = 10, state = 3, wait = 4, next = 0, dvx = 8, mp = 25, centerx = 40, centery = 79,
      itr = { { kind = 0, x = 30, y = 10, w = 55, h = 60, injury = 60, fall = 25 } },
      bdy = { { kind = 0, x = 20, y = 10, w = 40, h = 65 } },
    },
    [240] = {
      pic = 11, state = 3, wait = 6, next = 240, centerx = 40, centery = 79,
      bdy = { { kind = 0, x = 20, y = 10, w = 40, h = 65 } },
    },
  },
  hooks = {
    on_spawn = function(ctx, self)
      self.vars.spawns = (self.vars.spawns or 0) + 1
    end,
    on_frame_enter = function(ctx, self, fid)
      if fid == 235 then
        self.vars.casts = (self.vars.casts or 0) + 1
        ctx.spawn_projectile("void_orb", {
          owner = self,
          x = self.x + 35,
          y = self.y,
          z = self.z,
          vx = 10,
          vz = 0,
        })
      end
    end,
    on_tick = function(ctx, self)
      self.vars.ticks = (self.vars.ticks or 0) + 1
    end,
  },
})
"#;

const PURE_LUA_MOD_V2_HOT_RELOAD: &str = r#"
lf2.register_character({
  id = "shadow_blade",
  name = "Shadow Blade Awakened",
  head = { walking_speed = 6.5, running_speed = 11.0, jump_height = -16.0 },
  combos = { { seq = "D>A", mp = 25, frame = 235 } },
  frames = {
    [0] = {
      pic = 0, state = 0, wait = 5, next = 0, centerx = 40, centery = 79,
      bdy = { { kind = 0, x = 20, y = 10, w = 40, h = 65 } },
    },
    [235] = {
      pic = 10, state = 3, wait = 4, next = 0, dvx = 18, mp = 25, centerx = 40, centery = 79,
      itr = { { kind = 0, x = 30, y = 10, w = 55, h = 60, injury = 140, fall = 35 } },
      bdy = { { kind = 0, x = 20, y = 10, w = 40, h = 65 } },
    },
  },
  hooks = {
    on_tick = function(ctx, self)
      self.vars.ticks = (self.vars.ticks or 0) + 10
    end,
  },
})
"#;

#[test]
fn pure_lua_character_projectile_item_and_mid_battle_hot_reload_preserve_state() {
    let mut app = Lf2App::new(Edition::Vanilla, true);
    // ZERO .dat files in VFS!
    assert_eq!(app.vfs.file_count(), 0);

    let registered = app
        .eval_lua_mod("mods/shadow_blade.lua", PURE_LUA_MOD_V1)
        .expect("pure-Lua mod compiles with zero .dat files");
    assert_eq!(registered.len(), 3);
    assert!(app.manifest_loaded);

    let db = app.db.as_ref().expect("AssetDb created for pure-Lua mod");
    let hero_id = db.resolve_entity_numeric_id("shadow_blade").unwrap();
    let orb_id = db.resolve_entity_numeric_id("void_orb").unwrap();
    let item_id = db.resolve_entity_numeric_id("rune_blade").unwrap();
    let hero_fidx = db.file_idx_by_id(hero_id).unwrap();
    assert!(db.file_by_id(orb_id).is_some());
    assert!(db.file_by_id(item_id).is_some());
    assert!(db
        .roster
        .iter()
        .any(|r| r.id == hero_id && r.name == "Shadow Blade"));

    // Start a live battle with two pure-Lua Shadow Blades
    app.router.scene = SceneId::Battle;
    app.world.mode = GameMode::Vs;
    {
        let db = app.db.clone().unwrap();
        assert!(app.world.spawn_fighter(&db, 0, hero_id, 1, 200, 400, true));
        assert!(app.world.spawn_fighter(&db, 1, hero_id, 2, 260, 400, false));
    }

    // Step 2 ticks -> on_spawn + on_tick populate POD EntityVars
    app.step_one_tick();
    app.step_one_tick();
    assert_eq!(app.world.pool.slots[0].vars.get_int("spawns"), Some(1));
    assert_eq!(app.world.pool.slots[0].vars.get_int("ticks"), Some(2));

    // Trigger special frame 235 -> on_frame_enter spawns custom "void_orb" projectile!
    app.world.pool.slots[0].frame_id1 = 235;
    app.world.pool.slots[0].wait_counter = 0;
    app.step_one_tick();
    assert_eq!(app.world.pool.slots[0].vars.get_int("casts"), Some(1));
    let orb_spawned = (10..400).any(|s| {
        app.world.pool.exists[s]
            && app
                .db
                .as_ref()
                .unwrap()
                .file(app.world.pool.slots[s].file_idx)
                .is_some_and(|f| f.id == orb_id)
    });
    assert!(
        orb_spawned,
        "Lua on_frame_enter must spawn custom void_orb projectile"
    );

    // Set distinct live combat state + move fighter into frame 240 (which V2 removes!)
    app.world.pool.slots[0].hp = 377;
    app.world.pool.slots[0].mp = 245;
    app.world.pool.slots[0].x = 312;
    app.world.pool.slots[0].x_position = 312.0;
    app.world.pool.slots[0].x_velocity = 0.0;
    app.world.pool.slots[0].frame_id1 = 240;
    app.world.pool.slots[0]
        .vars
        .set("custom_gauge", VarValue::Int(42))
        .unwrap();
    app.world
        .stage_runtime
        .vars
        .set("wave_flag", VarValue::Bool(true))
        .unwrap();

    // Queue V2 hot-reload off-tick (simulating notify watcher or DevTools save)
    app.queue_lua_hot_reload("mods/shadow_blade.lua", PURE_LUA_MOD_V2_HOT_RELOAD);
    assert_eq!(app.lua_hot_reload.pending_len(), 1);

    // Next tick boundary atomically swaps script & updates FileDef in-place!
    app.step_one_tick();
    assert_eq!(app.lua_hot_reload.pending_len(), 0);
    assert_eq!(app.lua_hot_reload.generation(), 2);

    // 1. Live HP, MP, position, EntityVars, StageVars, and FileIdx are 100% preserved!
    let p1 = &app.world.pool.slots[0];
    assert_eq!(
        p1.file_idx, hero_fidx,
        "FileIdx must stay stable across hot-reload"
    );
    assert_eq!(p1.hp, 377);
    assert_eq!(p1.mp, 245);
    assert_eq!(p1.x, 312);
    assert_eq!(p1.vars.get_int("custom_gauge"), Some(42));
    assert_eq!(p1.vars.get_int("spawns"), Some(1));
    // Removed frame 240 cleanly clamped to 0 without crashing!
    assert_eq!(p1.frame_id1, 0);
    assert_eq!(
        app.world.stage_runtime.vars.get_bool("wave_flag"),
        Some(true)
    );
    // New V2 on_tick hook (+10 per tick) executed on this tick!
    assert_eq!(p1.vars.get_int("ticks"), Some(13));

    // 2. Updated FileDef damage (60 -> 140), velocity (8 -> 18), and speed (5.0 -> 6.5) live immediately!
    let db = app.db.as_ref().unwrap();
    let updated_file = db.file(hero_fidx).unwrap();
    assert_eq!(updated_file.name, "Shadow Blade Awakened");
    assert!((updated_file.walking_speed - 6.5).abs() < 1e-9);
    assert_eq!(updated_file.frames.get(235).unwrap().dvx, 18);
    assert_eq!(updated_file.frames.itrs(235)[0].injury, 140);
}

#[test]
fn lua_stage_cutscene_sequence_is_rollback_deterministic() {
    let stage_mod = r#"
    lf2.register_character({
      id = "hero_a",
      name = "Hero A",
      frames = { [0] = { pic = 0, state = 0, wait = 5, next = 0, centerx = 40, centery = 79 } }
    })
    lf2.register_character({
      id = "boss_shadow",
      name = "Shadow Boss",
      frames = { [0] = { pic = 0, state = 0, wait = 5, next = 0, centerx = 40, centery = 79 } }
    })
    lf2.register_stage({
      id = 60,
      name = "Shadow Sanctum",
      phases = {
        {
          bound = 1400,
          cutscene = lf2.stage.sequence({
            { lock_camera = { min_x = 100, max_x = 900 }, lock_input = true },
            { spawn = { id = "boss_shadow", x = 600, z = 400, hp = 800, tag = "boss" } },
            { dialogue = { speaker = "Shadow", portrait = "boss_f", text = "Prepare!", ticks = 4 } },
            { wait = 3 },
            { music = "bgm/boss1.wma", unlock_input = true },
          }),
          on_tick = function(ctx, stage)
            stage.vars.ticks = (stage.vars.ticks or 0) + 1
          end,
        }
      }
    })
    "#;

    let mut app = Lf2App::new(Edition::Vanilla, true);
    app.eval_lua_mod("mods/stage60.lua", stage_mod)
        .expect("load lua cutscene stage");
    let hero_id = app
        .db
        .as_ref()
        .unwrap()
        .resolve_entity_numeric_id("hero_a")
        .unwrap();

    app.router.scene = SceneId::Battle;
    app.world.mode = GameMode::Stage;
    {
        let db = app.db.clone().unwrap();
        assert!(app.world.spawn_fighter(&db, 0, hero_id, 1, 200, 400, true));
        app.world.start_stage(&db, 60);
    }

    // Tick 1: cutscene runs lock_camera + spawn boss + dialogue + enters wait(3)
    app.step_one_tick();
    assert_eq!(app.world.lua_camera_lock, Some((100, 900)));
    assert!(app.world.stage_runtime.input_locked);
    assert!(app.world.active_dialogue.is_some());
    assert_eq!(app.world.stage_runtime.vars.seq_wait, 3);

    // Snapshot world at tick 1 (ZERO Lua VM cloning — POD StageVars/EntityVars only!)
    let snap = app.world.clone();

    // Advance 5 more ticks -> wait finishes, music fires, input unlocks
    for _ in 0..5 {
        app.step_one_tick();
    }
    assert!(!app.world.stage_runtime.input_locked);
    assert!(app.world.stage_runtime.vars.is_sequence_finished());
    let forward_hash = app.world.state_hash64();

    // Roll back to tick 1 snapshot and replay 5 ticks -> bit-identical state_hash64!
    app.world = snap;
    for _ in 0..5 {
        app.step_one_tick();
    }
    assert_eq!(app.world.state_hash64(), forward_hash);
}

#[test]
#[ignore = "Requires /Users/huiliu/Git/lf2-web/dist/ real 5-edition assets"]
fn five_edition_real_stage_dat_transpiles_through_lua_with_100pct_parity() {
    let dist_root = std::path::Path::new("/Users/huiliu/Git/lf2-web/dist");
    let editions = ["vanilla", "ver1", "ver2", "ver3", "ntsd"];
    let mut total_stages = 0usize;
    let mut total_phases = 0usize;
    let mut total_entries = 0usize;

    for ed in editions {
        let manifest_path = dist_root.join("manifests").join(format!("{ed}.json"));
        let manifest_txt = std::fs::read_to_string(&manifest_path)
            .unwrap_or_else(|e| panic!("read {}: {e}", manifest_path.display()));
        let manifest: serde_json::Value = serde_json::from_str(&manifest_txt).unwrap();
        let files = manifest["files"].as_object().unwrap();
        let stage_entry = files
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case("data/stage.dat"))
            .unwrap_or_else(|| panic!("{ed}: missing data/stage.dat"));
        let cas_rel = stage_entry.1["url"].as_str().unwrap();
        let raw = std::fs::read(dist_root.join(cas_rel)).unwrap();
        let plain = decode_dat_blob(&raw, true).unwrap();
        let catalog = parse_stage_dat_bytes(&plain);

        let mut sb = LuaSandbox::default();
        for (&sid, orig) in &catalog.stages {
            let lua_src = stage_ir_to_lua_source(orig);
            sb.load_script(&format!("{ed}_stage_{sid}.lua"), &lua_src)
                .unwrap_or_else(|e| panic!("{ed} stage {sid} failed Lua compile: {e}"));
            sb.gc_collect();

            let script_def = sb
                .registry()
                .get_stage(&sid.to_string())
                .unwrap_or_else(|| panic!("{ed} stage {sid} missing from Lua registry"));
            assert!(script_def.from_legacy_ir);
            let round = stage_script_to_stage_ir(script_def, sid, &|_| None);

            assert_eq!(
                round.phases.len(),
                orig.phases.len(),
                "{ed} stage {sid} phase count"
            );
            for (pi, (rp, op)) in round.phases.iter().zip(orig.phases.iter()).enumerate() {
                assert_eq!(rp.bound, op.bound, "{ed} s{sid} p{pi} bound");
                assert_eq!(rp.music, op.music, "{ed} s{sid} p{pi} music");
                assert_eq!(
                    rp.when_clear_goto_phase, op.when_clear_goto_phase,
                    "{ed} s{sid} p{pi} goto"
                );
                assert_eq!(
                    rp.enemies.len(),
                    op.enemies.len(),
                    "{ed} s{sid} p{pi} enemies"
                );
                for (ei, (re, oe)) in rp.enemies.iter().zip(op.enemies.iter()).enumerate() {
                    assert_eq!(re.id, oe.id, "{ed} s{sid} p{pi} e{ei} id");
                    assert_eq!(re.hp, oe.hp, "{ed} s{sid} p{pi} e{ei} hp");
                    assert_eq!(re.spawn_x, oe.spawn_x, "{ed} s{sid} p{pi} e{ei} x");
                    assert_eq!(re.spawn_y, oe.spawn_y, "{ed} s{sid} p{pi} e{ei} y");
                    assert_eq!(re.act, oe.act, "{ed} s{sid} p{pi} e{ei} act");
                    assert_eq!(re.times, oe.times, "{ed} s{sid} p{pi} e{ei} times");
                    assert!(
                        (re.ratio - oe.ratio).abs() < 1e-5,
                        "{ed} s{sid} p{pi} e{ei} ratio"
                    );
                    assert_eq!(re.is_boss, oe.is_boss, "{ed} s{sid} p{pi} e{ei} boss");
                    assert_eq!(
                        re.is_soldier, oe.is_soldier,
                        "{ed} s{sid} p{pi} e{ei} soldier"
                    );
                    assert_eq!(re.reserve, oe.reserve, "{ed} s{sid} p{pi} e{ei} reserve");
                    assert_eq!(re.join, oe.join, "{ed} s{sid} p{pi} e{ei} join");
                    assert_eq!(
                        re.join_reserve, oe.join_reserve,
                        "{ed} s{sid} p{pi} e{ei} join_reserve"
                    );
                }
                total_entries += op.enemies.len();
            }
            total_phases += orig.phases.len();
            total_stages += 1;
        }
    }

    assert_eq!(total_stages, 132, "expected 132 stages across 5 editions");
    assert_eq!(total_phases, 756, "expected 756 phases across 5 editions");
    assert_eq!(
        total_entries, 4920,
        "expected 4,920 entries across 5 editions"
    );
}
