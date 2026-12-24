//! Pictures that sit in the wrong place: the image is fine, the point it hangs from is not.
//!
//! The port and the original place sprites by the same rule, so all of this comes from the data.
//! None of it is certain without looking, these are the frames worth looking at.

use crate::bitmap::Visible;
use crate::reach::inputs;
use lf2_core::{
    STATE_ATTACKING, STATE_BURNING, STATE_DASHING, STATE_DEFEND, STATE_FALLING, STATE_JUMPING,
    STATE_ROWING, STATE_RUNNING, STATE_STANDING, STATE_WALKING, TYPE_CHARACTER,
};
use lf2_data::{FileDef, FrameDef};
use lf2_render::sprite::Rect;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::ops::RangeInclusive;

/// How far the same picture may move between two frames that use it.
const SAME_PICTURE: i32 = 15;
/// How far a picture may leap away for a single frame.
const LEAP: i32 = 35;
/// How far feet may be from the ground compared with the other frames of the fighter.
const FEET: i32 = 14;
/// How far a hand or a wound may be from what is visible.
const LOOSE: i32 = 25;
/// Weapons are sent this far away on purpose, to hide them.
const HIDDEN: i32 = 300;
/// Weapon and other attacks in the air, which look like those on the ground otherwise.
const AIR_ATTACKS: [RangeInclusive<u32>; 5] = [30..=34, 40..=44, 52..=54, 80..=84, 90..=94];

/// A frame with something to see, and where it is seen relative to the object's position.
pub struct Shown<'a> {
    pub frame: &'a FrameDef,
    pub cell: Rect,
    pub visible: Visible,
}

impl Shown<'_> {
    fn id(&self) -> u32 {
        u32::from(self.frame.frame_id)
    }

    /// Middle of the picture as seen from the object's position.
    fn middle(&self) -> (i32, i32) {
        let (x, y) = self.visible.middle;
        (x - self.frame.centerx, y - self.frame.centery)
    }

    /// Lowest visible row as seen from the ground the object stands on.
    fn feet(&self) -> i32 {
        self.visible.bounds.y + self.visible.bounds.h - self.frame.centery
    }

    fn loose(&self, x: i32, y: i32) -> i32 {
        distance(self.visible.bounds, x, y)
    }
}

fn distance(rect: Rect, x: i32, y: i32) -> i32 {
    let beyond = |at: i32, start: i32, len: i32| (start - at).max(at - (start + len)).max(0);
    beyond(x, rect.x, rect.w).max(beyond(y, rect.y, rect.h))
}

fn apart(a: (i32, i32), b: (i32, i32)) -> i32 {
    (a.0 - b.0).abs().max((a.1 - b.1).abs())
}

/// A suspicion: what, in which frame, how far off, and the numbers.
pub struct Suspicion {
    pub issue: &'static str,
    pub frame: u32,
    pub off: i32,
    pub detail: Value,
}

/// `shown` holds the frames of one object that show anything, in order.
pub fn check(file: &FileDef, shown: &[Shown]) -> Vec<Suspicion> {
    let mut found = Vec::new();
    outside_cell(shown, &mut found);
    same_picture(shown, &mut found);
    leaps(shown, &mut found);
    if file.obj_type == TYPE_CHARACTER {
        feet(file, shown, &mut found);
        loose_points(shown, &mut found);
    }
    found
}

fn outside_cell(shown: &[Shown], found: &mut Vec<Suspicion>) {
    for s in shown {
        let (x, y) = (s.frame.centerx, s.frame.centery);
        let off = distance(Rect::new(0, 0, s.cell.w, s.cell.h), x, y);
        if off > s.cell.w.max(s.cell.h) / 4 {
            found.push(Suspicion {
                issue: "centre-outside-cell",
                frame: s.id(),
                off,
                detail: json!({"centre": [x, y], "cell": [s.cell.w, s.cell.h]}),
            });
        }
    }
}

/// One picture is used by several frames, and one of them hangs it somewhere else.
fn same_picture(shown: &[Shown], found: &mut Vec<Suspicion>) {
    let mut by_picture: BTreeMap<u32, Vec<&Shown>> = BTreeMap::new();
    for s in shown {
        by_picture.entry(s.frame.pic).or_default().push(s);
    }
    for (pic, users) in by_picture.into_iter().filter(|(_, users)| users.len() >= 3) {
        let centre = |s: &Shown| (s.frame.centerx, s.frame.centery);
        let near = |to: (i32, i32)| users.iter().filter(move |s| apart(centre(s), to) <= 3);
        let usual = users
            .iter()
            .map(|s| centre(s))
            .max_by_key(|&c| near(c).count());
        let usual = usual.expect("not empty");
        if near(usual).count() * 3 < users.len() * 2 {
            continue;
        }
        for s in users
            .iter()
            .filter(|s| apart(centre(s), usual) >= SAME_PICTURE)
        {
            let (x, y) = centre(s);
            found.push(Suspicion {
                issue: "centre-unlike-others",
                frame: s.id(),
                off: apart((x, y), usual),
                detail: json!({"pic": pic, "centre": [x, y], "usual": [usual.0, usual.1]}),
            });
        }
    }
}

/// The picture is somewhere else for one frame only and then back where it was.
fn leaps(shown: &[Shown], found: &mut Vec<Suspicion>) {
    let by_id: BTreeMap<u32, &Shown> = shown.iter().map(|s| (s.id(), s)).collect();
    for before in shown {
        let Some(s) = by_id.get(&before.frame.next.unsigned_abs()) else {
            continue;
        };
        let Some(after) = by_id.get(&s.frame.next.unsigned_abs()) else {
            continue;
        };
        // Turning around changes sides on purpose.
        if s.frame.next < 0 || before.frame.next < 0 || after.id() == s.id() {
            continue;
        }
        let (a, b, c) = (before.middle(), s.middle(), after.middle());
        let off = apart(a, b).min(apart(b, c));
        if off >= LEAP && apart(a, c) * 3 <= off {
            found.push(Suspicion {
                issue: "leap-for-one-frame",
                frame: s.id(),
                off,
                detail: json!({
                    "before": before.id(), "after": after.id(),
                    "middles": [[a.0, a.1], [b.0, b.1], [c.0, c.1]],
                    "centre": [s.frame.centerx, s.frame.centery],
                }),
            });
        }
    }
}

/// Frames that come up in the air: jumps, dashes, falls and everything that follows from them.
fn airborne(file: &FileDef) -> BTreeSet<u32> {
    let leaves_ground = |f: &&FrameDef| {
        let states = [
            STATE_JUMPING,
            STATE_DASHING,
            STATE_ROWING,
            STATE_FALLING,
            STATE_BURNING,
        ];
        let id = u32::from(f.frame_id);
        f.dvy < 0 || states.contains(&f.state) || AIR_ATTACKS.iter().any(|r| r.contains(&id))
    };
    let frames = file.frames.frames.iter();
    let mut seen: BTreeSet<u32> = BTreeSet::new();
    let mut queue: Vec<u32> = frames
        .filter(leaves_ground)
        .map(|f| f.frame_id.into())
        .collect();
    while let Some(id) = queue.pop() {
        if !seen.insert(id) {
            continue;
        }
        if let Some(frame) = file.frames.get(id as usize) {
            let next = std::iter::once(frame.next);
            let targets = next.chain(inputs(file, frame).map(|(_, target)| target));
            queue.extend(targets.map(i32::unsigned_abs).filter(|&t| t != 0));
        }
    }
    seen
}

/// A fighter on the ground that floats above it or sinks in.
fn feet(file: &FileDef, shown: &[Shown], found: &mut Vec<Suspicion>) {
    let airborne = airborne(file);
    let grounded = |s: &&Shown| {
        let states = [
            STATE_STANDING,
            STATE_WALKING,
            STATE_RUNNING,
            STATE_ATTACKING,
            STATE_DEFEND,
        ];
        states.contains(&s.frame.state) && !airborne.contains(&s.id())
    };
    let mut heights: Vec<i32> = shown.iter().filter(grounded).map(Shown::feet).collect();
    heights.sort_unstable();
    let Some(&usual) = heights.get(heights.len() / 2) else {
        return;
    };
    for s in shown.iter().filter(grounded) {
        let off = s.feet() - usual;
        if off.abs() >= FEET {
            found.push(Suspicion {
                issue: "feet-off-the-ground",
                frame: s.id(),
                off: off.abs(),
                detail: json!({
                    "state": s.frame.state, "feet": s.feet(), "usual": usual,
                    "centre": [s.frame.centerx, s.frame.centery],
                }),
            });
        }
    }
}

/// Points on the body that are nowhere near it.
fn loose_points(shown: &[Shown], found: &mut Vec<Suspicion>) {
    for s in shown {
        let (w, b) = (&s.frame.wpoint, &s.frame.bpoint);
        // Speed means that the weapon is thrown right here and flies on by itself.
        let thrown = [w.dvx, w.dvy, w.dvz] != [0; 3];
        let held = (w.kind == 1 && !thrown).then_some(("held-weapon-loose", w.x, w.y));
        let blood = (b.x > 0).then_some(("blood-loose", b.x, b.y));
        for (issue, x, y) in held.into_iter().chain(blood) {
            let off = s.loose(x, y);
            if (LOOSE..HIDDEN).contains(&off) {
                let Rect {
                    x: left,
                    y: top,
                    w,
                    h,
                } = s.visible.bounds;
                found.push(Suspicion {
                    issue,
                    frame: s.id(),
                    off,
                    detail: json!({"point": [x, y], "visible": [left, top, w, h]}),
                });
            }
        }
    }
}
