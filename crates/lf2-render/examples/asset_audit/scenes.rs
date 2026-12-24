//! Backgrounds, stages, and the sounds and music that go with them.

use crate::bitmap::Bitmaps;
use crate::finding::{Cause, Finding, Severity};
use crate::objects::Object;
use lf2_core::{
    to_lower_posix_path, STAGE_META_BANDIT_HUNTER_ID, STAGE_META_HERO_ID,
    STAGE_META_MARK_BANDIT_HUNTER_ID, TYPE_CHARACTER, TYPE_CRIMINAL, WINDOW_HEIGHT, WINDOW_WIDTH,
};
use lf2_data::{AssetDb, BackgroundDef, BgLayer};
use lf2_render::scene::Lf2Renderer;
use lf2_render::Software794x550Renderer;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// Layers and bytes per layer path the original has room for (`0x0040c160`).
const MAX_LAYERS: usize = 30;
const LAYER_PATH_BYTES: usize = 30;
/// The panels with the health bars cover everything above.
const FIELD_TOP: usize = 128;
/// Painted first, so that whatever no layer covers can be told apart.
const NOTHING: u32 = 0xFF_00FF;
/// Difference per colour channel that is put down to the 16-bit palette of the original.
const SAME_COLOUR: u32 = 12;

fn place(bg: &BackgroundDef) -> Value {
    json!({"background": bg.id, "name": bg.name})
}

pub fn check_backgrounds(db: &AssetDb, bitmaps: &Bitmaps, out: &mut Vec<Finding>) {
    let mut seen = HashMap::new();
    for entry in &db.manifest.backgrounds {
        let place = json!({"background": entry.id, "file": entry.file});
        if !bitmaps.vfs().exists(&entry.file) {
            out.push(Finding::new(
                "missing-bg-dat",
                Cause::Data,
                Severity::High,
                place.clone(),
            ));
        }
        if let Some(first) = seen.insert(entry.id, &entry.file) {
            let detail = json!({"other_file": first});
            out.push(
                Finding::new("duplicate-bg-id", Cause::Data, Severity::High, detail).at(&place),
            );
        }
    }
    for bg in &db.backgrounds {
        let place = place(bg);
        let first = out.len();
        layers(bg, bitmaps, out);
        shadow(bg, bitmaps, out);
        compositions(bg, bitmaps, out);
        for finding in &mut out[first..] {
            *finding = finding.clone().at(&place);
        }
    }
    colour_keys(db, bitmaps, out);
}

fn layers(bg: &BackgroundDef, bitmaps: &Bitmaps, out: &mut Vec<Finding>) {
    if bg.layers.len() > MAX_LAYERS {
        let detail = json!({"layers": bg.layers.len(), "limit": MAX_LAYERS});
        out.push(Finding::new(
            "too-many-layers",
            Cause::Unsure,
            Severity::High,
            detail,
        ));
    }
    for (index, layer) in bg.layers.iter().enumerate() {
        let at = json!({"layer": index, "path": layer.path});
        let mut push = |finding: Finding| out.push(finding.at(&at));
        if layer.cc > 0 && (layer.c1 > layer.c2 || layer.c1 >= layer.cc) {
            let detail = json!({"cc": layer.cc, "c1": layer.c1, "c2": layer.c2});
            push(Finding::new(
                "layer-never-shown",
                Cause::Data,
                Severity::Medium,
                detail,
            ));
        }
        if layer.is_rect {
            if layer.width <= 0 || layer.height <= 0 {
                let detail = json!({"width": layer.width, "height": layer.height});
                push(Finding::new(
                    "empty-fill",
                    Cause::Data,
                    Severity::Medium,
                    detail,
                ));
            }
            continue;
        }
        if layer.path.len() >= LAYER_PATH_BYTES {
            let detail = json!({"length": layer.path.len(), "limit": LAYER_PATH_BYTES - 1});
            push(Finding::new(
                "layer-path-too-long",
                Cause::Unsure,
                Severity::Medium,
                detail,
            ));
        }
        let Some(image) = bitmaps.get(&layer.path) else {
            push(Finding::new(
                "missing-layer",
                Cause::Data,
                Severity::High,
                json!({}),
            ));
            continue;
        };
        let cameras = [0, (bg.width - WINDOW_WIDTH).max(0)];
        let xs = cameras.map(|camera| bg.calculate_layer_x(index, camera));
        let (left, right) = (xs[0].min(xs[1]), xs[0].max(xs[1]));
        let beside = layer.loop_x <= 0 && right + (image.width as i32) <= 0 || left >= WINDOW_WIDTH;
        let hidden = layer.y + image.height as i32 <= FIELD_TOP as i32 || layer.y >= WINDOW_HEIGHT;
        if beside || hidden {
            let detail = json!({
                "x": [left, right], "y": layer.y, "size": [image.width, image.height],
            });
            push(Finding::new(
                "layer-off-screen",
                Cause::Data,
                Severity::Medium,
                detail,
            ));
        }
        if layer.loop_x > 0 && bg.width == WINDOW_WIDTH {
            // `0x0041a250` divides by the difference without looking.
            let detail = json!({"loop": layer.loop_x});
            push(Finding::new(
                "loop-divides-by-zero",
                Cause::Unsure,
                Severity::Low,
                detail,
            ));
        }
    }
}

fn shadow(bg: &BackgroundDef, bitmaps: &Bitmaps, out: &mut Vec<Finding>) {
    let at = json!({"path": bg.shadow_path, "declared": [bg.shadow_w, bg.shadow_h]});
    let Some(image) = bitmaps.get(&bg.shadow_path) else {
        out.push(Finding::new(
            "missing-shadow",
            Cause::Data,
            Severity::High,
            at,
        ));
        return;
    };
    // Drawn in its own size, the declared one only says where the middle is.
    let off = [
        image.width as i32 - bg.shadow_w,
        image.height as i32 - bg.shadow_h,
    ];
    if off != [0, 0] {
        let severity = if off.iter().any(|d| d.abs() > 6) {
            Severity::Medium
        } else {
            Severity::Low
        };
        let detail = json!({"size": [image.width, image.height]});
        out.push(Finding::new("shadow-size", Cause::Data, severity, detail).at(&at));
    }
}

/// An image that is drawn with its black parts left out in one place and solid in another. The
/// port keeps one decoded copy per path, so the first use decides for both.
fn colour_keys(db: &AssetDb, bitmaps: &Bitmaps, out: &mut Vec<Finding>) {
    let mut uses: BTreeMap<String, [BTreeSet<String>; 2]> = BTreeMap::new();
    for bg in &db.backgrounds {
        for (index, layer) in bg.layers.iter().enumerate().filter(|(_, l)| !l.is_rect) {
            let users = uses.entry(to_lower_posix_path(&layer.path)).or_default();
            users[usize::from(layer.transparency != 0)].insert(format!("bg {}:{index}", bg.id));
        }
    }
    for file in &db.files {
        for (path, keyed) in [(&file.head, true), (&file.small, false)] {
            if !path.is_empty() {
                let users = uses.entry(to_lower_posix_path(path)).or_default();
                users[usize::from(keyed)].insert(format!("portrait {}", file.id));
            }
        }
    }
    for (path, [solid, keyed]) in uses {
        let has_black = bitmaps.get(&path).is_some_and(|image| !image.is_opaque());
        if has_black && !solid.is_empty() && !keyed.is_empty() {
            let detail = json!({"path": path, "solid": solid, "keyed": keyed});
            let issue = "colour-key-conflict";
            out.push(Finding::new(issue, Cause::Port, Severity::Medium, detail));
        }
    }
}

struct Canvas {
    colours: Vec<u32>,
    /// Where an image has black that is left out. On the black screen below it shows anyway.
    keyed: Vec<bool>,
}

impl Canvas {
    fn new() -> Self {
        let size = (WINDOW_WIDTH * WINDOW_HEIGHT) as usize;
        Self {
            colours: vec![NOTHING; size],
            keyed: vec![false; size],
        }
    }

    fn at(x: i32, y: i32) -> Option<usize> {
        let inside = (0..WINDOW_WIDTH).contains(&x) && (0..WINDOW_HEIGHT).contains(&y);
        inside.then_some((y * WINDOW_WIDTH + x) as usize)
    }

    fn fill(&mut self, layer: &BgLayer) {
        for y in layer.y..layer.y + layer.height {
            for x in layer.x..layer.x + layer.width {
                if let Some(at) = Self::at(x, y) {
                    self.colours[at] = fill_colour(layer.rect_rgb);
                }
            }
        }
    }

    fn image(&mut self, bitmaps: &Bitmaps, layer: &BgLayer, x: i32) {
        let Some(image) = bitmaps.get(&layer.path) else {
            return;
        };
        if x >= WINDOW_WIDTH || x + image.width as i32 <= 0 {
            return;
        }
        let rows = image.pixels.chunks_exact(image.width as usize);
        for (iy, row) in rows.enumerate() {
            for (ix, &px) in row.iter().enumerate() {
                let Some(at) = Self::at(x + ix as i32, layer.y + iy as i32) else {
                    continue;
                };
                if px >> 24 != 0 || layer.transparency == 0 {
                    self.colours[at] = lf2_render::bmp::rgba_to_rgb24(px);
                } else {
                    self.keyed[at] = true;
                }
            }
        }
    }
}

/// The background the way `0x0041a250` paints it.
fn paint_original(bg: &BackgroundDef, bitmaps: &Bitmaps, camera: i32, tick: i32) -> Canvas {
    let mut canvas = Canvas::new();
    let spare = bg.width - WINDOW_WIDTH;
    for layer in &bg.layers {
        if layer.is_rect {
            // Neither scrolled nor animated.
            canvas.fill(layer);
            continue;
        }
        if layer.cc > 0 && !(layer.c1..=layer.c2).contains(&(tick % layer.cc)) {
            continue;
        }
        let scrolled = (layer.width - WINDOW_WIDTH) * camera;
        if layer.loop_x == 0 {
            let shift = if spare > 0 { scrolled / spare } else { 0 };
            canvas.image(bitmaps, layer, layer.x - shift);
        } else if spare != 0 && layer.loop_x > 0 {
            let copies = (layer.x..layer.width).step_by(layer.loop_x as usize);
            copies.for_each(|x| canvas.image(bitmaps, layer, x - scrolled / spare));
        }
    }
    canvas
}

/// Four fills are swapped for the colour of the tiles on top of them.
fn fill_colour(rgb: u32) -> u32 {
    match rgb {
        0x17_5317 => 0x10_4F10,
        0x57_5347 => 0x5A_4E4B,
        0x97_7757 => 0x9A_6E5A,
        0x47_3F1F => 0x42_3818,
        rgb => rgb,
    }
}

fn close(a: u32, b: u32) -> bool {
    let channel = |rgb: u32, n: u32| rgb >> (8 * n) & 0xFF;
    (0..3).all(|n| channel(a, n).abs_diff(channel(b, n)) <= SAME_COLOUR)
}

/// Pixels of the battle field for which `wrong` holds, with the rectangle around them.
fn area(wrong: impl Fn(usize) -> bool) -> Option<(usize, [usize; 4])> {
    let width = WINDOW_WIDTH as usize;
    let cells = FIELD_TOP * width..(WINDOW_HEIGHT as usize) * width;
    let mut count = 0;
    let mut bounds = [usize::MAX, usize::MAX, 0, 0];
    for at in cells.filter(|&at| wrong(at)) {
        let (x, y) = (at % width, at / width);
        count += 1;
        bounds = [
            bounds[0].min(x),
            bounds[1].min(y),
            bounds[2].max(x),
            bounds[3].max(y),
        ];
    }
    let [left, top, right, bottom] = bounds;
    (count > 0).then(|| (count, [left, top, right - left + 1, bottom - top + 1]))
}

/// Paints the background at several camera positions with the port and as the original does.
fn compositions(bg: &BackgroundDef, bitmaps: &Bitmaps, out: &mut Vec<Finding>) {
    let furthest = (bg.width - WINDOW_WIDTH).max(0);
    let mut cameras = vec![0, furthest / 5, furthest / 2, furthest * 7 / 9, furthest];
    cameras.dedup();
    let longest = bg.layers.iter().map(|l| l.cc).max().unwrap_or(0);
    let ticks = [0, longest / 3, longest * 2 / 3];
    let ticks: BTreeSet<i32> = ticks.into_iter().collect();
    let mut renderer = Lf2Renderer::new();
    let mut screen = Software794x550Renderer::new();
    // The worst of each, a background with a flaw usually has it everywhere.
    let mut worst: BTreeMap<&str, (usize, Value)> = BTreeMap::new();
    let mut tick = 0;
    for wanted in ticks {
        while tick < wanted {
            renderer.advance_bg_anim();
            tick += 1;
        }
        for &camera in &cameras {
            renderer.begin_frame();
            renderer.fill_surface(NOTHING);
            renderer.draw_background(bitmaps.vfs(), bg, camera, 0);
            renderer.render_to_software(&mut screen);
            let port: Vec<u32> = screen
                .as_rgba_bytes()
                .chunks_exact(4)
                .map(|p| u32::from_be_bytes([0, p[0], p[1], p[2]]))
                .collect();
            let Canvas { colours, keyed } = paint_original(bg, bitmaps, camera, tick);
            let mut note = |issue, found: Option<(usize, [usize; 4])>| {
                let Some((count, bounds)) = found else { return };
                let entry = worst.entry(issue).or_default();
                if count > entry.0 {
                    let detail = json!({
                        "camera": camera, "tick": tick, "pixels": count, "area": bounds,
                    });
                    *entry = (count, detail);
                }
            };
            note(
                "painted-differently",
                area(|at| !close(port[at], colours[at])),
            );
            // Bars from side to side are how some backgrounds leave room for text.
            let width = WINDOW_WIDTH as usize;
            let bare = |at: usize| port[at] == NOTHING && colours[at] == NOTHING;
            let rows = 0..WINDOW_HEIGHT as usize;
            let bars: Vec<bool> = rows
                .map(|y| (y * width..(y + 1) * width).all(bare))
                .collect();
            note("background-bar", area(|at| bars[at / width]));
            note(
                "background-hole",
                area(|at| !bars[at / width] && bare(at) && !keyed[at]),
            );
        }
    }
    for (issue, (count, detail)) in worst {
        let severity = match issue {
            "background-bar" => Severity::Low,
            _ if count > 2000 => Severity::High,
            _ if count > 200 => Severity::Medium,
            _ => Severity::Low,
        };
        let cause = if issue == "painted-differently" {
            Cause::Port
        } else {
            Cause::Data
        };
        out.push(Finding::new(issue, cause, severity, detail));
    }
}

/// `music` holds the track names the edition can play.
pub fn check_stages(db: &AssetDb, music: Option<&BTreeSet<String>>, out: &mut Vec<Finding>) {
    for stage in db.stages.stages.values() {
        // The same choice as when a stage starts.
        let slot = ((stage.id / 10).min(5) + 1) as usize;
        let background = db.backgrounds.get(slot);
        if background.is_none() {
            let detail = json!({"stage": stage.id, "background_slot": slot});
            out.push(Finding::new(
                "stage-without-background",
                Cause::Data,
                Severity::High,
                detail,
            ));
        }
        for (number, phase) in stage.phases.iter().enumerate() {
            let place = json!({"stage": stage.id, "phase": number});
            let mut push = |finding: Finding| out.push(finding.at(&place));
            let track = to_lower_posix_path(&phase.music);
            if !track.is_empty() && music.is_some_and(|music| !music.contains(&track)) {
                let detail = json!({"path": track});
                push(Finding::new(
                    "missing-music",
                    Cause::Data,
                    Severity::High,
                    detail,
                ));
            }
            if let Some(bg) = background.filter(|bg| phase.bound > bg.width) {
                let detail = json!({
                    "bound": phase.bound, "background": bg.id, "width": bg.width,
                });
                push(Finding::new(
                    "bound-past-background",
                    Cause::Data,
                    // The camera stops where the background ends.
                    Severity::Low,
                    detail,
                ));
            }
            for enemy in &phase.enemies {
                let meta = [
                    STAGE_META_HERO_ID,
                    STAGE_META_BANDIT_HUNTER_ID,
                    STAGE_META_MARK_BANDIT_HUNTER_ID,
                ];
                if meta.contains(&enemy.id) {
                    continue;
                }
                let detail = json!({"object": enemy.id, "act": enemy.act});
                let Some((_, file)) = db.file_by_id(enemy.id) else {
                    push(Finding::new(
                        "unknown-stage-object",
                        Cause::Data,
                        Severity::High,
                        detail,
                    ));
                    continue;
                };
                let placed = matches!(file.obj_type, TYPE_CHARACTER | TYPE_CRIMINAL);
                if placed && !file.frames.is_present(enemy.act) {
                    let issue = "undefined-stage-frame";
                    let finding = Finding::new(issue, Cause::Data, Severity::Medium, detail);
                    push(finding.known("PR 21"));
                }
            }
        }
    }
}

/// Sounds the objects ask for that the edition does not have.
pub fn check_sounds(
    db: &AssetDb,
    objects: &[Object],
    files: &BTreeSet<String>,
    out: &mut Vec<Finding>,
) {
    let mut users: BTreeMap<i32, BTreeMap<u32, Vec<u32>>> = BTreeMap::new();
    for object in objects {
        let file = object.file;
        let own = [
            file.weapon_hit_sound_id,
            file.weapon_drop_sound_id,
            file.weapon_broken_sound_id,
        ];
        for id in own.into_iter().filter(|&id| id >= 0) {
            users.entry(id).or_default().entry(file.id).or_default();
        }
        for frame in file.frames.frames.iter().filter(|f| f.sound_id >= 0) {
            let frames = users.entry(frame.sound_id).or_default().entry(file.id);
            frames.or_default().push(u32::from(frame.frame_id));
        }
    }
    for (id, users) in users {
        let path = db.sound_paths.get(id as usize);
        if path.is_some_and(|path| files.contains(path) && path != "none") {
            continue;
        }
        let issue = if path.is_some() {
            "missing-sound"
        } else {
            "sound-over-limit"
        };
        let cause = if path.is_some() {
            Cause::Data
        } else {
            Cause::Unsure
        };
        let users: BTreeMap<String, Vec<u32>> = users
            .into_iter()
            .map(|(id, f)| (id.to_string(), f))
            .collect();
        let detail = json!({"path": path, "slot": id, "users": users});
        out.push(Finding::new(issue, cause, Severity::Medium, detail));
    }
}
