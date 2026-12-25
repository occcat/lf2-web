//! Rendering scenes: fixed command streams over generated bitmaps.
//!
//! A scene only produces commands and textures. [`Studio::commands`] and [`Studio::cache`] are what
//! every render path consumes, so a GPU path can draw the very same scenes and read them back.

use crate::assets::synthetic_vfs;
use crate::battle::{Match, SCENARIOS};
use crate::digest::hash_bytes;
use crate::record::Record;
use lf2_core::{Edition, MemoryVfs, FACING_LEFT, FACING_RIGHT};
use lf2_data::AssetDb;
use lf2_gameplay::Object;
use lf2_render::{
    compute_opponent_hp, get_spark_subrect, pack_rgba, BlendMode, EntityRenderView, HudPanelSlot,
    Lf2Renderer, Rect, RenderCommand, Software794x550Renderer, TextureCache, TextureId,
    VisibleOpponent, WINDOW_HEIGHT, WINDOW_WIDTH,
};
use lf2_testkit::dist::edition_db_from_vfs;

/// A scene of consecutive frames.
pub struct FrameScene {
    pub name: &'static str,
    pub frames: u32,
    draw: fn(&mut Studio<'_>, u32),
}

/// Every rendering scene.
pub const SCENES: &[FrameScene] = &[
    FrameScene {
        name: "color-key",
        frames: 1,
        draw: draw_color_key,
    },
    FrameScene {
        name: "edges-raw",
        frames: 1,
        draw: |studio, _| draw_edges(studio, false),
    },
    FrameScene {
        name: "edges-smooth",
        frames: 1,
        draw: |studio, _| draw_edges(studio, true),
    },
    FrameScene {
        name: "blending",
        frames: 1,
        draw: draw_blending,
    },
    FrameScene {
        name: "clipping",
        frames: 1,
        draw: draw_clipping,
    },
    FrameScene {
        name: "background",
        frames: 9,
        draw: draw_backgrounds,
    },
    FrameScene {
        name: "text",
        frames: 1,
        draw: draw_text,
    },
    FrameScene {
        name: "hud",
        frames: 2,
        draw: draw_hud,
    },
    FrameScene {
        name: "curtain",
        frames: 5,
        draw: draw_curtain,
    },
    FrameScene {
        name: "battle",
        frames: 3,
        draw: draw_battle,
    },
];

/// The generated files, shared by all scenes.
pub struct StudioAssets {
    vfs: MemoryVfs,
    db: AssetDb,
}

impl Default for StudioAssets {
    fn default() -> Self {
        let vfs = synthetic_vfs();
        let db = edition_db_from_vfs(Edition::Vanilla, &vfs);
        Self { vfs, db }
    }
}

/// Everything a scene draws with. State that the renderer carries from frame to frame, such as
/// animated background layers, survives between the frames of one scene.
pub struct Studio<'a> {
    assets: &'a StudioAssets,
    renderer: Lf2Renderer,
    /// Commands without a method on [`Lf2Renderer`], executed after its own stream.
    extra: Vec<RenderCommand>,
}

impl<'a> Studio<'a> {
    pub fn new(assets: &'a StudioAssets) -> Self {
        Self {
            assets,
            renderer: Lf2Renderer::new(),
            extra: Vec::new(),
        }
    }

    /// Records one frame of `scene`. Call with consecutive frame numbers starting at 0.
    pub fn draw(&mut self, scene: &FrameScene, frame: u32) {
        self.renderer.begin_frame();
        self.extra.clear();
        (scene.draw)(self, frame);
    }

    /// The commands of the frame drawn last.
    pub fn commands(&self) -> Vec<RenderCommand> {
        [self.renderer.commands(), &self.extra].concat()
    }

    /// The textures those commands refer to.
    pub fn cache(&self) -> &TextureCache {
        &self.renderer.cache
    }

    fn texture(&mut self, path: &str, color_key: bool) -> TextureId {
        self.renderer
            .load_texture(&self.assets.vfs, path, color_key)
            .unwrap_or_else(|| panic!("{path} is missing from the synthetic assets"))
    }

    fn sheet(&mut self, character: u32) -> TextureId {
        let (_, file) = self
            .assets
            .db
            .file_by_id(character)
            .expect("synthetic character");
        self.renderer
            .cache
            .load_sprite_texture(&self.assets.vfs, file, 0)
            .expect("synthetic sprite sheet")
    }
}

/// Runs `visit` with the software framebuffer of every frame of every scene.
pub fn render_all(mut visit: impl FnMut(&FrameScene, u32, &Software794x550Renderer)) {
    let assets = StudioAssets::default();
    for scene in SCENES {
        let mut studio = Studio::new(&assets);
        // Never cleared here, so a scene that leaves pixels untouched shows up as well.
        let mut framebuffer = Software794x550Renderer::new();
        for frame in 0..scene.frames {
            studio.draw(scene, frame);
            framebuffer.execute_commands(&studio.commands(), studio.cache());
            visit(scene, frame, &framebuffer);
        }
    }
}

/// Renders all scenes and records a digest of each framebuffer.
pub fn record_all() -> Vec<Record> {
    let mut records = Vec::new();
    render_all(|scene, frame, framebuffer| {
        records.push(Record {
            scene: format!("frames/{}", scene.name),
            frame,
            values: vec![("pixels", hash_bytes(framebuffer.as_rgba_bytes()))],
        });
    });
    records
}

fn draw_color_key(studio: &mut Studio<'_>, _: u32) {
    studio.renderer.fill_surface(0x0060_2080);
    // The same bitmap with and without its colour key, then as an opaque copy of a keyed texture.
    let lamp = studio.texture("bg/lamp.bmp", true);
    let hills = studio.texture("bg/hills.bmp", false);
    let sheet = studio.sheet(11);
    let r = &mut studio.renderer;
    r.draw_sprite(hills, None, 40, 30, false, 255);
    for i in 0..6 {
        r.draw_sprite(lamp, None, 30 + i * 28, 20 + i * 3, i % 2 == 1, 255);
    }
    r.draw_sprite(sheet, None, 0, 120, false, 255);
    r.blit_subrect_opaque(sheet, 80, 160, 240, 160, 520, 200);
    r.blit_subrect_opaque(lamp, 0, 0, 20, 60, 760, 400);
}

fn draw_edges(studio: &mut Studio<'_>, smooth: bool) {
    studio.renderer.set_sprite_smoothing(smooth);
    studio.renderer.fill_surface(0x00FF_FFFF);
    let sheet = studio.sheet(7);
    let r = &mut studio.renderer;
    r.fill_color_rect(0, 275, 794, 275, 0x0020_4060);
    for i in 0..14 {
        let source = Rect::new((i % 10) * 80, (i / 10) * 80, 79, 79);
        let (x, y) = (10 + (i % 7) * 110, 20 + (i / 7) * 270);
        r.draw_sprite(sheet, Some(source), x, y, false, 255);
        r.draw_sprite(sheet, Some(source), x, y + 100, true, 255);
        // Overlapping outlines blend with each other, not just with the background.
        r.draw_sprite(sheet, Some(source), x + 25, y + 50, i % 2 == 0, 170);
    }
}

fn draw_blending(studio: &mut Studio<'_>, _: u32) {
    let sheet = studio.sheet(8);
    let gradient = studio.texture("sprite/face.bmp", false);
    let shadow = studio.texture("bg/shadow.bmp", true);
    let r = &mut studio.renderer;
    for i in 0..16 {
        r.fill_color_rect(i * 50, 0, 50, 550, 0x0010_0804 * (i as u32 + 1));
    }
    r.draw_shadow(shadow, 90, 500, 0, 0, 37, 9);
    let blends = [BlendMode::Alpha, BlendMode::Additive, BlendMode::Opaque];
    for (row, blend) in blends.into_iter().enumerate() {
        let y = 20 + row as i32 * 170;
        for (column, alpha) in [0, 1, 64, 127, 128, 200, 254, 255].into_iter().enumerate() {
            let x = 8 + column as i32 * 98;
            for (texture, src, dst_y, flip_x) in [
                (gradient, Rect::new(10, 10, 60, 60), y, false),
                (sheet, Rect::new(160, 80, 79, 79), y + 40, column % 2 == 1),
            ] {
                studio.extra.push(RenderCommand::BlitSprite {
                    texture,
                    src: Some(src),
                    dst_x: x,
                    dst_y,
                    flip_x,
                    alpha,
                    blend,
                });
            }
            studio.extra.push(RenderCommand::FillRect {
                x,
                y: y + 125,
                w: 90,
                h: 20,
                rgba: pack_rgba(250, 120, 30, alpha),
                blend,
            });
            studio.extra.push(RenderCommand::StrokeRect {
                x: x - 2,
                y: y - 2,
                w: 94,
                h: 150,
                rgba: pack_rgba(60, 200, 250, alpha),
                blend,
            });
        }
    }
}

fn draw_clipping(studio: &mut Studio<'_>, _: u32) {
    let sheet = studio.sheet(9);
    let gradient = studio.texture("sprite/face.bmp", false);
    let r = &mut studio.renderer;
    r.fill_surface(0x0018_3018);
    for (i, x) in [-120, -79, -40, 0, 357, 715, 760, 793, 794, 2000]
        .into_iter()
        .enumerate()
    {
        for (j, y) in [-100, -40, 230, 510, 549, 550].into_iter().enumerate() {
            let source = Rect::new(i as i32 * 80, j as i32 * 80, 79, 79);
            r.draw_sprite(sheet, Some(source), x, y, (i + j) % 2 == 1, 230);
        }
    }
    // Source rectangles that leave the texture.
    r.draw_sprite(
        sheet,
        Some(Rect::new(-30, -20, 100, 90)),
        120,
        60,
        false,
        255,
    );
    r.draw_sprite(
        sheet,
        Some(Rect::new(760, 520, 120, 90)),
        260,
        60,
        true,
        255,
    );
    r.blit_subrect_opaque(gradient, 100, 90, 60, 60, 420, 60);
    r.blit_subrect_opaque(gradient, -10, -10, 60, 60, 520, 60);
    // Rectangles and text across every border, including degenerate sizes.
    r.fill_color_rect(-50, 150, 100, 20, 0x00C0_4040);
    r.fill_color_rect(780, 150, 5000, 20, 0x0040_C040);
    r.fill_color_rect(300, 540, 90, 400, 0x0040_40C0);
    r.fill_color_rect(300, 200, 0, 10, 0x00FF_FFFF);
    r.draw_rect(-5, -5, 804, 560, 255, 255, 0, 120, false);
    r.draw_rect(600, 300, i32::MAX, 30, 255, 0, 255, 90, true);
    r.draw_text("CLIPPED TEXT", -20, 340, 255, 255, 255, 1, true);
    r.draw_text("CLIPPED TEXT", 740, 360, 255, 255, 255, 2, true);
    r.draw_text("CLIPPED TEXT", 500, 540, 255, 255, 255, 3, false);
}

fn draw_backgrounds(studio: &mut Studio<'_>, frame: u32) {
    // Frames 0..8 show four camera positions, each with and without matched ground colours.
    let r = &mut studio.renderer;
    r.fill_surface(0);
    if frame == 8 {
        let sky = r.load_texture(&studio.assets.vfs, "bg/hills.bmp", false);
        let building = r.load_texture(&studio.assets.vfs, "bg/lamp.bmp", true);
        let road = r.load_texture(&studio.assets.vfs, "bg/tile.bmp", false);
        r.draw_default_arena_bg(333, sky, building, road);
        return;
    }
    r.set_ground_blend(frame.is_multiple_of(2));
    let arena = &studio.assets.db.backgrounds[0];
    let camera = (arena.width - 794) * (frame as i32 / 2) / 3;
    r.draw_background(&studio.assets.vfs, arena, camera, 0);
    r.advance_bg_anim(); // One logic tick per frame.
}

fn draw_text(studio: &mut Studio<'_>, _: u32) {
    let r = &mut studio.renderer;
    r.fill_surface(0x0030_3048);
    let printable: String = (32..127u8).map(char::from).collect();
    r.draw_text(&printable, 10, 10, 255, 255, 255, 1, false);
    r.draw_text(&printable, 10, 30, 255, 200, 60, 1, true);
    r.draw_text("two\nlines", 10, 50, 120, 255, 120, 2, true);
    r.draw_text("BIG", 200, 50, 255, 90, 90, 5, true);
    r.draw_text_opaque(" opaque box ", 400, 60, 0x0080_2010, 0x0010_F0F0, 1);
    r.draw_text_opaque(" opaque x2 ", 400, 90, 0x0010_2080, 0x00FF_FFFF, 2);
    for style in 0..3 {
        let mut text = String::from("wrapped text box\nwith a cursor");
        r.draw_text_box(&mut text, 20 + style * 150, 130, 10, 4, style, true);
        let mut text = String::from("shadowed text\nis cut off here");
        r.draw_text_shadow(&mut text, 20 + style * 150, 220, 12, 2, style, false);
    }
    r.draw_border_rect(20, 300, 200, 60, 0x00F0_F0F0);
    let mut blink = 0;
    for i in 0..4 {
        r.draw_select_rect(260 + i * 120, 300, 100, 60, 0x0040_E0FF, &mut blink);
    }
    r.draw_replay_hud(0, 5400, 1234, "Author", "Synthetic replay");
    r.draw_hud_status(1, 12, -1, true);
}

fn view(slot: usize, object: &Object) -> EntityRenderView {
    EntityRenderView {
        slot: slot as u16,
        frame_id: object.frame_id1,
        x: object.x,
        y: object.y,
        z: object.z,
        gain_x: object.pic_x_gain as i32,
        facing: object.facing,
        pic_no_gain: object.pic_no_gain,
        shaking: object.shaking,
        hp: object.hp,
        max_hp: object.max_hp,
        dark_hp: object.dark_hp,
        mp: object.mp,
        curing_hp: object.curing_hp,
        heal_timer: object.heal_timer,
        team: object.team,
        blink_time: object.blink_time,
    }
}

fn draw_panels(studio: &mut Studio<'_>, fighters: &[EntityRenderView], counter: i32) {
    let mut panels: [HudPanelSlot<'_>; 8] = [(None, None); 8];
    for (panel, fighter) in panels.iter_mut().zip(fighters) {
        // The fighter of seat 5 lacks a portrait, human or not.
        let portrait = if fighter.slot % 10 == 5 {
            "none"
        } else {
            "sprite/small.bmp"
        };
        // Panels fall back to the fighter ten slots further on when the first one is gone.
        if fighter.slot % 4 == 3 {
            panel.1 = Some((fighter, portrait));
        } else {
            panel.0 = Some((fighter, portrait));
        }
    }
    studio
        .renderer
        .draw_hud_panels(&studio.assets.vfs, &panels, counter);
}

fn draw_hud(studio: &mut Studio<'_>, frame: u32) {
    studio.renderer.fill_surface(0x0050_5050);
    let fighters: Vec<EntityRenderView> = [
        (500, 500, 500),
        (320, 410, 120),
        (90, 300, 0),
        (1, 1, 499),
        (0, 250, 77),
        (250, 250, 250),
        (499, 500, 1),
    ]
    .into_iter()
    .enumerate()
    .map(|(slot, (hp, dark_hp, mp))| EntityRenderView {
        slot: slot as u16,
        hp,
        dark_hp,
        max_hp: 500,
        mp,
        heal_timer: if slot == 1 { 50 } else { 0 },
        curing_hp: if slot == 2 { 40 } else { 0 },
        ..EntityRenderView::default()
    })
    .collect();
    draw_panels(studio, &fighters, 3 + 5 * frame as i32);
    let bars: Vec<VisibleOpponent> = [1, 12, 46]
        .into_iter()
        .enumerate()
        .map(|(slot, width)| VisibleOpponent {
            slot,
            x: 100 + 200 * slot as i32,
            y: 200,
            hp: width * 11,
            max_hp: 500,
            width,
        })
        .collect();
    studio.renderer.draw_opponent_hp(&bars);
}

/// One page per frame: closing, open with the arrow, opening, open without it, nearly open.
fn draw_curtain(studio: &mut Studio<'_>, frame: u32) {
    let (strip_height, arrow) =
        [(12, false), (0, true), (6, false), (0, false), (1, false)][frame as usize];
    let r = &mut studio.renderer;
    r.fill_surface(0x0011_2233);
    r.draw_ending(
        &studio.assets.vfs,
        Some(frame as usize),
        strip_height,
        arrow,
    );
}

/// Moments from the `brawl` scenario, composed in the order the game draws a battle.
fn draw_battle(studio: &mut Studio<'_>, frame: u32) {
    let scenario = SCENARIOS
        .iter()
        .find(|scenario| scenario.name == "brawl")
        .expect("brawl scenario");
    let world = {
        let mut game = Match::new(scenario, &studio.assets.db);
        for _ in 0..150 + 130 * frame {
            game.step();
        }
        game.world.clone()
    };
    studio.renderer.set_hitbox_debug(frame == 2);
    studio.renderer.set_sprite_smoothing(frame != 1);
    let shadow = studio.texture("bg/shadow.bmp", true);
    let sparks = studio.texture("SPARK.bmp", true);
    let bars = studio.texture("BARS.bmp", false);

    // The camera of the game follows the two humans, who may leave the others behind. This picture
    // is about drawing a crowd, so it shows the middle of all fighters. `brawl` covers the camera.
    let fighters: Vec<i32> = world.starters().map(|s| world.pool.slots[s].x).collect();
    let middle = fighters.iter().sum::<i32>() / fighters.len() as i32;
    let camera = (middle - WINDOW_WIDTH / 2).clamp(0, world.bg_width - WINDOW_WIDTH);
    let r = &mut studio.renderer;
    r.draw_background(
        &studio.assets.vfs,
        &studio.assets.db.backgrounds[0],
        camera,
        0,
    );
    r.advance_bg_anim();
    let mut views: Vec<(EntityRenderView, usize)> = (0..world.pool.slots.len())
        .filter(|&slot| world.pool.exists[slot])
        .map(|slot| (view(slot, &world.pool.slots[slot]), slot))
        .collect();
    views.sort_by_key(|(entity, slot)| (entity.z, *slot));
    for (entity, slot) in &views {
        let object = &world.pool.slots[*slot];
        let Some(file) = studio.assets.db.file(object.file_idx) else {
            continue;
        };
        r.draw_shadow(shadow, entity.x, entity.z, camera, 0, 37, 9);
        r.draw_character(
            &studio.assets.vfs,
            file,
            entity,
            camera,
            0,
            0,
            world.shake,
            Some(bars),
        );
        for spark in object.sparks.iter().take(object.spark_count) {
            if let Some((source, dx, dy)) = get_spark_subrect(spark.kind) {
                r.draw_sprite(
                    sparks,
                    Some(source),
                    spark.x - camera + dx,
                    spark.y + dy,
                    false,
                    255,
                );
            }
        }
    }
    r.draw_hitbox_debug_overlay(
        views.iter().filter_map(|(entity, slot)| {
            let file = studio.assets.db.file(world.pool.slots[*slot].file_idx)?;
            Some((entity, file))
        }),
        camera,
        0,
    );
    let opponents = compute_opponent_hp(
        views.iter().filter_map(|(entity, slot)| {
            let file = studio.assets.db.file(world.pool.slots[*slot].file_idx)?;
            Some((entity, file))
        }),
        1,
        camera,
        0,
        WINDOW_WIDTH,
        WINDOW_HEIGHT,
    );
    r.draw_opponent_hp(&opponents);
    // One idle figure facing each way, clear of the fight.
    for (x, facing) in [(60, FACING_RIGHT), (720, FACING_LEFT)] {
        let (_, file) = studio.assets.db.file_by_id(6).expect("synthetic character");
        r.draw_frame(&studio.assets.vfs, file, 0, x, 0, 520, facing, 0, 0, 0);
    }
    let fighters: Vec<EntityRenderView> = views
        .iter()
        .map(|(entity, _)| *entity)
        .filter(|entity| world.seat_in_slot(entity.slot.into()).is_some())
        .collect();
    draw_panels(studio, &fighters, world.counter_12);
}
