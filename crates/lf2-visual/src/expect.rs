//! What the original game would draw for the objects of a battle, worked out from its own rules
//! rather than through the code that is being checked.
//!
//! Sources: `0x0041a5a0` (order, shadows, sparks), `0x0040de30` (position, blood drop),
//! `0x0040be70` (sheet and cell), `0x0040bf30` (cell width). The places where this engine departs
//! from them on purpose are applied as well and reported as [`Departure`].

use lf2_app::battle_render::battle_view_x;
use lf2_core::{Edition, MemoryVfs, BROKEN_WEAPON_DAT, FACING_LEFT, FACING_RIGHT, MAX_OBJECTS};
use lf2_data::{AssetDb, BackgroundDef, FileDef, FrameDef};
use lf2_gameplay::{Object, WorldState};
use lf2_render::{BlendMode, Rect, RenderCommand, TextureCache, TextureId};

const SHADOW_ALPHA: u8 = 180;
const SCREEN_SPACE: u32 = 9997;
/// Leftmost position of the last screen-space picture that is still pulled back into view.
const SCREEN_SPACE_LIMIT: i32 = 0x2cb;
/// Undefined picture number that object files use for "nothing".
const NO_PICTURE: u32 = 999;

/// Pictures every battle uses.
#[derive(Clone, Copy)]
pub struct Common {
    pub shadow: Option<TextureId>,
    pub shadow_size: (i32, i32),
    pub bars: Option<TextureId>,
    pub spark: Option<TextureId>,
}

impl Common {
    pub fn load(cache: &mut TextureCache, vfs: &MemoryVfs, bg: &BackgroundDef) -> Self {
        let own = cache.load_texture(vfs, &bg.shadow_path, true);
        let or = |size: i32, default| if size > 0 { size } else { default };
        Self {
            shadow: own.or_else(|| cache.load_texture(vfs, "SHADOW1.bmp", true)),
            shadow_size: (or(bg.shadow_w, 37), or(bg.shadow_h, 9)),
            bars: cache.load_texture(vfs, "BARS.bmp", false),
            spark: cache.load_texture(vfs, "SPARK.bmp", true),
        }
    }
}

/// Deliberate differences from the original.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Departure {
    /// A held item is hidden while the pose of its holder has no hand position. The original
    /// leaves it hanging where it was.
    HiddenHeldItem,
    /// The recoloured pose is not on the sheet, so the plain one is drawn.
    PlainColours,
    /// NTSD's dark arena goes behind everyone.
    Backdrop,
    /// NTSD keeps a flying Sharingan eye in view.
    View,
}

impl Departure {
    pub fn describe(self) -> &'static str {
        match self {
            Self::HiddenHeldItem => "持有者的动作没有手部位置，手持物隐藏（原版停在原处）",
            Self::PlainColours => "换色后的格子不在图上，改用原色（原版不画）",
            Self::Backdrop => "幻术背景排在最后面（原版按纵深排序）",
            Self::View => "镜头跟随写轮眼（原版不跟随）",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Part {
    Shadow,
    Body,
    Blood,
    Spark,
}

/// A command the renderer should record, with the object it belongs to.
#[derive(Clone, Debug)]
pub struct Draw {
    pub slot: usize,
    pub part: Part,
    pub command: RenderCommand,
}

/// Why an object has no picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Absent {
    /// Blinking or already gone.
    Blink,
    /// The frame is not defined.
    Undefined,
    /// The frame asks for no picture.
    Empty,
    /// No sheet holds the picture number.
    NoCell,
    /// The sheet could not be loaded.
    NoSheet,
    HiddenItem,
}

/// The picture of one object.
#[derive(Clone, Copy, Debug)]
pub struct Body {
    pub texture: TextureId,
    pub cell: Rect,
    pub x: i32,
    pub y: i32,
    pub flip: bool,
}

#[derive(Default)]
pub struct Expected {
    pub draws: Vec<Draw>,
    /// Slots in drawing order with their picture.
    pub bodies: Vec<(usize, Result<Body, Absent>)>,
    pub departures: Vec<(usize, Departure)>,
    pub view_x: i32,
}

/// Index of the sheet that holds `pic` and the cell on it (`0x0040be70`). The loader (`0x0040ef70`)
/// numbers the cells through and ignores the range that the file declares for a sheet.
pub fn cell_of(file: &FileDef, pic: i64) -> Option<(usize, Rect)> {
    let mut start = 0;
    file.sheets.iter().enumerate().find_map(|(index, sheet)| {
        let on_sheet = pic - start;
        let cells = i64::from(sheet.row) * i64::from(sheet.col);
        start += cells;
        if !(0..cells).contains(&on_sheet) {
            return None;
        }
        let (column, line) = (on_sheet as i32 % sheet.row, on_sheet as i32 / sheet.row);
        let (x, y) = (column * (sheet.w + 1), line * (sheet.h + 1));
        Some((index, Rect::new(x, y, sheet.w, sheet.h)))
    })
}

fn blinks_visible(blink: i32) -> bool {
    blink.abs() % 4 < 2
}

fn has_shadow(object: &Object, file: &FileDef, frame: Option<&FrameDef>) -> bool {
    object.weapon_type >= 0
        && !matches!(file.id, 0xdf | 0xe0)
        && !frame.is_some_and(|f| matches!(f.state, 0xbbd | SCREEN_SPACE))
        && object.blink_time > -70
        && blinks_visible(object.blink_time)
}

fn sprite(texture: TextureId, src: Option<Rect>, x: i32, y: i32, flip: bool) -> RenderCommand {
    RenderCommand::BlitSprite {
        texture,
        src,
        dst_x: x,
        dst_y: y,
        flip_x: flip,
        alpha: 255,
        blend: BlendMode::Alpha,
    }
}

/// Cell of `SPARK.bmp` and its offset from the point of impact.
fn spark_cell(kind: i32) -> Option<(Rect, i32, i32)> {
    let big = |column, y| Some((Rect::new(column * 102, y, 102, 80), -51, -40));
    let small = |column, y| Some((Rect::new(column * 61, y, 61, 48), -30, -24));
    match kind {
        ..=4 => big(kind, 0),
        10..=14 => small(kind - 10, 80),
        20..=28 => big((kind - 20) / 2, 128),
        30..=38 => small((kind - 30) / 2, 208),
        _ => None,
    }
}

struct Scene<'a> {
    world: &'a WorldState,
    db: &'a AssetDb,
    vfs: &'a MemoryVfs,
    cache: &'a mut TextureCache,
    out: Expected,
}

impl Scene<'_> {
    fn holder_has_no_hand(&self, item: &Object) -> bool {
        let Ok(holder) = usize::try_from(item.holder_id) else {
            return false;
        };
        if item.weapon_type >= 0 || holder >= MAX_OBJECTS || !self.world.pool.exists[holder] {
            return false;
        }
        let holder = &self.world.pool.slots[holder];
        let frame = self.db.file(holder.file_idx);
        let frame = frame.and_then(|file| file.frames.get(holder.frame_id1 as usize));
        frame.is_some_and(|frame| frame.wpoint.kind == 0)
    }

    /// Picks the sheet cell. A recoloured fighter without one of its own keeps the plain picture.
    fn picture(&mut self, slot: usize, file: &FileDef, frame: &FrameDef) -> Option<(usize, Rect)> {
        let offset = self.world.pool.slots[slot].pic_no_gain;
        let plain = i64::from(frame.pic);
        if offset == 0 {
            return cell_of(file, plain);
        }
        let shifted = cell_of(file, plain + i64::from(offset)).filter(|&(sheet, cell)| {
            let texture = self.cache.load_sprite_texture(self.vfs, file, sheet);
            let size = texture.and_then(|texture| self.cache.texture_dims(texture));
            size.is_some_and(|(w, h)| cell.x + cell.w <= w as i32 && cell.y + cell.h <= h as i32)
        });
        if shifted.is_none() {
            self.out.departures.push((slot, Departure::PlainColours));
        }
        shifted.or_else(|| cell_of(file, plain))
    }

    fn picture_of(
        &mut self,
        slot: usize,
        file: &FileDef,
        frame: &FrameDef,
    ) -> Result<(TextureId, Rect), Absent> {
        if frame.pic == NO_PICTURE {
            return Err(Absent::Empty);
        }
        let (sheet, cell) = self.picture(slot, file, frame).ok_or(Absent::NoCell)?;
        let texture = self.cache.load_sprite_texture(self.vfs, file, sheet);
        Ok((texture.ok_or(Absent::NoSheet)?, cell))
    }

    fn body(&mut self, slot: usize, file: &FileDef) -> Result<Body, Absent> {
        let object = &self.world.pool.slots[slot];
        if !blinks_visible(object.blink_time) || object.blink_time <= -25 {
            return Err(Absent::Blink);
        }
        if self.holder_has_no_hand(object) {
            self.out.departures.push((slot, Departure::HiddenHeldItem));
            return Err(Absent::HiddenItem);
        }
        let frame = file.frames.get(object.frame_id1 as usize);
        let frame = frame.ok_or(Absent::Undefined)?;
        let shake = if object.shaking < 0 {
            self.world.shake * 6 - 3
        } else {
            0
        };
        let (world_x, height, depth) = place(file, object);
        let origin = world_x - self.out.view_x + shake;
        let mut x = origin - frame.centerx;
        if object.facing != FACING_RIGHT {
            // The width of the plain picture, whatever the recoloured one measures.
            let width = cell_of(file, i64::from(frame.pic)).map_or(0, |(_, cell)| cell.w);
            x = origin + frame.centerx - width;
        }
        let y = depth - frame.centery + height;
        let at_edge = frame.state == SCREEN_SPACE;
        if at_edge {
            x = x.clamp(0, SCREEN_SPACE_LIMIT - 1);
        }
        let drop = (!at_edge && object.hp < object.max_hp / 3 && frame.bpoint.x > 0).then(|| {
            let ahead = frame.bpoint.x - frame.centerx;
            let ahead = if object.facing == FACING_RIGHT {
                ahead
            } else {
                -ahead
            };
            (origin + ahead, y + frame.bpoint.y)
        });
        let flip = object.facing == FACING_LEFT;

        let body = self
            .picture_of(slot, file, frame)
            .map(|(texture, cell)| Body {
                texture,
                cell,
                x,
                y,
                flip,
            });
        if let Ok(body) = &body {
            let command = sprite(body.texture, Some(body.cell), x, y, flip);
            self.push(slot, Part::Body, command);
        }
        if let (Some((x, y)), Some(bars)) =
            (drop, self.cache.load_texture(self.vfs, "BARS.bmp", false))
        {
            let mut command = sprite(bars, Some(Rect::new(0, 20, 1, 3)), x, y, false);
            if let RenderCommand::BlitSprite { blend, .. } = &mut command {
                *blend = BlendMode::Opaque;
            }
            self.push(slot, Part::Blood, command);
        }
        body
    }

    fn push(&mut self, slot: usize, part: Part, command: RenderCommand) {
        let draw = Draw {
            slot,
            part,
            command,
        };
        self.out.draws.push(draw);
    }
}

/// Where an object is drawn: x, height and depth. Smoke and debris are first seen before the bounds of
/// the next tick round their place, so x and depth are taken from the exact one. So is their height,
/// but not that of others: it can be far off as long as a hit pauses them or somebody holds them.
pub fn place(file: &FileDef, object: &Object) -> (i32, i32, i32) {
    let height = match file.id {
        BROKEN_WEAPON_DAT => object.y_position as i32,
        _ => object.y,
    };
    (object.x_position as i32, height, object.z_position as i32)
}

/// Everything drawn for the objects of `world`, back to front.
pub fn battle(
    world: &WorldState,
    db: &AssetDb,
    vfs: &MemoryVfs,
    bg: &BackgroundDef,
    cache: &mut TextureCache,
    common: &Common,
) -> Expected {
    let slots = (0..MAX_OBJECTS).filter(|&slot| world.pool.exists[slot]);
    let mut order: Vec<usize> = slots
        .filter(|&slot| db.file(world.pool.slots[slot].file_idx).is_some())
        .collect();
    order.sort_by_key(|&slot| world.pool.slots[slot].z_position as i32);
    let mut scene = Scene {
        world,
        db,
        vfs,
        cache,
        out: Expected {
            view_x: battle_view_x(world, db, bg.width),
            ..Expected::default()
        },
    };
    if scene.out.view_x != world.camera_x {
        scene.out.departures.push((0, Departure::View));
    }
    let is_backdrop = |slot: usize| {
        let object = &world.pool.slots[slot];
        db.edition == Edition::Ntsd
            && object.frame_id1 == 56
            && db.file(object.file_idx).is_some_and(|file| file.id == 214)
    };
    let backdrops: Vec<_> = order.iter().copied().filter(|&s| is_backdrop(s)).collect();
    if !order.starts_with(&backdrops) {
        order.retain(|&slot| !is_backdrop(slot));
        order.splice(0..0, backdrops.iter().copied());
        scene
            .out
            .departures
            .push((backdrops[0], Departure::Backdrop));
    }

    let (shadow_w, shadow_h) = common.shadow_size;
    for slot in order {
        let object = &world.pool.slots[slot];
        let Some(file) = db.file(object.file_idx) else {
            continue;
        };
        let frame = file.frames.get(object.frame_id1 as usize);
        if let Some(shadow) = common.shadow.filter(|_| has_shadow(object, file, frame)) {
            let (world_x, _, depth) = place(file, object);
            let x = world_x - shadow_w / 2 - scene.out.view_x;
            let command = RenderCommand::BlitSprite {
                texture: shadow,
                src: None,
                dst_x: x,
                dst_y: depth - shadow_h / 2,
                flip_x: false,
                alpha: SHADOW_ALPHA,
                blend: BlendMode::Alpha,
            };
            scene.push(slot, Part::Shadow, command);
        }
        let body = scene.body(slot, file);
        scene.out.bodies.push((slot, body));
        for spark in object.sparks.iter().take(object.spark_count) {
            if let (Some((cell, dx, dy)), Some(texture)) = (spark_cell(spark.kind), common.spark) {
                let x = spark.x - scene.out.view_x + dx;
                let command = sprite(texture, Some(cell), x, spark.y + dy, false);
                scene.push(slot, Part::Spark, command);
            }
        }
    }
    scene.out
}

/// The commands of a recorded picture that belong to objects, texts left out.
pub fn recorded<'a>(
    commands: &'a [RenderCommand],
    common: &'a Common,
    is_sheet: impl Fn(TextureId) -> bool + 'a,
) -> impl Iterator<Item = &'a RenderCommand> + 'a {
    commands.iter().filter(move |command| match command {
        RenderCommand::BlitSprite {
            texture,
            src,
            alpha,
            ..
        } => {
            is_sheet(*texture)
                || (*alpha == SHADOW_ALPHA && Some(*texture) == common.shadow)
                || Some(*texture) == common.spark
                || (Some(*texture) == common.bars && *src == Some(Rect::new(0, 20, 1, 3)))
        }
        _ => false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use lf2_data::SpriteSheetDesc;

    #[test]
    fn cells_are_numbered_through_whatever_the_file_declares() {
        let sheet = |start_idx, row, col, w| SpriteSheetDesc {
            start_idx,
            row,
            col,
            w,
            h: 9,
            ..Default::default()
        };
        let mut file = FileDef::new(1, 0);
        file.sheets = vec![sheet(0, 5, 2, 9), sheet(13, 3, 1, 19)];
        assert_eq!(cell_of(&file, 7), Some((0, Rect::new(20, 10, 9, 9))));
        assert_eq!(cell_of(&file, 10), Some((1, Rect::new(0, 0, 19, 9))));
        assert_eq!(cell_of(&file, 12), Some((1, Rect::new(40, 0, 19, 9))));
        assert_eq!(cell_of(&file, 13), None);
        assert_eq!(cell_of(&file, -1), None);
    }

    #[test]
    fn blinking_hides_two_of_four_ticks() {
        let seen: Vec<_> = (0..8).map(blinks_visible).collect();
        assert_eq!(
            seen,
            [true, true, false, false, true, true, false, false],
            "counting down"
        );
        assert!((0..8).all(|blink| blinks_visible(blink) == blinks_visible(-blink)));
    }
}
