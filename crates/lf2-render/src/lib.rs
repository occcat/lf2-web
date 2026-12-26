#![forbid(unsafe_code)]
#![warn(clippy::unwrap_used, clippy::expect_used)]

//! LF2 100% pure-Rust dual-mode renderer (`#![forbid(unsafe_code)]`):
//! - Zero-dependency tolerant BMP decoder (1/4/8/16/24/32bpp `BI_RGB`, `BI_RLE8`/`BI_RLE4`,
//!   `BI_BITFIELDS`, transparent Zstd/zlib unwrap) & 24bpp BMP encoder
//! - Sprite sheet slicing (`0x0040be70`), `lf2_clip_rect` (`0x0043ef70`), bit-31 single-pass
//!   `smooth_sprite_edges`, OOB fallback, and `RowSpanSprite`
//! - Unified `RenderCommand` stream shared by `Software794x550Renderer` (`1,746,800` B RGBA8888)
//!   and `FrameComposer`, which prepares the same picture for WebGL2 and `wgpu`
//! - Authentic scene rendering, 8-panel HUD, floating enemy HP bars, `ENDING.bmp` pages behind a
//!   13-strip curtain, and upgraded real-time world-space `F10` hitbox debug overlay.

pub mod bmp;
pub mod cache;
pub mod command;
pub mod compose;
pub mod font8x10;
mod ground;
pub mod reference_gpu;
pub mod scene;
pub mod software;
pub mod sprite;
mod texture_build;

pub use bmp::{
    decode_bmp, encode_bmp_24bpp, encode_bmp_24bpp_dims, encode_bmp_8bpp, pack_rgb24, pack_rgba,
    rgba_to_rgb24, unpack_rgba, BmpError, RgbaImage,
};
pub use cache::{TextureCache, TextureEntry, TextureMemory, DEFAULT_TEXTURE_MEMORY_CAP};
pub use command::{BlendMode, RenderCommand, TextureId};
pub use compose::{ComposeStats, FrameComposer, PageUpload};
pub use font8x10::{glyph_8x10, FONT_8X10, GLYPH_ROWS};
pub use lf2_core::{WINDOW_HEIGHT, WINDOW_WIDTH};
pub use reference_gpu::ReferenceGpu;
pub use scene::{
    compute_entity_draw_pos, compute_hud_panel_metrics, compute_opponent_hp,
    format_battle_formation, format_hud_status, format_replay_time_segment, get_spark_subrect,
    Camera, EntityDrawLayout, EntityRenderView, HitboxOverlaySummary, HudPanelMetrics,
    HudPanelSlot, Lf2Renderer, ReplayHudLayout, VisibleOpponent,
};
pub use software::Software794x550Renderer;
pub use sprite::{
    clip_blit_rect, get_frame_height, get_frame_width, get_sprite_rect, lf2_clip_rect,
    resolve_sprite_pic, smooth_sprite_edges, Rect, RowSpan, RowSpanSprite,
};

#[cfg(test)]
mod tests {
    use super::*;
    use lf2_core::{MemoryVfs, FACING_LEFT, FACING_RIGHT, TYPE_CHARACTER, TYPE_HEAVY_WEAPON};
    use lf2_data::{BackgroundDef, Bdy, Bpoint, FileDef, FrameDef, Itr, SpriteSheetDesc};

    const RED: u32 = 0x00FF_0000;
    const GREEN: u32 = 0x0000_FF00;
    const BLUE: u32 = 0x0000_00FF;

    fn make_solid_sheet_bmp(w: u32, h: u32, rgb24: u32) -> Vec<u8> {
        let mut rgba = vec![0u8; (w * h * 4) as usize];
        let r = ((rgb24 >> 16) & 0xFF) as u8;
        let g = ((rgb24 >> 8) & 0xFF) as u8;
        let b = (rgb24 & 0xFF) as u8;
        for px in rgba.chunks_exact_mut(4) {
            px[0] = r;
            px[1] = g;
            px[2] = b;
            px[3] = 255;
        }
        encode_bmp_24bpp_dims(w, h, &rgba).unwrap()
    }

    fn make_edge_sheet_bmp(depth: u16) -> Vec<u8> {
        // Exact port of tests/renderer.cpp::make_edge_sheet (23 x 11)
        let w = 23usize;
        let h = 11usize;
        let pal = [
            (0u8, 0u8, 0u8),
            (255, 0, 0),
            (0, 255, 0),
            (255, 0, 255),
            (4, 4, 4),
        ];
        let mut idx = vec![0u8; w * h];
        let mut fill = |x0: usize, y0: usize, rw: usize, rh: usize, c: u8| {
            for y in y0..(y0 + rh) {
                for x in x0..(x0 + rw) {
                    idx[y * w + x] = c;
                }
            }
        };
        for y in 0..=7 {
            fill(7 - y, y, 4 + y, 1, 1); // red staircase
        }
        fill(0, 8, 11, 3, 1); // red bottom block
        fill(1, 1, 2, 1, 4); // (4,4,4) near-black inside cell 0
        fill(11, 0, 1, 11, 3); // magenta 1px gutter
        fill(12, 0, 11, 11, 2); // green cell 1

        if depth == 8 {
            encode_bmp_8bpp(w as u32, h as u32, &pal, &idx).unwrap()
        } else {
            let mut rgba = vec![0u8; w * h * 4];
            for (i, &c) in idx.iter().enumerate() {
                let (r, g, b) = pal[c as usize];
                rgba[i * 4] = r;
                rgba[i * 4 + 1] = g;
                rgba[i * 4 + 2] = b;
                rgba[i * 4 + 3] = 255;
            }
            encode_bmp_24bpp_dims(w as u32, h as u32, &rgba).unwrap()
        }
    }

    /// Parity: `0x0040be70` adds the palette offset to `pic` and looks the sum up in sheets that
    /// are numbered by the cells before them, whatever range the file declares.
    #[test]
    fn pictures_are_found_by_the_cells_before_them() {
        // Two sheets of 10 cells and a recolored copy of both, as in the real data.
        let find = |ranges: [&str; 4], pic: u32, offset: i32| {
            let names = ["a", "b", "a2", "b2"];
            let sheets = ranges.iter().zip(names);
            let sheets = sheets.map(|(r, n)| format!("file({r}): {n}.bmp w: 7 h: 7 row: 5 col: 2"));
            let text = sheets.collect::<Vec<_>>().join("\n");
            let text = format!("<bmp_begin>\n{text}\n<bmp_end>");
            let file = lf2_data::parse_dat_content(text.as_bytes(), 1, TYPE_CHARACTER);
            let (sheet, rect) = resolve_sprite_pic(&file, pic, offset, |_| Some((39, 15)))?;
            Some((names[sheet], rect.x / 8 + rect.y / 8 * 5))
        };
        let correct = ["0-9", "10-19", "20-29", "30-39"];
        let shifted = ["0-9", "13-22", "23-32", "36-45"];
        let repeated = ["0-9", "10-19", "0-9", "10-19"];
        for ranges in [correct, shifted, repeated] {
            assert_eq!(find(ranges, 3, 0), Some(("a", 3)), "{ranges:?}");
            assert_eq!(find(ranges, 10, 0), Some(("b", 0)), "{ranges:?}");
            assert_eq!(find(ranges, 39, 0), Some(("b2", 9)), "{ranges:?}");
            assert_eq!(find(ranges, 40, 0), None, "{ranges:?}");
            assert_eq!(find(ranges, 3, 20), Some(("a2", 3)), "{ranges:?}");
            assert_eq!(find(ranges, 17, 20), Some(("b2", 7)), "{ranges:?}");
        }
    }

    /// Kate declares ten cells too few for her skill sheet, so the copies that follow it seem to
    /// be 130 cells apart instead of 140.
    #[test]
    fn a_recolored_copy_after_a_misdeclared_sheet_keeps_its_row() {
        let text = "<bmp_begin>
            file(0-69): k0.bmp w: 7 h: 7 row: 10 col: 7 file(70-139): k1.bmp w: 7 h: 7 row: 10 col: 7
            file(140-209): k0.bmp w: 7 h: 7 row: 10 col: 7 file(210-279): k1.bmp w: 7 h: 7 row: 10 col: 7
            file(280-309): k2.bmp w: 7 h: 7 row: 10 col: 3 file(310-409): skill.bmp w: 7 h: 7 row: 10 col: 11
            file(410-439): k2.bmp w: 7 h: 7 row: 10 col: 3 file(440-539): skill.bmp w: 7 h: 7 row: 10 col: 11
            <bmp_end>";
        let kate = lf2_data::parse_dat_content(text.as_bytes(), 7, TYPE_CHARACTER);
        let find = |pic, offset| {
            let (sheet, rect) = resolve_sprite_pic(&kate, pic, offset, |_| Some((79, 87)))?;
            Some((kate.sheets[sheet].path.as_str(), rect))
        };
        for pic in (0..140).chain(280..420) {
            assert!(find(pic, 0).is_some());
            assert_eq!(find(pic, 140), find(pic, 0), "pic {pic}");
        }
    }

    /// 1:1 port of ALL assertions from the legacy C++ `tests/renderer.cpp`.
    #[test]
    fn full_parity_port_of_legacy_tests_renderer_cpp() {
        let mut screen = Software794x550Renderer::with_dimensions(32, 32);
        let mut renderer = Lf2Renderer::new();
        let mut vfs = MemoryVfs::new();

        // --- Part 1: Sheet gutter, OOB fallback, missing alternate, pic 999 ---
        let mut file = FileDef::new(11, TYPE_CHARACTER);
        file.sheets = vec![
            SpriteSheetDesc {
                start_idx: 0,
                end_idx: 3,
                w: 7,
                h: 7,
                row: 2,
                col: 2,
                path: "base.bmp".into(),
            },
            SpriteSheetDesc {
                start_idx: 140,
                end_idx: 143,
                w: 7,
                h: 7,
                row: 2,
                col: 2,
                path: "alt.bmp".into(),
            },
        ];
        file.frames.upsert_frame(0, FrameDef::default(), &[], &[]);

        vfs.write_file("base.bmp", make_solid_sheet_bmp(15, 15, RED));
        vfs.write_file("alt.bmp", make_solid_sheet_bmp(15, 7, GREEN));

        let mut obj = EntityRenderView {
            x: 12,
            z: 12,
            ..Default::default()
        };

        let check = |renderer: &mut Lf2Renderer,
                     screen: &mut Software794x550Renderer,
                     vfs: &MemoryVfs,
                     file: &mut FileDef,
                     obj: &mut EntityRenderView,
                     pic: u32,
                     offset: i32,
                     expected: u32| {
            obj.pic_no_gain = offset;
            file.frames.get_mut(0).unwrap().pic = pic;
            for facing in [FACING_RIGHT, FACING_LEFT] {
                obj.facing = facing;
                renderer.begin_frame();
                renderer.fill_surface(0);
                renderer.draw_character(vfs, file, obj, 0, 0, 0, 0, None);
                renderer.render_to_software(screen);
                let x = obj.x + if facing != 0 { -4 } else { 3 };
                let actual = screen.sample_rgb24(x, 15);
                assert_eq!(
                    actual, expected,
                    "pic={pic} offset={offset} facing={facing} expected={expected:06x} actual={actual:06x}"
                );
            }
        };

        check(
            &mut renderer,
            &mut screen,
            &vfs,
            &mut file,
            &mut obj,
            1,
            0,
            RED,
        );
        check(
            &mut renderer,
            &mut screen,
            &vfs,
            &mut file,
            &mut obj,
            1,
            140,
            GREEN,
        ); // Last valid col flush with edge
        check(
            &mut renderer,
            &mut screen,
            &vfs,
            &mut file,
            &mut obj,
            2,
            140,
            RED,
        ); // Declared row outside texture
        check(
            &mut renderer,
            &mut screen,
            &vfs,
            &mut file,
            &mut obj,
            1,
            280,
            RED,
        ); // No declared alternate
        check(
            &mut renderer,
            &mut screen,
            &vfs,
            &mut file,
            &mut obj,
            999,
            140,
            0,
        ); // Invisible sentinel

        assert!(renderer.release_texture(&vfs, "alt.bmp"));
        vfs.write_file("alt.bmp", make_solid_sheet_bmp(14, 15, BLUE));
        check(
            &mut renderer,
            &mut screen,
            &vfs,
            &mut file,
            &mut obj,
            1,
            140,
            RED,
        ); // Partial column
        check(
            &mut renderer,
            &mut screen,
            &vfs,
            &mut file,
            &mut obj,
            2,
            140,
            BLUE,
        );

        renderer.clear_textures();
        assert!(vfs.unlink("alt.bmp"));
        check(
            &mut renderer,
            &mut screen,
            &vfs,
            &mut file,
            &mut obj,
            0,
            140,
            RED,
        ); // Missing alternate

        // --- Part 2: UI alias fallback & cache invalidation ---
        vfs.write_file("data/ui/alt.bmp", make_solid_sheet_bmp(15, 15, GREEN));
        check(
            &mut renderer,
            &mut screen,
            &vfs,
            &mut file,
            &mut obj,
            0,
            140,
            GREEN,
        );
        let ui_alias = renderer.get_texture(&vfs, "data/ui/alt.bmp");
        assert!(ui_alias.is_some());
        assert_eq!(ui_alias, renderer.get_texture(&vfs, r"data\ui\alt.bmp"));
        assert_eq!(ui_alias, renderer.get_texture(&vfs, "ALT.bmp"));

        assert!(renderer.release_texture(&vfs, "data/ui/alt.bmp"));
        vfs.write_file("alt.bmp", make_solid_sheet_bmp(15, 15, BLUE));
        check(
            &mut renderer,
            &mut screen,
            &vfs,
            &mut file,
            &mut obj,
            0,
            140,
            BLUE,
        );
        let direct_alias = renderer.get_texture(&vfs, "alt.bmp");
        assert!(direct_alias.is_some());
        assert_eq!(direct_alias, renderer.get_texture(&vfs, "./alt.bmp"));
        assert_eq!(direct_alias, renderer.get_texture(&vfs, "ALT.bmp"));

        renderer.clear_textures();
        assert!(vfs.unlink("alt.bmp"));
        check(
            &mut renderer,
            &mut screen,
            &vfs,
            &mut file,
            &mut obj,
            0,
            140,
            GREEN,
        );

        // --- Part 3: check_edges (8bpp & 24bpp bit-31 smoothing, toggle, near-black preservation, UI preservation) ---
        let mut edge_file = FileDef::new(11, TYPE_CHARACTER);
        edge_file.sheets = vec![SpriteSheetDesc {
            start_idx: 0,
            end_idx: 1,
            w: 11,
            h: 11,
            row: 2,
            col: 1,
            path: String::new(),
        }];
        edge_file
            .frames
            .upsert_frame(0, FrameDef::default(), &[], &[]);
        let mut edge_obj = EntityRenderView {
            x: 15,
            z: 3,
            ..Default::default()
        };

        let check_blend = |value: u32, r: i32, b: i32| {
            assert!((((value >> 16) & 0xff) as i32 - r).abs() <= 2);
            assert_eq!(value & 0x00ff00, 0);
            assert!(((value & 0xff) as i32 - b).abs() <= 2);
        };

        for depth in [8u16, 24u16] {
            let name = if depth == 8 {
                "edge8.bmp"
            } else {
                "edge24.bmp"
            };
            vfs.write_file(name, make_edge_sheet_bmp(depth));
            edge_file.sheets[0].path = name.into();

            // Load as ordinary texture before drawing as sprite
            let ordinary = renderer.load_texture(&vfs, name, false);
            assert!(ordinary.is_some());

            for enabled in [true, false, true] {
                renderer.set_sprite_smoothing(enabled);
                assert_eq!(renderer.is_sprite_smoothing_enabled(), enabled);

                for flip in [false, true] {
                    edge_file.frames.get_mut(0).unwrap().pic = 0;
                    edge_obj.facing = if flip { FACING_LEFT } else { FACING_RIGHT };

                    renderer.begin_frame();
                    renderer.fill_surface(BLUE);
                    if flip {
                        renderer.draw_frame(
                            &vfs,
                            &edge_file,
                            0,
                            edge_obj.x,
                            0,
                            edge_obj.z,
                            edge_obj.facing,
                            0,
                            0,
                            0,
                        );
                    } else {
                        renderer.draw_character(&vfs, &edge_file, &edge_obj, 0, 0, 0, 0, None);
                    }
                    renderer.render_to_software(&mut screen);

                    let first_x = if flip { edge_obj.x - 1 } else { edge_obj.x };
                    let rendered = |x: i32, y: i32, sc: &Software794x550Renderer| {
                        sc.sample_rgb24(first_x + if flip { -x } else { x }, edge_obj.z + y)
                    };

                    if enabled {
                        check_blend(rendered(3, 3, &screen), 32, 223);
                        check_blend(rendered(3, 4, &screen), 223, 32);
                    } else {
                        assert_eq!(rendered(3, 3, &screen), BLUE);
                        assert_eq!(rendered(3, 4, &screen), RED);
                    }
                    assert_eq!(rendered(2, 1, &screen), 0x040404);
                    assert_eq!(rendered(3, 5, &screen), RED);
                    assert_eq!(rendered(10, 0, &screen), RED);
                    assert_eq!(rendered(11, 0, &screen), BLUE);

                    edge_file.frames.get_mut(0).unwrap().pic = 1;
                    renderer.begin_frame();
                    renderer.fill_surface(BLUE);
                    renderer.draw_character(&vfs, &edge_file, &edge_obj, 0, 0, 0, 0, None);
                    renderer.render_to_software(&mut screen);
                    assert_eq!(rendered(0, 0, &screen), GREEN);
                    assert_eq!(rendered(10, 10, &screen), GREEN);
                }
                // Ordinary UI texture must NOT be invalidated by set_sprite_smoothing!
                assert_eq!(renderer.get_texture(&vfs, name), ordinary);
            }
            assert!(renderer.release_texture(&vfs, name));
            assert!(renderer.get_texture(&vfs, name).is_none());
            assert!(vfs.unlink(name));
        }

        renderer.clear_textures();

        // --- Part 4: Floating opponent HP bars (slot 20 outside HUD slots, #fa5458 fill) ---
        let mut enemy = EntityRenderView {
            slot: 20,
            team: 5,
            x: 100,
            z: 195,
            max_hp: 500,
            hp: 250,
            ..Default::default()
        };
        file.obj_type = TYPE_CHARACTER;
        file.frames.get_mut(0).unwrap().pic = 0;

        let mut bars = compute_opponent_hp([(&enemy, &file)], 1, 0, 0, 794, 550);
        assert_eq!(bars.len(), 1);
        assert_eq!(bars[0].slot, 20);
        assert_eq!(bars[0].width, 23);

        bars[0].x = 0;
        bars[0].y = 0;
        renderer.begin_frame();
        renderer.fill_surface(0);
        renderer.draw_opponent_hp(&bars);
        renderer.render_to_software(&mut screen);
        assert_eq!(screen.sample_rgb24(23, 13), 0xFA_5458);
        assert_ne!(screen.sample_rgb24(24, 13), 0xFA_5458);

        enemy.hp = 1;
        assert_eq!(
            compute_opponent_hp([(&enemy, &file)], 1, 0, 0, 794, 550)[0].width,
            1
        );
        enemy.team = 1;
        assert!(compute_opponent_hp([(&enemy, &file)], 1, 0, 0, 794, 550).is_empty());
        enemy.team = 5;
        enemy.hp = 0;
        assert!(compute_opponent_hp([(&enemy, &file)], 1, 0, 0, 794, 550).is_empty());
        enemy.hp = 500;
        file.frames.get_mut(0).unwrap().pic = 999;
        assert!(compute_opponent_hp([(&enemy, &file)], 1, 0, 0, 794, 550).is_empty());
        file.frames.get_mut(0).unwrap().pic = 0;
        file.obj_type = TYPE_HEAVY_WEAPON;
        assert!(compute_opponent_hp([(&enemy, &file)], 1, 0, 0, 794, 550).is_empty());
    }

    #[test]
    fn whoever_is_alive_has_an_hp_bar() {
        let mut file = FileDef::new(53, TYPE_CHARACTER);
        file.frames.upsert_frame(0, FrameDef::default(), &[], &[]);
        let bar = |hp, max_hp| {
            let enemy = EntityRenderView {
                slot: 20,
                team: 5,
                x: 300,
                z: 350,
                hp,
                max_hp,
                ..Default::default()
            };
            compute_opponent_hp([(&enemy, &file)], 1, 0, 0, 794, 550)
                .first()
                .map(|bar| (bar.hp, bar.max_hp, bar.width))
        };
        // Placed with 0 HP by the stage and brought back by an explosion with a negative injury.
        assert_eq!(bar(7, 0), Some((7, 7, 46)));
        assert_eq!(bar(0, 0), None);
        assert_eq!(bar(-20, 0), None);
        // More than the maximum is a full bar, less is a part of it.
        assert_eq!(bar(207, 200), Some((207, 207, 46)));
        assert_eq!(bar(200, 200), Some((200, 200, 46)));
        assert_eq!(bar(100, 200), Some((100, 200, 23)));
        assert_eq!(bar(1, 200), Some((1, 200, 1)));
        assert_eq!(bar(0, 200), None);
    }

    #[test]
    fn opponent_hp_stacks_vertically_without_overlap() {
        let mut file = FileDef::new(30, TYPE_CHARACTER);
        file.frames.upsert_frame(
            0,
            FrameDef {
                centery: 80,
                ..Default::default()
            },
            &[],
            &[],
        );
        let e1 = EntityRenderView {
            slot: 20,
            team: 5,
            x: 300,
            z: 350,
            hp: 200,
            max_hp: 200,
            ..Default::default()
        };
        let e2 = EntityRenderView {
            slot: 21,
            team: 5,
            x: 310,
            z: 350,
            hp: 150,
            max_hp: 200,
            ..Default::default()
        };
        let bars = compute_opponent_hp([(&e1, &file), (&e2, &file)], 1, 0, 0, 794, 550);
        assert_eq!(bars.len(), 2);
        assert_eq!(bars[0].y - bars[1].y, 18);
    }

    #[test]
    fn software_794x550_size_hud_and_f10_hitbox_overlay() {
        let mut sw = Software794x550Renderer::new();
        assert_eq!(sw.as_rgba_bytes().len(), 794 * 550 * 4);
        assert_eq!(sw.as_rgba_bytes().len(), 1_746_800);

        let vfs = MemoryVfs::new();
        let mut renderer = Lf2Renderer::new();
        let mut file = FileDef::new(11, TYPE_CHARACTER);
        let f = FrameDef {
            pic: 0,
            centerx: 40,
            centery: 80,
            bpoint: Bpoint { x: 42, y: 30 },
            ..Default::default()
        };
        file.frames.upsert_frame(
            12,
            f,
            &[Itr {
                x: 45,
                y: 20,
                w: 30,
                h: 25,
                ..Default::default()
            }],
            &[Bdy {
                x: 20,
                y: 10,
                w: 40,
                h: 65,
                ..Default::default()
            }],
        );
        let entity = EntityRenderView {
            slot: 0,
            frame_id: 12,
            x: 200,
            y: 0,
            z: 300,
            facing: FACING_RIGHT,
            hp: 100,
            max_hp: 500,
            dark_hp: 300,
            mp: 250,
            ..Default::default()
        };

        // Check compute_entity_draw_pos blood drop (< 1/3 HP)
        let layout = compute_entity_draw_pos(&file, &entity, 0, 0, 0, 0);
        assert!(layout.valid && layout.draw_blood);
        assert_eq!(layout.blood_x, 202);
        assert_eq!(layout.blood_y, 250);

        // Check F10 hitbox overlay draws blue BDY, red ITR, yellow crosshair, overhead F12 text
        assert!(!renderer.is_hitbox_debug_enabled());
        assert!(renderer.toggle_hitbox_debug());
        renderer.begin_frame();
        renderer.fill_surface(0);
        let summary = renderer.draw_hitbox_debug_overlay([(&entity, &file)], 0, 0);
        assert_eq!(summary.entities_drawn, 1);
        assert_eq!(summary.bdy_count, 1);
        assert_eq!(summary.itr_count, 1);
        renderer.render_to_software(&mut sw);

        // Yellow crosshair pixel at entity anchor (200, 300)
        assert_eq!(sw.sample_rgb24(200, 300), 0xFF_EB3B);
        // Blue BDY outline at (200 - 40 + 20, 300 - 80 + 10) = (180, 230)
        assert_eq!(sw.sample_rgb24(180, 230), 0x40_B4FF);
        // Red ITR outline at (200 - 40 + 45, 300 - 80 + 20) = (205, 240)
        assert_eq!(sw.sample_rgb24(205, 240), 0xFF_5050);

        // HUD status formatting parity
        let (label, x, y) = format_hud_status(1, 50, -1, true);
        assert_eq!(label, "Survival Stage (CRAZY!)");
        assert_eq!(y, 0x1fe);
        assert_eq!(x, (label.len() as i32) * -8 + 0x316);

        // Background animation moves only with logic ticks & 24bpp framebuffer encode roundtrip
        let bg = BackgroundDef::parse_content(
            "name: Test\nwidth: 1200\nlayer:\n rect32: 16711680\n width: 794 height: 550 x: 0 y: 0 cc: 4 c1: 0 c2: 1\nlayer_end\n",
            None,
        );
        let layer_visible = |renderer: &mut Lf2Renderer| {
            renderer.begin_frame();
            renderer.draw_background(&vfs, &bg, 0, 0);
            !renderer.commands().is_empty()
        };
        assert!(layer_visible(&mut renderer) && layer_visible(&mut renderer));
        assert_eq!(renderer.bg_anim_counter(), 0);
        let phases: Vec<bool> = (0..5)
            .map(|_| {
                renderer.advance_bg_anim();
                layer_visible(&mut renderer)
            })
            .collect();
        assert_eq!(phases, [true, false, false, true, true]);

        let bmp = sw.encode_bmp_24bpp().unwrap();
        let dec = decode_bmp(&bmp, false).unwrap();
        assert_eq!((dec.width, dec.height), (794, 550));
    }

    /// Colour of the ending test sheet at `(x, y)`: the page, `RULE` between pages, or the arrow.
    fn ending_sheet_rgb(x: u32, y: u32) -> u32 {
        if (403..418).contains(&x) && (53..66).contains(&y) {
            return ARROW;
        }
        let page = [66, 158, 315, 485, 551].iter().position(|&rule| y < rule);
        match page {
            Some(page) if ![66, 158, 315, 485].contains(&y) && (page > 2 || x < 402) => PAGES[page],
            _ => RULE,
        }
    }
    const PAGES: [u32; 5] = [0x10_2030, 0x20_3040, 0x30_4050, 0x40_5060, 0x50_6070];
    const RULE: u32 = 0xFF_0000;
    const ARROW: u32 = 0xFF_FFFF;

    #[test]
    fn ending_shows_one_centred_page_on_black() {
        let mut rgba = Vec::with_capacity(419 * 552 * 4);
        for (y, x) in (0..552).flat_map(|y| (0..419).map(move |x| (y, x))) {
            let [_, r, g, b] = ending_sheet_rgb(x, y).to_be_bytes();
            rgba.extend([r, g, b, 255]);
        }
        let mut vfs = MemoryVfs::new();
        vfs.write_file(
            "ENDING.bmp",
            encode_bmp_24bpp_dims(419, 552, &rgba).unwrap(),
        );
        let mut renderer = Lf2Renderer::new();
        let mut sw = Software794x550Renderer::new();
        const BATTLE: u32 = 0x00_8000;

        // Left, top, width and height on the 794x550 screen.
        let places = [
            (199, 227, 402, 66),
            (199, 214, 402, 91),
            (199, 182, 402, 156),
            (190, 175, 419, 169),
            (190, 227, 419, 65),
        ];
        for (page, (left, top, w, h)) in places.into_iter().enumerate() {
            for (strip, arrow) in [(0, true), (0, false), (12, false), (5, false)] {
                renderer.begin_frame();
                renderer.fill_surface(BATTLE);
                renderer.draw_ending(&vfs, Some(page), strip, arrow);
                renderer.render_to_software(&mut sw);

                for (y, x) in (0..550).flat_map(|y| (0..794).map(move |x| (y, x))) {
                    let in_page = (left..left + w).contains(&x) && (top..top + h).contains(&y);
                    let in_arrow = arrow
                        && (left + w..left + w + 15).contains(&x)
                        && (top + h..top + h + 13).contains(&y);
                    let covered = (top..top + 169).contains(&y) && (y - top) % 13 < strip;
                    let expected = match y {
                        ..109 | 549.. => BATTLE,
                        _ if in_arrow => ARROW,
                        _ if in_page && !covered => PAGES[page],
                        _ => 0,
                    };
                    let shown = sw.sample_rgb24(x, y);
                    assert_eq!(shown, expected, "page {page}, strip {strip} at ({x}, {y})");
                }
            }
        }

        // The tick before the first page is black.
        renderer.begin_frame();
        renderer.fill_surface(BATTLE);
        renderer.draw_ending(&vfs, None, 12, false);
        renderer.render_to_software(&mut sw);
        assert_eq!(sw.sample_rgb24(397, 260), 0);
        assert_eq!(sw.sample_rgb24(397, 108), BATTLE);
    }

    #[test]
    fn ending_without_its_bitmap_still_says_the_end() {
        let mut renderer = Lf2Renderer::new();
        renderer.begin_frame();
        renderer.draw_ending(&MemoryVfs::new(), Some(0), 0, true);
        assert!(renderer
            .commands()
            .iter()
            .any(|c| matches!(c, RenderCommand::DrawTextOpaque { .. })));
    }
}
