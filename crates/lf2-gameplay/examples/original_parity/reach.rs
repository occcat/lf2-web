//! Which frames of a character play can get to, and how.
//!
//! A scene may put a character on any frame. That says something about play only if a command, grab or
//! hit can put it there too:
//!
//! - No key, `next`, grab or hit may lead to the frame at all.
//! - Only `next` may lead there. Placing a character counts as entering the frame from outside, which
//!   spends its first tick differently (`0x0040D960`).
//!
//! The search is generous: it ignores mana, states and timing. "Never reached" is therefore certain,
//! while a way only means that the data points there.

use lf2_core::{MAX_FRAMES, STATE_RUDOLF_TRANSFORM_COMMIT, STATE_TRANSFORM_BASE};
use lf2_data::{AssetDb, FileDef, FrameDef};
use std::{collections::BTreeSet, fmt::Write, ops::RangeInclusive};

/// Frames the engine sets by itself: standing first, then moving, basic attacks and being hit.
const STANDING: RangeInclusive<usize> = 0..=3;
const ENGINE: &[RangeInclusive<usize>] = &[
    4..=20,
    25..=25,
    30..=30,
    35..=35,
    40..=40,
    45..=45,
    50..=50,
    52..=52,
    55..=55,
    60..=60,
    65..=65,
    70..=70,
    80..=80,
    85..=85,
    90..=90,
    94..=94, // landing in state 100
    100..=102,
    108..=112,
    115..=117,
    130..=130,
    180..=191,
    200..=205,
    210..=231,
];
/// Two more that only some fighters are put on: leaving a shape taken from another, and the fusion.
const RESHAPED: usize = 245;
const FUSED: usize = 290;

/// Ways that let the frame go on instead of entering it from outside.
const NEXT: &str = "next";
const TRANSFORMED: &str = "transformed";

/// How a frame is entered: from which frame, or from outside when `None`, and by what.
type Step = (Option<usize>, &'static str);

pub struct Reach {
    steps: [Option<Step>; MAX_FRAMES],
    /// Entered by something other than `next` and a transformation.
    outside: [bool; MAX_FRAMES],
}

/// The ways out of a frame that its own data names. `next` comes first and costs no key.
fn exits(file: &FileDef, frame: &FrameDef) -> Vec<(i64, &'static str)> {
    let mut exits = vec![
        (i64::from(frame.next), NEXT),
        (i64::from(frame.hit_a), "attack"),
        (i64::from(frame.hit_d), "defend"),
        (i64::from(frame.hit_j), "jump"),
        (i64::from(frame.hit_fa), "defend+forward+attack"),
        (i64::from(frame.hit_ua), "defend+up+attack"),
        (i64::from(frame.hit_da), "defend+down+attack"),
        (i64::from(frame.hit_fj), "defend+forward+jump"),
        (i64::from(frame.hit_uj), "defend+up+jump"),
        (i64::from(frame.hit_dj), "defend+down+jump"),
        (i64::from(frame.hit_ja), "defend+jump+attack"),
    ];
    let hold = &frame.cpoint;
    match hold.kind {
        1 => exits.extend([
            (i64::from(hold.aaction), "hold: attack"),
            (i64::from(hold.taction), "hold: direction+attack"),
            (i64::from(hold.jaction), "hold: jump"),
            (i64::from(hold.daction), "hold: defend"),
        ]),
        2 => exits.extend([
            (i64::from(hold.fronthurtact()), "hit while held"),
            (i64::from(hold.backhurtact()), "hit while held"),
        ]),
        _ => {}
    }
    for itr in frame.itrs(&file.frames) {
        exits.extend([
            (i64::from(itr.catching_act_1), "grab"),
            (i64::from(itr.catching_act_2), "grab"),
        ]);
        if itr.kind == 8 {
            exits.push((i64::from(itr.dvx), "heal"));
        }
    }
    exits
}

/// What other objects do to this one: creating it on a frame, holding it on a frame. They may also
/// turn into it, which leaves them on the frame of the same number.
fn entries(db: &AssetDb, file: &FileDef) -> Vec<(i64, &'static str)> {
    let mut entries = Vec::new();
    for other in &db.files {
        for at in 0..MAX_FRAMES {
            let Some(frame) = other.frames.get(at) else {
                continue;
            };
            if frame.state == STATE_TRANSFORM_BASE + file.id {
                entries.push((at as i64, TRANSFORMED));
            }
            if frame.opoint.kind > 0 && frame.opoint.oid == file.id {
                entries.push((i64::from(frame.opoint.action), "created"));
            }
            if frame.cpoint.kind == 1 {
                entries.push((i64::from(frame.cpoint.vaction), "held"));
            }
            for itr in frame.itrs(&other.frames) {
                entries.push((i64::from(itr.caught_act_1), "grabbed"));
                entries.push((i64::from(itr.caught_act_2), "grabbed"));
            }
        }
    }
    entries
}

impl Reach {
    pub fn of(db: &AssetDb, file: &FileDef) -> Self {
        let mut best = [u32::MAX; MAX_FRAMES];
        let (mut steps, mut outside) = ([None; MAX_FRAMES], [false; MAX_FRAMES]);
        let mut open = BTreeSet::new();
        // The cost keeps the shown way short: keys count, and starting from standing is preferred.
        let mut offer = |open: &mut BTreeSet<_>, to: i64, cost: u32, step: Step| {
            let to = to.unsigned_abs() as usize;
            if to < MAX_FRAMES && file.frames.is_present(to as i32) {
                outside[to] |= step.1 != NEXT && step.1 != TRANSFORMED;
                if cost < best[to] {
                    (best[to], steps[to]) = (cost, Some(step));
                    open.insert((cost, to));
                }
            }
        };
        for frame in STANDING {
            offer(&mut open, frame as i64, 0, (None, "standing"));
        }
        let takes_shapes = file.frames.frames.iter().any(|f| {
            f.state == STATE_RUDOLF_TRANSFORM_COMMIT
                || f.cpoint.kind == 1 && f.cpoint.throwinjury == -1
        });
        let fusion = db.ruleset.firzen_fusion;
        let fused = fusion.is_some_and(|(_, _, id)| id == file.id);
        let special = [takes_shapes.then_some(RESHAPED), fused.then_some(FUSED)];
        for frame in ENGINE
            .iter()
            .cloned()
            .flatten()
            .chain(special.into_iter().flatten())
        {
            offer(&mut open, frame as i64, 1, (None, "engine"));
        }
        for (frame, how) in entries(db, file) {
            if frame != 0 {
                offer(&mut open, frame, 100, (None, how));
            }
        }
        while let Some((cost, at)) = open.pop_first() {
            for (to, how) in exits(file, file.frames.get(at).unwrap()) {
                // 0 means "none" for a command, and standing is reached anyway.
                if to != 0 {
                    let key = u32::from(how != NEXT);
                    offer(&mut open, to, cost + key, (Some(at), how));
                }
            }
        }
        Self { steps, outside }
    }

    /// Why a scene that starts on this frame differs from play, if it does.
    pub fn doubt(&self, frame: usize) -> Option<&'static str> {
        match (self.steps.get(frame)?, self.outside.get(frame)?) {
            (None, _) => Some("never reached"),
            (_, false) => Some("only by next"),
            _ => None,
        }
    }

    /// The shortest way to a frame, `...` standing for the frames that `next` passes through.
    pub fn way(&self, frame: usize) -> Option<String> {
        let mut path = Vec::new();
        let mut at = Some(frame);
        while let Some(frame) = at {
            let (from, how) = (*self.steps.get(frame)?)?;
            path.push((frame, how));
            at = from;
        }
        let (start, how) = path.pop()?;
        let (mut way, mut last) = (format!("{how} {start}"), start);
        let mut skipped = false;
        for (frame, how) in path.into_iter().rev() {
            if how != NEXT {
                if skipped {
                    write!(way, " ... {last}").unwrap();
                }
                write!(way, " -[{how}]-> {frame}").unwrap();
            }
            (skipped, last) = (how == NEXT, frame);
        }
        if skipped {
            write!(way, " ... {last}").unwrap();
        }
        Some(way)
    }
}

/// Prints how to get to each `<object id>:<frame>`, or which frames point to it in vain.
pub fn print(db: &AssetDb, wanted: &[String]) {
    for name in wanted {
        let (id, frame) = name.split_once(':').expect("<object id>:<frame>");
        let (id, frame): (u32, usize) = (id.parse().unwrap(), frame.parse().unwrap());
        let file = db
            .file(db.file_idx_by_id(id).expect("unknown object"))
            .unwrap();
        assert_eq!(file.obj_type, 0, "{name}: only characters are checked");
        let reach = Reach::of(db, file);
        if let Some(way) = reach.way(frame) {
            let doubt = reach.doubt(frame).map(|d| format!(" ({d})"));
            println!("{name}: {way}{}", doubt.unwrap_or_default());
            continue;
        }
        let from: Vec<_> = (0..MAX_FRAMES)
            .filter_map(|at| Some((at, file.frames.get(at)?)))
            .flat_map(|(at, f)| exits(file, f).into_iter().map(move |e| (at, e)))
            .filter(|(_, (to, _))| to.unsigned_abs() as usize == frame)
            .map(|(at, (_, how))| format!("{at} [{how}]"))
            .collect();
        println!("{name}: never reached, pointed to by {from:?}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lf2_core::{Edition, GameMode, MemoryVfs, RANDOM_ROSTER_ID};
    use lf2_data::encrypt_dat;
    use lf2_gameplay::{FrameInput, WorldState};
    use lf2_testkit::dist::DistDir;

    #[test]
    fn a_frame_is_reached_only_if_the_way_starts_in_play() {
        let frame = |id: u32, rest: &str| {
            format!("<frame> {id} f pic: 0 state: 0 wait: 1 {rest} <frame_end>\n")
        };
        let fighter = [
            "<bmp_begin>\nname: Fighter\n<bmp_end>\n".to_owned(),
            frame(0, "next: 1 hit_Ua: 240"),
            frame(1, "next: 0"),
            frame(240, "next: 241"),
            frame(241, "next: 242"),
            frame(242, "next: 999 hit_a: 250"),
            frame(250, "next: 251"),
            frame(251, "next: 999"),
            frame(
                121,
                "next: 0 cpoint: kind: 1 x: 1 y: 1 vaction: 130 taction: -232 cpoint_end:",
            ),
            frame(232, "next: 999"),
            frame(290, "next: 999"),
            frame(260, "next: 261"),
            frame(261, "next: 999"),
        ]
        .concat();
        let shape = "<bmp_begin>\nname: Shape\n<bmp_end>\n\
            <frame> 260 f pic: 0 state: 4001 wait: 1 next: 999 <frame_end>\n";
        let mut vfs = MemoryVfs::new();
        let index = b"<object>\nid: 1 type: 0 file: data\\fighter.dat\n\
            id: 2 type: 0 file: data\\shape.dat\n<object_end>\n";
        vfs.write_file("data/data.txt", index.to_vec());
        vfs.write_file("data/shape.dat", encrypt_dat(shape.as_bytes()));
        vfs.write_file("data/fighter.dat", encrypt_dat(fighter.as_bytes()));
        let db = AssetDb::load_from_vfs(Edition::Vanilla, &vfs, "data/data.txt", None).unwrap();

        let reach = Reach::of(&db, db.file(db.file_idx_by_id(1).unwrap()).unwrap());
        let way = "standing 0 -[defend+up+attack]-> 240 ... 242 -[attack]-> 250 ... 251";
        assert_eq!(reach.way(251).as_deref(), Some(way));
        assert_eq!(reach.doubt(250), None);
        assert_eq!(reach.doubt(251), Some("only by next"));
        // Another object goes on as this one, with the frame of the same number.
        assert_eq!(reach.way(261).as_deref(), Some("transformed 260 ... 261"));
        assert_eq!(reach.doubt(260), Some("only by next"));
        // As in NTSD's object 6: a hold that nothing leads to, and the throw it alone points to.
        assert_eq!(reach.doubt(121), Some("never reached"));
        assert_eq!(reach.doubt(232), Some("never reached"));
        // Only the fighter that a fusion makes is put there by the engine.
        assert_eq!(reach.doubt(290), Some("never reached"));
    }

    /// The search must not call a frame unreachable that a fight gets to.
    #[test]
    #[ignore = "requires dist/"]
    fn brawls_visit_only_frames_that_are_reached() {
        let dist = DistDir::locate();
        std::thread::scope(|scope| {
            for edition in Edition::ALL {
                let dist = &dist;
                scope.spawn(move || {
                    let db = dist.load_edition_db(edition);
                    let roster = db.roster.iter().map(|r| r.id);
                    let ids: Vec<u32> = roster.filter(|&id| id != RANDOM_ROSTER_ID).collect();
                    let mut visited = BTreeSet::new();
                    for four in ids.chunks(4) {
                        let mut world = WorldState::new(edition);
                        world.mode = GameMode::Vs;
                        world.set_background(&db.backgrounds[0], 0);
                        for (slot, &id) in four.iter().enumerate() {
                            let (team, x) = (slot as u32 + 1, 300 + 90 * slot as i32);
                            assert!(world.spawn_fighter(&db, slot, id, team, x, 400, false));
                        }
                        for _ in 0..3000 {
                            world.step_frame(&db, &FrameInput::default());
                            for slot in
                                (0..world.pool.slots.len()).filter(|&s| world.pool.exists[s])
                            {
                                let object = &world.pool.slots[slot];
                                visited.insert((object.file_idx.0, object.frame_id1 as usize));
                            }
                        }
                    }
                    let mut missed = Vec::new();
                    for (index, file) in
                        db.files.iter().enumerate().filter(|(_, f)| f.obj_type == 0)
                    {
                        let reach = Reach::of(&db, file);
                        let frames = visited.iter().filter(|(at, _)| usize::from(*at) == index);
                        let known = frames.filter(|(_, f)| file.frames.is_present(*f as i32));
                        missed.extend(
                            known
                                .filter(|(_, f)| reach.steps[*f].is_none())
                                .map(|(_, f)| (file.id, *f)),
                        );
                    }
                    assert!(missed.is_empty(), "{}: {missed:?}", edition.as_str());
                });
            }
        });
    }
}
