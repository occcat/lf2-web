//! Ice around fighters who freeze without a picture of it.
//!
//! In every edition but NTSD a fighter has frames of ice, whose pictures show fighter and ice in
//! one. NTSD knows no ice. When somebody from another edition freezes one of its fighters, they only
//! stand still in a stagger, see `Pose` in `lf2-gameplay`. This puts the ice of the other edition
//! around them.
//!
//! The ice is the same in the pictures of most fighters. Where two of them have the same colour,
//! there is ice in front of both. Where only one of them stands in front of the ice, the other one
//! shows it. That makes a picture like those of the original: the block, in front of it the fighter,
//! darker than usual, and in front of them the cracks.

use lf2_core::{
    FileIdx, MemoryVfs, BANDIT_DAT, DENNIS_DAT, EFFECT_FREEZE, EFFECT_ICE, FACING_LEFT,
    ITR_WHIRLWIND_ICE, STATE_ICE, TYPE_CHARACTER,
};
use lf2_data::{AssetDb, FileDef, Itr};
use lf2_gameplay::Object;
use lf2_render::{
    compute_entity_draw_pos, get_sprite_rect, pack_rgba, resolve_sprite_pic, unpack_rgba,
    EntityRenderView, Lf2Renderer, Rect, RgbaImage, TextureCache, TextureId,
};

/// The two whose pictures the ice is taken from. The ice of some others is a few pixels off. These
/// two hide the least of it together, and have the same numbers in every edition.
const MODELS: [u32; 2] = [BANDIT_DAT, DENNIS_DAT];

/// The frame that somebody without ice is frozen in, and how long that lasts.
const STAGGER: u32 = 220;
const TICKS: i32 = 96;
/// For how much of that the ice bursts, at the beginning and at the end.
const FORMING: i32 = 3;
const BREAKING: i32 = 2;

/// What a frozen fighter looks like.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Phase {
    /// As the ice forms and as it breaks: splinters all around.
    Burst,
    Block,
}

impl Phase {
    /// How somebody looks who is frozen without a frame for it. The rules count from `-TICKS` up to
    /// zero while that lasts, and nobody else in this frame has a counter below zero.
    fn of(obj: &Object) -> Option<Self> {
        let left = -obj.wait_counter;
        if obj.frame_id1 != STAGGER || !(1..=TICKS).contains(&left) {
            return None;
        }
        let solid = BREAKING + 1..=TICKS - FORMING;
        Some(if solid.contains(&left) {
            Self::Block
        } else {
            Self::Burst
        })
    }

    /// The frame of the [`MODELS`] that shows it.
    const fn frame(self) -> usize {
        match self {
            Self::Burst => 200,
            Self::Block => 201,
        }
    }
}

/// Part of a sheet, and where the feet of the fighter are in it.
#[derive(Clone, Copy, Debug)]
struct Cell {
    file: FileIdx,
    sheet: usize,
    rect: Rect,
    feet: (i32, i32),
}

/// The pictures of the [`MODELS`], from the first edition that has them.
fn models(db: &AssetDb, phase: Phase) -> Option<[Cell; 2]> {
    let cell = |guest, id| {
        let idx = db.file_idx_in(guest, id)?;
        let file = db.file(idx).filter(|file| has_ice(file))?;
        let frame = file.frames.get(phase.frame())?;
        let (sheet, rect) = get_sprite_rect(file, frame.pic)?;
        Some(Cell {
            file: idx,
            sheet,
            rect,
            feet: (frame.centerx, frame.centery),
        })
    };
    let mut editions = std::iter::once(None).chain((0..).map(Some).take(db.guests.len()));
    editions.find_map(|guest| {
        let [a, b] = MODELS.map(|id| cell(guest, id));
        let (a, b) = (a?, b?);
        let alike = (a.rect.w, a.rect.h, a.feet) == (b.rect.w, b.rect.h, b.feet);
        alike.then_some([a, b])
    })
}

/// Whether a fighter has frames of ice, by the same rule as `Pose` in `lf2-gameplay`.
fn has_ice(file: &FileDef) -> bool {
    let mut frames = (200..=202).filter_map(|frame| file.frames.get(frame));
    frames.any(|frame| frame.state == STATE_ICE)
}

/// The sheets that show the ice of a match between `files`. None if nobody there can freeze anybody
/// who has no ice.
pub(crate) fn sheets(
    db: &AssetDb,
    files: impl IntoIterator<Item = FileIdx>,
) -> Vec<(FileIdx, usize)> {
    let is_ice = |itr: &Itr| {
        [EFFECT_ICE, EFFECT_FREEZE].contains(&itr.effect) || itr.kind == ITR_WHIRLWIND_ICE
    };
    let (mut freezers, mut victims) = (Vec::new(), Vec::new());
    for idx in files {
        let Some(file) = db.file(idx) else {
            continue;
        };
        if file.obj_type == TYPE_CHARACTER && !has_ice(file) {
            victims.push(file.guest);
        }
        // The same numbers mean something else in NTSD.
        let mut hits = file.frames.itrs.iter().chain(&file.attacking_itrs);
        if !db.home_edition(idx).is_ntsd() && hits.any(is_ice) {
            freezers.push(file.guest);
        }
    }
    if !freezers.iter().any(|by| victims.iter().any(|v| v != by)) {
        return Vec::new();
    }
    let cells = [Phase::Burst, Phase::Block].map(|phase| models(db, phase));
    let cells = cells.into_iter().flatten().flatten();
    let mut sheets: Vec<_> = cells.map(|cell| (cell.file, cell.sheet)).collect();
    sheets.sort_unstable();
    sheets.dedup();
    sheets
}

/// Draws a fighter in ice, if that is how they are and if the pictures are there. Returns the part
/// of the screen that this takes up.
pub(crate) fn draw(
    renderer: &mut Lf2Renderer,
    vfs: &MemoryVfs,
    db: &AssetDb,
    obj: &Object,
    view: &EntityRenderView,
    camera_x: i32,
    shake: i32,
) -> Option<Rect> {
    let phase = Phase::of(obj)?;
    let models = models(db, phase)?;
    let file = db.file(obj.file_idx)?;
    let frame = file.frames.get(view.frame_id as usize)?;
    let place = compute_entity_draw_pos(file, view, camera_x, 0, 0, shake);
    let cache = &mut renderer.cache;
    let (sheet, rect) = resolve_sprite_pic(file, frame.pic, place.pic_offset, |sheet| {
        let texture = cache.load_sprite_texture(vfs, file, sheet)?;
        cache.texture_dims(texture)
    })?;
    let fighter = Cell {
        file: obj.file_idx,
        sheet,
        rect,
        feet: (frame.centerx, frame.centery),
    };
    let canvas = Canvas::around(&fighter, &models[0]);

    let smooth = cache.is_sprite_smoothing_enabled();
    let (id, pic) = (file.id, i64::from(frame.pic) + i64::from(place.pic_offset));
    let name = format!("ice/{id}/{pic}/{phase:?}/{smooth}");
    let texture = cache.load_texture(vfs, &name, true).or_else(|| {
        let [a, b] = models.map(|cell| pixels(cache, vfs, db, &cell));
        let (a, b, body) = (a?, b?, pixels(cache, vfs, db, &fighter)?);
        let picture = canvas.paint(phase, &fighter, &body, &models[0], [&a, &b]);
        Some(cache.insert_image(&name, picture, true))
    })?;

    // The fighter stays where they would be without the ice.
    let left = view.facing == FACING_LEFT;
    let beside = if left {
        canvas.w - canvas.feet.0 - (rect.w - fighter.feet.0)
    } else {
        canvas.feet.0 - fighter.feet.0
    };
    let x = place.screen_x - beside;
    let y = place.screen_y - (canvas.feet.1 - fighter.feet.1);
    renderer.draw_sprite(texture, None, x, y, left, 255);
    Some(Rect::new(x, y, canvas.w, canvas.h))
}

/// The pixels of a cell, row by row, or `None` while its sheet is not there.
fn pixels(
    cache: &mut TextureCache,
    vfs: &MemoryVfs,
    db: &AssetDb,
    cell: &Cell,
) -> Option<Vec<u32>> {
    let texture: TextureId = cache.load_sprite_texture(vfs, db.file(cell.file)?, cell.sheet)?;
    let entry = cache.get(texture)?;
    let (width, height) = (entry.width as i32, entry.height as i32);
    let Rect { x, y, w, h } = cell.rect;
    let at = |i: i32| {
        let (x, y) = (x + i % w, y + i / w);
        let inside = (0..width).contains(&x) && (0..height).contains(&y);
        if inside {
            entry.pixel(x as u32, y as u32)
        } else {
            0
        }
    };
    Some((0..w * h).map(at).collect())
}

/// Room for a fighter and the ice around them, standing on the same spot.
#[derive(Clone, Copy, Debug)]
struct Canvas {
    w: i32,
    h: i32,
    feet: (i32, i32),
}

impl Canvas {
    fn around(fighter: &Cell, ice: &Cell) -> Self {
        let reach = |of: fn(&Cell) -> i32| of(fighter).max(of(ice)).max(0);
        let feet = (reach(|c| c.feet.0), reach(|c| c.feet.1));
        Self {
            w: feet.0 + reach(|c| c.rect.w - c.feet.0),
            h: feet.1 + reach(|c| c.rect.h - c.feet.1),
            feet,
        }
    }

    fn paint(
        &self,
        phase: Phase,
        fighter: &Cell,
        body: &[u32],
        ice: &Cell,
        [a, b]: [&[u32]; 2],
    ) -> RgbaImage {
        let mut picture = RgbaImage::new_filled(self.w as u32, self.h as u32, 0);
        let mut layer = |cell: &Cell, pixels: &mut dyn Iterator<Item = u32>| {
            let corner = (self.feet.0 - cell.feet.0, self.feet.1 - cell.feet.1);
            for (i, pixel) in (0..).zip(pixels) {
                let x = (corner.0 + i % cell.rect.w) as u32;
                let y = (corner.1 + i / cell.rect.w) as u32;
                let below = picture.get_pixel(x, y);
                picture.set_pixel(x, y, over(pixel, below));
            }
        };
        let ice_pixels = || a.iter().zip(b).map(|(&a, &b)| (a, b));
        if phase == Phase::Block {
            layer(ice, &mut ice_pixels().map(|(a, b)| behind(a, b)));
        }
        layer(fighter, &mut body.iter().map(|&pixel| chilled(pixel)));
        layer(ice, &mut ice_pixels().map(|(a, b)| in_front(a, b)));
        picture
    }
}

type Rgba = (u8, u8, u8, u8);

fn brightness((r, g, b, _): Rgba) -> u32 {
    u32::from(r) + u32::from(g) + u32::from(b)
}

fn lighter(a: Rgba, b: Rgba) -> Rgba {
    if brightness(a) < brightness(b) {
        b
    } else {
        a
    }
}

/// Whether two pixels show the same. Every sheet has a palette of its own.
fn same((r, g, b, _): Rgba, other: Rgba) -> bool {
    let (or, og, ob, _) = other;
    [(r, or), (g, og), (b, ob)]
        .iter()
        .all(|(a, b)| a.abs_diff(*b) <= 40)
}

/// The block of ice. Where both hide it, a shade in the ice is left of them.
fn behind(a: u32, b: u32) -> u32 {
    let (a, b) = (unpack_rgba(a), unpack_rgba(b));
    if a.3 == 0 || b.3 == 0 {
        let (r, g, b, alpha) = if a.3 == 0 { b } else { a };
        return pack_rgba(r, g, b, alpha);
    }
    let (r, g, blue, alpha) = lighter(a, b);
    if same(a, b) || brightness((r, g, blue, alpha)) >= 230 {
        pack_rgba(r, g, blue, alpha)
    } else {
        pack_rgba(r / 2 + 28, g / 2 + 88, blue / 2 + 104, alpha)
    }
}

/// The ice in front of whoever is in it. Two bodies may have the same colour as well, but seldom
/// that of ice.
fn in_front(a: u32, b: u32) -> u32 {
    let (a, b) = (unpack_rgba(a), unpack_rgba(b));
    let (r, g, blue, alpha) = lighter(a, b);
    let is_icy = blue > r.saturating_add(20) || r.min(g).min(blue) > 150;
    if a.3 > 127 && b.3 > 127 && same(a, b) && is_icy && brightness((r, g, blue, alpha)) > 200 {
        pack_rgba(r, g, blue, alpha)
    } else {
        0
    }
}

/// A fighter seen through the ice: darker, with less colour of their own and some of the ice's.
fn chilled(pixel: u32) -> u32 {
    let (r, g, b, alpha) = unpack_rgba(pixel);
    let grey = brightness((r, g, b, alpha)) / 30;
    let mix = |own: u8, ice: u32| (u32::from(own) * 42 / 100 + grey + ice) as u8;
    pack_rgba(mix(r, 4), mix(g, 30), mix(b, 48), alpha)
}

/// `pixel` on top of `below`. The edges in a sheet can be half transparent.
fn over(pixel: u32, below: u32) -> u32 {
    let (top, under) = (unpack_rgba(pixel), unpack_rgba(below));
    match (top.3, under.3) {
        (255, _) => pixel,
        (0, 255) => below,
        (share, 255) => {
            let share = u32::from(share);
            let mix = |a: u8, b: u8| {
                let sum = u32::from(a) * share + u32::from(b) * (255 - share);
                (sum / 255) as u8
            };
            pack_rgba(
                mix(top.0, under.0),
                mix(top.1, under.1),
                mix(top.2, under.2),
                255,
            )
        }
        // Nothing solid yet, so whatever is more of it stays.
        (a, b) if a < b => below,
        _ => pixel,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lf2_core::{Edition, FACING_RIGHT, GUEST_ID_SPAN};
    use lf2_data::{EditionRuleset, FrameDef, SpriteSheetDesc};
    use lf2_render::encode_bmp_24bpp_dims;

    type Rgb = [u8; 3];
    const NOTHING: Rgb = [0; 3];
    const ICE: Rgb = [70, 200, 220];
    const BLACK: Rgb = [20, 24, 40];
    const BROWN: Rgb = [90, 50, 20];
    const RED: Rgb = [200, 40, 30];

    /// NTSD with guests from Kate's third edition.
    struct World {
        db: AssetDb,
        vfs: MemoryVfs,
        renderer: Lf2Renderer,
    }

    impl World {
        fn new() -> Self {
            let mut db = AssetDb::empty(Edition::Ntsd);
            db.guests = vec![EditionRuleset::for_edition(Edition::Kate3)];
            Self {
                db,
                vfs: MemoryVfs::new(),
                renderer: Lf2Renderer::new(),
            }
        }

        /// Adds a fighter with a single picture of 20 by 20, which all their `frames` show. Each of
        /// those has a number, a state and an effect of its hit.
        fn add(
            &mut self,
            guest: Option<u8>,
            id: u32,
            frames: &[(usize, u32, u32)],
            color: impl Fn(u32, u32) -> Rgb,
        ) -> FileIdx {
            let mut file = FileDef::new(id, TYPE_CHARACTER);
            file.guest = guest;
            file.id = guest.map_or(id, |_| GUEST_ID_SPAN + id);
            for &(number, state, effect) in frames {
                let frame = FrameDef {
                    state,
                    centerx: 10,
                    centery: 20,
                    ..Default::default()
                };
                let hit = Itr {
                    effect,
                    ..Default::default()
                };
                file.frames.upsert_frame(number, frame, &[hit], &[]);
            }
            let path = format!("sprite/{}.bmp", file.id);
            let pixels = (0..400).flat_map(|i| {
                let [r, g, b] = color(i % 20, i / 20);
                [r, g, b, 255]
            });
            let pixels: Vec<u8> = pixels.collect();
            let picture = encode_bmp_24bpp_dims(20, 20, &pixels).unwrap();
            self.vfs.write_file(&path, picture);
            file.sheets.push(SpriteSheetDesc {
                start_idx: 0,
                end_idx: 0,
                w: 20,
                h: 20,
                row: 1,
                col: 1,
                path,
            });
            let idx = FileIdx(self.db.files.len() as u16);
            self.db.file_id_map.insert(file.id, idx);
            self.db.files.push(file);
            idx
        }

        /// The two that the ice comes from. Below a row without anything both stand in the ice, one
        /// on the left and one on the right, and share the two columns in the middle.
        fn add_models(&mut self) -> [FileIdx; 2] {
            let frames = [(200, 15, 0), (201, STATE_ICE, 0)];
            let ice = |x: u32, y: u32, body: std::ops::Range<u32>, color| match y {
                0 => NOTHING,
                4.. if body.contains(&x) => color,
                _ => ICE,
            };
            [
                self.add(Some(0), BANDIT_DAT, &frames, |x, y| ice(x, y, 2..11, BLACK)),
                self.add(Some(0), DENNIS_DAT, &frames, |x, y| ice(x, y, 9..18, BROWN)),
            ]
        }

        /// A red one who fills the middle of the picture.
        fn add_ninja(&mut self) -> FileIdx {
            self.add(None, 2, &[(STAGGER as usize, 11, 0)], |x, y| {
                let inside = (4..16).contains(&x) && y >= 6;
                if inside {
                    RED
                } else {
                    NOTHING
                }
            })
        }

        /// Where they are drawn and what that looks like.
        fn draw(&mut self, obj: &Object) -> Option<(Rect, RgbaImage)> {
            let view = EntityRenderView {
                frame_id: obj.frame_id1,
                x: 300,
                z: 400,
                facing: obj.facing,
                ..Default::default()
            };
            let (renderer, vfs) = (&mut self.renderer, &self.vfs);
            let place = draw(renderer, vfs, &self.db, obj, &view, 100, 0)?;
            let command = renderer.commands().last().unwrap();
            let lf2_render::RenderCommand::BlitSprite { texture, .. } = command else {
                panic!("{command:?}");
            };
            let picture = renderer.cache.get(*texture).unwrap().to_image();
            Some((place, picture.into_owned()))
        }
    }

    fn frozen(file_idx: FileIdx, left: i32) -> Object {
        let mut obj = Object::default();
        (obj.file_idx, obj.facing) = (file_idx, FACING_RIGHT);
        (obj.frame_id1, obj.wait_counter) = (STAGGER, -left);
        obj
    }

    #[test]
    fn a_frozen_ninja_stands_in_the_ice_of_the_others() {
        let mut world = World::new();
        world.renderer.set_sprite_smoothing(false);
        world.add_models();
        let ninja = world.add_ninja();
        let (place, block) = world.draw(&frozen(ninja, 50)).unwrap();
        assert_eq!(place, Rect::new(190, 380, 20, 20));
        let at = |x, y| {
            let (r, g, b, alpha) = unpack_rgba(block.get_pixel(x, y));
            (alpha == 255).then_some([r, g, b])
        };
        assert_eq!(at(5, 0), None, "above the ice");
        assert_eq!(at(1, 10), Some(ICE), "beside both");
        assert_eq!(at(3, 10), Some(ICE), "where only one of the two stands");
        assert_eq!(at(17, 10), Some(ICE), "where only the other one stands");
        let [r, g, b] = at(10, 5).unwrap();
        assert!(g > r && b > g, "a shade in the ice where both stand");
        let [r, g, b] = at(6, 12).unwrap();
        assert!(
            r > g && r > b && r < RED[0],
            "a darker red one: {r} {g} {b}"
        );

        // Whoever looks the other way stands at the same place.
        let mut left = frozen(ninja, 50);
        left.facing = FACING_LEFT;
        assert_eq!(world.draw(&left).unwrap().0, place);
    }

    #[test]
    fn the_ice_bursts_as_it_forms_and_as_it_breaks() {
        let mut world = World::new();
        world.add_models();
        let ninja = world.add_ninja();
        let phases: Vec<_> = (0..=TICKS + 1)
            .rev()
            .map(|left| Phase::of(&frozen(ninja, left)))
            .collect();
        let (burst, block) = (Some(Phase::Burst), Some(Phase::Block));
        let runs = phases
            .chunk_by(|a, b| a == b)
            .map(|run| (run[0], run.len()));
        let runs: Vec<_> = runs.collect();
        assert_eq!(
            runs,
            [(None, 1), (burst, 3), (block, 91), (burst, 2), (None, 1)]
        );
        // Between the splinters one sees the arena.
        let (_, picture) = world.draw(&frozen(ninja, TICKS)).unwrap();
        assert_eq!(picture.get_pixel(3, 10), 0);
        let mut standing = frozen(ninja, 50);
        standing.frame_id1 = 0;
        assert_eq!(world.draw(&standing), None);
    }

    #[test]
    fn a_match_only_brings_ice_for_those_who_need_it() {
        let mut world = World::new();
        let models = world.add_models();
        let ninja = world.add_ninja();
        let frames = [(0, 0, EFFECT_ICE), (201, STATE_ICE, 0)];
        let freeze = world.add(Some(0), 8, &frames, |_, _| ICE);
        // By this number NTSD means something else.
        let other = world.add(None, 9, &[(0, 0, EFFECT_ICE)], |_, _| RED);
        let sheets = |files: &[FileIdx]| sheets(&world.db, files.iter().copied());
        let ice = models.map(|idx| (idx, 0));
        assert_eq!(sheets(&[freeze, ninja]), ice);
        for nobody in [&[ninja, other][..], &[freeze, models[0]], &[freeze], &[]] {
            assert_eq!(sheets(nobody), [], "{nobody:?}");
        }
    }

    #[test]
    fn without_the_pictures_nothing_is_drawn() {
        let mut world = World::new();
        let ninja = world.add_ninja();
        assert_eq!(world.draw(&frozen(ninja, 50)), None, "nobody has any ice");
        let [bandit, _] = world.add_models();
        let path = world.db.file(bandit).unwrap().sheets[0].path.clone();
        let picture = world.vfs.read_file(&path).unwrap().to_vec();
        world.vfs.unlink(&path);
        assert_eq!(world.draw(&frozen(ninja, 50)), None, "not there yet");
        world.vfs.write_file(&path, picture);
        assert!(world.draw(&frozen(ninja, 50)).is_some());
    }
}
