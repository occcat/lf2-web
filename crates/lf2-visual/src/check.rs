//! Looks at every tick of a battle for objects that are drawn wrongly or not at all.

use crate::cells::{Cell, Cells};
use crate::expect::{self, Absent, Body, Common, Departure, Expected, Part};
use lf2_app::{render_battle_world, BattleRenderConfig, Lf2App};
use lf2_core::{
    to_lower_posix_path, BEER_DAT, FACING_LEFT, FACING_RIGHT, MAX_OBJECTS, MILK_DAT,
    STATE_CATCHING, STATE_LYING, TYPE_ATTACK, TYPE_CHARACTER,
};
use lf2_data::{AssetDb, BackgroundDef, FileDef, FrameDef};
use lf2_gameplay::{Object, WorldState};
use lf2_render::{Rect, RenderCommand, TextureCache, TextureId};
use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

/// Standing, walking, running and guarding: the feet belong on the ground.
const GROUND_STATES: [u32; 4] = [0, 1, 2, 7];
const FEET_TOLERANCE: i32 = 8;
const GRIP_TOLERANCE: i32 = 2;
/// Share of a picture that may be behind others before it is no use for looking at.
const MAX_COVERED: f32 = 0.35;
/// Pictures of successive ticks that share less than this part of the smaller one jump.
const MIN_OVERLAP: f32 = 0.1;
const MIN_JUMP: f32 = 30.0;
/// Farther than any walk, run or throw moves a fighter in a tick.
const TELEPORT: i32 = 80;
/// Survival stages keep drinks this far inside the arena, even in the hand of a fighter outside.
const DRINK_MARGIN: i32 = 10;
/// Smallest solid rectangle that no longer passes for a small spark or a beam segment.
const MIN_BLOCK: u32 = 400;
const MIN_SPILL: u32 = 6;
/// A fault that lasts longer than a tenth of a second is seen.
const BRIEF: u32 = 3;
/// So is one that keeps coming back: more often than this in [`Spell::recent`].
const RARE: u32 = 6;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Kind {
    /// The recorded commands are not the ones the original rules ask for.
    Mismatch,
    /// The software and the GPU picture differ.
    Gpu,
    NoSheet,
    NoCell,
    /// The object is on a frame its file does not define.
    Undefined,
    /// The cell holds nothing.
    Blank,
    /// The cell reaches beyond the sheet.
    Outside,
    /// The picture is a plain rectangle.
    Block,
    /// The picture continues into the next cell.
    Spill,
    /// A shadow without a body.
    ShadowOnly,
    /// The body moves by itself between two poses.
    Jump,
    /// The object is suddenly elsewhere.
    Teleport,
    Feet,
    Grip,
    Catch,
    Departure(Departure),
}

impl Kind {
    pub fn describe(self) -> &'static str {
        match self {
            Self::Mismatch => "绘制内容与原版规则不符",
            Self::Gpu => "软件光栅与 GPU 画面不同",
            Self::NoSheet => "贴图加载不到",
            Self::NoCell => "图号不在任何一张图上",
            Self::Undefined => "停在未定义的帧，没有画面",
            Self::Blank => "格子全透明",
            Self::Outside => "格子超出图片边界",
            Self::Block => "整块矩形，没有透明部分",
            Self::Spill => "画面延伸到相邻格",
            Self::ShadowOnly => "有影子没有本体",
            Self::Jump => "相邻两帧画面跳开",
            Self::Teleport => "位置突变",
            Self::Feet => "脚底不在地面线上",
            Self::Grip => "手持物不在手上",
            Self::Catch => "被抓者与抓取点错开",
            Self::Departure(departure) => departure.describe(),
        }
    }

    /// Faults that look alike count as one that goes on. To the player an object without a picture
    /// is gone, for whatever reason.
    fn alike(self) -> Self {
        match self {
            Self::NoSheet | Self::NoCell | Self::Undefined | Self::ShadowOnly => Self::Blank,
            other => other,
        }
    }
}

/// What a finding is about: an object file, its frame, and a second frame or file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Subject {
    pub kind: Kind,
    pub file: u32,
    pub frame: u32,
    pub other: u32,
}

/// Where to see it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Site {
    pub scene: String,
    pub script: String,
    pub tick: u32,
    pub slot: usize,
    /// What the fighter was made to do: player, object, frame and name of the command.
    pub command: String,
}

#[derive(Clone, Debug)]
pub struct Finding {
    pub ticks: u32,
    /// Size of the worst case, in pixels for distances.
    pub worst: i32,
    pub detail: String,
    /// The most ticks in a row, over all frames that had a part in it. A jump lasts until the
    /// picture is back where it was. What still goes on when a match is left may last longer.
    pub lasts: u32,
    /// The most ticks out of 64, for what comes and goes.
    pub recurs: u32,
    /// The last tick of the longest case.
    pub site: Site,
}

impl Finding {
    /// Whether it is over before anybody notices.
    pub fn is_brief(&self) -> bool {
        self.lasts <= BRIEF && self.recurs <= RARE
    }
}

pub type Findings = BTreeMap<Subject, Finding>;

/// Adds `more` to `all`, keeping the worst and the longest case of each finding.
pub fn merge(all: &mut Findings, more: Findings) {
    for (subject, finding) in more {
        match all.get_mut(&subject) {
            Some(known) => {
                known.ticks += finding.ticks;
                known.recurs = known.recurs.max(finding.recurs);
                if finding.worst > known.worst {
                    (known.worst, known.detail) = (finding.worst, finding.detail);
                }
                if finding.lasts > known.lasts {
                    (known.lasts, known.site) = (finding.lasts, finding.site);
                }
            }
            None => {
                all.insert(subject, finding);
            }
        }
    }
}

/// The picture of an object at one tick, in world coordinates.
#[derive(Clone, Copy, Debug)]
struct Picture {
    file: u16,
    frame: u32,
    facing: u8,
    /// Something else decides where it is: a hand, or a fighter that caught it.
    held: bool,
    lies: bool,
    speed: (f64, f64),
    at: (i32, i32),
    bounds: Rect,
    centre: (f32, f32),
}

impl Picture {
    /// Where the centre is, seen from the object and in the direction it faces.
    fn offset(&self) -> (f32, f32) {
        let ahead = self.centre.0 - self.at.0 as f32;
        let ahead = if self.facing == FACING_LEFT {
            -ahead
        } else {
            ahead
        };
        (ahead, self.centre.1 - self.at.1 as f32)
    }
}

/// A picture that jumped away and has not come back yet.
#[derive(Clone, Copy)]
struct Displaced {
    subject: Subject,
    from: (f32, f32),
    to: (f32, f32),
}

impl Displaced {
    fn is_back(&self, now: &Picture) -> bool {
        let at = now.offset();
        let apart = |other: (f32, f32)| (at.0 - other.0).hypot(at.1 - other.1);
        apart(self.from) < apart(self.to)
    }
}

#[derive(Clone, Copy, Default)]
struct Track {
    last: Option<Picture>,
    /// Frame it was in and where it stood at the last look.
    frame: Option<u32>,
    x: i32,
    displaced: Option<Displaced>,
}

/// A fault of one object as it goes on from tick to tick.
#[derive(Default)]
struct Spell {
    tick: u32,
    lasts: u32,
    /// In which of the last 64 ticks it was there, the latest in the lowest bit.
    recent: u64,
    /// All that was found since it began.
    subjects: Vec<Subject>,
}

impl Spell {
    fn go_on(&mut self, tick: u32, subject: Subject) {
        let gap = tick - self.tick;
        if gap > 0 {
            self.recent = self.recent.checked_shl(gap).unwrap_or(0) | 1;
            self.lasts = if gap == 1 { self.lasts + 1 } else { 1 };
        }
        if gap > 1 {
            self.subjects.clear();
        }
        if !self.subjects.contains(&subject) {
            self.subjects.push(subject);
        }
        self.tick = tick;
    }
}

pub struct Checker {
    db: Arc<AssetDb>,
    sheets: HashSet<String>,
    cells: Cells,
    tracks: Vec<Track>,
    /// Counts the looks, from 1 so that the first one follows none.
    tick: u32,
    /// By slot, object file and kind.
    spells: HashMap<(usize, u32, Kind), Spell>,
    pub findings: Findings,
}

fn frame_of<'a>(db: &'a AssetDb, object: &Object) -> Option<(&'a FileDef, &'a FrameDef)> {
    let file = db.file(object.file_idx)?;
    Some((file, file.frames.get(object.frame_id1 as usize)?))
}

/// Where a point given in cell coordinates is in the world.
fn anchor(object: &Object, facing: u8, frame: &FrameDef, (x, y): (i32, i32)) -> (i32, i32) {
    let ahead = x - frame.centerx;
    let ahead = if facing == FACING_LEFT { -ahead } else { ahead };
    (object.x + ahead, object.y - frame.centery + y)
}

fn distance(a: (i32, i32), b: (i32, i32)) -> i32 {
    (a.0 - b.0).abs().max((a.1 - b.1).abs())
}

/// Area that two rectangles have in common.
fn shared(a: Rect, b: Rect) -> f32 {
    let w = (a.x + a.w).min(b.x + b.w) - a.x.max(b.x);
    let h = (a.y + a.h).min(b.y + b.h) - a.y.max(b.y);
    (w.max(0) * h.max(0)) as f32
}

/// Shared part of two rectangles relative to the smaller one.
fn overlap(a: Rect, b: Rect) -> f32 {
    let smaller = (a.w * a.h).min(b.w * b.h);
    shared(a, b) / smaller.max(1) as f32
}

fn picture(
    file: &FileDef,
    object: &Object,
    lies: bool,
    body: &Body,
    cell: &Cell,
    view_x: i32,
) -> Picture {
    let mirrored = |x: i32, w: i32| if body.flip { body.cell.w - x - w } else { x };
    let left = body.x + view_x;
    let (x, height, depth) = expect::place(file, object);
    let centre_x = if body.flip {
        body.cell.w as f32 - cell.centre.0
    } else {
        cell.centre.0
    };
    Picture {
        file: object.file_idx.0,
        frame: object.frame_id1,
        facing: object.facing,
        held: object.weapon_type < 0 || object.cpoint_caught >= 0,
        lies,
        speed: (object.x_velocity, object.y_velocity),
        at: (x, height + depth),
        bounds: Rect {
            x: left + mirrored(cell.bounds.x, cell.bounds.w),
            y: body.y + cell.bounds.y,
            ..cell.bounds
        },
        centre: (left as f32 + centre_x, body.y as f32 + cell.centre.1),
    }
}

impl Checker {
    pub fn new(db: Arc<AssetDb>) -> Self {
        let sheets = db.files.iter().flat_map(|file| &file.sheets);
        Self {
            sheets: sheets.map(|s| to_lower_posix_path(&s.path)).collect(),
            db,
            cells: Cells::default(),
            tracks: vec![Track::default(); MAX_OBJECTS],
            tick: 0,
            spells: HashMap::new(),
            findings: Findings::new(),
        }
    }

    /// Forgets the previous tick, because the next one does not follow it.
    pub fn cut(&mut self) {
        self.tracks.fill(Track::default());
        self.spells.clear();
    }

    pub fn report(
        &mut self,
        subject: Subject,
        slot: usize,
        worst: i32,
        detail: impl FnOnce() -> String,
        site: &dyn Fn(usize) -> Site,
    ) {
        match self.findings.entry(subject) {
            Entry::Occupied(mut known) => {
                let known = known.get_mut();
                known.ticks += 1;
                if worst > known.worst {
                    (known.worst, known.detail) = (worst, detail());
                }
            }
            Entry::Vacant(new) => {
                new.insert(Finding {
                    ticks: 1,
                    worst,
                    detail: detail(),
                    lasts: 0,
                    recurs: 0,
                    site: site(slot),
                });
            }
        }
        self.go_on(subject, slot, site);
    }

    /// Notes that a fault is there in this tick, for every frame that has a part in it.
    fn go_on(&mut self, subject: Subject, slot: usize, site: &dyn Fn(usize) -> Site) {
        let key = (slot, subject.file, subject.kind.alike());
        let spell = self.spells.entry(key).or_default();
        spell.go_on(self.tick, subject);
        let recurs = spell.recent.count_ones();
        for subject in &spell.subjects {
            let Some(finding) = self.findings.get_mut(subject) else {
                continue;
            };
            finding.recurs = finding.recurs.max(recurs);
            if spell.lasts > finding.lasts {
                (finding.lasts, finding.site) = (spell.lasts, site(slot));
            }
        }
    }

    /// Records the current picture without panels and checks it. `site` tells where an object is
    /// to be found again.
    pub fn look(
        &mut self,
        app: &mut Lf2App,
        bg: &BackgroundDef,
        site: &dyn Fn(usize) -> Site,
    ) -> Expected {
        self.tick += 1;
        let db = self.db.clone();
        let panels = std::mem::replace(&mut app.world.hud_visible, false);
        let config = BattleRenderConfig::default();
        render_battle_world(
            &app.world,
            &db,
            &app.vfs,
            Some(bg),
            &mut app.renderer,
            &config,
        );
        app.world.hud_visible = panels;

        let common = Common::load(&mut app.renderer.cache, &app.vfs, bg);
        let cache = &mut app.renderer.cache;
        let expected = expect::battle(&app.world, &db, &app.vfs, bg, cache, &common);
        self.compare(app, &common, &expected, site);

        for (slot, body) in &expected.bodies {
            let object = &app.world.pool.slots[*slot];
            if let Some(file) = db.file(object.file_idx) {
                self.look_at(app, file, *slot, body, &expected, site);
            }
            self.check_grip(&app.world, *slot, site);
            self.check_catch(&app.world, *slot, site);
        }
        for (slot, departure) in &expected.departures {
            let object = &app.world.pool.slots[*slot];
            let file = db.file(object.file_idx).map_or(0, |file| file.id);
            let subject = Subject {
                kind: Kind::Departure(*departure),
                file,
                frame: object.frame_id1,
                other: 0,
            };
            self.report(subject, *slot, 0, String::new, site);
        }
        for (slot, track) in self.tracks.iter_mut().enumerate() {
            if app.world.pool.exists[slot] {
                let object = &app.world.pool.slots[slot];
                (track.frame, track.x) = (Some(object.frame_id1), object.x);
            } else {
                *track = Track::default();
            }
        }
        expected
    }

    /// Whether most of `body` is behind the pictures in `above`.
    pub fn hidden<'a>(
        &mut self,
        cache: &TextureCache,
        body: &Body,
        above: impl Iterator<Item = &'a Body>,
    ) -> bool {
        let (own, _) = self.solid_part(cache, body);
        let covered: f32 = above
            .map(|other| {
                let (part, density) = self.solid_part(cache, other);
                shared(own, part) * density
            })
            .sum();
        covered > MAX_COVERED * (own.w * own.h) as f32
    }

    /// The part of the screen that a picture takes up, and how much of it is solid.
    fn solid_part(&mut self, cache: &TextureCache, body: &Body) -> (Rect, f32) {
        let cell = self.cells.get(cache, body.texture, body.cell);
        let mut part = cell.bounds;
        if body.flip {
            part.x = body.cell.w - part.x - part.w;
        }
        let area = (part.w * part.h).max(1);
        (part.x, part.y) = (part.x + body.x, part.y + body.y);
        (part, cell.solid as f32 / area as f32)
    }

    /// Whether a texture belongs to an object rather than to the arena or the panels.
    pub fn is_sheet(&self, cache: &TextureCache, id: TextureId) -> bool {
        let entry = cache.get(id);
        entry.is_some_and(|entry| self.sheets.contains(&entry.path))
    }

    fn compare(
        &mut self,
        app: &Lf2App,
        common: &Common,
        expected: &Expected,
        site: &dyn Fn(usize) -> Site,
    ) {
        let cache = &app.renderer.cache;
        let is_sheet = |id| self.is_sheet(cache, id);
        let commands = app.renderer.commands();
        let recorded: Vec<_> = expect::recorded(commands, common, is_sheet).collect();
        let wanted = expected.draws.iter().map(|draw| &draw.command);
        if wanted.eq(recorded.iter().copied()) {
            return;
        }
        let same = expected.draws.iter().zip(&recorded);
        let first = same
            .take_while(|(draw, command)| draw.command == ***command)
            .count();
        let (wanted, found) = (expected.draws.get(first), recorded.get(first).copied());
        let last = expected.draws.last();
        let slot = wanted.or(last).map_or(0, |draw| draw.slot);
        let object = &app.world.pool.slots[slot];
        let subject = Subject {
            kind: Kind::Mismatch,
            file: self.db.file(object.file_idx).map_or(0, |file| file.id),
            frame: object.frame_id1,
            other: wanted.map_or(9, |draw| draw.part as u32),
        };
        let describe = |command: Option<&RenderCommand>| match command {
            Some(RenderCommand::BlitSprite {
                texture,
                src,
                dst_x,
                dst_y,
                flip_x,
                alpha,
                ..
            }) => {
                let path = cache.get(*texture).map_or("?", |entry| &entry.path);
                format!("{path} {src:?} at {dst_x},{dst_y} flip={flip_x} alpha={alpha}")
            }
            _ => "nothing".into(),
        };
        let wanted = describe(wanted.map(|draw| &draw.command));
        let found = describe(found);
        let detail = format!("应为 {wanted}；实际 {found}");
        self.report(subject, slot, 0, || detail, site);
    }

    fn look_at(
        &mut self,
        app: &Lf2App,
        file: &FileDef,
        slot: usize,
        body: &Result<Body, Absent>,
        expected: &Expected,
        site: &dyn Fn(usize) -> Site,
    ) {
        let object = &app.world.pool.slots[slot];
        let subject = |kind, other| Subject {
            kind,
            file: file.id,
            frame: object.frame_id1,
            other,
        };
        let shadow = || {
            let mut draws = expected.draws.iter();
            draws.any(|draw| draw.slot == slot && draw.part == Part::Shadow)
        };
        let body = match body {
            Ok(body) => body,
            Err(absent) => {
                let kind = match absent {
                    Absent::Blink | Absent::HiddenItem => return,
                    Absent::Undefined => Kind::Undefined,
                    Absent::NoCell => Kind::NoCell,
                    Absent::NoSheet => Kind::NoSheet,
                    Absent::Empty if shadow() => Kind::ShadowOnly,
                    Absent::Empty => return,
                };
                (self.tracks[slot].last, self.tracks[slot].displaced) = (None, None);
                let pic = || {
                    let frame = file.frames.get(object.frame_id1 as usize);
                    let pic = frame.map_or(0, |frame| frame.pic as i32);
                    format!("图号 {pic} + {}", object.pic_no_gain)
                };
                self.report(subject(kind, 0), slot, 0, pic, site);
                return;
            }
        };
        let cell = self.cells.get(&app.renderer.cache, body.texture, body.cell);
        let texture = app.renderer.cache.get(body.texture);
        let describe = || {
            let path = texture.map_or("?", |entry| &entry.path);
            format!("{path} {:?}", body.cell)
        };
        if cell.outside {
            self.report(subject(Kind::Outside, 0), slot, 0, describe, site);
        }
        if cell.solid == 0 {
            let kind = if shadow() {
                Kind::ShadowOnly
            } else {
                Kind::Blank
            };
            self.report(subject(kind, 1), slot, 0, describe, site);
            (self.tracks[slot].last, self.tracks[slot].displaced) = (None, None);
            return;
        }
        if cell.block && cell.solid >= MIN_BLOCK {
            let size = cell.solid as i32;
            self.report(subject(Kind::Block, 0), slot, size, describe, site);
        }
        let spill = cell.spill.into_iter().max().unwrap_or(0);
        if spill >= MIN_SPILL {
            let sides = || format!("{} 左上右下 {:?}", describe(), cell.spill);
            self.report(subject(Kind::Spill, 0), slot, spill as i32, sides, site);
        }

        let frame = file.frames.get(object.frame_id1 as usize);
        if let Some(frame) = frame.filter(|frame| {
            file.obj_type == TYPE_CHARACTER && object.y == 0 && GROUND_STATES.contains(&frame.state)
        }) {
            let above = frame.centery - (cell.bounds.y + cell.bounds.h);
            if above.abs() > FEET_TOLERANCE {
                let detail = || format!("脚底高于地面 {above} 像素；{}", describe());
                self.report(subject(Kind::Feet, 0), slot, above.abs(), detail, site);
            }
        }

        let lies = frame.is_some_and(|frame| frame.state == STATE_LYING);
        let now = picture(file, object, lies, body, &cell, expected.view_x);
        let before = self.tracks[slot].last.replace(now);
        if let Some(before) = before.filter(|before| before.file == now.file) {
            self.check_motion(file, slot, &before, &now, site);
        }
        if let Some(displaced) = self.tracks[slot].displaced {
            if now.held || displaced.subject.file != file.id || displaced.is_back(&now) {
                self.tracks[slot].displaced = None;
            } else {
                self.go_on(displaced.subject, slot, site);
            }
        }
    }

    fn check_motion(
        &mut self,
        file: &FileDef,
        slot: usize,
        before: &Picture,
        now: &Picture,
        site: &dyn Fn(usize) -> Site,
    ) {
        if before.held || now.held {
            return;
        }
        let moved = (now.at.0 - before.at.0, now.at.1 - before.at.1);
        let subject = |kind| Subject {
            kind,
            file: file.id,
            frame: before.frame,
            other: now.frame,
        };
        if moved.0.abs().max(moved.1.abs()) > TELEPORT {
            let explained =
                |moved: i32, a: f64, b: f64| f64::from(moved.abs()) <= a.abs().max(b.abs()) + 20.0;
            let flies = explained(moved.0, before.speed.0, now.speed.0)
                && explained(moved.1, before.speed.1, now.speed.1);
            // A slot that changed hands looks the same for anything but fighters.
            if file.obj_type == TYPE_CHARACTER && !flies {
                let size = moved.0.abs().max(moved.1.abs());
                let detail = || format!("一帧内移动 {moved:?}");
                self.report(subject(Kind::Teleport), slot, size, detail, site);
            }
            return;
        }
        if before.frame == now.frame && before.facing == now.facing || before.lies != now.lies {
            return;
        }
        let along = (
            now.centre.0 - before.centre.0 - moved.0 as f32,
            now.centre.1 - before.centre.1 - moved.1 as f32,
        );
        let jump = along.0.hypot(along.1);
        let followed = Rect {
            x: now.bounds.x - moved.0,
            y: now.bounds.y - moved.1,
            ..now.bounds
        };
        if jump >= MIN_JUMP && overlap(followed, before.bounds) < MIN_OVERLAP {
            let detail = || format!("画面中心相对位置移动 ({:.0}, {:.0})", along.0, along.1);
            // It moved away from somewhere else than the one before.
            self.spells.remove(&(slot, file.id, Kind::Jump));
            self.report(subject(Kind::Jump), slot, jump as i32, detail, site);
            self.tracks[slot].displaced = Some(Displaced {
                subject: subject(Kind::Jump),
                from: before.offset(),
                to: now.offset(),
            });
        }
    }

    /// Whether what depends on the pose of a fighter had the time to follow. It is placed before the
    /// fighter changes its frame, before the edges of the arena or of a part of a stage push the
    /// fighter back, and before a new stage puts it at the start.
    fn settled(&self, world: &WorldState, slot: usize) -> bool {
        let object = &world.pool.slots[slot];
        let end = match world.stage_player_x_bound {
            0 => world.bg_width,
            bound => bound.min(world.bg_width),
        };
        let track = &self.tracks[slot];
        track.frame == Some(object.frame_id1)
            && (object.x - track.x).abs() <= TELEPORT
            && (1..end).contains(&object.x)
    }

    fn check_grip(&mut self, world: &WorldState, slot: usize, site: &dyn Fn(usize) -> Site) {
        let db = self.db.clone();
        let item = &world.pool.slots[slot];
        let holder = usize::try_from(item.holder_id).ok();
        let holder = holder.filter(|&h| h < MAX_OBJECTS && world.pool.exists[h]);
        let gap = holder
            // One handed over by a move is put in the hand a tick after it appears.
            .filter(|_| item.weapon_type < 0 && self.tracks[slot].frame.is_some())
            .and_then(|holder_slot| {
                let holder = &world.pool.slots[holder_slot];
                let (holder_file, held_by) = frame_of(&db, holder)?;
                let (item_file, held) = frame_of(&db, item)?;
                if held_by.wpoint.kind != 1 || !self.settled(world, holder_slot) {
                    return None;
                }
                if [MILK_DAT, BEER_DAT].contains(&item_file.id)
                    && [DRINK_MARGIN, world.bg_width - DRINK_MARGIN].contains(&item.x)
                {
                    return None;
                }
                let hand = anchor(
                    holder,
                    holder.facing,
                    held_by,
                    (held_by.wpoint.x, held_by.wpoint.y),
                );
                let handle = anchor(item, item.facing, held, (held.wpoint.x, held.wpoint.y));
                Some((holder_file.id, holder.frame_id1, distance(hand, handle)))
            });
        if let Some((file, frame, gap)) = gap.filter(|gap| gap.2 > GRIP_TOLERANCE) {
            let subject = Subject {
                kind: Kind::Grip,
                file,
                frame,
                other: db.file(item.file_idx).map_or(0, |file| file.id),
            };
            let detail = || format!("物品帧 {}，离手 {gap} 像素", item.frame_id1);
            self.report(subject, slot, gap, detail, site);
        }
    }

    fn check_catch(&mut self, world: &WorldState, slot: usize, site: &dyn Fn(usize) -> Site) {
        let db = self.db.clone();
        let victim = &world.pool.slots[slot];
        let catcher = usize::try_from(victim.cpoint_caught).ok();
        let catcher = catcher.filter(|&c| c < MAX_OBJECTS && world.pool.exists[c]);
        let gap = catcher.and_then(|catcher_slot| {
            let catcher = &world.pool.slots[catcher_slot];
            let (file, holds) = frame_of(&db, catcher)?;
            let (_, held) = frame_of(&db, victim)?;
            let paired = catcher.cpoint_catcher == slot as i32
                && holds.cpoint.kind == 1
                && held.cpoint.kind == 2;
            // Only this state carries the victim along; projectiles always do.
            let carries = holds.state == STATE_CATCHING || file.obj_type == TYPE_ATTACK;
            // A height below -500 leaves the victim where it is.
            if !paired || !carries || holds.cpoint.y <= -500 {
                return None;
            }
            if !self.settled(world, catcher_slot) || !self.settled(world, slot) {
                return None;
            }
            let grip = anchor(
                catcher,
                catcher.facing,
                holds,
                (holds.cpoint.x, holds.cpoint.y),
            );
            if victim.frame_id1 != holds.cpoint.vaction.unsigned_abs() {
                // It stays in its own frame while it shakes, but where the other one belongs.
                return None;
            }
            // The victim is placed before it is turned around, so either side may be right.
            let gaps = [FACING_LEFT, FACING_RIGHT].map(|facing| {
                let point = (held.cpoint.x, held.cpoint.y);
                distance(grip, anchor(victim, facing, held, point))
            });
            Some((file.id, catcher.frame_id1, gaps[0].min(gaps[1])))
        });
        if let Some((file, frame, gap)) = gap.filter(|gap| gap.2 > GRIP_TOLERANCE) {
            let subject = Subject {
                kind: Kind::Catch,
                file,
                frame,
                other: db.file(victim.file_idx).map_or(0, |file| file.id),
            };
            let detail = || format!("被抓者帧 {}，错开 {gap} 像素", victim.frame_id1);
            self.report(subject, slot, gap, detail, site);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lf2_core::Edition;
    use lf2_testkit::synthetic::build_synthetic_db;

    fn at(frame: u32, kind: Kind) -> Subject {
        let (file, other) = (7, 0);
        Subject {
            kind,
            file,
            frame,
            other,
        }
    }

    fn site(tick: u32) -> Site {
        Site {
            scene: String::new(),
            script: String::new(),
            tick,
            slot: 0,
            command: String::new(),
        }
    }

    /// Plays `ticks` ticks with the fault that `fault` tells for each of them.
    fn watch(ticks: u32, fault: impl Fn(u32) -> Option<Subject>) -> Findings {
        let mut checker = Checker::new(Arc::new(build_synthetic_db(Edition::Ntsd)));
        for tick in 1..=ticks {
            checker.tick = tick;
            if let Some(subject) = fault(tick) {
                checker.report(subject, 0, 0, String::new, &|_| site(tick));
            }
        }
        checker.findings
    }

    #[test]
    fn a_fighter_without_a_picture_is_gone_through_all_its_frames() {
        // Three frames of a throw, each for another reason.
        let findings = watch(40, |tick| match tick {
            10..=16 => Some(at(52, Kind::NoCell)),
            17..=22 => Some(at(53, Kind::Blank)),
            23..=28 => Some(at(54, Kind::Undefined)),
            _ => None,
        });
        assert_eq!(findings.len(), 3);
        for (subject, finding) in &findings {
            assert_eq!(finding.lasts, 19, "{subject:?}");
            assert_eq!(finding.site.tick, 28, "{subject:?}");
            assert!(!finding.is_brief());
        }
        assert_eq!(findings[&at(52, Kind::NoCell)].ticks, 7);
    }

    #[test]
    fn what_blinks_is_told_from_what_happens_once() {
        let blinks = watch(200, |tick| {
            (tick % 16 < 3).then_some(at(105, Kind::Undefined))
        });
        let blinks = &blinks[&at(105, Kind::Undefined)];
        assert_eq!((blinks.lasts, blinks.recurs), (3, 12));
        assert!(!blinks.is_brief());

        let once = watch(200, |tick| {
            (100..103).contains(&tick).then_some(at(9, Kind::Blank))
        });
        let once = &once[&at(9, Kind::Blank)];
        assert_eq!((once.lasts, once.recurs, once.site.tick), (3, 3, 102));
        assert!(once.is_brief());
    }

    #[test]
    fn the_longest_and_the_worst_case_are_kept() {
        let finding = |worst, lasts, recurs, tick| Finding {
            ticks: 5,
            worst,
            detail: worst.to_string(),
            lasts,
            recurs,
            site: site(tick),
        };
        let subject = at(1, Kind::Grip);
        let mut all = Findings::from([(subject, finding(40, 2, 9, 11))]);
        merge(&mut all, Findings::from([(subject, finding(3, 50, 4, 22))]));
        let known = &all[&subject];
        assert_eq!((known.ticks, known.recurs), (10, 9));
        assert_eq!((known.worst, known.detail.as_str()), (40, "40"));
        assert_eq!((known.lasts, known.site.tick), (50, 22));
    }

    #[test]
    fn a_picture_is_displaced_until_it_is_back() {
        let picture = |facing, (x, y): (f32, f32)| Picture {
            file: 0,
            frame: 0,
            facing,
            held: false,
            lies: false,
            speed: (0.0, 0.0),
            at: (100, 400),
            bounds: Rect {
                x: 0,
                y: 0,
                w: 0,
                h: 0,
            },
            centre: (x, y),
        };
        let flying = picture(FACING_RIGHT, (110.0, 280.0));
        let sunk = picture(FACING_RIGHT, (145.0, 400.0));
        let displaced = Displaced {
            subject: at(200, Kind::Jump),
            from: flying.offset(),
            to: sunk.offset(),
        };
        assert!(!displaced.is_back(&sunk));
        assert!(!displaced.is_back(&picture(FACING_LEFT, (55.0, 400.0))));
        assert!(displaced.is_back(&picture(FACING_LEFT, (90.0, 280.0))));
        assert!(displaced.is_back(&flying));
    }
}
