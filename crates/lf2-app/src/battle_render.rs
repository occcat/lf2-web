//! 1:1 Battle Scene Compositor (`app.cpp::render_battle`, `0x0041a5a0`) bridging
//! `lf2-gameplay::WorldState` and `lf2-render::{Lf2Renderer}`.
//!
//! Preserves exact authentic Z-order:
//! 1. Parallax background (`bg.dat` layers or Default Arena 99 `BACK99_1..3.bmp`)
//! 2. Active entity collection & ascending-`z` stable painter's sort
//! 3. Per-entity: shadow (`alpha = 180`), sprite + `< 1/3 HP` `bpoint` 1×3 blood drop
//!    (hiding held weapons when holder frame has `wpoint.kind == 0`), `"xN"` reserve label,
//!    `"1P..8P"` / `"Com"` tag, and `SPARK.bmp` hit flashes
//! 4. Floating enemy HP bars (`48×6` `#fa5458`, `18px` stacking), but for those behind a picture
//!    as large as the screen, + 8-panel top HUD
//! 5. Pause / Demo / F6–F9 banner / Replay HUD / Battle Mode army HUD
//! 6. Post-round `SCORE_BOARD1..4.bmp` & Stage & Survival overlays (`stage_hud.rs`)
//! 7. Ending pages behind a 13-strip curtain & bottom-right mode/difficulty status label
//! 8. Real-time world-space `F10` hitbox debug overlay (`draw_hitbox_debug_overlay`)

use lf2_core::{
    Edition, FileIdx, GameMode, MemoryVfs, ObjSlot, BROKEN_WEAPON_DAT, MAX_FRAMES, MAX_OBJECTS,
    TYPE_CHARACTER, WINDOW_HEIGHT, WINDOW_WIDTH,
};
use lf2_data::{AssetDb, BackgroundDef};
use lf2_gameplay::{Object, WorldState};
use lf2_render::{
    compute_hud_panel_metrics, compute_opponent_hp, get_spark_subrect, EntityRenderView,
    HudPanelSlot, Lf2Renderer, Rect, TextureId, VisibleOpponent,
};

use crate::ice;
use crate::option_label::draw_label;
use crate::round_end_label::{AGAIN_LINE, HOST_LINE, LEAVE_LINE, REVIVE_LINE};
use crate::scenes::net_lobby::SeatWay;
use crate::stage_hud::draw_stage_hud;

/// Whether a `picture` drawn over a fighter hides his HP bar as well.
///
/// NTSD blacks the screen out with a picture larger than the screen, to hide where the others are,
/// and a bar on top of that would tell. Anything smaller goes below the bars.
fn is_behind_curtain(bar: &VisibleOpponent, picture: Rect) -> bool {
    picture.w >= WINDOW_WIDTH
        && picture.h >= WINDOW_HEIGHT
        && picture.contains(bar.x, bar.y)
        && picture.contains(bar.x + 47, bar.y + 15)
}

/// How much taller the strip at the foot of the score board is after a versus match.
const CHOICES_H: i32 = 14;

/// The foot of the score board after a versus match (`SCORE_BOARD3.bmp`), with its upper edge at
/// `y`. The sheet has one sentence about the keys, which no longer holds there: Attack leaves,
/// Jump brings everybody back and Defend starts over. The strip is made taller for three lines,
/// with the parts of the sheet that have nothing written on them.
fn draw_versus_choices(renderer: &mut Lf2Renderer, sheet: TextureId, y: i32, host_decides: bool) {
    const X: i32 = 0x96;
    /// The colour of the sentence on the sheet.
    const DIM: (u8, u8, u8) = (114, 134, 191);
    // The upper rows of the strip once more. On their right, where the sheet says the time and
    // has the dark field for it, comes a piece of them that has nothing on it.
    let empty = |x, w, h| Rect::new(x, 0, w, h);
    let (all, blank) = (empty(0, 490, CHOICES_H), empty(160, 154, CHOICES_H));
    renderer.draw_sprite(sheet, Some(all), X, y, false, 255);
    renderer.draw_sprite(sheet, Some(blank), X + 336, y, false, 255);
    let strip = y + CHOICES_H;
    renderer.draw_sprite(sheet, None, X, strip, false, 255);
    // The sentence of the sheet goes under a piece of the strip above it.
    renderer.draw_sprite(
        sheet,
        Some(empty(9, 322, 12)),
        X + 9,
        strip + 13,
        false,
        255,
    );
    for (line, dots) in [&LEAVE_LINE, &REVIVE_LINE, &AGAIN_LINE].iter().enumerate() {
        draw_label(renderer, *dots, X + 9, y + 2 + 13 * line as i32, DIM);
    }
    if host_decides {
        let x = X + 478 - HOST_LINE[0].len() as i32;
        draw_label(renderer, &HOST_LINE, x, y + 2, DIM);
    }
}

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
    /// In a room: only its host chooses what follows a versus match, and the score board says so.
    pub host_decides: bool,
    /// In a room: how the keys of each player get here.
    pub seat_ways: [Option<SeatWay>; 8],
}

impl BattleRenderConfig {
    fn visual_override(&self, slot: usize) -> Option<(i32, i32, i32)> {
        self.visual_overrides
            .iter()
            .find(|&&(s, _, _, _)| s == slot)
            .map(|&(_, vx, vy, vz)| (vx, vy, vz))
    }
}

/// Says in the panels of the other players how their keys get here. The words are above the health,
/// where the frames of all editions are empty, and end with it.
fn draw_seat_ways(renderer: &mut Lf2Renderer, ways: &[Option<SeatWay>; 8]) {
    for (panel, way) in ways.iter().enumerate() {
        let Some((text, [r, g, b])) = way.map(SeatWay::label) else {
            continue;
        };
        let panel = compute_hud_panel_metrics(panel as u32, None, None, 0);
        let x = panel.panel_x + 181 - 8 * text.len() as i32;
        renderer.draw_text(text, x, panel.panel_y + 4, r, g, b, 1, true);
    }
}

/// Where to draw an object. Something born while the frames advance has only its exact position until
/// the bounds of the next tick round it, like the smoke of a burning fighter. The original draws
/// before the frames advance and so never shows it earlier.
///
/// Only smoke and splinters are born at a height of their own. The exact height of anybody else says
/// nothing while a hit pauses them or somebody holds them: it can be 70 pixels off for seconds, and
/// the original draws the rounded one.
pub(crate) fn drawn_position(db: &AssetDb, obj: &Object) -> (i32, i32, i32) {
    let scatters = db
        .file(obj.file_idx)
        .is_some_and(|file| file.original_id == BROKEN_WEAPON_DAT);
    let y = if scatters {
        obj.y_position as i32
    } else {
        obj.y
    };
    (obj.x_position as i32, y, obj.z_position as i32)
}

/// Projects a live gameplay `Object` into `lf2-render`'s decoupled `EntityRenderView`.
#[inline]
pub fn object_to_render_view(db: &AssetDb, slot: usize, obj: &Object) -> EntityRenderView {
    let (x, y, z) = drawn_position(db, obj);
    EntityRenderView {
        slot: slot as u16,
        frame_id: obj.frame_id1,
        x,
        y,
        z,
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

/// Whether an object is the one that NTSD calls `id`, wherever that edition takes part.
fn is_of_ntsd(db: &AssetDb, idx: FileIdx, id: u32) -> bool {
    db.original_id(idx) == Some(id) && db.home_edition(idx) == Edition::Ntsd
}

/// Computes the presentation camera X (`app.cpp::battle_view_x`), tracking NTSD Itachi's
/// Sharingan eye (`id == 435`) during long-range blackout without mutating simulation `camera_x`.
pub fn battle_view_x(world: &WorldState, db: &AssetDb, bg_width: i32) -> i32 {
    let view_x = world.camera_x;
    if !world.replay_panning && bg_width > WINDOW_WIDTH {
        for i in 0..MAX_OBJECTS {
            if !world.pool.exists[i] {
                continue;
            }
            let fx = &world.pool.slots[i];
            let Some(file) = db.file(fx.file_idx) else {
                continue;
            };
            if !is_of_ntsd(db, fx.file_idx, 435)
                || (fx.frame_id1 as usize) >= MAX_FRAMES
                || !usize::try_from(fx.owner).is_ok_and(|o| world.human_seat_in_slot(o).is_some())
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
            // The first human, or in a demo the first computer.
            let mut fighters = world.starters();
            fighters.next().map(|s| world.pool.slots[s].team)
        })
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
        let mut view = object_to_render_view(db, i, obj);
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
    let is_backdrop = |obj: &Object| obj.frame_id1 == 56 && is_of_ntsd(db, obj.file_idx, 214);
    active_indices.sort_by_key(|&slot| {
        let obj = &world.pool.slots[slot];
        (!is_backdrop(obj), drawn_position(db, obj).2)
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
    let opponents = collect_visible_opponents(world, db, cfg);
    // The bars of those who have been drawn and are not behind a curtain.
    let mut bars = Vec::with_capacity(opponents.len());
    for &idx in &active_indices {
        let fidx = world.pool.slots[idx].file_idx;
        let Some(file) = db.file(fidx) else {
            continue;
        };

        let vis_override = cfg.visual_override(idx);

        if let Some(sh_tex) = shadow_tex {
            if world.is_shadow_visible(db, ObjSlot(idx as u16)) {
                let o = &world.pool.slots[idx];
                let (sx, _, sz) = vis_override.unwrap_or_else(|| drawn_position(db, o));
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

        let mut view = object_to_render_view(db, idx, &world.pool.slots[idx]);
        if let Some((vx, vy, vz)) = vis_override {
            view.x = vx;
            view.y = vy;
            view.z = vz;
        }
        if !hide_held_no_wpoint && WorldState::is_entity_visible(blink_time) {
            let obj = &world.pool.slots[idx];
            let in_ice = ice::draw(renderer, vfs, db, obj, &view, view_x, world.shake);
            let picture = in_ice.or_else(|| {
                renderer.draw_character(vfs, file, &view, view_x, 0, 0, world.shake, bars_tex)
            });
            if let Some(picture) = picture {
                bars.retain(|bar| !is_behind_curtain(bar, picture));
            }
        }
        if let Ok(i) = opponents.binary_search_by_key(&idx, |bar| bar.slot) {
            bars.push(opponents[i]);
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
    if world.hud_visible {
        bars.sort_unstable_by_key(|bar| bar.slot);
        renderer.draw_opponent_hp(&bars);

        let mut primary_views = [EntityRenderView::default(); 8];
        let mut primary_valid = [false; 8];
        let mut primary_small = [""; 8];
        let mut fallback_views = [EntityRenderView::default(); 8];
        let mut fallback_valid = [false; 8];
        let mut fallback_small = [""; 8];

        for p in 0..8usize {
            if world.pool.exists[p] {
                if let Some(f) = db.file(world.pool.slots[p].file_idx) {
                    primary_views[p] = object_to_render_view(db, p, &world.pool.slots[p]);
                    primary_valid[p] = true;
                    primary_small[p] = f.small.as_str();
                }
            }
            let fp = p + 10;
            if world.pool.exists[fp] {
                if let Some(f) = db.file(world.pool.slots[fp].file_idx) {
                    fallback_views[p] = object_to_render_view(db, fp, &world.pool.slots[fp]);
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
        draw_seat_ways(renderer, &cfg.seat_ways);
    }

    // 5. Pause, Demo & Function-Key banners (0x0041bc90). A pause hides everything else that lies
    // over the fight, except the replay HUD and the mode.
    let paused = world.battle_paused;
    if paused {
        if let Some(pause_tex) = renderer.load_texture(vfs, "PAUSE.bmp", true) {
            renderer.draw_sprite(pause_tex, None, 0x168, 0x120, false, 255);
        } else {
            renderer.draw_text("PAUSED", 360, 240, 255, 255, 0, 3, false);
        }
    } else if world.mode == GameMode::Demo {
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
    if world.mode == GameMode::Battle && !paused {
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
    if (101..350).contains(&world.round_counter) && !paused {
        let mut row_count = 0i32;
        for s in 0..8usize {
            if world.pool.exists[s] || world.pool.exists[s + 10] {
                row_count += 1;
            }
        }
        let rows_h = row_count * 0x2d;
        // A versus match says below the board what each key does, which takes more room.
        let choices_h = if world.mode == GameMode::Vs {
            CHOICES_H
        } else {
            0
        };
        let total_h = if world.mode == GameMode::Battle {
            rows_h + 0x8a
        } else {
            rows_h + 0x5d + choices_h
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
        } else if let Some(t) = sb3.filter(|_| choices_h > 0) {
            draw_versus_choices(renderer, t, footer_y, cfg.host_decides);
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
            top_y + 0x43 + rows_h + choices_h
        };
        renderer.draw_text_opaque(&tbuf, 0x244, time_y, 0, 0x00FF_FFFF, 1);
    }

    // 8. Stage & Survival: titles, arrow, the way to the next stage and the status line
    if world.mode == GameMode::Stage && !paused {
        draw_stage_hud(renderer, vfs, db, world);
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
            dbg_entities.push((object_to_render_view(db, idx, o), o.file_idx.as_usize()));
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
    use lf2_core::GUEST_ID_SPAN;
    use lf2_data::{encrypt_dat, guest_path, EditionRuleset, FileDef};
    use lf2_render::{encode_bmp_24bpp_dims, RenderCommand, Software794x550Renderer};

    /// The smoke of a burning fighter spreads at once, though the simulation rounds its place later.
    /// The exact height of a fighter whom somebody holds lags behind.
    #[test]
    fn only_smoke_is_drawn_at_its_exact_height() {
        let mut db = AssetDb::empty(Edition::Vanilla);
        let mut smoke_of_a_guest = FileDef::new(BROKEN_WEAPON_DAT, 5);
        smoke_of_a_guest.id += GUEST_ID_SPAN;
        smoke_of_a_guest.guest = Some(0);
        db.guests = vec![EditionRuleset::for_edition(Edition::Ntsd)];
        db.files = vec![
            FileDef::new(1, 0),
            FileDef::new(BROKEN_WEAPON_DAT, 5),
            smoke_of_a_guest,
        ];
        let object = |file| Object {
            file_idx: FileIdx(file),
            x: 600,
            x_position: 626.7,
            y: -40,
            y_position: -52.9,
            z: 400,
            z_position: 401.2,
            ..Object::default()
        };
        let place = |file| {
            let view = object_to_render_view(&db, 60, &object(file));
            (view.x, view.y, view.z)
        };
        let smoke = (626, -52, 401);
        assert_eq!([0, 1, 2].map(place), [(626, -40, 401), smoke, smoke]);
    }

    /// Itachi of NTSD hides everybody behind a black picture larger than the screen. The bars are
    /// above everything else, however large it is.
    #[test]
    fn only_a_curtain_hides_the_hp_bars_of_those_behind_it() {
        let mut vfs = MemoryVfs::new();
        let list = r"
<object>
id: 9   type: 0 file: data\fighter.dat
id: 214 type: 3 file: data\curtain.dat
<object_end>
";
        let fighter = b"<bmp_begin>\nname: Fighter\n<bmp_end>\n\
            <frame> 0 standing pic: 0 state: 0 wait: 5 next: 0 centerx: 40 centery: 79 <frame_end>";
        let curtain = br"<bmp_begin>
file(0): curtain.bmp w: 1000 h: 800 row: 1 col: 1
file(1): curtain.bmp w: 793 h: 800 row: 1 col: 1
file(2): curtain.bmp w: 1000 h: 549 row: 1 col: 1
<bmp_end>
<frame> 0 black pic: 0 state: 9997 wait: 5 next: 0 centerx: 500 centery: 600 <frame_end>
<frame> 1 narrow pic: 1 state: 9997 wait: 5 next: 1 centerx: 500 centery: 600 <frame_end>
<frame> 2 low pic: 2 state: 9997 wait: 5 next: 2 centerx: 500 centery: 400 <frame_end>";
        vfs.write_file("data/data.txt", list.as_bytes().to_vec());
        vfs.write_file("data/fighter.dat", encrypt_dat(fighter));
        vfs.write_file("data/curtain.dat", encrypt_dat(curtain));
        let dark = [16, 16, 16, 255].repeat(1001 * 801);
        let dark = encode_bmp_24bpp_dims(1001, 801, &dark).unwrap();
        vfs.write_file("curtain.bmp", dark);
        let db = AssetDb::load_from_vfs(Edition::Ntsd, &vfs, "data/data.txt", None).unwrap();
        let (fighter, _) = db.file_by_id(9).unwrap();
        let (curtain, _) = db.file_by_id(214).unwrap();

        let mut world = WorldState::new(Edition::Ntsd);
        let mut place = |slot: usize, file_idx, team, x, z| {
            world.pool.exists[slot] = true;
            let object = &mut world.pool.slots[slot];
            (object.file_idx, object.team) = (file_idx, team);
            (object.x_position, object.z_position) = (f64::from(x), f64::from(z));
            (object.hp, object.max_hp) = (500, 500);
        };
        place(0, fighter, 1, 100, 400);
        place(10, fighter, 2, 300, 380);
        place(11, fighter, 2, 500, 420);
        place(60, curtain, 0, 397, 400);

        let bar_shows = |world: &WorldState, x: i32, z: i32| {
            let mut renderer = Lf2Renderer::new();
            let config = BattleRenderConfig::default();
            let bars = render_battle_world(world, &db, &vfs, None, &mut renderer, &config);
            assert_eq!(bars.len(), 2);
            let bar = bars.iter().find(|bar| bar.x == x - 24).unwrap();
            assert_eq!(bar.y, z - 99);
            let mut screen = Software794x550Renderer::new();
            renderer.render_to_software(&mut screen);
            match screen.sample_rgb24(x, bar.y + 13) {
                0xFA_5458 => true,
                0x10_1010 => false,
                other => panic!("neither the bar nor the curtain: {other:06x}"),
            }
        };
        let hides_everything = |world: &WorldState| {
            assert_eq!(bar_shows(world, 300, 380), bar_shows(world, 500, 420));
            !bar_shows(world, 300, 380)
        };
        // One stands behind the curtain, the other in front of it.
        assert!(!bar_shows(&world, 300, 380));
        assert!(bar_shows(&world, 500, 420));
        world.pool.slots[60].z_position = 430.0;
        assert!(hides_everything(&world));
        for frame in [1, 2] {
            world.pool.slots[60].frame_id1 = frame;
            assert!(
                !hides_everything(&world),
                "a picture smaller than the screen"
            );
        }
        world.pool.slots[60].frame_id1 = 0;
        world.pool.slots[60].z_position = 370.0;
        assert!(!hides_everything(&world));
    }

    /// The host may use the same numbers for something else.
    #[test]
    fn the_genjutsu_of_a_guest_from_ntsd_looks_as_it_does_at_home() {
        let mut vfs = MemoryVfs::new();
        let list = r"
<object>
id: 214 type: 3 file: data\backdrop.dat
id: 435 type: 3 file: data\eye.dat
<object_end>
";
        let backdrop = b"<bmp_begin>\nfile(0): backdrop.bmp w: 9 h: 9 row: 1 col: 1\n<bmp_end>\n\
            <frame> 56 backdrop pic: 0 state: 15 wait: 5 next: 56 centerx: 4 centery: 4 <frame_end>";
        let eye = b"<bmp_begin>\nfile(0-39): eye.bmp w: 9 h: 9 row: 10 col: 4\n<bmp_end>\n\
            <frame> 0 eye pic: 36 state: 15 wait: 5 next: 0 centerx: 4 centery: 4 <frame_end>";
        for place in [str::to_owned, |path: &str| guest_path(Edition::Ntsd, path)] {
            vfs.write_file(&place("data/data.txt"), list.as_bytes().to_vec());
            vfs.write_file(&place("data/backdrop.dat"), encrypt_dat(backdrop));
            vfs.write_file(&place("data/eye.dat"), encrypt_dat(eye));
            for (name, w, h) in [("backdrop.bmp", 10, 10), ("eye.bmp", 100, 40)] {
                let white = vec![255; w * h * 4];
                let white = encode_bmp_24bpp_dims(w as u32, h as u32, &white).unwrap();
                vfs.write_file(&place(name), white);
            }
        }
        let open = |edition, guests: &[Edition]| {
            AssetDb::load_from_vfs_with_guests(edition, &vfs, "data/data.txt", None, guests)
                .unwrap()
        };
        let at_home = open(Edition::Ntsd, &[]);
        let abroad = open(Edition::Vanilla, &[Edition::Ntsd]);

        // Where the camera looks, and which of the pictures comes first.
        let sight = |db: &AssetDb, first_id: u32| {
            let mut world = WorldState::new(db.edition);
            world.pool.exists[0] = true;
            (world.slots[0].joined, world.slots[0].is_human) = (true, true);
            for (slot, id, frame, x, z) in [(20, 435, 0, 1500, 300), (21, 214, 56, 1300, 400)] {
                let (file_idx, _) = db.file_by_id(first_id + id).unwrap();
                world.pool.exists[slot] = true;
                let object = &mut world.pool.slots[slot];
                (object.file_idx, object.frame_id1, object.owner) = (file_idx, frame, 0);
                (object.x, object.z) = (x, z);
                (object.x_position, object.z_position) = (f64::from(x), f64::from(z));
            }
            let mut renderer = Lf2Renderer::new();
            let config = BattleRenderConfig::default();
            render_battle_world(&world, db, &vfs, None, &mut renderer, &config);
            let textures = renderer
                .commands()
                .iter()
                .filter_map(|command| match command {
                    RenderCommand::BlitSprite { texture, .. } => renderer.cache.get(*texture),
                    _ => None,
                });
            let names = textures.filter_map(|texture| texture.path.rsplit('/').next());
            let names = names.filter(|name| ["backdrop.bmp", "eye.bmp"].contains(name));
            let names: Vec<String> = names.map(str::to_owned).collect();
            (battle_view_x(&world, db, 2400), names)
        };
        let looks_at_the_eye = 1500 - (WINDOW_WIDTH - 200);
        let as_ntsd_does = (
            looks_at_the_eye,
            vec!["backdrop.bmp".to_owned(), "eye.bmp".to_owned()],
        );
        assert_eq!(sight(&at_home, 0), as_ntsd_does);
        assert_eq!(sight(&abroad, GUEST_ID_SPAN), as_ntsd_does);
        let (view_x, mut names) = sight(&abroad, 0);
        names.reverse();
        assert_eq!((view_x, names), (0, as_ntsd_does.1));
    }

    #[test]
    fn the_panels_of_the_others_say_how_their_keys_get_here() {
        let mut world = WorldState::new(Edition::Vanilla);
        let mut seat_ways = [None; 8];
        (seat_ways[1], seat_ways[6]) = (Some(SeatWay::Direct), Some(SeatWay::Relay));
        let config = BattleRenderConfig {
            seat_ways,
            ..BattleRenderConfig::default()
        };
        let mut words = |is_visible| {
            world.hud_visible = is_visible;
            let mut renderer = Lf2Renderer::new();
            renderer.begin_frame();
            let (db, vfs) = (AssetDb::empty(Edition::Vanilla), MemoryVfs::new());
            render_battle_world(&world, &db, &vfs, None, &mut renderer, &config);
            let commands = renderer.commands().iter();
            let words = commands.filter_map(|command| match command {
                RenderCommand::DrawText { text, x, y, .. } => Some((text.clone(), *x, *y)),
                _ => None,
            });
            words
                .filter(|(text, ..)| ["DIRECT", "RELAY"].contains(&text.as_str()))
                .collect::<Vec<_>>()
        };
        // The second panel of the upper row and the third of the lower one. The health ends 181
        // pixels from the left edge of a panel.
        let places = [
            ("DIRECT".to_string(), 198 + 181 - 48, 4),
            ("RELAY".to_string(), 2 * 198 + 181 - 40, 54 + 4),
        ];
        assert_eq!(words(true), places);
        assert_eq!(words(false), [], "the panels are hidden");
    }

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
