//! Fighters, weapons, projectiles: their sheets, every frame, and whatever a frame refers to.

use crate::bitmap::{overlap, same_picture, same_shape, visible, Bitmaps, Overlap, Visible};
use crate::finding::{Cause, Finding, Severity};
use crate::original::{self, Difference};
use crate::placement::{self, Shown};
use crate::reach::{inputs, is_fighter, is_heavy, is_weapon, Reach};
use lf2_core::{
    ITR_CATCH, ITR_CATCH_INJURED, MAX_BMP_SHEETS, MAX_FRAMES, STATE_HEAVY_WEAPON_GROUND,
    STATE_LIGHT_WEAPON_GROUND, TYPE_ATTACK,
};
use lf2_data::{decode_dat_blob, parse_dat_content, AssetDb, FileDef, FrameDef};
use lf2_render::sprite::{get_sprite_rect, resolve_sprite_pic, Rect};
use lf2_render::RgbaImage;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::rc::Rc;

/// The picture number that means nothing is drawn.
pub const INVISIBLE: u32 = 999;
/// First number that ends an object instead of naming a frame.
const FRAME_LIMIT: u32 = MAX_FRAMES as u32;
/// "The next standing or resting frame".
const BACK_TO_DEFAULT: u32 = 999;
/// Frames in which a fighter carries something heavy, all others are for light weapons.
const HEAVY_LOAD: [u32; 12] = [12, 13, 14, 15, 16, 17, 18, 19, 50, 51, 116, 117];

/// One object with everything the checks need to know about it.
pub struct Object<'a> {
    pub index: usize,
    pub file: &'a FileDef,
    /// As parsed, before the repairs `AssetDb` applies to known broken links.
    pub parsed: FileDef,
    /// A weapon that ends up in someone's hand.
    pub held: bool,
    pub original: original::File,
}

pub fn load<'a>(db: &'a AssetDb, bitmaps: &Bitmaps) -> Vec<Object<'a>> {
    let frames = || db.files.iter().flat_map(|file| &file.frames.frames);
    let created_in_hand = frames()
        .filter(|f| f.opoint.kind == 2)
        .map(|f| f.opoint.oid);
    let created_in_hand: BTreeSet<u32> = created_in_hand.collect();
    let picked_up = |file: &FileDef| {
        let lying = [STATE_LIGHT_WEAPON_GROUND, STATE_HEAVY_WEAPON_GROUND];
        let mut frames = file.frames.frames.iter();
        frames.any(|f| lying.contains(&f.state) && !f.bdys(&file.frames).is_empty())
    };
    let objects = db.files.iter().enumerate();
    objects
        .map(|(index, file)| {
            let raw = bitmaps.vfs().read_file(&file.source_path);
            let is_dat = file.source_path.to_ascii_lowercase().ends_with(".dat");
            let text =
                decode_dat_blob(raw.expect("loaded before"), is_dat).expect("decoded before");
            Object {
                index,
                file,
                parsed: parse_dat_content(&text, file.id, file.obj_type),
                held: is_weapon(file) && (created_in_hand.contains(&file.id) || picked_up(file)),
                original: original::read(&text),
            }
        })
        .collect()
}

impl Object<'_> {
    pub fn place(&self) -> Value {
        json!({
            "object": self.file.id,
            "name": self.file.name,
            "type": self.file.obj_type,
            "file": self.file.source_path.replace('\\', "/"),
        })
    }

    pub fn frame_name(&self, frame: u32) -> &str {
        let frame = self.original.frames.get(&(frame as i32));
        frame.map_or("", |f| f.name.as_str())
    }

    fn frame_place(&self, frame: u32) -> Value {
        let mut place = self.place();
        place["frame"] = json!(frame);
        place["frame_name"] = json!(self.frame_name(frame));
        place
    }
}

/// A sprite cell with the bitmap it is cut from.
#[derive(Clone)]
struct Cell {
    sheet: usize,
    rect: Rect,
    image: Rc<RgbaImage>,
}

impl Cell {
    fn new(bitmaps: &Bitmaps, path: &str, (sheet, rect): (usize, Rect)) -> Option<Self> {
        let image = bitmaps.get(path)?;
        Some(Self { sheet, rect, image })
    }

    fn port(bitmaps: &Bitmaps, file: &FileDef, found: Option<(usize, Rect)>) -> Option<Self> {
        let found = found?;
        Self::new(bitmaps, &file.sheets.get(found.0)?.path, found)
    }

    fn original(bitmaps: &Bitmaps, file: &original::File, pic: i32) -> Option<Self> {
        let found = file.sprite(pic)?;
        Self::new(bitmaps, &file.sheets[found.0].path, found)
    }

    fn looks_like(&self, other: &Self) -> bool {
        same_picture((&self.image, self.rect), (&other.image, other.rect))
    }

    fn has_shape_of(&self, other: &Self) -> bool {
        same_shape((&self.image, self.rect), (&other.image, other.rect))
    }

    fn is_in_bitmap(&self) -> bool {
        overlap(&self.image, self.rect) != Overlap::Outside
    }

    /// DirectDraw refuses to copy from outside a surface, even if only a part of it is.
    fn drawn_by_original(&self) -> bool {
        overlap(&self.image, self.rect) == Overlap::Inside
    }

    fn describe(&self) -> Value {
        let Rect { x, y, w, h } = self.rect;
        json!({"sheet": self.sheet, "x": x, "y": y, "w": w, "h": h})
    }
}

pub fn check(db: &AssetDb, bitmaps: &Bitmaps, objects: &[Object], out: &mut Vec<Finding>) {
    let reach = Reach::new(db);
    check_list(db, bitmaps, out);
    for object in objects {
        let audit = ObjectAudit {
            db,
            bitmaps,
            objects,
            object,
            reach: &reach,
        };
        let before = out.len();
        audit.sheets(out);
        audit.reading(out);
        audit.pictures(out);
        audit.shifted_pictures(out);
        audit.references(out);
        for finding in &mut out[before..] {
            let frame = finding.detail.get("frame").and_then(Value::as_u64);
            if let Some(frame) = frame {
                let route = reach.route(object.index, frame as u32);
                finding.detail.insert("route".to_string(), json!(route));
            }
        }
    }
}

/// `data.txt` itself: files that are not there and ids that are used twice.
fn check_list(db: &AssetDb, bitmaps: &Bitmaps, out: &mut Vec<Finding>) {
    let mut seen: HashMap<i32, &str> = HashMap::new();
    for entry in &db.manifest.objects {
        let place = json!({"object": entry.id, "type": entry.obj_type, "file": entry.file});
        if !bitmaps.vfs().exists(&entry.file) {
            out.push(Finding::new(
                "missing-dat",
                Cause::Data,
                Severity::High,
                place.clone(),
            ));
        }
        if let Some(first) = seen.insert(entry.id, &entry.file) {
            let detail = json!({"other_file": first});
            // The original walks the list and takes the first, the port's map keeps the last.
            out.push(Finding::new("duplicate-id", Cause::Port, Severity::High, detail).at(&place));
        }
    }
}

struct ObjectAudit<'a> {
    db: &'a AssetDb,
    bitmaps: &'a Bitmaps<'a>,
    objects: &'a [Object<'a>],
    object: &'a Object<'a>,
    reach: &'a Reach<'a>,
}

impl ObjectAudit<'_> {
    fn frames(&self) -> impl Iterator<Item = &FrameDef> {
        let table = &self.object.file.frames;
        (0..MAX_FRAMES).filter_map(|id| table.get(id))
    }

    fn reachable(&self, frame: u32) -> bool {
        self.reach.contains(self.object.index, frame)
    }

    /// `usual`, or low if the frame never comes up.
    fn weigh(&self, frame: u32, usual: Severity) -> Severity {
        if self.reachable(frame) {
            usual
        } else {
            Severity::Low
        }
    }

    fn port_cell(&self, pic: u32) -> Option<Cell> {
        let file = self.object.file;
        Cell::port(self.bitmaps, file, get_sprite_rect(file, pic))
    }

    fn original_cell(&self, pic: i32) -> Option<Cell> {
        Cell::original(self.bitmaps, &self.object.original, pic)
    }

    fn sheets(&self, out: &mut Vec<Finding>) {
        let (file, place) = (self.object.file, self.object.place());
        let mut push = |finding: Finding| out.push(finding.at(&place));
        let portraits = [
            ("head", &file.head, (120, 120)),
            ("small", &file.small, (40, 45)),
        ];
        // Nobody else is ever shown by a portrait.
        for (what, path, size) in portraits.into_iter().filter(|_| is_fighter(file)) {
            // The loader's own word for nothing.
            if path == "none" {
                let detail = json!({"portrait": what});
                push(Finding::new(
                    "no-portrait",
                    Cause::Data,
                    Severity::High,
                    detail,
                ));
                continue;
            }
            match self.bitmaps.get(path) {
                None => {
                    let detail = json!({"portrait": what, "path": path});
                    push(Finding::new(
                        "missing-portrait",
                        Cause::Data,
                        Severity::High,
                        detail,
                    ));
                }
                Some(image) if (image.width, image.height) != size => {
                    let detail = json!({
                        "portrait": what, "path": path,
                        "size": [image.width, image.height], "expected": [size.0, size.1],
                    });
                    let off = image
                        .width
                        .abs_diff(size.0)
                        .max(image.height.abs_diff(size.1));
                    let severity = if off > 2 {
                        Severity::Medium
                    } else {
                        Severity::Low
                    };
                    push(Finding::new("portrait-size", Cause::Data, severity, detail));
                }
                Some(_) => {}
            }
        }
        let original = &self.object.original.sheets;
        if original.len() > MAX_BMP_SHEETS {
            let detail = json!({"sheets": original.len(), "limit": MAX_BMP_SHEETS});
            push(Finding::new(
                "too-many-sheets",
                Cause::Unsure,
                Severity::High,
                detail,
            ));
        }
        for (index, sheet) in file.sheets.iter().enumerate() {
            let place = json!({"sheet": index, "path": sheet.path});
            let Some(image) = self.bitmaps.get(&sheet.path) else {
                // Left out by the authors, or lost when the files were packed.
                let finding = Finding::new("missing-sheet", Cause::Unsure, Severity::High, place);
                push(finding);
                continue;
            };
            let numbered = original.get(index);
            if numbered.is_some_and(|s| s.start != sheet.start_idx) {
                let detail = json!({
                    "port": sheet.start_idx, "original": numbered.map(|s| s.start),
                });
                let finding =
                    Finding::new("sheet-numbering", Cause::Port, Severity::Medium, detail);
                push(finding.at(&place));
            }
            let needed = (sheet.row * (sheet.w + 1) - 1, sheet.col * (sheet.h + 1) - 1);
            if needed.0 > image.width as i32 || needed.1 > image.height as i32 {
                let detail = json!({
                    "size": [image.width, image.height], "needed": [needed.0, needed.1],
                });
                push(
                    Finding::new("sheet-too-small", Cause::Data, Severity::Low, detail).at(&place),
                );
            }
        }
    }

    /// Where the port's parser and the original's disagree.
    fn reading(&self, out: &mut Vec<Finding>) {
        let object = self.object;
        let place = object.place();
        let values = |differences: Vec<Difference>| {
            let values = differences.into_iter();
            let values =
                values.map(|d| json!({"field": d.field, "port": d.port, "original": d.original}));
            values.collect::<Vec<_>>()
        };
        for (entry, differences) in original::compare_strengths(object.file, &object.original) {
            let detail = json!({"entry": entry, "values": values(differences)});
            let finding = Finding::new(
                "strength-read-differently",
                Cause::Port,
                Severity::High,
                detail,
            );
            out.push(finding.at(&place));
        }
        let strengths = &object.original.strengths;
        if !strengths.is_empty() && strengths.values().flatten().all(|value| *value == 0) {
            let finding = Finding::new("strength-empty", Cause::Data, Severity::Medium, json!({}));
            out.push(finding.at(&place));
        }
        for (&id, original) in &object.original.frames {
            let place = object.frame_place(id as u32);
            let mut push = |finding: Finding| out.push(finding.at(&place));
            if original.definitions > 1 {
                let detail = json!({"definitions": original.definitions});
                push(Finding::new(
                    "frame-defined-twice",
                    Cause::Data,
                    Severity::Low,
                    detail,
                ));
            }
            if !(0..FRAME_LIMIT as i32).contains(&id) {
                push(Finding::new(
                    "frame-out-of-range",
                    Cause::Data,
                    Severity::Medium,
                    json!({}),
                ));
                continue;
            }
            let Some(frame) = object.parsed.frames.get(id as usize) else {
                push(Finding::new(
                    "frame-not-read",
                    Cause::Port,
                    Severity::High,
                    json!({}),
                ));
                continue;
            };
            let differences = original::compare(frame, &object.parsed, original);
            if !differences.is_empty() {
                let seen = |d: &Difference| {
                    let field = d.field.as_str();
                    let own = ["pic", "next", "wait", "state", "centerx", "centery"];
                    own.contains(&field) || field.contains("point.")
                };
                let severity = if differences.iter().any(seen) {
                    Severity::High
                } else {
                    Severity::Medium
                };
                let detail = json!({
                    // Without a name the original takes the first word, and its number is lost.
                    "why": if original.name.ends_with(':') {
                        "no name"
                    } else if original.definitions > 1 {
                        "defined twice"
                    } else {
                        "typo"
                    },
                    "values": values(differences),
                });
                let severity = self.weigh(id as u32, severity);
                push(Finding::new(
                    "read-differently",
                    Cause::Port,
                    severity,
                    detail,
                ));
            }
        }
        for frame in &object.parsed.frames.frames {
            let id = u32::from(frame.frame_id);
            if !object.original.frames.contains_key(&(id as i32)) {
                let severity = self.weigh(id, Severity::High);
                let finding = Finding::new("frame-only-in-port", Cause::Port, severity, json!({}));
                out.push(finding.at(&object.frame_place(id)));
            }
        }
        for (issue, words) in [
            ("unknown-word", &object.original.unknown),
            ("word-without-number", &object.original.without_number),
        ] {
            for (frame, block, word) in words {
                let severity = self.weigh(*frame as u32, Severity::Medium);
                let detail = json!({"block": block, "word": word});
                let finding = Finding::new(issue, Cause::Data, severity, detail);
                out.push(finding.at(&object.frame_place(*frame as u32)));
            }
        }
    }

    fn pictures(&self, out: &mut Vec<Finding>) {
        let mut shown: BTreeMap<u32, (Cell, Visible)> = BTreeMap::new();
        for frame in self.frames().filter(|f| f.pic != INVISIBLE) {
            let id = u32::from(frame.frame_id);
            let place = self.object.frame_place(id);
            let mut push = |issue, cause, severity, detail: Value| {
                let severity = self.weigh(id, severity);
                let mut finding = Finding::new(issue, cause, severity, detail).at(&place);
                if issue == "pic-unmapped" {
                    finding = finding.known("qa-full-sweep C6");
                }
                out.push(finding);
            };
            let (port, original) = (
                self.port_cell(frame.pic),
                self.original_cell(frame.pic as i32),
            );
            let differs = match (&port, &original) {
                (Some(port), Some(original)) => !port.looks_like(original),
                (port, original) => port.is_some() != original.is_some(),
            };
            if differs {
                let detail = json!({
                    "pic": frame.pic,
                    "port": port.as_ref().map(Cell::describe),
                    "original": original.as_ref().map(Cell::describe),
                });
                push("wrong-cell", Cause::Port, Severity::High, detail);
            }
            let Some(cell) = original.or(port) else {
                if get_sprite_rect(self.object.file, frame.pic).is_none() {
                    push(
                        "pic-unmapped",
                        Cause::Data,
                        Severity::Medium,
                        json!({"pic": frame.pic}),
                    );
                }
                continue;
            };
            let detail = json!({
                "pic": frame.pic,
                "cell": cell.describe(),
                "bitmap": [cell.image.width, cell.image.height],
            });
            match overlap(&cell.image, cell.rect) {
                Overlap::Outside => {
                    push("cell-outside-bitmap", Cause::Data, Severity::Medium, detail);
                    continue;
                }
                Overlap::Partly => {
                    push(
                        "cell-partly-outside",
                        Cause::Unsure,
                        Severity::Medium,
                        detail,
                    );
                }
                Overlap::Inside => {}
            }
            let seen = visible(&cell.image, cell.rect);
            shown.insert(id, (cell, seen));
        }
        self.empty_cells(&shown, out);
        self.placement(shown, out);
    }

    /// Frames that would show something if their cell held anything.
    fn empty_cells(&self, shown: &BTreeMap<u32, (Cell, Visible)>, out: &mut Vec<Finding>) {
        let is_empty = |id: u32| shown.get(&id).is_some_and(|(_, seen)| seen.pixels == 0);
        let is_visible = |id: u32| shown.get(&id).is_some_and(|(_, seen)| seen.pixels > 0);
        let table = &self.object.file.frames;
        for frame in self.frames().filter(|f| is_empty(u32::from(f.frame_id))) {
            let id = u32::from(frame.frame_id);
            let next = frame.next.unsigned_abs();
            let before = self
                .frames()
                .any(|f| f.next.unsigned_abs() == id && is_visible(u32::from(f.frame_id)));
            let between = before && is_visible(next);
            let body = !frame.bdys(table).is_empty();
            let attack = !frame.itrs(table).is_empty();
            let severity = if between {
                Severity::High
            } else if body || attack {
                Severity::Medium
            } else {
                Severity::Low
            };
            let detail = json!({
                "pic": frame.pic, "cell": shown[&id].0.describe(), "wait": frame.wait,
                "state": frame.state, "between_visible": between, "body": body, "attack": attack,
            });
            let severity = self.weigh(id, severity);
            let finding = Finding::new("empty-cell", Cause::Data, severity, detail);
            out.push(finding.at(&self.object.frame_place(id)));
        }
    }

    fn placement(&self, shown: BTreeMap<u32, (Cell, Visible)>, out: &mut Vec<Finding>) {
        let file = self.object.file;
        let shown = shown.into_iter().filter(|(_, (_, seen))| seen.pixels > 0);
        let shown: Vec<Shown> = shown
            .map(|(id, (cell, visible))| Shown {
                frame: file.frames.get(id as usize).expect("shown"),
                cell: cell.rect,
                visible,
            })
            .collect();
        for suspicion in placement::check(file, &shown) {
            let usual = if suspicion.issue == "blood-loose" {
                Severity::Low
            } else {
                Severity::Medium
            };
            let severity = self.weigh(suspicion.frame, usual);
            let detail = json!({"off": suspicion.off});
            let finding = Finding::new(suspicion.issue, Cause::Data, severity, detail);
            let finding = finding.at(&suspicion.detail);
            out.push(finding.at(&self.object.frame_place(suspicion.frame)));
        }
    }

    /// Recoloured fighters, drawn from a second set of sheets further down the list.
    fn shifted_pictures(&self, out: &mut Vec<Finding>) {
        let file = self.object.file;
        for offset in picture_offsets(self.db, file.id) {
            let (mut wrong, mut unchanged, mut lost) = (Vec::new(), Vec::new(), Vec::new());
            let mut better = Vec::new();
            for frame in self.frames().filter(|f| f.pic != INVISIBLE) {
                let id = u32::from(frame.frame_id);
                let size = |sheet: usize| {
                    let image = self.bitmaps.get(&file.sheets[sheet].path)?;
                    Some((image.width, image.height))
                };
                let port = resolve_sprite_pic(file, frame.pic, offset, size);
                let port = Cell::port(self.bitmaps, file, port);
                let original = self.original_cell(frame.pic as i32 + offset);
                let original = original.filter(Cell::drawn_by_original);
                let plain = self.port_cell(frame.pic);
                match (port, original) {
                    (Some(port), Some(original)) if !port.looks_like(&original) => {
                        let plain = plain.filter(|plain| plain.looks_like(&port));
                        let frames = match plain {
                            Some(plain) if original.has_shape_of(&plain) => &mut unchanged,
                            // The second set of sheets is out of step, only the port copes.
                            Some(_) => &mut better,
                            None => &mut wrong,
                        };
                        frames.push(id);
                    }
                    (None, Some(_)) => wrong.push(id),
                    (Some(port), None) if port.is_in_bitmap() => lost.push(id),
                    _ => {}
                }
            }
            for (issue, severity, frames) in [
                ("shifted-wrong-cell", Severity::High, wrong),
                ("shifted-not-recoloured", Severity::High, unchanged),
                ("shifted-only-in-port", Severity::Low, lost),
                ("shifted-wrong-in-original", Severity::Low, better),
            ] {
                if !frames.is_empty() {
                    let detail = json!({
                        "offset": offset, "count": frames.len(), "frames": frames,
                    });
                    let finding = Finding::new(issue, Cause::Port, severity, detail);
                    out.push(finding.at(&self.object.place()));
                }
            }
        }
    }

    fn references(&self, out: &mut Vec<Finding>) {
        let file = self.object.file;
        let defined = |frame: u32| file.frames.is_present(frame as i32);
        let mut victims: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
        let mut weapons: BTreeMap<(bool, u32), Vec<u32>> = BTreeMap::new();
        for frame in self.frames() {
            let id = u32::from(frame.frame_id);
            let place = self.object.frame_place(id);
            let mut push = |issue, severity, detail: Value| {
                let finding =
                    Finding::new(issue, Cause::Data, self.weigh(id, severity), detail).at(&place);
                out.push(finding.known("PR 21"));
            };
            let mut own = vec![("next", frame.next)];
            own.extend(inputs(file, frame));
            let c = &frame.cpoint;
            if c.kind == 1 {
                own.extend([
                    ("cpoint.aaction", c.aaction),
                    ("cpoint.jaction", c.jaction),
                    ("cpoint.daction", c.daction),
                    ("cpoint.taction", c.taction),
                ]);
                let act = c.vaction.unsigned_abs();
                if act != 0 && act < FRAME_LIMIT {
                    victims.entry(act).or_default().push(id);
                }
            }
            for attack in frame.itrs(&file.frames) {
                if matches!(attack.kind, ITR_CATCH | ITR_CATCH_INJURED) {
                    own.push(("itr.catchingact", attack.catching_act_1 as i32));
                    if attack.caught_act_1 != 0 && attack.caught_act_1 < FRAME_LIMIT {
                        victims.entry(attack.caught_act_1).or_default().push(id);
                    }
                }
            }
            for (field, target) in own {
                let frame = target.unsigned_abs();
                if frame != 0 && frame != BACK_TO_DEFAULT && frame < FRAME_LIMIT && !defined(frame)
                {
                    // The engine ignores an input that leads nowhere.
                    let ignored = field.starts_with("hit_") && file.obj_type != TYPE_ATTACK;
                    let severity = if ignored {
                        Severity::Low
                    } else {
                        Severity::Medium
                    };
                    push(
                        "undefined-frame",
                        severity,
                        json!({"field": field, "target": target}),
                    );
                }
            }
            if frame.opoint.kind > 0 && frame.opoint.oid > 0 {
                let detail = json!({"oid": frame.opoint.oid, "action": frame.opoint.action});
                match self.db.file_by_id(frame.opoint.oid) {
                    None => push("unknown-object", Severity::High, detail),
                    Some((_, child)) if !child.frames.is_present(frame.opoint.action as i32) => {
                        push("undefined-spawn-frame", Severity::High, detail);
                    }
                    Some(_) => {}
                }
            }
            let act = frame.wpoint.weaponact;
            if is_fighter(file) && frame.wpoint.kind == 1 && act < FRAME_LIMIT {
                let act = (HEAVY_LOAD.contains(&id), act);
                weapons.entry(act).or_default().push(id);
            }
        }
        for (target, frames) in victims {
            let caught = self.objects.iter().filter(|o| is_fighter(o.file));
            self.missing_in_others("undefined-victim-frame", target, &frames, caught, out);
        }
        for ((heavy, target), frames) in weapons {
            let held = self
                .objects
                .iter()
                .filter(|o| o.held && is_heavy(o.file) == heavy);
            self.missing_in_others("undefined-weapon-frame", target, &frames, held, out);
        }
    }

    /// A frame some other object is put into, and that not all of them have.
    fn missing_in_others<'b>(
        &self,
        issue: &'static str,
        target: u32,
        frames: &[u32],
        others: impl Iterator<Item = &'b Object<'b>>,
        out: &mut Vec<Finding>,
    ) {
        let missing = others.filter(|o| !o.file.frames.is_present(target as i32));
        let missing: BTreeSet<u32> = missing.map(|o| o.file.id).collect();
        if missing.is_empty() {
            return;
        }
        let reachable = frames.iter().any(|&f| self.reachable(f));
        let severity = if reachable {
            Severity::Medium
        } else {
            Severity::Low
        };
        let detail = json!({"target": target, "frames": frames, "missing_in": missing});
        let finding = Finding::new(issue, Cause::Data, severity, detail);
        out.push(finding.at(&self.object.place()));
    }
}

/// What gets added to the picture numbers of a fighter in some situations: 140 for enemies that
/// join the player and after a change of shape, other values for the troops of battle mode.
pub fn picture_offsets(db: &AssetDb, id: u32) -> BTreeSet<i32> {
    let mut offsets = BTreeSet::new();
    let Some((_, file)) = db.file_by_id(id) else {
        return offsets;
    };
    if !is_fighter(file) {
        return offsets;
    }
    if (30..=36).contains(&id) {
        offsets.insert(140);
    }
    // 38 is no kind of soldier.
    if (30..=39).contains(&id) && id != 38 {
        offsets.insert(match (db.edition, id) {
            (lf2_core::Edition::Ntsd, 30) => 140,
            (lf2_core::Edition::Ntsd, _) => 0,
            (edition, 30) if edition.is_kate() => 280,
            (_, 37) => 0x72,
            _ => 140,
        });
    }
    let frames = db.files.iter().flat_map(|file| &file.frames.frames);
    if frames.into_iter().any(|frame| frame.state == 8000 + id) {
        offsets.insert(140);
    }
    offsets.remove(&0);
    offsets
}
