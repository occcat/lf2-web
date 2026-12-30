//! Authentic LF2 scene renderer, camera, entity projection (`0x0040de30`), parallax
//! backgrounds (`0x0041a250`), 8-panel top HUD (`0x0041ae60`), floating enemy HP bars,
//! `ENDING.bmp` pages behind a 13-strip curtain, and upgraded real-time world-space `F10`
//! hitbox debug overlay (§8.2 #4).

use crate::bmp::{pack_rgb24, pack_rgba};
use crate::cache::TextureCache;
use crate::command::{BlendMode, RenderCommand, TextureId};
use crate::compose::FrameComposer;
use crate::ground::{original_fill, GroundFills};
use crate::software::Software794x550Renderer;
use crate::sprite::{get_frame_width, get_sprite_rect, resolve_sprite_pic, Rect};
use lf2_core::{
    MemoryVfs, CRIMINAL_DAT, FACING_LEFT, FACING_RIGHT, MAX_FRAMES, TYPE_CHARACTER, WINDOW_WIDTH,
};
use lf2_data::{convert_rect16_to_rgb24, BackgroundDef, FileDef};

/// Pages of `ENDING.bmp` and the arrow asking for the next one (`0x004246b0`). Normal and Easy show
/// pages 0, 2, 3 and 4, the harder levels 1, 2, 3 and 4.
const ENDING_PAGES: [Rect; 5] = [
    Rect::new(0, 0, 402, 66),
    Rect::new(0, 67, 402, 91),
    Rect::new(0, 159, 402, 156),
    Rect::new(0, 316, 419, 169),
    Rect::new(0, 486, 419, 65),
];
const ENDING_ARROW: Rect = Rect::new(403, 53, 15, 13);

/// 2D Camera tracker and stage boundary enforcer (`graphics/renderer.h::camera_t`).
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct Camera {
    pub x: i32,
    pub y: i32,
    pub bounds_min_x: i32,
    pub bounds_max_x: i32,
    pub bounds_min_y: i32,
    pub bounds_max_y: i32,
}

impl Camera {
    pub fn set_stage_width(&mut self, stage_width: i32) {
        self.bounds_min_x = 0;
        self.bounds_max_x = (stage_width - WINDOW_WIDTH).max(0);
    }

    pub fn update_target(&mut self, target_world_x: i32, target_world_y: i32) {
        // Authentic screen center is 397 (794 / 2)
        self.x = (target_world_x - 397).clamp(self.bounds_min_x, self.bounds_max_x);
        self.y = target_world_y.clamp(self.bounds_min_y, self.bounds_max_y);
    }
}

/// Lightweight POD projection view of an active world entity for rendering and HUD metrics
/// (keeps `lf2-render` cleanly decoupled from `lf2-gameplay`).
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct EntityRenderView {
    pub slot: u16,
    pub frame_id: u32,
    pub x: i32,
    pub y: i32,
    pub z: i32,
    /// Horizontal shake / visual offset (`object_t::_unknown2`).
    pub gain_x: i32,
    pub facing: u8,
    pub pic_no_gain: i32,
    pub shaking: i32,
    pub hp: i32,
    pub max_hp: i32,
    pub dark_hp: i32,
    pub mp: i32,
    pub curing_hp: i32,
    pub heal_timer: i32,
    pub team: u32,
    pub blink_time: i32,
}

/// Computed screen layout & blood-point metadata for `draw_character` (`0x0040de30`).
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct EntityDrawLayout {
    pub valid: bool,
    pub screen_x: i32,
    pub screen_y: i32,
    pub pic_offset: i32,
    pub clamped_9997: bool,
    pub draw_blood: bool,
    pub blood_x: i32,
    pub blood_y: i32,
}

/// Computed geometry & bar widths for one of the 8 top HUD panels (`0x0041ae60`).
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct HudPanelMetrics {
    pub panel_x: i32,
    pub panel_y: i32,
    pub obj_idx: i32,
    pub dark_hp_w: i32,
    pub hp_w: i32,
    pub blink_heal: bool,
    pub mp_w: i32,
}

/// Floating enemy HP bar entry (matches `opponent_hp_t` and `_lf2_web_get_state_json` `opponents`).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct VisibleOpponent {
    pub slot: usize,
    pub x: i32,
    pub y: i32,
    pub hp: i32,
    /// What a full bar stands for, never less than `hp`.
    pub max_hp: i32,
    /// Filled red bar width in pixels (`1..=46` inside the `48×6` bar frame).
    pub width: i32,
}

/// Replay playback HUD overlay metadata (`0x0041b390`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ReplayHudLayout {
    pub author_y: i32,
    pub info_y: i32,
    pub show_author: bool,
    pub show_info: bool,
    pub author_text: String,
    pub info_text: String,
    pub timer_text: String,
}

/// Pair of `(primary_slot[panel], fallback_slot[panel + 10])` entity views and portrait paths
/// passed into [`Lf2Renderer::draw_hud_panels`].
pub type HudPanelSlot<'a> = (
    Option<(&'a EntityRenderView, &'a str)>,
    Option<(&'a EntityRenderView, &'a str)>,
);

/// Summary metrics emitted by the upgraded real-time `F10` hitbox debug overlay.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct HitboxOverlaySummary {
    pub entities_drawn: usize,
    pub bdy_count: usize,
    pub itr_count: usize,
}

/// Computes exact screen position, shake offset, `state == 9997` clamp, and `< 1/3 HP` blood drop.
///
/// Parity: `0x0040de30` (`compute_entity_draw_pos`).
pub fn compute_entity_draw_pos(
    file: &FileDef,
    entity: &EntityRenderView,
    camera_x: i32,
    camera_y: i32,
    pic_offset: i32,
    shake_dir: i32,
) -> EntityDrawLayout {
    let mut out = EntityDrawLayout::default();
    if (entity.frame_id as usize) >= MAX_FRAMES {
        return out;
    }
    let Some(frame) = file.frames.get(entity.frame_id as usize) else {
        return out;
    };

    let shake_offset = if entity.shaking < 0 {
        shake_dir * 6 - 3
    } else {
        0
    };
    let gain_x = entity.gain_x;

    out.valid = true;
    out.pic_offset = entity.pic_no_gain + pic_offset;
    out.screen_y = (entity.z - frame.centery) + entity.y - camera_y;

    if entity.facing == FACING_RIGHT {
        out.screen_x = ((gain_x - frame.centerx) + entity.x - camera_x) + shake_offset;
    } else {
        let w = get_frame_width(file, entity.frame_id as i32);
        out.screen_x = ((frame.centerx + gain_x + entity.x - camera_x) + shake_offset) - w;
    }

    if frame.state == 9997 {
        out.clamped_9997 = true;
        if out.screen_x < 0 {
            out.screen_x = 0;
        } else if out.screen_x >= 0x2cb {
            out.screen_x = 0x2ca;
        }
        return out;
    }

    if entity.hp < entity.max_hp / 3 && frame.bpoint.x > 0 {
        let blood_dx = if entity.facing == FACING_RIGHT {
            frame.bpoint.x - frame.centerx
        } else {
            frame.centerx - frame.bpoint.x
        };
        out.draw_blood = true;
        out.blood_x = ((blood_dx + gain_x + entity.x) - camera_x) + shake_offset;
        out.blood_y = (frame.bpoint.y - frame.centery) + entity.z + entity.y - camera_y;
    }
    out
}

/// Returns `(src_rect, offset_x, offset_y)` for hit-spark sprite kinds (`0..5`, `10..=14`,
/// `20..=28`, `30..=38`) from `SPARK.bmp`.
pub fn get_spark_subrect(spark_kind: i32) -> Option<(Rect, i32, i32)> {
    if (0..5).contains(&spark_kind) {
        return Some((Rect::new(spark_kind * 102, 0, 102, 80), -51, -40));
    }
    if (10..=14).contains(&spark_kind) {
        return Some((Rect::new((spark_kind - 10) * 61, 80, 61, 48), -30, -24));
    }
    if (20..=28).contains(&spark_kind) {
        return Some((
            Rect::new(((spark_kind - 20) / 2) * 102, 128, 102, 80),
            -51,
            -40,
        ));
    }
    if (30..=38).contains(&spark_kind) {
        return Some((
            Rect::new(((spark_kind - 30) / 2) * 61, 208, 61, 48),
            -30,
            -24,
        ));
    }
    None
}

/// Computes geometry & bar widths for one of the 8 top HUD panels (`0x0041ae60`).
pub fn compute_hud_panel_metrics(
    panel: u32,
    primary_slot: Option<&EntityRenderView>,
    fallback_plus_10: Option<&EntityRenderView>,
    counter_12: i32,
) -> HudPanelMetrics {
    let mut m = HudPanelMetrics {
        panel_x: ((panel & 3) as i32) * 0xc6,
        panel_y: ((panel >> 2) as i32) * 0x36,
        obj_idx: -1,
        ..Default::default()
    };
    if panel >= 8 {
        return m;
    }
    let chosen = if let Some(p) = primary_slot {
        m.obj_idx = panel as i32;
        Some(p)
    } else if let Some(f) = fallback_plus_10 {
        m.obj_idx = (panel + 10) as i32;
        Some(f)
    } else {
        None
    };

    if let Some(obj) = chosen {
        if obj.hp > 0 {
            // The original's bar is full at 500. A fighter that can have more fills it with that.
            let full = obj.max_hp.max(500);
            m.dark_hp_w = ((obj.dark_hp * 0x7c) / full).clamp(0, 0x7c);
            m.hp_w = ((obj.hp * 0x7c) / full).clamp(0, 0x7c);
            m.blink_heal =
                (obj.curing_hp / 1000 == 1 || obj.heal_timer > 0) && ((counter_12 & 1) == 0);
            m.mp_w = ((obj.mp * 0x1f) / 0x7d).clamp(0, 0x7c);
        }
    }
    m
}

/// Computes floating enemy HP bars (`48×6` `#fa5458` fill, `18px` vertical anti-overlap stacking)
/// for all visible living enemy characters (`0x0041ae60` + `157b6b1`).
pub fn compute_opponent_hp<'a>(
    entities: impl IntoIterator<Item = (&'a EntityRenderView, &'a FileDef)>,
    ally_team: u32,
    camera_x: i32,
    camera_y: i32,
    width: i32,
    height: i32,
) -> Vec<VisibleOpponent> {
    let mut enemies: Vec<VisibleOpponent> = Vec::new();
    for (o, file) in entities {
        if file.obj_type != TYPE_CHARACTER
            || o.team == ally_team
            || file.id == CRIMINAL_DAT
            || o.hp <= 0
            || o.blink_time <= -25
            || (o.frame_id as usize) >= MAX_FRAMES
        {
            continue;
        }
        let Some(frame) = file.frames.get(o.frame_id as usize) else {
            continue;
        };
        if frame.pic == 999 {
            continue;
        }
        let x = o.x + o.gain_x - camera_x;
        let foot = o.z + o.y - camera_y;
        if x < 0 || x >= width || foot < 108 || foot > height + 40 {
            continue;
        }
        // Anchor to standing pose (frame 0) to keep the label steady through attack frames.
        let stand_cy = file
            .frames
            .get(0)
            .map(|f| f.centery)
            .unwrap_or(0)
            .clamp(38, 105);
        let left = (x - 24).clamp(1, (width - 49).max(1));
        let top = (foot - stand_cy - 20).clamp(111, (height - 18).max(111));
        let mut y = top;
        for prev in &enemies {
            if (prev.x - left).abs() < 49 && (prev.y - y).abs() < 18 {
                y = (prev.y - 18).max(111);
            }
        }
        // Kate's second edition has enemies that begin with no HP and no maximum, and a healing
        // chest that gives HP back to them. They get up with more than their maximum.
        let full = i64::from(o.max_hp.max(o.hp));
        let fill = ((46 * i64::from(o.hp) + full - 1) / full) as i32;
        enemies.push(VisibleOpponent {
            slot: usize::from(o.slot),
            x: left,
            y: y.max(111),
            hp: o.hp,
            max_hp: full as i32,
            width: fill,
        });
    }
    enemies
}

/// Formats the bottom-right HUD status label and computes its `(x, y)` coordinates (`0x0041b130`).
pub fn format_hud_status(
    game_mode: i32,
    stage_num: i32,
    difficulty: i32,
    show_hint: bool,
) -> (String, i32, i32) {
    let mut label = String::new();
    match game_mode {
        0 => label.push_str("VS mode "),
        1 => {
            if stage_num / 10 == 5 {
                label.push_str("Survival Stage ");
            } else {
                label.push_str("Stage mode ");
            }
        }
        2 => label.push_str("1 on 1 "),
        3 => label.push_str("2 on 2 "),
        4 => label.push_str("Battle mode "),
        _ => {}
    }

    match difficulty {
        0 => label.push_str("(Difficult)"),
        1 => label.push_str("(Normal)"),
        2 => label.push_str("(Easy)"),
        -1 => label.push_str("(CRAZY!)"),
        _ => {}
    }

    let x = (label.len() as i32) * -8 + 0x316;
    let y = if show_hint { 0x1fe } else { 0x213 };
    (label, x, y)
}

/// Formats replay timestamps (`mm:ss` or `hh:mm:ss`, 30 FPS rounded, `0x0041b390`).
pub fn format_replay_time_segment(frames: i32) -> String {
    let secs = (frames.max(0) + 15) / 30;
    if secs < 3600 {
        format!("{:02}:{:02}", secs / 60, secs % 60)
    } else {
        format!(
            "{:02}:{:02}:{:02}",
            secs / 3600,
            (secs % 3600) / 60,
            secs % 60
        )
    }
}

/// Formats Battle Mode army formation label (`0x0043a860`).
pub fn format_battle_formation(formation: i32, ratio_mode: i32, defense: i32) -> String {
    let mut out = match formation {
        0 => "Zero",
        1 => "Balanced",
        2 => "Inferior",
        3 => "Ranged attack",
        4 => "Melee attack",
        5 => "Giant",
        6 => "Full",
        _ => "",
    }
    .to_string();

    if (1..=5).contains(&formation) {
        match ratio_mode {
            0 => out.push_str("(S)"),
            1 => out.push_str("(M)"),
            2 => out.push_str("(L)"),
            _ => {}
        }
    }

    if defense != 100 {
        if formation != -1 {
            out.push_str("    ");
        }
        out.push_str(&format!(
            "Defense: {}.{}",
            defense / 100,
            (defense % 100) / 10
        ));
    }
    out
}

/// High-level LF2 scene renderer recording a unified `RenderCommand` stream that drives both
/// `Software794x550Renderer` and `FrameComposer`.
pub struct Lf2Renderer {
    pub cache: TextureCache,
    commands: Vec<RenderCommand>,
    bg_anim_counter: i32,
    hitbox_debug: bool,
    ground_blend: bool,
    ground_fills: GroundFills,
}

impl Default for Lf2Renderer {
    fn default() -> Self {
        Self::new()
    }
}

impl Lf2Renderer {
    pub fn new() -> Self {
        Self {
            cache: TextureCache::new(),
            commands: Vec::with_capacity(256),
            bg_anim_counter: 0,
            hitbox_debug: false,
            ground_blend: true,
            ground_fills: GroundFills::default(),
        }
    }

    pub fn set_sprite_smoothing(&mut self, enabled: bool) {
        self.cache.set_sprite_smoothing(enabled);
    }

    pub fn is_sprite_smoothing_enabled(&self) -> bool {
        self.cache.is_sprite_smoothing_enabled()
    }

    /// Toggles repainting 16-bit `rect:` ground fills in the colour of the tiles laid over them.
    /// Off paints exactly what the original paints.
    pub fn set_ground_blend(&mut self, enabled: bool) {
        self.ground_blend = enabled;
    }

    pub fn is_ground_blend_enabled(&self) -> bool {
        self.ground_blend
    }

    pub fn reset_bg_anim(&mut self) {
        self.bg_anim_counter = 0;
    }

    /// Moves animated background layers (`c1..=c2` out of `cc`) forward by one logic tick.
    /// Drawing never advances the counter, so the speed is independent of the render rate.
    pub fn advance_bg_anim(&mut self) {
        self.bg_anim_counter = (self.bg_anim_counter + 1) & 0x3FFF_FFFF;
    }

    pub fn bg_anim_counter(&self) -> i32 {
        self.bg_anim_counter
    }

    pub fn set_hitbox_debug(&mut self, enabled: bool) {
        self.hitbox_debug = enabled;
    }

    pub fn toggle_hitbox_debug(&mut self) -> bool {
        self.hitbox_debug = !self.hitbox_debug;
        self.hitbox_debug
    }

    pub fn is_hitbox_debug_enabled(&self) -> bool {
        self.hitbox_debug
    }

    /// Starts a new frame, clearing the recorded `RenderCommand` buffer.
    pub fn begin_frame(&mut self) {
        self.commands.clear();
        self.cache.begin_frame();
    }

    /// Returns the unified `RenderCommand` stream recorded for the current frame.
    #[inline]
    pub fn commands(&self) -> &[RenderCommand] {
        &self.commands
    }

    /// Executes the recorded commands onto a `Software794x550Renderer`.
    pub fn render_to_software(&self, sw: &mut Software794x550Renderer) {
        sw.execute_commands(&self.commands, &self.cache);
    }

    /// Prepares the recorded commands for a GPU. Fails if the picture needs more than the GPU side
    /// can hold; [`Self::render_to_software`] always works.
    pub fn render_to_gpu(&self, composer: &mut FrameComposer) -> Result<(), &'static str> {
        composer.compose(&self.commands, &self.cache)
    }

    // ---------------------------------------------------------------------
    // Texture Cache Forwarding
    // ---------------------------------------------------------------------

    pub fn load_texture(
        &mut self,
        vfs: &MemoryVfs,
        path: &str,
        color_key: bool,
    ) -> Option<TextureId> {
        self.cache.load_texture(vfs, path, color_key)
    }

    pub fn get_texture(&self, vfs: &MemoryVfs, path: &str) -> Option<TextureId> {
        self.cache.get_texture(vfs, path)
    }

    pub fn release_texture(&mut self, vfs: &MemoryVfs, path: &str) -> bool {
        self.cache.release_texture(vfs, path)
    }

    pub fn clear_textures(&mut self) {
        self.cache.clear_textures();
    }

    // ---------------------------------------------------------------------
    // Primitives & Text (0x00401250, 0x00401290, 0x00415160, 0x00423940, 0x00423a70)
    // ---------------------------------------------------------------------

    /// Parity: `0x00401250` (`fill_surface`).
    pub fn fill_surface(&mut self, rgb24: u32) {
        self.commands.push(RenderCommand::Clear { rgb24 });
    }

    /// Parity: `0x00415160` (`fill_color_rect`).
    pub fn fill_color_rect(&mut self, x: i32, y: i32, w: i32, h: i32, rgb24: u32) {
        self.commands.push(RenderCommand::FillRect {
            x,
            y,
            w,
            h,
            rgba: pack_rgb24(rgb24, 255),
            blend: BlendMode::Opaque,
        });
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw_rect(
        &mut self,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        r: u8,
        g: u8,
        b: u8,
        a: u8,
        filled: bool,
    ) {
        if w <= 0 || h <= 0 {
            return;
        }
        let blend = if a < 255 {
            BlendMode::Alpha
        } else {
            BlendMode::Opaque
        };
        let rgba = pack_rgba(r, g, b, a);
        if filled {
            self.commands.push(RenderCommand::FillRect {
                x,
                y,
                w,
                h,
                rgba,
                blend,
            });
        } else {
            self.commands.push(RenderCommand::StrokeRect {
                x,
                y,
                w,
                h,
                rgba,
                blend,
            });
        }
    }

    /// Parity: `0x00438ad0` (`draw_border_rect`).
    pub fn draw_border_rect(&mut self, x: i32, y: i32, w: i32, h: i32, rgb24: u32) {
        self.fill_color_rect(x + 1, y, w - 2, 1, rgb24);
        self.fill_color_rect(x + 1, y - 1 + h, w - 2, 1, rgb24);
        self.fill_color_rect(x, y + 1, 1, h - 2, rgb24);
        self.fill_color_rect(x - 1 + w, y + 1, 1, h - 2, rgb24);
    }

    /// Parity: `0x004389a0` (`draw_select_rect`).
    pub fn draw_select_rect(
        &mut self,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        rgb24: u32,
        anim_counter: &mut u32,
    ) {
        *anim_counter = (*anim_counter + 1) & 3;
        if *anim_counter < 2 {
            self.draw_border_rect(x, y, w, h, rgb24);
            return;
        }
        self.fill_color_rect(x, y - 1, w, 1, rgb24);
        self.fill_color_rect(x, y + h, w, 1, rgb24);
        self.fill_color_rect(x - 1, y, 1, h, rgb24);
        self.fill_color_rect(x + w, y, 1, h, rgb24);
        self.fill_color_rect(x, y, w, 1, rgb24);
        self.fill_color_rect(x, y + h - 1, w, 1, rgb24);
        self.fill_color_rect(x, y, 1, h, rgb24);
        self.fill_color_rect(x + w - 1, y, 1, h, rgb24);
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw_text(
        &mut self,
        text: &str,
        x: i32,
        y: i32,
        r: u8,
        g: u8,
        b: u8,
        scale: i32,
        shadow: bool,
    ) {
        if text.is_empty() {
            return;
        }
        self.commands.push(RenderCommand::DrawText {
            text: text.to_string(),
            x,
            y,
            rgba: pack_rgba(r, g, b, 255),
            scale: scale.max(1),
            shadow,
        });
    }

    /// Parity: `0x00423940` (`draw_text_box`). Truncates `text` to the characters that fit.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_text_box(
        &mut self,
        text: &mut String,
        x: i32,
        y: i32,
        max_cols: i32,
        max_rows: i32,
        font_style: i32,
        show_cursor: bool,
    ) -> usize {
        let valid_style = matches!(font_style, 0..=2);
        let rgba = match font_style {
            0 => pack_rgba(0, 0, 0, 255),
            2 => pack_rgba(150, 200, 255, 255),
            _ => pack_rgba(255, 255, 255, 255),
        };

        let bytes = text.as_bytes();
        let mut col = 0i32;
        let mut row = 0i32;
        let mut cur_x = x;
        let mut cur_y = y;
        let mut idx = 0usize;

        while idx < bytes.len() {
            if max_rows <= row {
                break;
            }
            let ch = bytes[idx];
            if ch == b'\n' {
                if max_rows - 1 <= row {
                    break;
                }
                cur_y += 0x10;
                row += 1;
                col = 0;
                cur_x = x;
            } else {
                col += 1;
                if valid_style {
                    let s = if (32..=126).contains(&ch) {
                        (ch as char).to_string()
                    } else {
                        "?".to_string()
                    };
                    self.commands.push(RenderCommand::DrawText {
                        text: s,
                        x: cur_x,
                        y: cur_y,
                        rgba,
                        scale: 1,
                        shadow: false,
                    });
                }
                cur_x += 8;
                if max_cols <= col {
                    if row < max_rows - 1 {
                        cur_y += 0x10;
                        row += 1;
                        col = 0;
                        cur_x = x;
                    } else {
                        idx += 1;
                        break;
                    }
                }
            }
            idx += 1;
        }

        // Preserve UTF-8 char boundary on truncation
        while idx > 0 && !text.is_char_boundary(idx) {
            idx -= 1;
        }
        text.truncate(idx);
        if show_cursor && valid_style {
            self.commands.push(RenderCommand::DrawText {
                text: "_".to_string(),
                x: cur_x,
                y: cur_y,
                rgba,
                scale: 1,
                shadow: false,
            });
        }
        idx
    }

    /// Parity: `0x00423a70` (`draw_text_shadow`).
    #[allow(clippy::too_many_arguments)]
    pub fn draw_text_shadow(
        &mut self,
        text: &mut String,
        x: i32,
        y: i32,
        max_cols: i32,
        max_rows: i32,
        font_style: i32,
        show_cursor: bool,
    ) -> usize {
        self.draw_text_box(text, x - 1, y + 1, max_cols, max_rows, 0, show_cursor);
        self.draw_text_box(text, x - 1, y, max_cols, max_rows, 0, show_cursor);
        self.draw_text_box(text, x, y + 1, max_cols, max_rows, 0, show_cursor);
        self.draw_text_box(text, x, y, max_cols, max_rows, font_style, show_cursor)
    }

    /// Parity: `0x00401290` (`draw_text_opaque`).
    pub fn draw_text_opaque(
        &mut self,
        text: &str,
        x: i32,
        y: i32,
        bg_bgr: u32,
        fg_bgr: u32,
        scale: i32,
    ) {
        if text.is_empty() {
            return;
        }
        self.commands.push(RenderCommand::DrawTextOpaque {
            text: text.to_string(),
            x,
            y,
            bg_bgr,
            fg_bgr,
            scale: scale.max(1),
        });
    }

    // ---------------------------------------------------------------------
    // Sprite & Entity Drawing (0x0043f010, 0x0043f310, 0x00415d00, 0x0040de30)
    // ---------------------------------------------------------------------

    pub fn draw_sprite(
        &mut self,
        tex: TextureId,
        src: Option<Rect>,
        dst_x: i32,
        dst_y: i32,
        flip_horizontal: bool,
        alpha: u8,
    ) {
        self.commands.push(RenderCommand::BlitSprite {
            texture: tex,
            src,
            dst_x,
            dst_y,
            flip_x: flip_horizontal,
            alpha,
            blend: BlendMode::Alpha,
        });
    }

    #[allow(clippy::too_many_arguments)]
    pub fn blit_subrect_opaque(
        &mut self,
        tex: TextureId,
        sx: i32,
        sy: i32,
        w: i32,
        h: i32,
        dx: i32,
        dy: i32,
    ) {
        if w <= 0 || h <= 0 {
            return;
        }
        self.commands.push(RenderCommand::BlitSprite {
            texture: tex,
            src: Some(Rect::new(sx, sy, w, h)),
            dst_x: dx,
            dst_y: dy,
            flip_x: false,
            alpha: 255,
            blend: BlendMode::Opaque,
        });
    }

    /// Parity: `0x00415d00` (`draw_frame`).
    #[allow(clippy::too_many_arguments)]
    pub fn draw_frame(
        &mut self,
        vfs: &MemoryVfs,
        file: &FileDef,
        frame_id: u32,
        world_x: i32,
        world_y: i32,
        world_z: i32,
        facing: u8,
        camera_x: i32,
        camera_y: i32,
        pic_offset: i32,
    ) {
        let Some(frame) = file.frames.get(frame_id as usize) else {
            return;
        };
        if frame.pic == 999 {
            return;
        }
        let pic_sum =
            (i64::from(frame.pic) + i64::from(pic_offset)).clamp(0, i64::from(u32::MAX)) as u32;
        let Some((sheet_idx, src_rect)) = get_sprite_rect(file, pic_sum) else {
            return;
        };
        let Some(tex) = self.cache.load_sprite_texture(vfs, file, sheet_idx) else {
            return;
        };

        let screen_x = if facing == FACING_RIGHT {
            world_x - camera_x - frame.centerx
        } else {
            world_x - camera_x - (src_rect.w - frame.centerx)
        };
        let screen_y = world_y + world_z - camera_y - frame.centery;
        self.draw_sprite(
            tex,
            Some(src_rect),
            screen_x,
            screen_y,
            facing == FACING_LEFT,
            255,
        );
    }

    /// Parity: `0x0040de30` (`draw_character` with OOB fallback,
    /// `pic == 999`, `state == 9997` clamp, and `< 1/3 HP` blood drop).
    ///
    /// Returns the part of the screen that the picture takes up, if there is one.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_character(
        &mut self,
        vfs: &MemoryVfs,
        file: &FileDef,
        entity: &EntityRenderView,
        camera_x: i32,
        camera_y: i32,
        pic_offset: i32,
        shake_dir: i32,
        bars_texture: Option<TextureId>,
    ) -> Option<Rect> {
        let layout =
            compute_entity_draw_pos(file, entity, camera_x, camera_y, pic_offset, shake_dir);
        if !layout.valid {
            return None;
        }
        let frame = file.frames.get(entity.frame_id as usize)?;

        let mut drawn = None;
        if frame.pic != 999 {
            let mut loaded_sheet: Option<(usize, TextureId)> = None;
            let resolved = resolve_sprite_pic(file, frame.pic, layout.pic_offset, |sheet_idx| {
                let tex = self.cache.load_sprite_texture(vfs, file, sheet_idx)?;
                loaded_sheet = Some((sheet_idx, tex));
                self.cache.texture_dims(tex)
            });
            if let Some((sheet_idx, src_rect)) = resolved {
                let tex = match loaded_sheet {
                    Some((idx, id)) if idx == sheet_idx => Some(id),
                    _ => self.cache.load_sprite_texture(vfs, file, sheet_idx),
                };
                if let Some(tex) = tex {
                    self.draw_sprite(
                        tex,
                        Some(src_rect),
                        layout.screen_x,
                        layout.screen_y,
                        entity.facing == FACING_LEFT,
                        255,
                    );
                    drawn = Some(Rect::new(
                        layout.screen_x,
                        layout.screen_y,
                        src_rect.w,
                        src_rect.h,
                    ));
                }
            }
        }

        if layout.draw_blood {
            let bars = bars_texture.or_else(|| self.cache.load_texture(vfs, "BARS.bmp", false));
            if let Some(bars_tex) = bars {
                self.blit_subrect_opaque(bars_tex, 0, 0x14, 1, 3, layout.blood_x, layout.blood_y);
            } else {
                self.draw_rect(layout.blood_x, layout.blood_y, 1, 3, 255, 0, 0, 255, true);
            }
        }
        drawn
    }

    /// Ground shadow blitting (`alpha = 180`).
    #[allow(clippy::too_many_arguments)]
    pub fn draw_shadow(
        &mut self,
        shadow_texture: TextureId,
        world_x: i32,
        world_z: i32,
        camera_x: i32,
        camera_y: i32,
        shadow_w: i32,
        shadow_h: i32,
    ) {
        let screen_x = world_x - camera_x - (shadow_w / 2);
        let screen_y = world_z - camera_y - (shadow_h / 2);
        self.draw_sprite(shadow_texture, None, screen_x, screen_y, false, 180);
    }

    // ---------------------------------------------------------------------
    // Backgrounds (0x0041a250, 0x0041a050)
    // ---------------------------------------------------------------------

    /// Multi-layer parallax background with `loop`, `rect`/`rect32`, and `cc`/`c1`..`c2`
    /// animation counter (moved by [`Self::advance_bg_anim`], never by drawing).
    pub fn draw_background(
        &mut self,
        vfs: &MemoryVfs,
        bg: &BackgroundDef,
        camera_x: i32,
        camera_y: i32,
    ) {
        if self.ground_blend {
            self.ground_fills.refresh(&mut self.cache, vfs, bg);
        }

        for (i, layer) in bg.layers.iter().enumerate() {
            if layer.cc > 0 {
                let phase = self.bg_anim_counter % layer.cc;
                if phase < layer.c1 || phase > layer.c2 {
                    continue;
                }
            }

            let draw_x = bg.calculate_layer_x(i, camera_x);
            let draw_y = layer.y - camera_y;

            if layer.is_rect {
                let blended = self.ground_blend.then(|| self.ground_fills.get(i));
                let rgb = blended.flatten().unwrap_or_else(|| {
                    original_fill(if layer.has_rgb24 {
                        layer.rect_rgb
                    } else {
                        convert_rect16_to_rgb24(layer.rect_color as u32)
                    })
                });
                self.fill_color_rect(draw_x, draw_y, layer.width, layer.height, rgb);
                continue;
            }

            let Some(tex) = self
                .cache
                .load_texture(vfs, &layer.path, layer.transparency != 0)
            else {
                continue;
            };

            let src = if layer.has_rect && !layer.is_rect && layer.rect_w > 0 && layer.rect_h > 0 {
                Some(Rect::new(
                    layer.rect_x,
                    layer.rect_y,
                    layer.rect_w,
                    layer.rect_h,
                ))
            } else {
                None
            };

            if layer.loop_x > 0 {
                let mut tx = draw_x;
                while tx < WINDOW_WIDTH {
                    self.draw_sprite(tex, src, tx, draw_y, false, 255);
                    tx += layer.loop_x;
                }
            } else {
                self.draw_sprite(tex, src, draw_x, draw_y, false, 255);
            }
        }
    }

    /// Parity: `0x0041a050` (`draw_default_arena_bg`, Default Arena 99 "Lee On Road").
    pub fn draw_default_arena_bg(
        &mut self,
        camera_x: i32,
        sky_tex: Option<TextureId>,
        building_tex: Option<TextureId>,
        road_tex: Option<TextureId>,
    ) {
        if let Some(tex) = sky_tex {
            self.draw_sprite(tex, None, 0xfa - camera_x / 100, 0x78, false, 255);
        }
        if let Some(tex) = building_tex {
            let mut x = 0;
            while x < 4000 {
                self.draw_sprite(
                    tex,
                    None,
                    (x - (camera_x * 7) / 10) + 0x1e,
                    0xaf,
                    false,
                    255,
                );
                x += 500;
            }
        }

        self.fill_color_rect(0, 0x146, 0x31a, 0x14, 0x3f3f3f);
        self.fill_color_rect(0, 0x159, 0x31a, 0x9c, 0x575757);
        self.fill_color_rect(0, 0x1d7, 0x31a, 0x1e, 0x3f3f3f);
        self.fill_color_rect(0, 0x148, 0x31a, 2, 0x373737);

        let mut px = (900 - camera_x) % 0x46;
        while px < 0x319 {
            self.fill_color_rect(px, 0x124, 1, 0x25, 0x577fa7);
            self.fill_color_rect(px + 1, 0x124, 1, 0x25, 0x2f4357);
            px += 0x46;
        }

        self.fill_color_rect(0, 0x136, 0x31a, 1, 0x577fa7);
        self.fill_color_rect(0, 0x137, 0x31a, 1, 0x2f4357);
        self.fill_color_rect(0, 0x122, 0x31a, 1, 0x577fa7);
        self.fill_color_rect(0, 0x123, 0x31a, 1, 0x2f4357);

        if let Some(tex) = road_tex {
            let mut rx = 0;
            while rx < 0xc80 {
                self.draw_sprite(tex, None, (rx - camera_x) + 10, 0x186, false, 255);
                rx += 0x140;
            }
        }
    }

    // ---------------------------------------------------------------------
    // HUD, Opponent HP, Curtain Wipe & Upgraded F10 Hitbox Debug Overlay
    // ---------------------------------------------------------------------

    /// Draws the authentic 8-panel top HUD (`FRAME.bmp` + `BARS.bmp`, `0x0041ae60`).
    ///
    /// `panels` supplies `(primary_slot[panel], fallback_slot[panel + 10])` alongside their
    /// optional small portrait path (`FileDef::small`).
    pub fn draw_hud_panels(
        &mut self,
        vfs: &MemoryVfs,
        panels: &[HudPanelSlot<'_>; 8],
        counter_12: i32,
    ) {
        let frame_tex = self.cache.load_texture(vfs, "FRAME.bmp", false);
        let bars_tex = self.cache.load_texture(vfs, "BARS.bmp", false);

        for (panel, (primary, fallback)) in panels.iter().enumerate() {
            let m = compute_hud_panel_metrics(
                panel as u32,
                primary.map(|(e, _)| e),
                fallback.map(|(e, _)| e),
                counter_12,
            );
            if let Some(ft) = frame_tex {
                self.draw_sprite(ft, None, m.panel_x, m.panel_y, false, 255);
            } else {
                self.draw_rect(m.panel_x, m.panel_y, 198, 54, 18, 28, 72, 255, true);
                self.draw_rect(m.panel_x, m.panel_y, 198, 54, 100, 130, 190, 255, false);
            }

            let chosen = primary.or(*fallback);
            let Some((obj, small_path)) = chosen else {
                continue;
            };

            if !small_path.is_empty() && small_path != "none" {
                if let Some(face_tex) = self.cache.load_texture(vfs, small_path, false) {
                    self.draw_sprite(face_tex, None, m.panel_x + 9, m.panel_y + 7, false, 255);
                }
            }

            if obj.hp > 0 {
                let bar_x = m.panel_x + 0x39;
                if let Some(bt) = bars_tex {
                    if m.dark_hp_w > 0 {
                        self.blit_subrect_opaque(
                            bt,
                            0,
                            0x1e,
                            m.dark_hp_w,
                            10,
                            bar_x,
                            m.panel_y + 0x10,
                        );
                    }
                    if m.hp_w > 0 {
                        self.blit_subrect_opaque(bt, 0, 0x14, m.hp_w, 10, bar_x, m.panel_y + 0x10);
                        if m.blink_heal {
                            self.blit_subrect_opaque(
                                bt,
                                0,
                                0x28,
                                m.hp_w,
                                10,
                                bar_x,
                                m.panel_y + 0x10,
                            );
                        }
                    }
                    self.blit_subrect_opaque(bt, 0, 10, 0x7c, 10, bar_x, m.panel_y + 0x24);
                    if m.mp_w > 0 {
                        self.blit_subrect_opaque(bt, 0, 0, m.mp_w, 10, bar_x, m.panel_y + 0x24);
                    }
                } else {
                    if m.dark_hp_w > 0 {
                        self.draw_rect(
                            bar_x,
                            m.panel_y + 0x10,
                            m.dark_hp_w,
                            10,
                            90,
                            0,
                            0,
                            255,
                            true,
                        );
                    }
                    if m.hp_w > 0 {
                        self.draw_rect(bar_x, m.panel_y + 0x10, m.hp_w, 10, 255, 40, 40, 255, true);
                    }
                    self.draw_rect(bar_x, m.panel_y + 0x24, 0x7c, 10, 10, 20, 60, 255, true);
                    if m.mp_w > 0 {
                        self.draw_rect(
                            bar_x,
                            m.panel_y + 0x24,
                            m.mp_w,
                            10,
                            40,
                            120,
                            255,
                            255,
                            true,
                        );
                    }
                }
            }
        }
    }

    /// Draws the floating enemy HP bars (`48×6` dark background + `#fa5458` fill + highlight + HP text).
    pub fn draw_opponent_hp(&mut self, enemies: &[VisibleOpponent]) {
        for bar in enemies {
            let label = bar.hp.to_string();
            let tx = bar.x + 24 - (label.len() as i32) * 4;
            self.draw_text(&label, tx, bar.y, 255, 246, 232, 1, true);
            self.draw_rect(bar.x, bar.y + 10, 48, 6, 26, 17, 24, 220, true);
            self.draw_rect(bar.x + 1, bar.y + 11, bar.width, 4, 250, 84, 88, 255, true);
            self.draw_rect(
                bar.x + 1,
                bar.y + 11,
                bar.width,
                1,
                255,
                146,
                136,
                255,
                true,
            );
        }
    }

    /// Draws the bottom-right mode/difficulty status string (`0x0041b130`).
    pub fn draw_hud_status(
        &mut self,
        game_mode: i32,
        stage_num: i32,
        difficulty: i32,
        show_hint: bool,
    ) -> (String, i32, i32) {
        let (label, x, y) = format_hud_status(game_mode, stage_num, difficulty, show_hint);
        let mut copy = label.clone();
        self.draw_text_shadow(&mut copy, x, y, 0x40, 4, 1, false);
        (label, x, y)
    }

    /// Draws replay playback HUD metadata (`0x0041b390`).
    pub fn draw_replay_hud(
        &mut self,
        game_mode: i32,
        total_frames: i32,
        cur_frame: i32,
        author: &str,
        info: &str,
    ) -> ReplayHudLayout {
        let mut y = if game_mode == 4 { 0x9b } else { 0x85 };
        let mut out = ReplayHudLayout {
            author_y: y,
            info_y: y,
            ..Default::default()
        };

        if author != "<No name>" {
            out.show_author = true;
            out.author_y = y;
            out.author_text = author.to_string();
            self.draw_text("Author:", 10, y, 255, 255, 255, 1, true);
            self.draw_text(author, 0x4b, y, 255, 255, 255, 1, true);
            y += 0x16;
        }
        if info != "<No info>" {
            out.show_info = true;
            out.info_y = y;
            out.info_text = info.to_string();
            self.draw_text("  Info:", 10, y, 255, 255, 255, 1, true);
            self.draw_text(info, 0x4b, y, 255, 255, 255, 1, true);
        }
        out.timer_text = format!(
            "{} / {}",
            format_replay_time_segment(cur_frame),
            format_replay_time_segment(total_frames)
        );
        self.draw_text(&out.timer_text, 5, 0x1fe, 255, 255, 255, 1, true);
        out
    }

    /// One tick of the ending. Parity: `0x00437220`.
    ///
    /// The original leaves the battle behind before it gets here: everything between the HUD and
    /// the bottom row is black. Over that it centres one page of `ENDING.bmp`, 13 black strips
    /// whose height opens and closes the page, and the arrow that asks for the next page.
    /// `page` is `None` on the black tick before the first page.
    pub fn draw_ending(
        &mut self,
        vfs: &MemoryVfs,
        page: Option<usize>,
        strip_height: i32,
        arrow: bool,
    ) {
        self.fill_color_rect(0, 0x6d, WINDOW_WIDTH, 0x1b8, 0);
        let Some(&Rect { x, y, w, h }) = page.and_then(|page| ENDING_PAGES.get(page)) else {
            return;
        };
        let (left, top) = ((800 - w) / 2, (0x208 - h) / 2);

        let sheet = self.cache.load_texture(vfs, "ENDING.bmp", false);
        if let Some(sheet) = sheet {
            self.blit_subrect_opaque(sheet, x, y, w, h, left, top);
        } else {
            self.draw_text_opaque("THE END", 340, 250, 0, 0x00FF_FFFF, 2);
        }
        if strip_height > 0 {
            for strip in 0..13 {
                self.fill_color_rect(0, top + 13 * strip, WINDOW_WIDTH, strip_height, 0);
            }
        }
        if let (Some(sheet), true) = (sheet, arrow) {
            let Rect { x, y, w: aw, h: ah } = ENDING_ARROW;
            self.blit_subrect_opaque(sheet, x, y, aw, ah, left + w, top + h);
        }
    }

    /// Upgraded real-time world-space `F10` hitbox debug overlay (§8.2 #4).
    ///
    /// When `self.hitbox_debug` is enabled, draws for every visible entity:
    /// - Translucent blue fill + crisp blue outline for every `bdy` hurtbox
    /// - Translucent red fill + crisp red outline for every `itr` hitbox
    /// - Yellow center crosshair at the entity's `(x, y + z)` anchor
    /// - Overhead `frame_id` label above the entity
    ///
    /// Uses `i64` coordinate arithmetic before screen culling so VC6-wrapped off-screen
    /// condition boxes (e.g. `-604_552_159`) never overflow or pollute the viewport.
    pub fn draw_hitbox_debug_overlay<'a>(
        &mut self,
        entities: impl IntoIterator<Item = (&'a EntityRenderView, &'a FileDef)>,
        camera_x: i32,
        camera_y: i32,
    ) -> HitboxOverlaySummary {
        let mut summary = HitboxOverlaySummary::default();
        if !self.hitbox_debug {
            return summary;
        }

        for (entity, file) in entities {
            let Some(frame) = file.frames.get(entity.frame_id as usize) else {
                continue;
            };
            if frame.pic == 999 {
                continue;
            }

            let anchor_x = i64::from(entity.x) + i64::from(entity.gain_x) - i64::from(camera_x);
            let anchor_y = i64::from(entity.y) + i64::from(entity.z) - i64::from(camera_y);
            if !(-256..=i64::from(WINDOW_WIDTH) + 256).contains(&anchor_x)
                || !(-256..=i64::from(lf2_core::WINDOW_HEIGHT) + 256).contains(&anchor_y)
            {
                continue;
            }

            summary.entities_drawn += 1;

            // 1. Blue BDY hurtboxes
            for bdy in frame.bdys(&file.frames) {
                if bdy.w <= 0 || bdy.h <= 0 {
                    continue;
                }
                let bx = if entity.facing == FACING_RIGHT {
                    anchor_x - i64::from(frame.centerx) + i64::from(bdy.x)
                } else {
                    anchor_x + i64::from(frame.centerx) - i64::from(bdy.w) - i64::from(bdy.x)
                };
                let by = anchor_y - i64::from(frame.centery) + i64::from(bdy.y);
                if bx + i64::from(bdy.w) < 0
                    || bx > i64::from(WINDOW_WIDTH)
                    || by + i64::from(bdy.h) < 0
                    || by > i64::from(lf2_core::WINDOW_HEIGHT)
                {
                    continue;
                }
                let (rx, ry) = (bx as i32, by as i32);
                self.draw_rect(rx, ry, bdy.w, bdy.h, 32, 128, 255, 64, true);
                self.draw_rect(rx, ry, bdy.w, bdy.h, 64, 180, 255, 255, false);
                summary.bdy_count += 1;
            }

            // 2. Red ITR hitboxes
            for itr in frame.itrs(&file.frames) {
                if itr.w <= 0 || itr.h <= 0 {
                    continue;
                }
                let ix = if entity.facing == FACING_RIGHT {
                    anchor_x - i64::from(frame.centerx) + i64::from(itr.x)
                } else {
                    anchor_x + i64::from(frame.centerx) - i64::from(itr.w) - i64::from(itr.x)
                };
                let iy = anchor_y - i64::from(frame.centery) + i64::from(itr.y);
                if ix + i64::from(itr.w) < 0
                    || ix > i64::from(WINDOW_WIDTH)
                    || iy + i64::from(itr.h) < 0
                    || iy > i64::from(lf2_core::WINDOW_HEIGHT)
                {
                    continue;
                }
                let (rx, ry) = (ix as i32, iy as i32);
                self.draw_rect(rx, ry, itr.w, itr.h, 255, 48, 48, 72, true);
                self.draw_rect(rx, ry, itr.w, itr.h, 255, 80, 80, 255, false);
                summary.itr_count += 1;
            }

            // 3. Yellow center crosshair at entity anchor
            let cx = anchor_x as i32;
            let cy = anchor_y as i32;
            self.draw_rect(cx - 4, cy, 9, 1, 255, 235, 59, 255, true);
            self.draw_rect(cx, cy - 4, 1, 9, 255, 235, 59, 255, true);

            // 4. Overhead frame_id text
            let label = format!("F{}", entity.frame_id);
            let label_x = (cx - (label.len() as i32) * 4).clamp(2, WINDOW_WIDTH - 40);
            let label_y = (cy - frame.centery.clamp(24, 110) - 10).clamp(2, 538);
            self.draw_text(&label, label_x, label_y, 255, 240, 120, 1, true);
        }

        summary
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bars_of_a_panel_are_full_at_what_the_fighter_can_have() {
        let bars = |hp, dark_hp, max_hp| {
            let fighter = EntityRenderView {
                hp,
                dark_hp,
                max_hp,
                mp: 250,
                ..Default::default()
            };
            let m = compute_hud_panel_metrics(0, Some(&fighter), None, 0);
            (m.hp_w, m.dark_hp_w, m.mp_w)
        };
        // As the original draws them (`hp * 31 / 125`), whatever the fighter has left of 500.
        for hp in 1..=500 {
            let dark_hp = (hp + 37).min(500);
            let width = |points: i32| points * 0x1f / 0x7d;
            assert_eq!(bars(hp, dark_hp, 500), (width(hp), width(dark_hp), 62));
            // A fighter that can have less, as in a championship, is not drawn any fuller.
            assert_eq!(bars(hp, dark_hp, 120), bars(hp, dark_hp, 500));
        }
        // Someone who starts with more does not look unhurt until 500 are left.
        assert_eq!(bars(2000, 2000, 2000), (124, 124, 62));
        assert_eq!(bars(1000, 1500, 2000), (62, 93, 62));
        assert_eq!(bars(500, 500, 5000), (12, 12, 62));
        assert_eq!(bars(1, 1, 5000), (0, 0, 62));
        // More than the most, after a script for example, stays inside the panel.
        assert_eq!(bars(900, 900, 500), (124, 124, 62));
        assert_eq!(bars(0, 300, 500), (0, 0, 0), "nothing for the fallen");
    }
}
