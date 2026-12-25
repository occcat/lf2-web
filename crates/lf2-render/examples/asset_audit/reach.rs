//! Which frames can come up in play, to tell real problems from leftovers in the files.
//!
//! Generous on purpose: whatever the engine picks by itself counts, and so does every input.

use lf2_core::{
    BROKEN_WEAPON_DAT, ETC_DAT, ITR_CATCH, ITR_CATCH_INJURED, MAX_FRAMES, TYPE_ATTACK,
    TYPE_CHARACTER, TYPE_CRIMINAL, TYPE_HEAVY_WEAPON,
};
use lf2_data::{phase_spawns, AssetDb, FileDef, FrameDef};
use std::collections::VecDeque;
use std::ops::RangeInclusive;

/// Frames of a fighter that the engine enters without being told by the data. The rest follows
/// from these, or is left over like the "dash_defend" and "tired" of the standard fighters.
const FIGHTER_FRAMES: [RangeInclusive<u32>; 23] = [
    0..=20,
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
    100..=102,
    108..=108,
    110..=112,
    115..=116,
    180..=206,
    210..=231,
    245..=245,
    290..=290,
];
/// The same for weapons: in the air, in a hand, thrown and on the ground.
const WEAPON_FRAMES: std::ops::Range<u32> = 0..80;
/// The same for projectiles: created, hitting, hit, rebounding, gone and landed.
const PROJECTILE_FRAMES: [u32; 6] = [0, 10, 20, 30, 40, 60];

/// How a frame comes up first.
#[derive(Copy, Clone)]
enum Way {
    Never,
    /// The engine or a stage picks it.
    Chosen,
    /// By a setting of another frame.
    From {
        index: usize,
        frame: u32,
        setting: &'static str,
    },
}

pub struct Reach<'a> {
    db: &'a AssetDb,
    files: Vec<Vec<Way>>,
}

impl<'a> Reach<'a> {
    pub fn new(db: &'a AssetDb) -> Self {
        let mut walk = Walk {
            db,
            files: vec![vec![Way::Never; MAX_FRAMES]; db.files.len()],
            queue: VecDeque::new(),
        };
        let mut choose = |index, frame| walk.enter(index, frame, Way::Chosen);
        for (index, file) in db.files.iter().enumerate() {
            match (file.id, file.obj_type) {
                (ETC_DAT | BROKEN_WEAPON_DAT, _) | (_, TYPE_CRIMINAL) => {
                    (0..MAX_FRAMES as u32).for_each(|f| choose(index, f));
                }
                (_, TYPE_CHARACTER) => {
                    let frames = FIGHTER_FRAMES.into_iter().flatten();
                    frames.for_each(|f| choose(index, f));
                }
                (_, TYPE_ATTACK) => {
                    let frames = PROJECTILE_FRAMES.into_iter();
                    frames.for_each(|f| choose(index, f));
                }
                _ => WEAPON_FRAMES.for_each(|f| choose(index, f)),
            }
        }
        let phases = db.stages.stages.values().flat_map(|stage| &stage.phases);
        for (id, frame) in phases.flat_map(phase_spawns) {
            if let Some(index) = db.file_idx_by_id(id) {
                choose(index.as_usize(), frame);
            }
        }
        while let Some((index, frame)) = walk.queue.pop_front() {
            let file = &db.files[index];
            if let Some(frame) = file.frames.get(frame as usize) {
                walk.follow(index, file, frame);
            }
        }
        let files = walk.files;
        Self { db, files }
    }

    fn way(&self, index: usize, frame: u32) -> Way {
        let way = self.files[index].get(frame as usize);
        way.copied().unwrap_or(Way::Never)
    }

    pub fn contains(&self, index: usize, frame: u32) -> bool {
        !matches!(self.way(index, frame), Way::Never)
    }

    /// One way to get to a frame: `object:frame setting` for each setting that leads there, the
    /// frames in between left out. Starts with a frame the engine picks by itself.
    pub fn route(&self, mut index: usize, mut frame: u32) -> Vec<String> {
        let mut steps = Vec::new();
        while let Way::From {
            index: from,
            frame: before,
            setting,
        } = self.way(index, frame)
        {
            let first = matches!(self.way(from, before), Way::Chosen);
            if first || setting != "next" {
                steps.push(format!("{}:{before} {setting}", self.db.files[from].id));
            }
            (index, frame) = (from, before);
        }
        steps.reverse();
        steps
    }
}

struct Walk<'a> {
    db: &'a AssetDb,
    files: Vec<Vec<Way>>,
    queue: VecDeque<(usize, u32)>,
}

impl Walk<'_> {
    fn enter(&mut self, index: usize, frame: u32, way: Way) {
        if let Some(seen @ Way::Never) = self.files[index].get_mut(frame as usize) {
            *seen = way;
            self.queue.push_back((index, frame));
        }
    }

    fn enter_every(&mut self, wanted: impl Fn(&FileDef) -> bool, frame: u32, way: Way) {
        for index in 0..self.db.files.len() {
            if wanted(&self.db.files[index]) {
                self.enter(index, frame, way);
            }
        }
    }

    fn follow(&mut self, index: usize, file: &FileDef, frame: &FrameDef) {
        let by = |setting| Way::From {
            index,
            frame: frame.frame_id.into(),
            setting,
        };
        self.enter(index, frame.next.unsigned_abs(), by("next"));
        for (setting, target) in inputs(file, frame) {
            self.enter(index, target.unsigned_abs(), by(setting));
        }
        // Another object goes on with the same frame, or stands if it has none of that number.
        let other = frame.state.checked_sub(4000).filter(|id| *id < 1000);
        if let Some(other) = other.and_then(|id| self.db.file_idx_by_id(id)) {
            let other = other.as_usize();
            let same = self.db.files[other]
                .frames
                .is_present(frame.frame_id.into());
            let there = if same { frame.frame_id.into() } else { 0 };
            self.enter(other, there, by("state"));
        }
        let o = &frame.opoint;
        if let Some(spawned) = self.db.file_idx_by_id(o.oid).filter(|_| o.kind > 0) {
            self.enter(spawned.as_usize(), o.action, by("opoint"));
        }
        if frame.wpoint.kind == 1 && is_fighter(file) {
            self.enter_every(is_weapon, frame.wpoint.weaponact, by("weaponact"));
        }
        if frame.cpoint.kind == 1 {
            let c = &frame.cpoint;
            for (setting, target) in [
                ("aaction", c.aaction),
                ("jaction", c.jaction),
                ("daction", c.daction),
                ("taction", c.taction),
            ] {
                self.enter(index, target.unsigned_abs(), by(setting));
            }
            self.enter_every(is_fighter, c.vaction.unsigned_abs(), by("vaction"));
        }
        for attack in frame.itrs(&file.frames) {
            if matches!(attack.kind, ITR_CATCH | ITR_CATCH_INJURED) {
                for target in [attack.catching_act_1, attack.catching_act_2] {
                    self.enter(index, target, by("catchingact"));
                }
                for target in [attack.caught_act_1, attack.caught_act_2] {
                    self.enter_every(is_fighter, target, by("caughtact"));
                }
            }
        }
    }
}

pub fn is_fighter(file: &FileDef) -> bool {
    file.obj_type == TYPE_CHARACTER
}

pub fn is_weapon(file: &FileDef) -> bool {
    !matches!(file.obj_type, TYPE_CHARACTER | TYPE_ATTACK | TYPE_CRIMINAL)
}

pub fn is_heavy(file: &FileDef) -> bool {
    file.obj_type == TYPE_HEAVY_WEAPON
}

/// The `hit_` settings that name a frame. On anything but a fighter most of them mean something
/// else, `hit_d` is where a projectile goes once its life is used up.
pub fn inputs<'a>(
    file: &FileDef,
    frame: &'a FrameDef,
) -> impl Iterator<Item = (&'static str, i32)> + 'a {
    let fighter = is_fighter(file);
    let projectile = file.obj_type == TYPE_ATTACK;
    [
        ("hit_d", frame.hit_d),
        ("hit_a", frame.hit_a),
        ("hit_j", frame.hit_j),
        ("hit_Fa", frame.hit_fa),
        ("hit_Ua", frame.hit_ua),
        ("hit_Da", frame.hit_da),
        ("hit_Fj", frame.hit_fj),
        ("hit_Uj", frame.hit_uj),
        ("hit_Dj", frame.hit_dj),
        ("hit_ja", frame.hit_ja),
    ]
    .into_iter()
    .filter(move |(name, value)| *value != 0 && (fighter || projectile && *name == "hit_d"))
    .map(|(name, value)| (name, value as i32))
}
