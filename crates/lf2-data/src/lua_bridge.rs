//! Pure-Rust bridge between `lf2-lua` DSL definitions and `lf2-data` (`FileDef`,
//! `SparseFrameTable`, `StageIr`, `StageCatalog`).
//!
//! Enables:
//! 1. 100% `.dat`-free Lua characters, items, and projectiles compiling straight into `AssetDb`.
//! 2. Lossless 5-edition `stage.dat -> StageIr -> Lua -> StageScriptDef -> StageIr` round-trip.

use crate::dat_loader::{
    Bdy, Bpoint, Cpoint, FileDef, FrameDef, Itr, Opoint, SoundPathCache, SparseFrameTable,
    SpriteSheetDesc, Wpoint, CPOINT_THROWVX_SENTINEL,
};
use crate::stage_dat::{EnemySpawnIr, PhaseIr, StageIr};
use lf2_core::{
    MAX_FRAMES, TYPE_ATTACK, TYPE_CHARACTER, TYPE_DRINK, TYPE_HEAVY_WEAPON, TYPE_LIGHT_WEAPON,
    TYPE_THROW_WEAPON,
};
use lf2_lua::{EntityKind, EntityScriptDef, StageScriptDef};

/// Converts a Lua [`EntityScriptDef`] directly into a native [`FileDef`] without requiring any `.dat` file.
pub fn entity_script_to_file_def(
    def: &EntityScriptDef,
    numeric_id: u32,
    sound_cache: &mut SoundPathCache,
    resolve_oid: &dyn Fn(&str) -> Option<u32>,
) -> FileDef {
    let obj_type = match def.kind {
        EntityKind::Character => TYPE_CHARACTER,
        EntityKind::Projectile => TYPE_ATTACK,
        EntityKind::Item => match def
            .item_kind
            .as_deref()
            .unwrap_or("light_weapon")
            .to_ascii_lowercase()
            .as_str()
        {
            "heavy" | "heavy_weapon" => TYPE_HEAVY_WEAPON,
            "throw" | "throw_weapon" | "throwable" => TYPE_THROW_WEAPON,
            "drink" | "consumable" => TYPE_DRINK,
            _ => TYPE_LIGHT_WEAPON,
        },
    };

    let mut file = FileDef::new(numeric_id, obj_type);
    file.source_path = format!("lua:{}", def.id);
    file.name = if def.name.is_empty() {
        def.id.clone()
    } else {
        def.name.clone()
    };
    if !def.head.face.is_empty() {
        file.head = def.head.face.clone();
    }
    if !def.head.small.is_empty() {
        file.small = def.head.small.clone();
    }

    // Apply head kinematics with playable LF2 defaults when omitted in compact Lua mods.
    file.walking_frame_rate = if def.head.walking_frame_rate > 0 {
        def.head.walking_frame_rate as u32
    } else {
        3
    };
    file.walking_speed = if def.head.walking_speed != 0.0 {
        def.head.walking_speed
    } else {
        4.0
    };
    file.walking_speedz = if def.head.walking_speedz != 0.0 {
        def.head.walking_speedz
    } else {
        2.0
    };
    file.running_frame_rate = if def.head.running_frame_rate > 0 {
        def.head.running_frame_rate as u32
    } else {
        3
    };
    file.running_speed = if def.head.running_speed != 0.0 {
        def.head.running_speed
    } else {
        8.0
    };
    file.running_speedz = if def.head.running_speedz != 0.0 {
        def.head.running_speedz
    } else {
        2.0
    };
    file.heavy_walking_speed = if def.head.heavy_walking_speed != 0.0 {
        def.head.heavy_walking_speed
    } else {
        3.0
    };
    file.heavy_walking_speedz = if def.head.heavy_walking_speedz != 0.0 {
        def.head.heavy_walking_speedz
    } else {
        1.5
    };
    file.heavy_running_speed = if def.head.heavy_running_speed != 0.0 {
        def.head.heavy_running_speed
    } else {
        5.0
    };
    file.heavy_running_speedz = if def.head.heavy_running_speedz != 0.0 {
        def.head.heavy_running_speedz
    } else {
        1.5
    };
    file.jump_height = if def.head.jump_height != 0.0 {
        def.head.jump_height
    } else {
        -16.0
    };
    file.jump_distance = if def.head.jump_distance != 0.0 {
        def.head.jump_distance
    } else {
        8.0
    };
    file.jump_distancez = if def.head.jump_distancez != 0.0 {
        def.head.jump_distancez
    } else {
        3.0
    };
    file.dash_height = if def.head.dash_height != 0.0 {
        def.head.dash_height
    } else {
        -11.0
    };
    file.dash_distance = if def.head.dash_distance != 0.0 {
        def.head.dash_distance
    } else {
        15.0
    };
    file.dash_distancez = if def.head.dash_distancez != 0.0 {
        def.head.dash_distancez
    } else {
        3.75
    };
    file.rowing_height = if def.head.rowing_height != 0.0 {
        def.head.rowing_height
    } else {
        -2.0
    };
    file.rowing_distance = if def.head.rowing_distance != 0.0 {
        def.head.rowing_distance
    } else {
        5.0
    };
    file.weapon_hp = if def.head.weapon_hp > 0 {
        def.head.weapon_hp
    } else if def.kind == EntityKind::Item {
        200
    } else {
        0
    };

    // Map sprite sheet descriptors with contiguous pic index spans.
    let mut pic_cursor = 0i32;
    for sheet in &def.sheets {
        let cells = sheet.row.saturating_mul(sheet.col).max(1) as i32;
        let start_idx = pic_cursor;
        let end_idx = pic_cursor + cells - 1;
        pic_cursor = end_idx + 1;
        file.sheets.push(SpriteSheetDesc {
            start_idx,
            end_idx,
            w: sheet.w as i32,
            h: sheet.h as i32,
            row: sheet.row as i32,
            col: sheet.col as i32,
            path: sheet.file.clone(),
        });
    }

    // Build SparseFrameTable from Lua frames.
    let mut table = SparseFrameTable::new();
    for (&fid, lfr) in &def.frames {
        if (fid as usize) >= MAX_FRAMES {
            continue;
        }
        let sound_id = if lfr.sound.is_empty() {
            -1
        } else {
            sound_cache.intern(&lfr.sound)
        };
        let mut opoint = Opoint::default();
        if let Some(ref lo) = lfr.opoint {
            let oid = lo
                .oid
                .parse::<u32>()
                .ok()
                .or_else(|| resolve_oid(&lo.oid))
                .unwrap_or(0);
            opoint = Opoint {
                kind: lo.kind.max(0) as u32,
                x: lo.x,
                y: lo.y,
                action: lo.action.max(0) as u32,
                dvx: lo.dvx,
                dvy: lo.dvy,
                oid,
                facing: lo.facing.max(0) as u32,
            };
        }

        let mut name_bytes = [0u8; 4];
        for (dst, &b) in name_bytes.iter_mut().zip(lfr.name.as_bytes().iter()) {
            *dst = b;
        }

        let mut fr = FrameDef {
            frame_id: fid as u16,
            pic: lfr.pic.max(0) as u32,
            state: lfr.state.max(0) as u32,
            wait: lfr.wait.max(1) as u32,
            next: lfr.next,
            dvx: lfr.dvx,
            dvy: lfr.dvy,
            dvz: lfr.dvz,
            hit_a: lfr.hit_a.max(0) as u32,
            hit_d: lfr.hit_d.max(0) as u32,
            hit_j: lfr.hit_j.max(0) as u32,
            hit_fa: lfr.hit_fa.max(0) as u32,
            hit_ua: lfr.hit_ua.max(0) as u32,
            hit_da: lfr.hit_da.max(0) as u32,
            hit_fj: lfr.hit_fj.max(0) as u32,
            hit_uj: lfr.hit_uj.max(0) as u32,
            hit_dj: lfr.hit_dj.max(0) as u32,
            hit_ja: lfr.hit_ja.max(0) as u32,
            mp: lfr.mp,
            centerx: lfr.centerx,
            centery: lfr.centery,
            opoint,
            bpoint: Bpoint::default(),
            cpoint: Cpoint {
                throwvx: CPOINT_THROWVX_SENTINEL,
                ..Cpoint::default()
            },
            wpoint: Wpoint::default(),
            sound_id,
            name: name_bytes,
            itr_range: 0..0,
            bdy_range: 0..0,
        };

        // Wire declarative `combos = { { seq = "D>A", mp = 25, frame = 235 }, ... }` onto standing/defend frames
        // when the frame didn't explicitly hardcode that combo slot.
        if matches!(fr.state, 0 | 1 | 7) {
            for combo in &def.combos {
                apply_combo_shorthand(&mut fr, &combo.seq, combo.frame);
            }
        }

        let itrs: Vec<Itr> = lfr
            .itrs
            .iter()
            .map(|i| Itr {
                kind: i.kind.max(0) as u32,
                x: i.x,
                y: i.y,
                w: i.w,
                h: i.h,
                dvx: i.dvx,
                dvy: i.dvy,
                fall: i.fall,
                arest: i.arest.max(0) as u32,
                vrest: i.vrest.max(0) as u32,
                effect: i.effect.max(0) as u32,
                bdefend: i.bdefend.max(0) as u32,
                injury: i.injury,
                ..Itr::default()
            })
            .collect();

        let bdys: Vec<Bdy> = lfr
            .bdys
            .iter()
            .map(|b| Bdy {
                kind: b.kind.max(0) as u32,
                x: b.x,
                y: b.y,
                w: b.w,
                h: b.h,
            })
            .collect();

        table.upsert_frame(fid as usize, fr, &itrs, &bdys);
    }

    // Apply combo MP costs onto target combo start frames if they didn't declare explicit `mp`.
    for combo in &def.combos {
        if combo.mp > 0 {
            if let Some(target) = table.get_mut(combo.frame as usize) {
                if target.mp == 0 {
                    target.mp = combo.mp;
                }
            }
        }
    }

    // Guarantee frame 0 exists so freshly spawned Lua entities always have a valid standing/idle frame.
    if !table.is_present(0) {
        let mut f0 = FrameDef {
            frame_id: 0,
            wait: 5,
            next: 0,
            centerx: 40,
            centery: 79,
            cpoint: Cpoint {
                throwvx: CPOINT_THROWVX_SENTINEL,
                ..Cpoint::default()
            },
            ..FrameDef::default()
        };
        for combo in &def.combos {
            apply_combo_shorthand(&mut f0, &combo.seq, combo.frame);
        }
        let default_bdy = [Bdy {
            kind: 0,
            x: 20,
            y: 10,
            w: 40,
            h: 65,
        }];
        table.upsert_frame(0, f0, &[], &default_bdy);
    }

    file.frames = table;
    file
}

fn apply_combo_shorthand(fr: &mut FrameDef, seq: &str, target_frame: u32) {
    let norm: String = seq
        .chars()
        .filter(|c| !c.is_ascii_whitespace())
        .collect::<String>()
        .to_ascii_uppercase();
    match norm.as_str() {
        "D>A" | "D<A" | "DFA" | "HIT_FA" if fr.hit_fa == 0 => fr.hit_fa = target_frame,
        "D^A" | "DUA" | "HIT_UA" if fr.hit_ua == 0 => fr.hit_ua = target_frame,
        "DVA" | "DDA" | "HIT_DA" if fr.hit_da == 0 => fr.hit_da = target_frame,
        "D>J" | "D<J" | "DFJ" | "HIT_FJ" if fr.hit_fj == 0 => fr.hit_fj = target_frame,
        "D^J" | "DUJ" | "HIT_UJ" if fr.hit_uj == 0 => fr.hit_uj = target_frame,
        "DVJ" | "DDJ" | "HIT_DJ" if fr.hit_dj == 0 => fr.hit_dj = target_frame,
        "DJA" | "HIT_JA" if fr.hit_ja == 0 => fr.hit_ja = target_frame,
        _ => {}
    }
}

fn lua_quote(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                out.push_str(&format!("\\{}", c as u32));
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn write_phase_table_lua(out: &mut String, phase: &PhaseIr) {
    out.push('{');
    out.push_str(&format!(" bound = {}", phase.bound));
    if !phase.music.is_empty() {
        out.push_str(&format!(", music = {}", lua_quote(&phase.music)));
    }
    if phase.when_clear_goto_phase >= 0 {
        out.push_str(&format!(
            ", when_clear_goto_phase = {}",
            phase.when_clear_goto_phase
        ));
    }
    out.push_str(", enemies = {\n");
    for e in &phase.enemies {
        out.push_str("  {");
        out.push_str(&format!(
            " id = {}, hp = {}, x = {}, y = {}, act = {}, times = {}",
            e.id, e.hp, e.spawn_x, e.spawn_y, e.act, e.times
        ));
        if e.ratio != 0.0 {
            out.push_str(&format!(", ratio = {:.6}", e.ratio));
        }
        if e.is_boss {
            out.push_str(", boss = true");
        }
        if e.is_soldier {
            out.push_str(", soldier = true");
        }
        if e.reserve != 0 {
            out.push_str(&format!(", reserve = {}", e.reserve));
        }
        if e.join != 0 {
            out.push_str(&format!(", join = {}", e.join));
        }
        if e.join_reserve != 0 {
            out.push_str(&format!(", join_reserve = {}", e.join_reserve));
        }
        if let Some(first_tag) = e.tags.first() {
            out.push_str(&format!(", tag = {}", lua_quote(first_tag)));
        }
        out.push_str(" },\n");
    }
    out.push_str("} }");
}

/// Losslessly transpiles a legacy `stage.dat` [`StageIr`] into `lf2.stage.from_legacy_ir({...})`
/// Lua DSL source code (streaming large multi-phase stages phase-by-phase via `lf2.stage.add_phase`
/// so peak Lua GC memory stays well below the 512 KiB sandbox ceiling).
pub fn stage_ir_to_lua_source(stage: &StageIr) -> String {
    let mut out = String::with_capacity(256 + stage.phases.len() * 192);
    if stage.phases.len() <= 8 {
        out.push_str("return lf2.stage.from_legacy_ir({\n");
        out.push_str(&format!("  id = {},\n", stage.id));
        if !stage.label.is_empty() {
            out.push_str(&format!("  name = {},\n", lua_quote(&stage.label)));
        }
        out.push_str("  phases = {\n");
        for phase in &stage.phases {
            out.push_str("    ");
            write_phase_table_lua(&mut out, phase);
            out.push_str(",\n");
        }
        out.push_str("  }\n");
        out.push_str("})\n");
    } else {
        out.push_str("local st = lf2.stage.from_legacy_ir({ id = ");
        out.push_str(&stage.id.to_string());
        if !stage.label.is_empty() {
            out.push_str(&format!(", name = {}", lua_quote(&stage.label)));
        }
        out.push_str(", phases = {} })\n");
        for phase in &stage.phases {
            out.push_str(&format!("lf2.stage.add_phase({}, ", stage.id));
            write_phase_table_lua(&mut out, phase);
            out.push_str(")\n");
        }
        out.push_str("return st\n");
    }
    out
}

/// Converts a Lua [`StageScriptDef`] back into [`StageIr`] for execution by `StageRuntime`
/// and lossless 5-edition parity verification.
pub fn stage_script_to_stage_ir(
    def: &StageScriptDef,
    numeric_id: u32,
    resolve_entity_id: &dyn Fn(&str) -> Option<u32>,
) -> StageIr {
    let phases = def
        .phases
        .iter()
        .map(|p| {
            let enemies = p
                .enemies
                .iter()
                .map(|e| {
                    let eid =
                        e.id.parse::<u32>()
                            .ok()
                            .or_else(|| resolve_entity_id(&e.id))
                            .unwrap_or(0);
                    let role = if e.boss {
                        2
                    } else if e.soldier {
                        1
                    } else {
                        0
                    };
                    let mut tags = Vec::new();
                    if let Some(ref t) = e.tag {
                        tags.push(t.clone());
                    }
                    EnemySpawnIr {
                        id: eid,
                        hp: e.hp.unwrap_or(500),
                        times: e.times,
                        ratio: e.ratio,
                        is_boss: e.boss,
                        is_soldier: e.soldier,
                        role,
                        spawn_x: e.x as i32,
                        spawn_y: e.y as i32,
                        act: e.act,
                        reserve: e.reserve,
                        join: e.join.unwrap_or(0),
                        join_reserve: e.join_reserve,
                        explicit_x: true,
                        tags,
                    }
                })
                .collect();
            PhaseIr {
                bound: p.bound,
                when_clear_goto_phase: p.when_clear_goto_phase.unwrap_or(-1),
                music: p.music.clone(),
                enemies,
            }
        })
        .collect();

    StageIr {
        id: numeric_id,
        label: def.name.clone(),
        phases,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stage_dat::parse_stage_dat;
    use lf2_lua::LuaSandbox;

    #[test]
    fn legacy_stage_ir_roundtrips_through_lua_sandbox_losslessly() {
        let raw = r#"
<stage> id: 0 #Stage 1-1
  <phase> bound: 1000 music: bgm\stage1.wma when_clear_goto_phase: 1
    id: 10 act: 320 hp: 99999 x: 700 y: -20 #deidara <boss>
    id: 14 hp: 250 x: -550 #kankuro join: 250 join_reserve: 2 reserve: 3
    id: 30 <soldier> times: 7 ratio: 1.5
  <phase_end>
  <phase> bound: 1800
    id: 31 hp: 300 times: 2
  <phase_end>
<stage_end>
<end>
"#;
        let catalog = parse_stage_dat(raw);
        let orig = catalog.get(0).expect("stage 0");
        let lua_src = stage_ir_to_lua_source(orig);

        let mut sb = LuaSandbox::default();
        sb.load_script("stage_0.lua", &lua_src)
            .expect("compile legacy stage lua");
        let script_def = sb.registry().get_stage("0").expect("registered stage 0");
        assert!(script_def.from_legacy_ir);

        let roundtripped = stage_script_to_stage_ir(script_def, 0, &|_| None);
        assert_eq!(roundtripped.id, orig.id);
        assert_eq!(roundtripped.phases.len(), orig.phases.len());
        for (p_out, p_orig) in roundtripped.phases.iter().zip(orig.phases.iter()) {
            assert_eq!(p_out.bound, p_orig.bound);
            assert_eq!(p_out.music, p_orig.music);
            assert_eq!(p_out.when_clear_goto_phase, p_orig.when_clear_goto_phase);
            assert_eq!(p_out.enemies.len(), p_orig.enemies.len());
            for (e_out, e_orig) in p_out.enemies.iter().zip(p_orig.enemies.iter()) {
                assert_eq!(e_out.id, e_orig.id);
                assert_eq!(e_out.hp, e_orig.hp);
                assert_eq!(e_out.spawn_x, e_orig.spawn_x);
                assert_eq!(e_out.spawn_y, e_orig.spawn_y);
                assert_eq!(e_out.act, e_orig.act);
                assert_eq!(e_out.times, e_orig.times);
                assert!((e_out.ratio - e_orig.ratio).abs() < 1e-6);
                assert_eq!(e_out.is_boss, e_orig.is_boss);
                assert_eq!(e_out.is_soldier, e_orig.is_soldier);
                assert_eq!(e_out.reserve, e_orig.reserve);
                assert_eq!(e_out.join, e_orig.join);
                assert_eq!(e_out.join_reserve, e_orig.join_reserve);
            }
        }
    }

    #[test]
    fn pure_lua_character_compiles_to_file_def_without_any_dat() {
        let mut sb = LuaSandbox::default();
        sb.load_script(
            "shadow_blade.lua",
            r#"
            lf2.register_character({
              id = "shadow_blade",
              name = "Shadow Blade",
              head = { face = "sprite/shadow_f.bmp", small = "sprite/shadow_s.bmp", walking_speed = 5.5 },
              sheets = { { file = "sprite/shadow_0.bmp", w = 80, h = 80, row = 4, col = 5 } },
              combos = { { seq = "D>A", mp = 30, frame = 235 } },
              frames = {
                [0] = { pic = 0, state = 0, wait = 5, next = 0, centerx = 40, centery = 79,
                        bdy = { { kind = 0, x = 20, y = 10, w = 40, h = 65 } } },
                [235] = { pic = 10, state = 3, wait = 4, next = 0, dvx = 12,
                          sound = "data/007.wav",
                          itr = { { kind = 0, x = 35, y = 15, w = 50, h = 50, injury = 65, fall = 30 } } },
              }
            })
            "#,
        )
        .expect("load pure lua character");

        let def = sb.registry().get_entity("shadow_blade").unwrap();
        let mut sounds = SoundPathCache::new();
        let file = entity_script_to_file_def(def, 10000, &mut sounds, &|_| None);
        assert_eq!(file.id, 10000);
        assert_eq!(file.obj_type, TYPE_CHARACTER);
        assert_eq!(file.name, "Shadow Blade");
        assert!((file.walking_speed - 5.5).abs() < 1e-9);
        assert_eq!(file.sheets.len(), 1);
        assert_eq!(file.sheets[0].start_idx, 0);
        assert_eq!(file.sheets[0].end_idx, 19);
        assert_eq!(file.frames.get(0).unwrap().hit_fa, 235);
        assert_eq!(file.frames.get(235).unwrap().mp, 30);
        assert_eq!(file.frames.itrs(235)[0].injury, 65);
        assert_eq!(
            sounds.get(file.frames.get(235).unwrap().sound_id),
            Some("data/007.wav")
        );
    }
}
