//! Software rasterizer cases: recorded frames replayed onto a framebuffer.

use crate::{scenes, Case};
use lf2_app::{Lf2App, SceneId};
use lf2_core::{WINDOW_HEIGHT, WINDOW_WIDTH};
use lf2_render::{
    pack_rgba, smooth_sprite_edges, BlendMode, Rect, RenderCommand, RgbaImage,
    Software794x550Renderer, TextureCache, TextureId,
};
use std::hint::black_box;
use std::rc::Rc;

const CELL: i32 = 79;
const SHEET_COLS: i32 = 10;
const SHEET_ROWS: i32 = 7;

/// Builds an 800×560 sheet of 79×79 cells, each holding a shaded disc on a transparent ground.
/// Curved outlines give the edge smoothing and the row spans the same work as drawn characters.
pub fn sprite_sheet() -> RgbaImage {
    let (w, h) = (SHEET_COLS * (CELL + 1), SHEET_ROWS * (CELL + 1));
    let mut img = RgbaImage::new_filled(w as u32, h as u32, 0);
    for y in 0..h {
        for x in 0..w {
            let (cx, cy) = (x % (CELL + 1) - 39, y % (CELL + 1) - 39);
            let radius = 18 + (x / (CELL + 1) + y / (CELL + 1)) % 5 * 4;
            if cx * cx + cy * cy * 2 / 3 < radius * radius {
                let shade = (128 + cx * 3) as u8;
                let px = pack_rgba(shade, (100 + cy) as u8, 60, 255);
                img.set_pixel(x as u32, y as u32, px);
            }
        }
    }
    img
}

/// Opaque scenery without any black pixel.
fn scenery(w: u32, h: u32) -> RgbaImage {
    let mut img = RgbaImage::new_filled(w, h, 0);
    for y in 0..h {
        for x in 0..w {
            let px = pack_rgba((x * 7 + y) as u8, (x ^ y) as u8, 1 + (y / 3) as u8, 255);
            img.set_pixel(x, y, px);
        }
    }
    img
}

fn blit(texture: TextureId, src: Option<Rect>, x: i32, y: i32, flip_x: bool) -> RenderCommand {
    RenderCommand::BlitSprite {
        texture,
        src,
        dst_x: x,
        dst_y: y,
        flip_x,
        alpha: 255,
        blend: BlendMode::Alpha,
    }
}

/// Replays `frames` in turn, one per run.
fn replay_case(name: String, cache: Rc<TextureCache>, frames: Vec<Vec<RenderCommand>>) -> Case {
    assert!(!frames.is_empty(), "{name}: no frames recorded");
    let mut screen = Software794x550Renderer::new();
    let mut next = 0;
    Case::new(name, move || {
        screen.execute_commands(black_box(&frames[next]), &cache);
        black_box(screen.as_rgba_bytes());
        next = (next + 1) % frames.len();
    })
}

pub fn synthetic_cases() -> Vec<Case> {
    let mut cache = TextureCache::new();
    let mut sheet = sprite_sheet();
    smooth_sprite_edges(&mut sheet, CELL as u32, CELL as u32);
    let sheet = cache.insert_image("sheet", sheet, true);
    let wall = cache.insert_image("wall", scenery(1200, WINDOW_HEIGHT as u32), false);
    let cache = Rc::new(cache);
    let clear = RenderCommand::Clear { rgb24: 0 };

    let sprites = |count: i32| {
        (0..count).map(move |i| {
            let cell = i % (SHEET_COLS * SHEET_ROWS);
            let src = Rect::new(
                cell % SHEET_COLS * (CELL + 1),
                cell / SHEET_COLS * (CELL + 1),
                CELL,
                CELL,
            );
            // Primes spread the sprites over the screen and a little past its borders.
            let x = i * 97 % (WINDOW_WIDTH + CELL) - CELL;
            let y = i * 61 % (WINDOW_HEIGHT + CELL) - CELL;
            blit(sheet, Some(src), x, y, i % 2 == 1)
        })
    };

    let clear_only = vec![vec![clear.clone()]];
    let backdrop = (0..8)
        .map(|i| vec![clear.clone(), blit(wall, None, -i * 50, 0, false)])
        .collect();
    let battle = (0..8)
        .map(|i| {
            let mut frame = vec![clear.clone(), blit(wall, None, -i * 50, 0, false)];
            frame.extend(sprites(24));
            frame
        })
        .collect();
    let crowd = vec![std::iter::once(clear.clone()).chain(sprites(400)).collect()];
    [
        ("raster/clear", clear_only),
        ("raster/backdrop", backdrop),
        ("raster/backdrop+24-sprites", battle),
        ("raster/400-sprites", crowd),
    ]
    .into_iter()
    .map(|(name, frames)| replay_case(name.to_string(), Rc::clone(&cache), frames))
    .collect()
}

/// Records menus and an eight-fighter match of a real edition. Leaves `app` in that match.
pub fn edition_cases(app: &mut Lf2App) -> Vec<Case> {
    let mut recorded = Vec::new();
    for (name, scene) in [
        ("title", SceneId::Title),
        ("char-select", SceneId::CharSelect),
    ] {
        scenes::open_menu(app, scene);
        recorded.push((name, record(app, 4, 1)));
    }
    let first_bg = app.backgrounds().first().map_or(99, |bg| bg.id);
    scenes::start_versus(app, first_bg);
    recorded.push(("battle", record(app, 32, 8)));

    // Texture ids stay valid because nothing above unloads a texture between two recordings.
    let cache = Rc::new(app.renderer.cache.clone());
    let edition = app.edition().as_str();
    recorded
        .into_iter()
        .map(|(name, frames)| {
            replay_case(
                format!("raster/{edition}/{name}"),
                Rc::clone(&cache),
                frames,
            )
        })
        .collect()
}

fn record(app: &mut Lf2App, frames: usize, ticks_between: usize) -> Vec<Vec<RenderCommand>> {
    (0..frames)
        .map(|_| {
            for _ in 0..ticks_between {
                app.step_one_tick();
            }
            app.render();
            app.renderer.commands().to_vec()
        })
        .collect()
}
