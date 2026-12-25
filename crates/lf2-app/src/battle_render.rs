//! 1:1 Battle Scene Compositor (`app.cpp::render_battle`, `0x0041a5a0`) bridging
//! `lf2-gameplay::WorldState` and `lf2-render::{Lf2Renderer}`.
//!
//! Preserves exact authentic Z-order:
//! 1. Parallax background (`bg.dat` layers or Default Arena 99 `BACK99_1..3.bmp`)
//! 2. Active entity collection & ascending-`z` stable painter's sort
//! 3. Per-entity: shadow (`alpha = 180`), sprite + `< 1/3 HP` `bpoint` 1×3 blood drop
//!    (hiding held weapons when holder frame has `wpoint.kind == 0`), `"xN"` reserve label,
//!    `"1P..8P"` / `"Com"` tag, and `SPARK.bmp` hit flashes
//! 4. Floating enemy HP bars (`48×6` `#fa5458`, `18px` stacking) + 8-panel top HUD
//! 5. Pause / Demo / F6–F9 banner / Replay HUD / Battle Mode army HUD
//! 6. Post-round `SCORE_BOARD1..4.bmp` & Stage/Survival overlays / `"Go ->"` / `"CLEAR!"`
//! 7. Ending pages behind a 13-strip curtain & bottom-right mode/difficulty status label
//! 8. Real-time world-space `F10` hitbox debug overlay (`draw_hitbox_debug_overlay`)

use lf2_core::{
    Edition, GameMode, MemoryVfs, ObjSlot, MAX_FRAMES, MAX_OBJECTS, TYPE_CHARACTER, WINDOW_HEIGHT,
    WINDOW_WIDTH,
};
use lf2_data::{AssetDb, BackgroundDef};
use lf2_gameplay::{Object, WorldState};
use lf2_render::{
    compute_opponent_hp, get_spark_subrect, EntityRenderView, HudPanelSlot, Lf2Renderer,
    VisibleOpponent,
};

/// Optional host/overlay configuration passed to `render_battle_world`.
#[derive(Clone, Debug, Default)]
pub struct BattleRenderConfig {
    pub hitbox_debug: bool,
    pub local_slot: Option<usize>,
    pub replay_playback: bool,
    pub replay_total_frames: i32,
    pub replay_cur_frame: i32,
    pub replay_author: String,
    pub replay_info: String,
    /// Optional presentation-only `(slot, x, y, z)` overrides for 120/240Hz sub-tick
    /// interpolation & 2-frame rollback smoothing (simulation hitboxes remain untouched).
    pub visual_overrides: Vec<(usize, i32, i32, i32)>,
    /// Presentation-only camera shift matching `visual_overrides` (`0` when not interpolating).
    pub visual_camera_dx: i32,
}

impl BattleRenderConfig {
    fn visual_override(&self, slot: usize) -> Option<(i32, i32, i32)> {
        self.visual_overrides
            .iter()
            .find(|&&(s, _, _, _)| s == slot)
            .map(|&(_, vx, vy, vz)| (vx, vy, vz))
    }
}

/// Projects a live gameplay `Object` into `lf2-render`'s decoupled `EntityRenderView`.
#[inline]
pub fn object_to_render_view(slot: usize, obj: &Object) -> EntityRenderView {
    EntityRenderView {
        slot: slot as u16,
        frame_id: obj.frame_id1,
        x: obj.x,
        y: obj.y,
        z: obj.z,
        gain_x: 0,
        facing: obj.facing,
        pic_no_gain: obj.pic_no_gain,
        shaking: obj.shaking,
        hp: obj.hp,
        max_hp: obj.max_hp,
        dark_hp: obj.dark_hp,
        mp: obj.mp,
        curing_hp: obj.curing_hp,
        heal_timer: obj.heal_timer,
        team: obj.team,
        blink_time: obj.blink_time,
    }
}

/// Computes the presentation camera X (`app.cpp::battle_view_x`), tracking NTSD Itachi's
/// Sharingan eye (`id == 435`) during long-range blackout without mutating simulation `camera_x`.
pub fn battle_view_x(world: &WorldState, db: &AssetDb, bg_width: i32) -> i32 {
    let view_x = world.camera_x;
    if db.edition == Edition::Ntsd && !world.replay_panning && bg_width > WINDOW_WIDTH {
        for i in 0..MAX_OBJECTS {
            if !world.pool.exists[i] {
                continue;
            }
            let fx = &world.pool.slots[i];
            let Some(file) = db.file(fx.file_idx) else {
                continue;
            };
            if file.id != 435
                || (fx.frame_id1 as usize) >= MAX_FRAMES
                || fx.owner < 0
                || (fx.owner as usize) >= 8
                || !world.slots[fx.owner as usize].joined
                || !world.slots[fx.owner as usize].is_human
            {
                continue;
            }
            let Some(fr) = file.frames.get(fx.frame_id1 as usize) else {
                continue;
            };
            let pic = fr.pic;
            if pic != 36 && pic != 37 && !(62..=65).contains(&pic) {
                continue;
            }
            const MARGIN: i32 = 200;
            let offset = (fx.x - view_x).clamp(MARGIN, WINDOW_WIDTH - MARGIN);
            return fx.x - offset;
        }
    }
    view_x
}

/// Whether `bg` is drawn from `bg.dat` layers (and so runs the background animation counter)
/// rather than by the hard-coded Default Arena 99 painter.
#[inline]
pub(crate) fn has_layered_background(bg: &BackgroundDef) -> bool {
    bg.id != 99 && !bg.layers.is_empty()
}

/// Computes floating enemy HP bars (`VisibleOpponent`) for the active battle world.
pub fn compute_world_visible_opponents(
    world: &WorldState,
    db: &AssetDb,
    local_slot: Option<usize>,
) -> Vec<VisibleOpponent> {
    collect_visible_opponents(
        world,
        db,
        &BattleRenderConfig {
            local_slot,
            ..Default::default()
        },
    )
}

/// Same, at the interpolated positions in `cfg`, so bars stay attached to the drawn fighters.
fn collect_visible_opponents(
    world: &WorldState,
    db: &AssetDb,
    cfg: &BattleRenderConfig,
) -> Vec<VisibleOpponent> {
    let ally_team = cfg
        .local_slot
        .and_then(|s| (s < MAX_OBJECTS && world.pool.exists[s]).then_some(world.pool.slots[s].team))
        .or_else(|| {
            (0..8usize)
                .find(|&s| world.pool.exists[s] && world.slots[s].joined && world.slots[s].is_human)
                .map(|s| world.pool.slots[s].team)
        })
        .or_else(|| world.pool.exists[0].then_some(world.pool.slots[0].team))
        .unwrap_or(1);

    let mut pairs: Vec<(EntityRenderView, usize)> = Vec::with_capacity(32);
    for i in 0..MAX_OBJECTS {
        if !world.pool.exists[i] {
            continue;
        }
        let obj = &world.pool.slots[i];
        if db.file(obj.file_idx).is_none() {
            continue;
        }
        let mut view = object_to_render_view(i, obj);
        if let Some((vx, vy, vz)) = cfg.visual_override(i) {
            (view.x, view.y, view.z) = (vx, vy, vz);
        }
        pairs.push((view, obj.file_idx.as_usize()));
    }

    let view_x = battle_view_x(world, db, world.bg_width) + cfg.visual_camera_dx;
    compute_opponent_hp(
        pairs.iter().map(|(view, fidx)| (view, &db.files[*fidx])),
        ally_team,
        view_x,
        0,
        WINDOW_WIDTH,
        WINDOW_HEIGHT,
    )
}

/// Records one complete battle frame into `renderer`, returning the computed floating
/// `VisibleOpponent` list.
///
/// Matches `patched_src/app/app.cpp::render_battle` Z-order 1:1. Only reads `world`: hit sparks
/// and the background counter advance with logic ticks (`WorldState::advance_hit_sparks`,
/// `Lf2Renderer::advance_bg_anim`), so any number of renders per tick gives the same picture.
pub fn render_battle_world(
    world: &WorldState,
    db: &AssetDb,
    vfs: &MemoryVfs,
    bg: Option<&BackgroundDef>,
    renderer: &mut Lf2Renderer,
    cfg: &BattleRenderConfig,
) -> Vec<VisibleOpponent> {
    renderer.begin_frame();
    renderer.fill_surface(0);

    // 1. Arena background pass (custom bg.dat layers or Arena 99 BACK99_1..3 fallback)
    let active_bg = bg.unwrap_or(&db.default_arena);
    let view_x = battle_view_x(world, db, active_bg.width) + cfg.visual_camera_dx;
    if has_layered_background(active_bg) {
        renderer.draw_background(vfs, active_bg, view_x, 0);
    } else {
        let sky_tex = renderer.load_texture(vfs, "BACK99_1.bmp", true);
        let bldg_tex = renderer.load_texture(vfs, "BACK99_2.bmp", true);
        let road_tex = renderer.load_texture(vfs, "BACK99_3.bmp", true);
        renderer.draw_default_arena_bg(view_x, sky_tex, bldg_tex, road_tex);
    }

    // 2. Collect ONLY active slots (eliminates ghost sprites) & ascending-Z stable sort
    //    (with ntsd_genjutsu_backdrop always ordered behind actors & Sharingan eye)
    let mut active_indices: Vec<usize> = Vec::with_capacity(64);
    for i in 0..MAX_OBJECTS {
        if world.pool.exists[i] && db.file(world.pool.slots[i].file_idx).is_some() {
            active_indices.push(i);
        }
    }
    let is_ntsd = db.edition == Edition::Ntsd;
    active_indices.sort_by(|&a, &b| {
        if is_ntsd {
            let is_backdrop = |idx: usize| -> bool {
                let o = &world.pool.slots[idx];
                o.frame_id1 == 56 && db.file(o.file_idx).is_some_and(|f| f.id == 214)
            };
            let ba = is_backdrop(a);
            let bb = is_backdrop(b);
            if ba != bb {
                return if ba {
                    std::cmp::Ordering::Less
                } else {
                    std::cmp::Ordering::Greater
                };
            }
        }
        world.pool.slots[a].z.cmp(&world.pool.slots[b].z)
    });

    let shadow_tex = if !active_bg.shadow_path.is_empty() {
        renderer.load_texture(vfs, &active_bg.shadow_path, true)
    } else {
        None
    }
    .or_else(|| renderer.load_texture(vfs, "SHADOW1.bmp", true));
    let bars_tex = renderer.load_texture(vfs, "BARS.bmp", false);
    let spark_tex = renderer.load_texture(vfs, "SPARK.bmp", true);

    let sh_w = if active_bg.shadow_w > 0 {
        active_bg.shadow_w
    } else {
        37
    };
    let sh_h = if active_bg.shadow_h > 0 {
        active_bg.shadow_h
    } else {
        9
    };

    // 3. Per-entity shadow, sprite/blood point, reserve count, player tag & SPARK.bmp pass
    for &idx in &active_indices {
        let fidx = world.pool.slots[idx].file_idx;
        let Some(file) = db.file(fidx) else {
            continue;
        };

        let vis_override = cfg.visual_override(idx);

        if let Some(sh_tex) = shadow_tex {
            if world.is_shadow_visible(db, ObjSlot(idx as u16)) {
                let o = &world.pool.slots[idx];
                let (sx, sz) = vis_override
                    .map(|(vx, _, vz)| (vx, vz))
                    .unwrap_or((o.x, o.z));
                renderer.draw_shadow(sh_tex, sx, sz, view_x, 0, sh_w, sh_h);
            }
        }

        // hide_held_weapon_when_holder_wpoint_zero_p5
        let mut hide_held_no_wpoint = false;
        let (wtype, holder_id, blink_time) = {
            let o = &world.pool.slots[idx];
            (o.weapon_type, o.holder_id, o.blink_time)
        };
        if wtype < 0 && holder_id >= 0 && (holder_id as usize) < MAX_OBJECTS {
            let hid = holder_id as usize;
            if world.pool.exists[hid] {
                let h = &world.pool.slots[hid];
                if let Some(hf) = db.file(h.file_idx) {
                    if hf
                        .frames
                        .get(h.frame_id1 as usize)
                        .is_some_and(|fr| fr.wpoint.kind == 0)
                    {
                        hide_held_no_wpoint = true;
                    }
                }
            }
        }

        let mut view = object_to_render_view(idx, &world.pool.slots[idx]);
        if let Some((vx, vy, vz)) = vis_override {
            view.x = vx;
            view.y = vy;
            view.z = vz;
        }
        if !hide_held_no_wpoint && WorldState::is_entity_visible(blink_time) {
            renderer.draw_character(vfs, file, &view, view_x, 0, 0, world.shake, bars_tex);
        }

        // "xN" reserve label
        if world.pool.slots[idx].reserve > 1 {
            if let Some(fr) = file.frames.get(world.pool.slots[idx].frame_id1 as usize) {
                let res_str = format!("x{}", world.pool.slots[idx].reserve);
                let half_w = (res_str.len() as i32 * 9) / 2;
                let rx = view.x + view.gain_x - view_x - half_w;
                let ry = view.z - fr.centery - 7 + view.y;
                renderer.draw_text(&res_str, rx, ry, 255, 255, 255, 1, true);
            }
        }

        // "1P..8P" / "Com" tag
        if (idx < 20 || (view.team != 5 && file.obj_type == TYPE_CHARACTER))
            && view.blink_time > -25
        {
            let tag = world
                .human_seat_in_slot(idx)
                .map_or_else(|| "Com".to_string(), |p| format!("{}P", p + 1));
            let tag_w = (tag.len() as i32) * 9;
            let tx = (view.x + view.gain_x - view_x - (tag_w / 2)).clamp(0, (0x31a - tag_w).max(0));
            let ty = view.z + 3;
            let (tr, tg, tb) = match view.team {
                1 => (150, 200, 255),
                2 => (255, 130, 130),
                3 => (140, 255, 140),
                4 => (255, 240, 120),
                _ => (220, 220, 220),
            };
            renderer.draw_text(&tag, tx, ty, tr, tg, tb, 1, true);
        }

        // SPARK.bmp hit flashes
        let obj = &world.pool.slots[idx];
        if let Some(stex) = spark_tex {
            for spark in &obj.sparks[..obj.spark_count.min(obj.sparks.len())] {
                if let Some((srect, ox, oy)) = get_spark_subrect(spark.kind) {
                    let sx = spark.x + view.gain_x - view_x + ox;
                    let sy = spark.y + oy;
                    renderer.draw_sprite(stex, Some(srect), sx, sy, false, 255);
                }
            }
        }
    }

    // 4. Floating opponent HP bars + 8-panel top HUD bar (0x0041ae60)
    let opponents = collect_visible_opponents(world, db, cfg);
    if world.hud_visible {
        renderer.draw_opponent_hp(&opponents);

        let mut primary_views = [EntityRenderView::default(); 8];
        let mut primary_valid = [false; 8];
        let mut primary_small = [""; 8];
        let mut fallback_views = [EntityRenderView::default(); 8];
        let mut fallback_valid = [false; 8];
        let mut fallback_small = [""; 8];

        for p in 0..8usize {
            if let Some(seat) = world.seat_in_slot(p).filter(|_| world.pool.exists[p]) {
                if let Some(f) = db.file(world.pool.slots[p].file_idx) {
                    primary_views[seat] = object_to_render_view(p, &world.pool.slots[p]);
                    primary_valid[seat] = true;
                    primary_small[seat] = f.small.as_str();
                }
            }
            let fp = p + 10;
            if world.pool.exists[fp] {
                if let Some(f) = db.file(world.pool.slots[fp].file_idx) {
                    fallback_views[p] = object_to_render_view(fp, &world.pool.slots[fp]);
                    fallback_valid[p] = true;
                    fallback_small[p] = f.small.as_str();
                }
            }
        }

        let panels: [HudPanelSlot<'_>; 8] = core::array::from_fn(|p| {
            let pri = primary_valid[p].then_some((&primary_views[p], primary_small[p]));
            let fb = fallback_valid[p].then_some((&fallback_views[p], fallback_small[p]));
            (pri, fb)
        });
        renderer.draw_hud_panels(vfs, &panels, world.counter_12);
    }

    // 5. Pause, Demo & Function-Key banners (0x0041bc90)
    if world.battle_paused {
        if let Some(pause_tex) = renderer.load_texture(vfs, "PAUSE.bmp", true) {
            renderer.draw_sprite(pause_tex, None, 0x168, 0x120, false, 255);
        } else {
            renderer.draw_text("PAUSED", 360, 240, 255, 255, 0, 3, false);
        }
    }

    if world.mode == GameMode::Demo {
        renderer.draw_text_opaque("Press F4 or 'Attack' to exit", 0x262, 0x6e, 0, 0x7d_7d7d, 1);
        renderer.draw_text_opaque("http://www.LittleFighter.com", 5, 0x6e, 0, 0xc8_c8c8, 1);
        if let Some(demo_tex) = renderer.load_texture(vfs, "DEMO.bmp", true) {
            renderer.draw_sprite(demo_tex, None, 0x168, 0x120, false, 255);
        }
    } else if world.fkey_state == 1 {
        let fbuf = format!(
            "Function Keys Used:    F6: {} time(s)    F7: {} time(s)    F8: {} time(s)    F9: {} time(s)",
            world.f6_uses, world.f7_uses, world.f8_uses, world.f9_uses
        );
        let fy = if world.mode == GameMode::Stage {
            renderer.fill_color_rect(0, 0x80, 0x31a, 0x15, 0);
            0x81
        } else {
            0x6d
        };
        renderer.draw_text_opaque(&fbuf, 0, fy, 0, 0x00FF_FFFF, 1);
    } else if world.fkey_state == 2 {
        renderer.draw_text_opaque("Function Keys Locked", 0, 0x6d, 0, 0x00FF_FFFF, 1);
    }

    // 6. Replay playback HUD overlay (0x0041b390)
    if cfg.replay_playback && world.hud_visible {
        renderer.draw_replay_hud(
            world.mode as i32,
            cfg.replay_total_frames,
            cfg.replay_cur_frame,
            &cfg.replay_author,
            &cfg.replay_info,
        );
    }

    // 6b. Live Battle Mode army counts & formation overlays (0x0043a860)
    if world.mode == GameMode::Battle {
        // Every character of this font is 8 wide, more than those of the original, where the
        // second line starts at 0x1c2. Narrower gaps make room for both.
        let [army1, army2] = [
            &world.last_battle_hud.team1_line,
            &world.last_battle_hud.team2_line,
        ]
        .map(|line| line.replace("     ", "   "));
        let x2 = WINDOW_WIDTH - 10 - 8 * army2.len() as i32;
        renderer.draw_text_opaque(&army1, 10, 0x6e, 0, 0x00ff_b294, 1);
        renderer.draw_text_opaque(&army2, x2, 0x6e, 0, 0x00ad_a6ff, 1);
        renderer.draw_text(
            &world.last_battle_hud.team1_formation_line,
            10,
            0x85,
            255,
            255,
            255,
            1,
            true,
        );
        renderer.draw_text(
            &world.last_battle_hud.team2_formation_line,
            world.last_battle_hud.team2_formation_x,
            0x85,
            255,
            255,
            255,
            1,
            true,
        );
    }

    // 7. Post-round scoreboard (SCORE_BOARD1..4.bmp, WIN_ALIVE, WIN_DEAD, LOSE_DEAD)
    if (101..350).contains(&world.round_counter) {
        let mut row_count = 0i32;
        for s in 0..8usize {
            if world.pool.exists[s] || world.pool.exists[s + 10] {
                row_count += 1;
            }
        }
        let rows_h = row_count * 0x2d;
        let total_h = if world.mode == GameMode::Battle {
            rows_h + 0x8a
        } else {
            rows_h + 0x5d
        };
        let top_y = (0x212 - total_h) / 2;

        let sb1 = renderer.load_texture(vfs, "SCORE_BOARD1.bmp", false);
        let sb2 = renderer.load_texture(vfs, "SCORE_BOARD2.bmp", false);
        let sb3 = renderer.load_texture(vfs, "SCORE_BOARD3.bmp", false);
        let sb4 = renderer.load_texture(vfs, "SCORE_BOARD4.bmp", false);
        let wa = renderer.load_texture(vfs, "WIN_ALIVE.bmp", false);
        let wd = renderer.load_texture(vfs, "WIN_DEAD.bmp", false);
        let ld = renderer.load_texture(vfs, "LOSE_DEAD.bmp", false);

        if let Some(t) = sb1 {
            renderer.draw_sprite(t, None, 0x96, top_y, false, 255);
        }

        let mut row_y = top_y + 0x10;
        for s in 0..8usize {
            let obj_idx = if world.pool.exists[s] {
                Some(s)
            } else if world.pool.exists[s + 10] {
                Some(s + 10)
            } else {
                None
            };
            let Some(oi) = obj_idx else {
                continue;
            };
            row_y += 0x2d;
            if let Some(t) = sb2 {
                renderer.draw_sprite(t, None, 0x96, row_y, false, 255);
            }
            let obj = &world.pool.slots[oi];
            if let Some(f) = db.file(obj.file_idx) {
                if !f.small.is_empty() && f.small != "none" {
                    if let Some(face) = renderer.load_texture(vfs, &f.small, false) {
                        renderer.draw_sprite(face, None, 0xa5, row_y, false, 255);
                    }
                }
            }
            let text_y = row_y + 0x0f;
            let ptag = world
                .human_seat_in_slot(oi)
                .map_or_else(|| "Com".to_string(), |p| format!("P{}", p + 1));
            renderer.draw_text(&ptag, 0xce, text_y, 255, 255, 255, 1, true);
            for (count, x, color) in [
                (obj.kills, 0x10f, 0xaa_aaff),
                (obj.total_attack, 0x146, 0xaa_aaff),
                (obj.hp_lost, 0x186, 0xaa_f0f0),
                (obj.mp_used, 0x1c6, 0xaa_f0f0),
                (obj.get_weapon_counter, 0x206, 0xaa_f5aa),
            ] {
                // The original prints them with `%d`. Moves that give HP or MP back can bring a
                // total below zero.
                let count = (count as i32).to_string();
                renderer.draw_text_opaque(&count, x, text_y, 0, color, 1);
            }

            if world.mode == GameMode::Stage || world.winning_team >= 0 {
                let won = if world.mode == GameMode::Stage {
                    world.stage_runtime.cleared
                } else {
                    obj.team as i32 == world.winning_team
                };
                let badge = if won {
                    if obj.hp > 0 {
                        wa
                    } else {
                        wd
                    }
                } else {
                    ld
                };
                if let Some(bt) = badge {
                    renderer.draw_sprite(bt, None, 0x23b, text_y, false, 255);
                }
            }
        }

        let footer_y = top_y + 0x3d + rows_h;
        if world.mode == GameMode::Battle {
            if let Some(t) = sb4 {
                renderer.draw_sprite(t, None, 0x96, footer_y, false, 255);
            }
            // Men lost and damage taken, for both armies.
            let armies = &world.battle_hud_ctx;
            let [damage1, damage2] = armies.damage_taken.0;
            for (count, x, color) in [
                (armies.team1_kills_or_deaths, 0xf3, 0xff_afaf),
                (damage1, 0x143, 0xff_afaf),
                (armies.team2_kills_or_deaths, 0x1e3, 0xaf_afff),
                (damage2, 0x233, 0xaf_afff),
            ] {
                renderer.draw_text_opaque(&count.to_string(), x, footer_y + 0x17, 0, color, 1);
            }
            if let Some(t) = sb3 {
                renderer.draw_sprite(t, None, 0x96, footer_y + 0x2d, false, 255);
            }
        } else if let Some(t) = sb3 {
            renderer.draw_sprite(t, None, 0x96, footer_y, false, 255);
        }

        let secs = (world.battle_elapsed as i32 + 15) / 30;
        let tbuf = if secs < 3600 {
            format!("{:02} : {:02}", secs / 60, secs % 60)
        } else {
            format!(
                "{:02} : {:02} : {:02}",
                secs / 3600,
                (secs % 3600) / 60,
                secs % 60
            )
        };
        let time_y = if world.mode == GameMode::Battle {
            top_y + 0x70 + rows_h
        } else {
            top_y + 0x43 + rows_h
        };
        renderer.draw_text_opaque(&tbuf, 0x244, time_y, 0, 0x00FF_FFFF, 1);
    }

    // 8. Stage / Survival overlays ("STAGE X-Y", ally/enemy Man/HP, "Go ->", banners, "CLEAR!")
    if world.mode == GameMode::Stage {
        let (mut ally_men, mut ally_hp, mut enemy_men, mut enemy_hp) = (0i32, 0i32, 0i32, 0i32);
        for i in 0..MAX_OBJECTS {
            if !world.pool.exists[i] {
                continue;
            }
            let o = &world.pool.slots[i];
            if o.hp <= 0 {
                continue;
            }
            if db
                .file(o.file_idx)
                .is_some_and(|f| f.obj_type == TYPE_CHARACTER)
            {
                if o.team == 5 {
                    enemy_men += 1;
                    enemy_hp += o.hp;
                } else {
                    ally_men += 1;
                    ally_hp += o.hp;
                }
            }
        }

        let sbuf = if world.is_survival_stage {
            let s = format!("Survival Stage: {}", world.survival_runtime.current_wave);
            renderer.draw_text_opaque(&s, 0x154, 0x6e, 0, 0xc8_c8c8, 1);
            s
        } else {
            let sid = world.stage_runtime.current_stage_id;
            let s = format!("STAGE {}-{}", sid / 10 + 1, sid % 10 + 1);
            renderer.draw_text_opaque(&s, 0x168, 0x6e, 0, 0xc8_c8c8, 1);
            s
        };

        let pbuf = format!("Man: {ally_men:3}      HP: {ally_hp:4}");
        let ebuf = format!("Man: {enemy_men:3}      HP: {enemy_hp:4}");
        renderer.draw_text_opaque(&pbuf, 10, 0x6e, 0, 0xff_7878, 1);
        let enemy_x = WINDOW_WIDTH - 10 - (ebuf.len() as i32) * 8;
        renderer.draw_text_opaque(&ebuf, enemy_x, 0x6e, 0, 0xff_00ff, 1);

        let overlay = world.stage_overlay;
        if overlay.go {
            renderer.draw_text_opaque("Go ->", 0x294, 299, 0, 0x00_ffff, 2);
        }
        if overlay.title {
            renderer.draw_text_opaque(&sbuf, 310, 250, 0, 0x00FF_FFFF, 2);
        }
        if overlay.stage_clear {
            renderer.draw_text_opaque("CLEAR!", 335, 290, 0, 0x00_ffff, 2);
        }
        if overlay.blackout {
            renderer.fill_color_rect(0, 0x6d, WINDOW_WIDTH, 0x1b8, 0);
        }
        for row in 0..10 {
            renderer.fill_color_rect(0, 0x87 + row * 0x2b, WINDOW_WIDTH, overlay.shutter, 0);
        }
    }

    // 9. Ending pages and their 13-strip curtain (0x00437220)
    if world.curtain_active {
        let view = world.survival_runtime.curtain_view();
        renderer.draw_ending(vfs, view.page, view.strip_height, view.arrow);
    }

    // 10. Mode & difficulty label (0x0041b130)
    renderer.draw_hud_status(
        world.mode as i32,
        world.stage_runtime.current_stage_id as i32,
        world.difficulty,
        cfg.replay_playback,
    );

    // 11. Upgraded real-time world-space F10 hitbox debug overlay
    renderer.set_hitbox_debug(cfg.hitbox_debug);
    if cfg.hitbox_debug {
        let mut dbg_entities: Vec<(EntityRenderView, usize)> =
            Vec::with_capacity(active_indices.len());
        for &idx in &active_indices {
            let o = &world.pool.slots[idx];
            dbg_entities.push((object_to_render_view(idx, o), o.file_idx.as_usize()));
        }
        renderer.draw_hitbox_debug_overlay(
            dbg_entities.iter().map(|(v, f)| (v, &db.files[*f])),
            view_x,
            0,
        );
    }

    opponents
}

#[cfg(test)]
mod tests {
    use super::*;
    use lf2_render::RenderCommand;

    #[test]
    fn totals_below_zero_keep_their_sign_on_the_score_board() {
        let mut world = WorldState::new(Edition::Vanilla);
        world.round_counter = 150;
        world.pool.exists[0] = true;
        let fighter = &mut world.pool.slots[0];
        fighter.kills = 2;
        fighter.total_attack = 340;
        fighter.hp_lost = -12i32 as u32;
        fighter.mp_used = -88i32 as u32;
        fighter.get_weapon_counter = 1;

        let mut renderer = Lf2Renderer::new();
        renderer.begin_frame();
        render_battle_world(
            &world,
            &AssetDb::empty(Edition::Vanilla),
            &MemoryVfs::new(),
            None,
            &mut renderer,
            &BattleRenderConfig::default(),
        );
        let columns = [0x10f, 0x146, 0x186, 0x1c6, 0x206].map(|column| {
            let commands = renderer.commands().iter();
            let mut texts = commands.filter_map(|command| match command {
                RenderCommand::DrawTextOpaque { text, x, .. } if *x == column => Some(text),
                _ => None,
            });
            texts.next().expect("every column has a number").as_str()
        });
        assert_eq!(columns, ["2", "340", "-12", "-88", "1"]);
    }
}
