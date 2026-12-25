//! Turns what the matches of an edition showed into files to read.

use crate::check::{merge, Findings, Site};
use crate::expect::cell_of;
use crate::explore::{FrameKey, MoveKey, Outcome, Seen, Tried};
use crate::moves::{arrived, is_skipped, IDLE};
use crate::trail::{self, Stance, Trail};
use lf2_core::{MemoryVfs, MAX_FRAMES, TYPE_CHARACTER};
use lf2_data::{AssetDb, FileDef, FrameDef};
use lf2_render::TextureCache;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::Path;

#[derive(Default)]
pub struct Totals {
    pub seen: BTreeMap<FrameKey, Seen>,
    pub moves: BTreeMap<MoveKey, Tried>,
    pub trail: Trail,
    pub findings: Findings,
    pub jobs: usize,
    pub probes: usize,
    pub ticks: u64,
    pub pictures: usize,
    pub gpu_pictures: usize,
    pub failed: Vec<String>,
    pub unfinished: Vec<String>,
}

impl Totals {
    pub fn add(&mut self, outcome: Outcome) {
        for (key, seen) in outcome.seen {
            let known = self.seen.entry(key).or_insert_with(|| Seen {
                ticks: 0,
                visible: 0,
                facing: [0; 2],
                first: seen.first.clone(),
            });
            known.ticks += seen.ticks;
            known.visible += seen.visible;
            known.facing[0] += seen.facing[0];
            known.facing[1] += seen.facing[1];
        }
        for (key, tried) in outcome.moves {
            let known = self.moves.entry(key).or_insert(Tried::to(tried.target));
            if let Some(site) = tried.site {
                known.note(site, tried.damage);
            }
        }
        trail::merge(&mut self.trail.stances, outcome.trail.stances);
        trail::merge(&mut self.trail.steps, outcome.trail.steps);
        merge(&mut self.findings, outcome.findings);
        self.jobs += 1;
        self.probes += outcome.probes;
        self.ticks += outcome.ticks;
        self.pictures += outcome.pictures;
        self.unfinished.extend(outcome.unfinished);
        self.gpu_pictures += outcome.gpu_pictures;
    }
}

fn site(site: &Site) -> Value {
    json!({
        "scene": site.scene,
        "script": site.script,
        "tick": site.tick,
        "slot": site.slot,
        "command": site.command,
    })
}

pub fn findings(db: &AssetDb, totals: &Totals) -> Value {
    let row = |(subject, finding): (&crate::check::Subject, &crate::check::Finding)| {
        let name = db
            .file_by_id(subject.file)
            .map_or("", |(_, f)| &f.source_path);
        json!({
            "kind": format!("{:?}", subject.kind),
            "what": subject.kind.describe(),
            "file": subject.file,
            "path": name,
            "frame": subject.frame,
            "other": subject.other,
            "ticks": finding.ticks,
            "worst": finding.worst,
            "lasts": finding.lasts,
            "recurs": finding.recurs,
            "brief": finding.is_brief(),
            "detail": finding.detail,
            "site": site(&finding.site),
        })
    };
    totals.findings.iter().map(row).collect()
}

/// Frames that seen frames lead to, with one of the reasons each.
fn leads(db: &AssetDb, seen: &BTreeMap<FrameKey, Seen>) -> BTreeMap<FrameKey, String> {
    let mut leads = BTreeMap::new();
    for &(id, frame_id) in seen.keys() {
        let Some((_, file)) = db.file_by_id(id) else {
            continue;
        };
        let Some(frame) = file.frames.get(frame_id as usize) else {
            continue;
        };
        let mut lead = |file: u32, target: i64, how: &str| {
            let target = target.unsigned_abs() as u32;
            if target != 0 && target != 999 && target < MAX_FRAMES as u32 {
                let reason = || format!("{id}:{frame_id} {how}");
                leads.entry((file, target)).or_insert_with(reason);
            }
        };
        let own = [
            ("next", frame.next),
            ("hit_a", frame.hit_a as i32),
            ("hit_d", frame.hit_d as i32),
            ("hit_j", frame.hit_j as i32),
            ("hit_Fa", frame.hit_fa as i32),
            ("hit_Ua", frame.hit_ua as i32),
            ("hit_Da", frame.hit_da as i32),
            ("hit_Fj", frame.hit_fj as i32),
            ("hit_Uj", frame.hit_uj as i32),
            ("hit_Dj", frame.hit_dj as i32),
            ("hit_ja", frame.hit_ja as i32),
        ];
        for (how, target) in own {
            // Projectiles use hit_a, hit_j and hit_Fa as numbers, not as frames.
            if file.obj_type == TYPE_CHARACTER || matches!(how, "next" | "hit_d") {
                lead(id, i64::from(target), how);
            }
        }
        if frame.cpoint.kind == 1 {
            let grips = [
                ("aaction", frame.cpoint.aaction),
                ("jaction", frame.cpoint.jaction),
                ("taction", frame.cpoint.taction),
            ];
            for (how, target) in grips {
                lead(id, i64::from(target), how);
            }
        }
        for itr in frame.itrs(&file.frames) {
            if matches!(itr.kind, 1 | 3) {
                lead(id, i64::from(itr.catching_act_1), "catchingact");
                lead(id, i64::from(itr.catching_act_2), "catchingact");
            }
        }
        if frame.opoint.kind != 0 {
            lead(frame.opoint.oid, i64::from(frame.opoint.action), "opoint");
        }
    }
    leads
}

fn defined(file: &FileDef) -> impl Iterator<Item = u32> + '_ {
    (0..MAX_FRAMES as u32).filter(|&frame| file.frames.is_present(frame as i32))
}

pub fn coverage(db: &AssetDb, totals: &Totals) -> Value {
    let leads = leads(db, &totals.seen);
    let mut files = Vec::new();
    for file in &db.files {
        let is_seen = |frame: &u32| totals.seen.contains_key(&(file.id, *frame));
        let all: Vec<u32> = defined(file).collect();
        let missing: Vec<u32> = all
            .iter()
            .copied()
            .filter(|frame| !is_seen(frame))
            .collect();
        let open: BTreeMap<String, String> = missing
            .iter()
            .filter_map(|&frame| {
                let lead = leads.get(&(file.id, frame))?;
                let entered = !lead.ends_with(" next");
                let skipped = file.frames.get(frame as usize).is_some_and(is_skipped);
                let note = if entered && skipped {
                    "，当帧就过去"
                } else {
                    ""
                };
                Some((frame.to_string(), format!("{lead}{note}")))
            })
            .collect();
        let one_sided = all.iter().filter(|&&frame| {
            let seen = totals.seen.get(&(file.id, frame));
            seen.is_some_and(|seen| seen.facing.contains(&0))
        });
        files.push(json!({
            "id": file.id,
            "type": file.obj_type,
            "path": file.source_path,
            "name": file.name,
            "defined": all.len(),
            "seen": all.len() - missing.len(),
            "one_sided": one_sided.count(),
            "missing": missing,
            "open": open,
        }));
    }
    files.into()
}

/// Commands no match got to work, unless another command leads to the same frame.
pub fn failed_moves(db: &AssetDb, totals: &Totals) -> Value {
    let is_reached = |id: u32, target: u32| {
        let file = db.file_by_id(id).map(|(_, file)| file);
        let mut seen = totals.seen.range((id, 0)..(id + 1, 0));
        // Everyone stands and jumps, so that says nothing about a command.
        let tells = |frame| frame == target || !IDLE.contains(&frame);
        file.is_some_and(|file| {
            seen.any(|(&(_, frame), _)| tells(frame) && arrived(file, target, frame))
        })
    };
    let failed = totals
        .moves
        .iter()
        .filter(|(_, tried)| tried.site.is_none());
    let row = |((file, frame, name), tried): (&MoveKey, &Tried)| {
        json!({
            "file": file,
            "frame": frame,
            "command": name,
            "target": tried.target,
            "target_seen": is_reached(*file, tried.target),
        })
    };
    failed.map(row).collect()
}

/// What `tools/qa_reach.py` compares the poses of the move sweep with: the poses fighters got into,
/// the frames each of them was followed by and the commands that worked.
pub fn reached(totals: &Totals) -> Value {
    let pose = |at: &Stance| json!([at.file, at.frame, at.hold as u8, u8::from(at.airborne)]);
    let stances = totals.trail.stances.iter();
    let stances: Vec<_> = stances
        .map(|(at, first)| json!({"pose": pose(at), "site": site(first)}))
        .collect();
    let steps = totals.trail.steps.iter();
    let steps: Vec<_> = steps
        .map(|((at, to), first)| json!({"pose": pose(at), "to": [to.0, to.1], "site": site(first)}))
        .collect();
    let moves = totals.moves.iter();
    let moves: Vec<_> = moves
        .filter_map(|((file, frame, name), tried)| {
            let first = tried.site.as_ref()?;
            Some(json!({
                "file": file,
                "frame": frame,
                "command": name,
                "target": tried.target,
                "damage": tried.damage,
                "site": site(first),
            }))
        })
        .collect();
    json!({"poses": stances, "steps": steps, "moves": moves})
}

/// What each frame looks like in short: its object, the pixels of its cell and where they go.
/// Frames with the same text need to be looked at only once.
pub type Looks = BTreeMap<FrameKey, String>;

pub fn looks(db: &AssetDb, vfs: &MemoryVfs, totals: &Totals) -> Looks {
    let mut cache = TextureCache::new();
    let mut look = |file: &FileDef, frame: &FrameDef| {
        let (sheet, cell) = cell_of(file, i64::from(frame.pic))?;
        let texture = cache.load_sprite_texture(vfs, file, sheet)?;
        let texture = cache.get(texture)?;
        let (right, bottom) = (
            (cell.x + cell.w).min(texture.width as i32),
            (cell.y + cell.h).min(texture.height as i32),
        );
        let rows = cell.y..bottom;
        let pixels = rows.flat_map(|y| (cell.x..right).map(move |x| (x as u32, y as u32)));
        // FNV-1a, so that the text stays the same from one toolchain to the next.
        let print = pixels.fold(0xCBF2_9CE4_8422_2325_u64, |hash, (x, y)| {
            (hash ^ u64::from(texture.pixel(x, y))).wrapping_mul(0x0100_0000_01B3)
        });
        let (w, h, x, y) = (cell.w, cell.h, frame.centerx, frame.centery);
        Some(format!("{} {print:016x} {w}x{h} {x},{y}", file.id))
    };
    let seen = totals.seen.keys().filter_map(|&key| {
        let (_, file) = db.file_by_id(key.0)?;
        let frame = file.frames.get(key.1 as usize)?;
        Some((key, look(file, frame)?))
    });
    seen.collect()
}

/// The looks in the `frames.json` of an earlier run that had a clear picture.
pub fn known_looks(path: &Path) -> std::io::Result<HashSet<String>> {
    let frames: Vec<Value> = serde_json::from_slice(&std::fs::read(path)?)?;
    let clear = frames.iter().filter(|row| row["covered"] != true);
    let looks = clear.filter_map(|row| row["look"].as_str());
    Ok(looks.map(str::to_owned).collect())
}

pub fn first_sites(totals: &Totals, looks: &Looks, covered: &BTreeSet<FrameKey>) -> Value {
    let row = |((file, frame), seen): (&FrameKey, &Seen)| {
        json!({
            "file": file,
            "frame": frame,
            "look": looks.get(&(*file, *frame)),
            "covered": covered.contains(&(*file, *frame)),
            "ticks": seen.ticks,
            "visible": seen.visible,
            "right": seen.facing[0],
            "left": seen.facing[1],
            "site": site(&seen.first),
        })
    };
    totals.seen.iter().map(row).collect()
}

pub fn summary(totals: &Totals, seconds: f32) -> Value {
    let mut kinds: BTreeMap<String, usize> = BTreeMap::new();
    let mut lasting = kinds.clone();
    for (subject, finding) in &totals.findings {
        let kind = format!("{:?}", subject.kind);
        if !finding.is_brief() {
            *lasting.entry(kind.clone()).or_default() += 1;
        }
        *kinds.entry(kind).or_default() += 1;
    }
    json!({
        "matches": totals.jobs,
        "probes": totals.probes,
        "ticks": totals.ticks,
        "frames_seen": totals.seen.len(),
        "moves": totals.moves.len(),
        "pictures": totals.pictures,
        "gpu_pictures": totals.gpu_pictures,
        "findings": kinds,
        "lasting": lasting,
        "failed": totals.failed,
        "unfinished": totals.unfinished,
        "seconds": seconds,
    })
}
