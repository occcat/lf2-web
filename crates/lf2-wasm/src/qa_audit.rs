//! QA-only world auditor: follows every pool slot across ticks and reports objects parked on
//! undefined frames, sprites without a sheet cell, motionless leftovers, frozen fighters, fighters
//! who go round in circles, out-of-range values and pool pressure. Read-only, compiled out of the
//! shipping build.

use lf2_core::{
    FileIdx, ObjSlot, MAX_FRAMES, MAX_OBJECTS, STATE_RUNNING, STATE_STANDING, STATE_WALKING,
    TYPE_ATTACK, TYPE_CHARACTER,
};
use lf2_data::{AssetDb, FileDef};
use lf2_gameplay::{Object, WorldState};
use lf2_render::get_sprite_rect;
use std::collections::BTreeMap;
use std::fmt::Write as _;

/// An effect resting on one spot, or a fighter showing one frame, for this long is reported.
const PARKED_TICKS: u32 = 300;
/// A fighter who shows no more than [`LOOP_FRAMES`] different frames for this long without standing,
/// walking or running in the meantime is reported as looping. Moves and holds end long before.
const LOOP_TICKS: u32 = 2000;
const LOOP_FRAMES: usize = 4;
/// Effects this far outside the arena should already have been recycled.
const STRAY_MARGIN: i32 = 1000;
/// Origins kept per finding, enough to name the culprits without flooding the report.
const MAX_ORIGINS: usize = 8;
/// First slot the engine hands out to anything that is not a fighter.
const FIRST_FREE_SLOT: usize = 50;
/// Fighters listed from the final scene.
const CAST_LIMIT: usize = 48;
/// Team the stage script gives its enemies.
const STAGE_TEAM: u32 = 5;

/// Where a slot's current occupant came from.
#[derive(Copy, Clone, Debug, Default, Eq, Ord, PartialEq, PartialOrd)]
enum Origin {
    /// On stage at the first audited tick, with no parent there to explain it.
    #[default]
    Fixture,
    /// Created by engine code rather than by an `opoint`.
    Engine,
    /// Spawned by the `opoint` of this `(file id, frame)`.
    Parent(u32, u32),
    /// Took over a slot that held this `(file id, frame)` a tick ago: a transformation, or a slot
    /// reused by engine code within one tick.
    Replaced(u32, u32),
    /// Walked into the reported frame from this frame of its own file.
    Frame(u32),
}

impl Origin {
    fn label(self) -> String {
        match self {
            Self::Fixture => "fixture".into(),
            Self::Engine => "engine".into(),
            Self::Parent(id, frame) => format!("spawn:{id}:{frame}"),
            Self::Replaced(id, frame) => format!("replaced:{id}:{frame}"),
            Self::Frame(frame) => format!("frame:{frame}"),
        }
    }
}

/// The longest time up to now in which a fighter showed no more than [`LOOP_FRAMES`] frames.
#[derive(Copy, Clone, Debug, Default)]
struct Loop {
    /// The frames, and the tick in which each was last seen.
    seen: [(u32, u32); LOOP_FRAMES],
    len: usize,
    since: u32,
}

impl Loop {
    fn starting(tick: u32) -> Self {
        Self {
            since: tick,
            ..Self::default()
        }
    }

    fn show(&mut self, frame: u32, tick: u32) {
        if let Some(entry) = self.seen[..self.len].iter_mut().find(|(f, _)| *f == frame) {
            entry.1 = tick;
            return;
        }
        if self.len < LOOP_FRAMES {
            self.seen[self.len] = (frame, tick);
            self.len += 1;
            return;
        }
        // One too many: the time starts after the frame that has been away the longest.
        let oldest = self.seen.iter_mut().min_by_key(|(_, last)| *last);
        let oldest = oldest.expect("there are frames");
        self.since = oldest.1 + 1;
        *oldest = (frame, tick);
    }

    fn ticks(&self, tick: u32) -> u32 {
        (tick + 1).saturating_sub(self.since)
    }

    fn lowest(&self) -> u32 {
        let frames = self.seen[..self.len].iter().map(|&(frame, _)| frame);
        frames.min().unwrap_or_default()
    }
}

#[derive(Copy, Clone, Debug, Default)]
struct Track {
    live: bool,
    file: Option<FileIdx>,
    frame: u32,
    frame_since: u32,
    came_from: Option<u32>,
    pos: (i32, i32, i32),
    still_since: u32,
    origin: Origin,
    hp: i32,
    round: Loop,
}

/// One kind of finding, summed over all objects that showed it.
#[derive(Clone, Debug, Default)]
struct Tally {
    kind: u32,
    detail: i64,
    objects: u32,
    ticks: u64,
    shadow_ticks: u64,
    longest: u32,
    first_tick: u32,
    origins: BTreeMap<Origin, u32>,
}

impl Tally {
    fn add(&mut self, kind: u32, tick: u32, dwell: u32, fresh: bool, origin: Origin) {
        self.kind = kind;
        if self.ticks == 0 {
            self.first_tick = tick;
        }
        self.ticks += 1;
        self.longest = self.longest.max(dwell);
        if fresh {
            self.objects += 1;
            if self.origins.len() < MAX_ORIGINS || self.origins.contains_key(&origin) {
                *self.origins.entry(origin).or_default() += 1;
            }
        }
    }
}

#[derive(Clone, Debug, Default)]
struct Extreme {
    value: i64,
    ticks: u64,
    first_tick: u32,
}

type FrameKey = (u32, u32);

/// Accumulates one match. Create it with [`QaAudit::begin`] and feed it once per tick.
#[derive(Clone, Debug, Default)]
pub struct QaAudit {
    enabled: bool,
    ticks: u32,
    peak: usize,
    peak_tick: u32,
    saturated_ticks: u32,
    tracks: Vec<Track>,
    missing: BTreeMap<FrameKey, Tally>,
    unmapped: BTreeMap<FrameKey, Tally>,
    parked: BTreeMap<FrameKey, Tally>,
    frozen: BTreeMap<FrameKey, Tally>,
    looping: BTreeMap<FrameKey, Tally>,
    values: BTreeMap<(u32, &'static str), Extreme>,
}

fn is_effect(file: &FileDef) -> bool {
    file.obj_type == TYPE_ATTACK
}

fn position(obj: &Object) -> (i32, i32, i32) {
    (obj.x, obj.y, obj.z)
}

impl QaAudit {
    /// Starts a fresh report. The arena is usually rebuilt before the next tick, so nothing is
    /// tracked yet: whatever the first tick shows counts as the fixture.
    pub fn begin() -> Self {
        Self {
            enabled: true,
            tracks: vec![Track::default(); MAX_OBJECTS],
            ..Self::default()
        }
    }

    /// Names the frame whose `opoint` explains a new object. Children appear after their parent
    /// acted, so both the parent's current frame and the one it showed a tick ago are candidates.
    fn parent_of(&self, world: &WorldState, db: &AssetDb, child: usize) -> Origin {
        let newborn = &world.pool.slots[child];
        let Some(id) = db.file(newborn.file_idx).map(|f| f.id) else {
            return Origin::Engine;
        };
        for slot in 0..MAX_OBJECTS {
            if slot == child || !(world.pool.exists[slot] || self.tracks[slot].live) {
                continue;
            }
            let now = &world.pool.slots[slot];
            let before = self.tracks[slot];
            for (file_idx, frame) in [
                (Some(now.file_idx), now.frame_id1),
                (before.file, before.frame),
            ] {
                let Some(file) = file_idx.and_then(|idx| db.file(idx)) else {
                    continue;
                };
                let spawns = file.frames.get(frame as usize).is_some_and(|f| {
                    f.opoint.kind > 0
                        && f.opoint.oid == id
                        && (f.opoint.action == newborn.frame_id1
                            || f.opoint.action == newborn.frame_id4)
                });
                if spawns {
                    return Origin::Parent(file.id, frame);
                }
            }
        }
        let before = self.tracks[child];
        match before.file.and_then(|idx| db.file(idx)) {
            Some(file) if before.live => Origin::Replaced(file.id, before.frame),
            _ => Origin::Engine,
        }
    }

    fn note(&mut self, id: u32, field: &'static str, value: i64) {
        let tick = self.ticks;
        let entry = self.values.entry((id, field)).or_insert(Extreme {
            value,
            ticks: 0,
            first_tick: tick,
        });
        entry.ticks += 1;
        if value.unsigned_abs() > entry.value.unsigned_abs() {
            entry.value = value;
        }
    }

    fn check_values(&mut self, world: &WorldState, file: &FileDef, obj: &Object) {
        let id = file.id;
        let coordinates = [
            obj.x_position,
            obj.y_position,
            obj.z_position,
            obj.x_velocity,
            obj.y_velocity,
            obj.z_velocity,
        ];
        if coordinates.iter().any(|v| !v.is_finite()) {
            self.note(id, "not-finite", 1);
        }
        if obj.x < -STRAY_MARGIN || obj.x > world.bg_width + STRAY_MARGIN {
            self.note(id, "x-stray", i64::from(obj.x));
        }
        if file.obj_type != TYPE_CHARACTER {
            return;
        }
        if obj.max_hp > 0 && obj.hp > obj.max_hp {
            self.note(
                id,
                "hp-above-max",
                i64::from(obj.hp) - i64::from(obj.max_hp),
            );
        }
        if obj.hp > obj.dark_hp && obj.hp > 0 {
            self.note(
                id,
                "hp-above-dark",
                i64::from(obj.hp) - i64::from(obj.dark_hp),
            );
        }
        if !(0..=500).contains(&obj.mp) {
            self.note(id, "mp-range", i64::from(obj.mp));
        }
        if obj.y > 0 {
            self.note(id, "below-ground", i64::from(obj.y));
        }
        if obj.z < world.bg_zmin || obj.z > world.bg_zmax {
            self.note(id, "z-outside", i64::from(obj.z));
        }
    }

    /// Records the state left behind by the tick that has just finished.
    pub fn observe(&mut self, world: &WorldState, db: &AssetDb) {
        if !self.enabled || world.battle_paused {
            return;
        }
        self.ticks += 1;
        let tick = self.ticks;
        let live = world.pool.active_count();
        if live > self.peak {
            self.peak = live;
            self.peak_tick = tick;
        }
        if world.pool.find_free_slot(FIRST_FREE_SLOT).is_none() {
            self.saturated_ticks += 1;
        }

        // Resolve parents before any track is overwritten with this tick's frame.
        let births: Vec<(usize, Origin)> = (0..MAX_OBJECTS)
            .filter(|&slot| {
                let track = &self.tracks[slot];
                world.pool.exists[slot]
                    && (!track.live || track.file != Some(world.pool.slots[slot].file_idx))
            })
            .map(|slot| match self.parent_of(world, db, slot) {
                Origin::Engine if tick == 1 => (slot, Origin::Fixture),
                origin => (slot, origin),
            })
            .collect();
        for &(slot, origin) in &births {
            let obj = &world.pool.slots[slot];
            self.tracks[slot] = Track {
                live: true,
                file: Some(obj.file_idx),
                frame: obj.frame_id1,
                frame_since: tick,
                came_from: None,
                pos: position(obj),
                still_since: tick,
                origin,
                hp: obj.hp,
                round: Loop::starting(tick),
            };
        }

        for slot in 0..MAX_OBJECTS {
            if !world.pool.exists[slot] {
                self.tracks[slot].live = false;
                continue;
            }
            let obj = &world.pool.slots[slot];
            let Some(file) = db.file(obj.file_idx) else {
                continue;
            };
            let track = &mut self.tracks[slot];
            if track.frame != obj.frame_id1 {
                track.came_from = Some(track.frame);
                track.frame = obj.frame_id1;
                track.frame_since = tick;
            }
            if track.pos != position(obj) {
                track.pos = position(obj);
                track.still_since = tick;
            }
            let track = *track;
            let dwell = tick - track.frame_since + 1;
            let origin = track.came_from.map_or(track.origin, Origin::Frame);
            let key = (file.id, obj.frame_id1);
            let shadow = world.is_shadow_visible(db, ObjSlot(slot as u16));
            self.check_values(world, file, obj);

            let Some(frame) = file.frames.get(obj.frame_id1 as usize) else {
                if (obj.frame_id1 as usize) < MAX_FRAMES {
                    let tally = self.missing.entry(key).or_default();
                    tally.add(file.obj_type, tick, dwell, dwell == 1, origin);
                    tally.shadow_ticks += u64::from(shadow);
                }
                continue;
            };

            let shown = frame.pic != 999 && WorldState::is_entity_visible(obj.blink_time);
            if shown && get_sprite_rect(file, frame.pic).is_none() {
                let tally = self.unmapped.entry(key).or_default();
                tally.detail = i64::from(frame.pic);
                tally.add(file.obj_type, tick, dwell, dwell == 1, origin);
                tally.shadow_ticks += u64::from(shadow);
            }

            let still = tick - track.still_since + 1;
            if is_effect(file) && still >= PARKED_TICKS {
                let tally = self.parked.entry(key).or_default();
                let fresh = still == PARKED_TICKS;
                tally.add(file.obj_type, tick, still, fresh, track.origin);
                tally.shadow_ticks += u64::from(shadow);
            }
            if file.obj_type == TYPE_CHARACTER && obj.hp > 0 && dwell >= PARKED_TICKS {
                let tally = self.frozen.entry(key).or_default();
                tally.detail = i64::from(frame.state);
                tally.add(file.obj_type, tick, dwell, dwell == PARKED_TICKS, origin);
            }
            if file.obj_type == TYPE_CHARACTER {
                let stays = dwell >= PARKED_TICKS;
                self.watch_loop(slot, file.id, frame.state, stays, obj, origin);
            }
        }
    }

    /// Reports a fighter who goes round a few frames, under the lowest of them. Whoever `stays` on
    /// one frame is `frozen` instead. Whoever keeps being hit is not to blame, and starts over with
    /// every hit.
    fn watch_loop(
        &mut self,
        slot: usize,
        id: u32,
        state: u32,
        stays: bool,
        obj: &Object,
        origin: Origin,
    ) {
        let tick = self.ticks;
        let track = &mut self.tracks[slot];
        let is_hit = obj.hp < track.hp || obj.shaking < 0;
        track.hp = obj.hp;
        let can_act = matches!(state, STATE_STANDING | STATE_WALKING | STATE_RUNNING);
        if obj.hp <= 0 || is_hit || can_act || stays {
            track.round = Loop::starting(tick + 1);
            return;
        }
        track.round.show(obj.frame_id1, tick);
        let round = track.round;
        let ticks = round.ticks(tick);
        if ticks >= LOOP_TICKS {
            let tally = self.looping.entry((id, round.lowest())).or_default();
            tally.detail = i64::from(state);
            tally.add(TYPE_CHARACTER, tick, ticks, ticks == LOOP_TICKS, origin);
        }
    }

    /// Serializes the report. Effects still alive are listed as `residue`.
    pub fn report(&self, world: &WorldState, db: &AssetDb) -> String {
        let mut residue: BTreeMap<FrameKey, (u32, u32)> = BTreeMap::new();
        let (mut fighters, mut items) = (Vec::new(), 0u32);
        for slot in 0..MAX_OBJECTS {
            if !world.pool.exists[slot] {
                continue;
            }
            let obj = &world.pool.slots[slot];
            let Some(file) = db.file(obj.file_idx) else {
                continue;
            };
            if is_effect(file) {
                let entry = residue.entry((file.id, obj.frame_id1)).or_default();
                entry.0 = file.obj_type;
                entry.1 += 1;
            } else if file.obj_type == TYPE_CHARACTER {
                fighters.push(slot);
            } else {
                items += 1;
            }
        }

        // Player 1 and the stage enemies come first, so a crowd of allies cannot hide who holds a phase open.
        fighters.sort_by_key(|&slot| slot != 0 && world.pool.slots[slot].team != STAGE_TEAM);
        let mut cast = String::new();
        for &slot in fighters.iter().take(CAST_LIMIT) {
            let obj = &world.pool.slots[slot];
            if let Some(file) = db.file(obj.file_idx) {
                write_fighter(&mut cast, slot, file, obj);
            }
        }
        let fighters = fighters.len();

        let mut out = String::with_capacity(512);
        let _ = write!(
            out,
            "{{\"ticks\":{},\"peak\":{},\"peakTick\":{},\"saturatedTicks\":{},\"live\":{},\"fighters\":{fighters},\"items\":{items},\"hash\":\"{:016x}\",\"liveHash\":\"{:016x}\"",
            self.ticks,
            self.peak,
            self.peak_tick,
            self.saturated_ticks,
            world.pool.active_count(),
            world.state_hash64(),
            live_hash(world)
        );
        for (name, detail, tallies) in [
            ("missing", None, &self.missing),
            ("unmapped", Some("pic"), &self.unmapped),
            ("parked", None, &self.parked),
            ("frozen", Some("state"), &self.frozen),
            ("looping", Some("state"), &self.looping),
        ] {
            write_tallies(&mut out, name, detail, tallies);
        }
        out.push_str(",\"values\":[");
        for (i, (&(id, field), extreme)) in self.values.iter().enumerate() {
            let _ = write!(
                out,
                "{}{{\"id\":{id},\"field\":\"{field}\",\"extreme\":{},\"ticks\":{},\"firstTick\":{}}}",
                if i > 0 { "," } else { "" },
                extreme.value,
                extreme.ticks,
                extreme.first_tick
            );
        }
        out.push_str("],\"residue\":[");
        for (i, (&(id, frame), &(kind, count))) in residue.iter().enumerate() {
            let _ = write!(
                out,
                "{}{{\"id\":{id},\"frame\":{frame},\"type\":{kind},\"count\":{count}}}",
                if i > 0 { "," } else { "" }
            );
        }
        let _ = write!(out, "],\"cast\":[{cast}]}}");
        out
    }
}

/// State hash that does not depend on what was played before the current match.
///
/// A new match frees the object slots but keeps what is in them, and `state_hash64` covers that. This
/// one leaves the empty slots out, except for a fighter waiting there for a fusion to end. A leftover
/// that did influence the match still shows, because it changed something else.
fn live_hash(world: &WorldState) -> u64 {
    let mut world = world.clone();
    let mut kept = world.pool.exists;
    for slot in 0..MAX_OBJECTS {
        if world.pool.exists[slot] {
            if let Some(partner) = world.pool.slots[slot].hidden_partner() {
                kept[partner] = true;
            }
        }
    }
    for slot in (0..MAX_OBJECTS).filter(|&slot| !kept[slot]) {
        world.pool.slots[slot].reset();
    }
    world.state_hash64()
}

/// Appends one fighter of the final scene. Fallen enemies that still hold a stage phase open have
/// no hp, so the stage harness does not list them; `join`, `reserve` and `blink` explain them.
fn write_fighter(out: &mut String, slot: usize, file: &FileDef, obj: &Object) {
    let state = file
        .frames
        .get(obj.frame_id1 as usize)
        .map_or(-1, |frame| i64::from(frame.state));
    let _ = write!(
        out,
        "{}{{\"slot\":{slot},\"id\":{},\"team\":{},\"hp\":{},\"join\":{},\"reserve\":{},\"frame\":{},\"state\":{state},\"wait\":{},\"shaking\":{},\"blink\":{},\"x\":{},\"y\":{},\"z\":{}}}",
        if out.is_empty() { "" } else { "," },
        file.id,
        obj.team,
        obj.hp,
        obj.join_hp,
        obj.reserve,
        obj.frame_id1,
        obj.wait_counter,
        obj.shaking,
        obj.blink_time,
        obj.x,
        obj.y,
        obj.z
    );
}

fn write_tallies(
    out: &mut String,
    name: &str,
    detail: Option<&str>,
    tallies: &BTreeMap<FrameKey, Tally>,
) {
    let _ = write!(out, ",\"{name}\":[");
    for (i, (&(id, frame), tally)) in tallies.iter().enumerate() {
        let _ = write!(
            out,
            "{}{{\"id\":{id},\"frame\":{frame},\"type\":{}",
            if i > 0 { "," } else { "" },
            tally.kind
        );
        if let Some(field) = detail {
            let _ = write!(out, ",\"{field}\":{}", tally.detail);
        }
        let _ = write!(
            out,
            ",\"objects\":{},\"ticks\":{},\"shadowTicks\":{},\"longest\":{},\"firstTick\":{},\"origins\":{{",
            tally.objects, tally.ticks, tally.shadow_ticks, tally.longest, tally.first_tick
        );
        for (n, (origin, count)) in tally.origins.iter().enumerate() {
            let _ = write!(
                out,
                "{}\"{}\":{count}",
                if n > 0 { "," } else { "" },
                origin.label()
            );
        }
        out.push_str("}}");
    }
    out.push(']');
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_loop_starts_after_the_frame_that_has_been_away_the_longest() {
        let mut round = Loop::starting(1);
        let mut tick = 0;
        let mut show = |round: &mut Loop, frames: &[u32]| {
            for &frame in frames {
                tick += 1;
                round.show(frame, tick);
            }
            round.ticks(tick)
        };
        assert_eq!(show(&mut round, &[5, 6, 5, 7, 8]), 5);
        // A fifth frame: 6 was last seen in tick 2, so four frames fill the time from tick 3 on.
        assert_eq!(show(&mut round, &[9]), 4);
        assert_eq!(round.lowest(), 5);
        assert_eq!(show(&mut round, &[8, 9, 8, 9, 7]), 9);
        // And 5 in tick 3.
        assert_eq!(show(&mut round, &[1]), 9);
        assert_eq!(round.lowest(), 1);
    }
}
