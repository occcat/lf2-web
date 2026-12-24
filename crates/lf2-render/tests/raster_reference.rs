//! Compares the software rasterizer and the edge smoothing with naive per-pixel references.
//!
//! The reference is the rasterizer as it was before the span fast paths. It spells out what every
//! command means for each single pixel, so any optimisation has to reproduce it exactly.

use lf2_render::compose::{self_test_scene, ATLAS_LAYERS};
use lf2_render::{
    clip_blit_rect, glyph_8x8, pack_rgba, smooth_sprite_edges, unpack_rgba, BlendMode,
    FrameComposer, Rect, ReferenceGpu, RenderCommand, RgbaImage, Software794x550Renderer,
    TextureCache, TextureEntry, TextureId,
};

struct Reference {
    width: i32,
    height: i32,
    rgba: Vec<u8>,
}

fn div255(value: u32) -> u8 {
    let t = value + 128;
    ((t + (t >> 8)) >> 8) as u8
}

fn mul_alpha(a: u8, b: u8) -> u8 {
    div255(u32::from(a) * u32::from(b))
}

impl Reference {
    fn new(width: i32, height: i32) -> Self {
        Self {
            width,
            height,
            rgba: [0, 0, 0, 255].repeat((width * height) as usize),
        }
    }

    fn write_pixel(&mut self, x: i32, y: i32, px: u32, alpha: u8, blend: BlendMode) {
        if x < 0 || y < 0 || x >= self.width || y >= self.height {
            return;
        }
        let (r, g, b, _) = unpack_rgba(px);
        let off = ((y * self.width + x) * 4) as usize;
        if blend != BlendMode::Opaque && alpha == 0 {
            return;
        }
        for (dst, src) in self.rgba[off..off + 3].iter_mut().zip([r, g, b]) {
            *dst = match blend {
                BlendMode::Opaque => src,
                BlendMode::Alpha => {
                    let inverse = 255 - u32::from(alpha);
                    div255(u32::from(src) * u32::from(alpha) + u32::from(*dst) * inverse)
                }
                BlendMode::Additive => dst.saturating_add(mul_alpha(src, alpha)),
            };
        }
        self.rgba[off + 3] = 255;
    }

    fn fill_rect(&mut self, x: i32, y: i32, w: i32, h: i32, rgba: u32, blend: BlendMode) {
        for py in y..y + h {
            for px in x..x + w {
                self.write_pixel(px, py, rgba, unpack_rgba(rgba).3, blend);
            }
        }
    }

    fn stroke_rect(&mut self, x: i32, y: i32, w: i32, h: i32, rgba: u32, blend: BlendMode) {
        for py in y..y + h {
            for px in x..x + w {
                if py == y || py == y + h - 1 || px == x || px == x + w - 1 {
                    self.write_pixel(px, py, rgba, unpack_rgba(rgba).3, blend);
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn blit(
        &mut self,
        entry: &TextureEntry,
        src: Option<Rect>,
        x: i32,
        y: i32,
        flip_x: bool,
        alpha: u8,
        blend: BlendMode,
    ) {
        let (tex_w, tex_h) = (entry.width as i32, entry.height as i32);
        let src = src.unwrap_or(Rect::new(0, 0, tex_w, tex_h));
        let Some((dst, src)) = clip_blit_rect(x, y, src, self.width, self.height, flip_x) else {
            return;
        };
        // Keyed sprites close the gap left by columns outside the sheet, plain images keep it.
        let keyed = entry.color_key && blend != BlendMode::Opaque;
        let (left, right) = if keyed {
            (src.x.max(0), (src.x + src.w).min(tex_w))
        } else {
            (src.x, src.x + src.w)
        };
        for row in 0..dst.h {
            let sy = src.y + row;
            for col in 0..right - left {
                let sx = if flip_x { right - 1 - col } else { left + col };
                if sx < 0 || sy < 0 || sx >= tex_w || sy >= tex_h {
                    continue;
                }
                let px = entry.image.get_pixel(sx as u32, sy as u32);
                let alpha = mul_alpha(unpack_rgba(px).3, alpha);
                self.write_pixel(dst.x + col, dst.y + row, px, alpha, blend);
            }
        }
    }

    fn text(&mut self, text: &str, x: i32, y: i32, rgba: u32, scale: i32) {
        let (mut left, mut top) = (x, y);
        for ch in text.bytes() {
            if ch == b'\n' {
                left = x;
                top += 10 * scale;
                continue;
            }
            for (row, bits) in (0..).zip(glyph_8x8(ch)) {
                for col in (0..8).filter(|col| bits & (0x80 >> col) != 0) {
                    let (px, py) = (left + col * scale, top + row * scale);
                    self.fill_rect(px, py, scale, scale, rgba, BlendMode::Alpha);
                }
            }
            left += 8 * scale;
        }
    }

    fn execute(&mut self, cmd: &RenderCommand, cache: &TextureCache) {
        match cmd {
            RenderCommand::Clear { rgb24 } => {
                let [_, r, g, b] = rgb24.to_be_bytes();
                let (w, h, px) = (self.width, self.height, pack_rgba(r, g, b, 255));
                self.fill_rect(0, 0, w, h, px, BlendMode::Opaque);
            }
            &RenderCommand::FillRect {
                x,
                y,
                w,
                h,
                rgba,
                blend,
            } => self.fill_rect(x, y, w, h, rgba, blend),
            &RenderCommand::StrokeRect {
                x,
                y,
                w,
                h,
                rgba,
                blend,
            } => self.stroke_rect(x, y, w, h, rgba, blend),
            &RenderCommand::BlitSprite {
                texture,
                src,
                dst_x,
                dst_y,
                flip_x,
                alpha,
                blend,
            } => {
                if let Some(entry) = cache.get(texture) {
                    self.blit(entry, src, dst_x, dst_y, flip_x, alpha, blend);
                }
            }
            RenderCommand::DrawText {
                text,
                x,
                y,
                rgba,
                scale,
                shadow,
            } => {
                let scale = (*scale).max(1);
                if *shadow {
                    let ink = pack_rgba(10, 10, 20, 255);
                    self.text(text, x + scale, y + scale, ink, scale);
                }
                self.text(text, *x, *y, *rgba, scale);
            }
            RenderCommand::DrawTextOpaque {
                text,
                x,
                y,
                bg_bgr,
                fg_bgr,
                scale,
            } => {
                let scale = (*scale).max(1);
                let ink = |bgr: u32| bgr & 0x00FF_FFFF | 0xFF00_0000;
                let width = text.len() as i32 * 8 * scale;
                let (paper, pen) = (ink(*bg_bgr), ink(*fg_bgr));
                self.fill_rect(*x, *y, width, 8 * scale, paper, BlendMode::Opaque);
                self.text(text, *x, *y, pen, scale);
            }
        }
    }
}

/// SplitMix64.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// Uniform in `low..high`.
    fn range(&mut self, low: i32, high: i32) -> i32 {
        low + (self.next() % (high - low) as u64) as i32
    }

    fn one_in(&mut self, n: i32) -> bool {
        self.range(0, n) == 0
    }

    fn pick<T: Copy>(&mut self, items: &[T]) -> T {
        items[self.range(0, items.len() as i32) as usize]
    }

    fn alpha(&mut self) -> u8 {
        let any = self.next() as u8;
        self.pick(&[0, 1, 32, 127, 128, 180, 223, 254, 255, 255, 255, any])
    }

    fn color(&mut self) -> u32 {
        self.next() as u32 & 0x00FF_FFFF | u32::from(self.alpha()) << 24
    }

    fn blend(&mut self) -> BlendMode {
        self.pick(&[
            BlendMode::Alpha,
            BlendMode::Alpha,
            BlendMode::Opaque,
            BlendMode::Additive,
        ])
    }

    /// Random runs of transparent, solid and translucent pixels, or one solid block.
    fn image(&mut self) -> RgbaImage {
        let (w, h) = (self.range(1, 90), self.range(1, 40));
        self.image_of(w, h)
    }

    fn image_of(&mut self, w: i32, h: i32) -> RgbaImage {
        let solid = self.one_in(3);
        let mut img = RgbaImage::new_filled(w as u32, h as u32, 0);
        let mut left = 0;
        let mut alpha = 255;
        for px in &mut img.pixels {
            if left == 0 {
                left = self.pick(&[1, 1, 2, 5, 17, 40, 200]);
                alpha = self.pick(&[0, 0, 255, 255, 32, 223, 1]);
            }
            left -= 1;
            let alpha = if solid { 255 } else { alpha };
            *px = self.next() as u32 & 0x00FF_FFFF | alpha << 24;
        }
        img
    }

    /// Mostly rectangles near the screen, some far bigger, empty, negative or outside.
    fn rect(&mut self, width: i32, height: i32) -> Rect {
        let (w, h) = match self.range(0, 6) {
            0 => (width * 2, height * 2),
            1 => (width + 20, self.range(1, height + 1)),
            2 => (self.range(-3, 3), self.range(-3, 3)),
            _ => (self.range(1, 60), self.range(1, 40)),
        };
        let x = self.range(-w.max(1) - 4, width + 4);
        let y = self.range(-h.max(1) - 4, height + 4);
        Rect::new(x, y, w, h)
    }

    fn text(&mut self) -> String {
        let len = self.range(0, 9);
        (0..len)
            .map(|_| self.pick(&['A', 'g', '8', '%', ' ', '_', '\n', 'é']))
            .collect()
    }

    fn command(&mut self, textures: &[(TextureId, i32, i32)], w: i32, h: i32) -> RenderCommand {
        let rect = self.rect(w, h);
        let scale = self.range(0, 4);
        match self.range(0, 20) {
            0 => RenderCommand::Clear {
                rgb24: self.next() as u32 & 0x00FF_FFFF,
            },
            1..=3 => RenderCommand::FillRect {
                x: rect.x,
                y: rect.y,
                w: rect.w,
                h: rect.h,
                rgba: self.color(),
                blend: self.blend(),
            },
            4 => RenderCommand::StrokeRect {
                x: rect.x,
                y: rect.y,
                w: rect.w,
                h: rect.h,
                rgba: self.color(),
                blend: self.blend(),
            },
            5 => RenderCommand::DrawText {
                text: self.text(),
                x: rect.x,
                y: rect.y,
                rgba: self.color(),
                scale,
                shadow: self.one_in(2),
            },
            6 => RenderCommand::DrawTextOpaque {
                text: self.text(),
                x: rect.x,
                y: rect.y,
                bg_bgr: self.color(),
                fg_bgr: self.color(),
                scale,
            },
            _ => {
                let (texture, tex_w, tex_h) = self.pick(textures);
                // Source rectangles may reach past every side of the texture.
                let src = (!self.one_in(3)).then(|| {
                    let (x, y) = (self.range(-8, tex_w), self.range(-8, tex_h));
                    Rect::new(x, y, self.range(-1, tex_w + 12), self.range(-1, tex_h + 12))
                });
                RenderCommand::BlitSprite {
                    texture,
                    src,
                    dst_x: self.range(-tex_w - 4, w + 4),
                    dst_y: self.range(-tex_h - 4, h + 4),
                    flip_x: self.one_in(2),
                    alpha: self.alpha(),
                    blend: self.blend(),
                }
            }
        }
    }
}

#[test]
fn random_frames_match_the_per_pixel_reference() {
    let mut rng = Rng(0x1F2_2026);
    for round in 0..150 {
        let mut cache = TextureCache::new();
        let mut textures: Vec<(TextureId, i32, i32)> = (0..6)
            .map(|i| {
                let img = rng.image();
                let (w, h) = (img.width as i32, img.height as i32);
                let color_key = rng.one_in(2);
                (cache.insert_image(&format!("t{i}"), img, color_key), w, h)
            })
            .collect();
        // Scenery wider and taller than the screen, like a stage background.
        let wall = RgbaImage::new_filled(230, 130, rng.color() | 0xFF00_0000);
        textures.push((cache.insert_image("wall", wall, false), 230, 130));
        textures.push((TextureId(99), 10, 10));

        let (w, h) = (rng.range(1, 160), rng.range(1, 100));
        let mut screen = Software794x550Renderer::with_dimensions(w as u32, h as u32);
        let mut reference = Reference::new(w, h);
        for frame in 0..12 {
            let count = rng.range(1, 14);
            let mut commands: Vec<RenderCommand> =
                (0..count).map(|_| rng.command(&textures, w, h)).collect();
            if !rng.one_in(4) {
                commands.insert(0, RenderCommand::Clear { rgb24: 0x10_2030 });
            }
            screen.execute_commands(&commands, &cache);
            for cmd in &commands {
                reference.execute(cmd, &cache);
            }
            let differing = screen
                .as_rgba_bytes()
                .chunks_exact(4)
                .zip(reference.rgba.chunks_exact(4))
                .position(|(a, b)| a != b);
            if let Some(i) = differing {
                let (x, y) = (i as i32 % w, i as i32 / w);
                panic!("round {round} frame {frame}: ({x}, {y}) of {w}x{h} differs\n{commands:#?}");
            }
        }
    }
}

struct Gpu {
    composer: FrameComposer,
    card: ReferenceGpu,
}

impl Gpu {
    fn new(layers: u32) -> Self {
        Self {
            composer: FrameComposer::new(layers),
            card: ReferenceGpu::new(layers),
        }
    }

    fn draw(&mut self, commands: &[RenderCommand], cache: &TextureCache) -> Option<Vec<u8>> {
        let picture = self.card.render(&mut self.composer, commands, cache);
        picture.ok()
    }
}

/// Fails at the first pixel that a GPU would draw differently.
fn assert_same_picture(gpu: &[u8], software: &Software794x550Renderer, what: &str) {
    let pixels = |rgba: &[u8]| rgba.as_chunks::<4>().0.to_vec();
    let (gpu, software) = (pixels(gpu), pixels(software.as_rgba_bytes()));
    assert_eq!(gpu.len(), software.len());
    if let Some(i) = (0..gpu.len()).find(|&i| gpu[i] != software[i]) {
        let (x, y) = (i % 794, i / 794);
        panic!("{what}: ({x}, {y}) is {:?}, not {:?}", gpu[i], software[i]);
    }
}

#[test]
fn random_frames_look_the_same_on_a_gpu() {
    let mut rng = Rng(0x6B0);
    let mut gpu = Gpu::new(1);
    for round in 0..6 {
        // A new cache hands out the same ids for other pixels, like a cleared one does.
        let mut cache = TextureCache::new();
        let mut screen = Software794x550Renderer::new();
        let mut textures = Vec::new();
        for i in 0..10 {
            let (w, h) = (rng.range(1, 700), rng.range(1, 300));
            let (image, color_key) = (rng.image_of(w, h), rng.one_in(2));
            let id = cache.insert_image(&format!("t{i}"), image, color_key);
            textures.push((id, w, h));
        }
        textures.push((TextureId(99), 10, 10));
        for frame in 0..4 {
            let mut commands = vec![RenderCommand::Clear { rgb24: 0x10_2030 }];
            commands.extend((0..80).map(|_| rng.command(&textures, 794, 550)));
            screen.execute_commands(&commands, &cache);
            let picture = gpu.draw(&commands, &cache).expect("fits the atlas");
            assert_same_picture(&picture, &screen, &format!("round {round} frame {frame}"));
        }
        gpu.composer.forget_pages();
    }
}

#[test]
fn the_self_test_picture_looks_the_same_on_a_gpu() {
    let (cache, commands) = self_test_scene();
    let mut screen = Software794x550Renderer::new();
    screen.execute_commands(&commands, &cache);
    let picture = Gpu::new(ATLAS_LAYERS).draw(&commands, &cache).unwrap();
    assert_same_picture(&picture, &screen, "self test");
}

/// Shows one texture as large as the screen allows, starting at column `x`.
fn show(texture: TextureId, x: i32) -> Vec<RenderCommand> {
    vec![
        RenderCommand::Clear { rgb24: 0 },
        RenderCommand::BlitSprite {
            texture,
            src: None,
            dst_x: -x,
            dst_y: 0,
            flip_x: false,
            alpha: 255,
            blend: BlendMode::Alpha,
        },
    ]
}

#[test]
fn a_full_atlas_makes_room_by_dropping_what_was_not_drawn_lately() {
    let mut rng = Rng(7);
    let mut cache = TextureCache::new();
    // One layer has 255 pages next to the font. Each wall takes 35 of them.
    let walls: Vec<TextureId> = (0..9)
        .map(|i| cache.insert_image(&format!("w{i}"), rng.image_of(794, 550), false))
        .collect();
    let mut gpu = Gpu::new(1);
    let mut screen = Software794x550Renderer::new();
    for (step, wall) in [0, 1, 2, 3, 4, 5, 6, 0, 7, 8, 0, 1, 2, 7]
        .into_iter()
        .enumerate()
    {
        let commands = show(walls[wall], 0);
        screen.execute_commands(&commands, &cache);
        let picture = gpu.draw(&commands, &cache).unwrap();
        assert_same_picture(&picture, &screen, &format!("step {step}"));
        let stats = gpu.composer.stats();
        assert_eq!((stats.pages_in_frame, stats.capacity), (35, 255));
        let evicted = [0, 0, 0, 0, 0, 0, 0, 0, 25, 60, 60, 95, 130, 130][step];
        assert_eq!(stats.evicted, evicted, "step {step}");
    }
}

#[test]
fn a_picture_that_does_not_fit_is_refused_and_the_next_one_is_right() {
    let mut rng = Rng(8);
    let mut cache = TextureCache::new();
    let walls: Vec<TextureId> = (0..8)
        .map(|i| cache.insert_image(&format!("w{i}"), rng.image_of(794, 550), true))
        .collect();
    let everything: Vec<RenderCommand> = walls.iter().flat_map(|&wall| show(wall, 0)).collect();
    let mut gpu = Gpu::new(1);
    assert!(gpu.draw(&everything, &cache).is_none());

    let mut screen = Software794x550Renderer::new();
    for &wall in &walls {
        screen.execute_commands(&show(wall, 3), &cache);
        let picture = gpu.draw(&show(wall, 3), &cache).unwrap();
        assert_same_picture(&picture, &screen, "after a refused picture");
    }

    let crowd = vec![everything[1].clone(); 70_000];
    assert!(Gpu::new(ATLAS_LAYERS).draw(&crowd, &cache).is_none());
}

/// Edge smoothing spelled out per pixel, reading the neighbours in place.
fn smooth_reference(img: &mut RgbaImage, cell_w: i32, cell_h: i32) {
    for px in &mut img.pixels {
        let rgb = *px & 0x00FF_FFFF;
        *px = if rgb == 0 { 0 } else { 0xFF00_0000 | rgb };
    }
    let (w, h) = (img.width as i32, img.height as i32);
    if cell_w < 3 || cell_h < 3 {
        return;
    }
    for y in 0..h {
        for x in 0..w {
            let (col, row) = (x % (cell_w + 1), y % (cell_h + 1));
            let inside = |pos: i32, cell: i32, at: i32, limit: i32| {
                pos > 0 && pos < cell - 1 && at - pos + cell <= limit
            };
            if !inside(col, cell_w, x, w) || !inside(row, cell_h, y, h) {
                continue;
            }
            let at = |dx: i32, dy: i32| img.get_pixel((x + dx) as u32, (y + dy) as u32);
            let differs = |dx, dy| (at(dx, dy) ^ at(0, 0)) >> 31 != 0;
            if differs(-1, 0) == differs(1, 0) || differs(0, -1) == differs(0, 1) {
                continue;
            }
            let dx = if differs(-1, 0) { -1 } else { 1 };
            let dy = if differs(0, -1) { -1 } else { 1 };
            if !differs(dx, dy) || differs(-dx, dy) || differs(dx, -dy) || differs(-dx, -dy) {
                continue;
            }
            let smoothed = if at(0, 0) >> 31 != 0 {
                0xDF00_0000 | (at(0, 0) & 0x00FF_FFFF)
            } else {
                let (r1, g1, b1, _) = unpack_rgba(at(dx, 0));
                let (r2, g2, b2, _) = unpack_rgba(at(0, dy));
                pack_rgba(r1.midpoint(r2), g1.midpoint(g2), b1.midpoint(b2), 0x20)
            };
            img.set_pixel(x as u32, y as u32, smoothed);
        }
    }
}

#[test]
fn edge_smoothing_matches_the_per_pixel_reference() {
    let mut rng = Rng(0xED6E);
    let mut smoothed_pixels = 0;
    for round in 0..300 {
        let (w, h) = (rng.range(1, 200), rng.range(1, 60));
        let mut img = RgbaImage::new_filled(w as u32, h as u32, 0);
        // Slanted blocks give the staircase edges that get smoothed, single pixels all the
        // irregular cases.
        for _ in 0..rng.range(1, 60) {
            let (x0, y0) = (rng.range(0, w), rng.range(0, h));
            let (bw, bh) = (rng.pick(&[1, 1, 2, 5, 30]), rng.pick(&[1, 1, 2, 5, 30]));
            let slant = rng.range(-1, 2);
            let any = rng.next() as u32;
            let px = rng.pick(&[0, 0xFF04_0404, any]);
            for y in y0..(y0 + bh).min(h) {
                let left = x0 + slant * (y - y0);
                for x in left.max(0)..(left + bw).min(w) {
                    img.set_pixel(x as u32, y as u32, px);
                }
            }
        }
        let (cell_w, cell_h) = (rng.range(0, 90), rng.range(0, 40));
        let mut expected = img.clone();
        smooth_reference(&mut expected, cell_w, cell_h);
        smooth_sprite_edges(&mut img, cell_w as u32, cell_h as u32);
        assert!(
            img == expected,
            "round {round}: {w}x{h}, cell {cell_w}x{cell_h}"
        );
        smoothed_pixels += img.pixels.iter().filter(|&&px| px >> 24 == 0xDF).count();
    }
    assert!(smoothed_pixels > 1000, "only {smoothed_pixels} corners");
}
