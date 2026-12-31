//! Which assets a battle may touch, derived from the loaded data alone.
//!
//! The set starts from the objects a battle begins with and grows until nothing new turns up:
//! `opoint` children, homing opcodes, transform states, fusion results, stage enemies. The rules
//! mirror the spawn and transform sites in `lf2-gameplay`. A file missing here is not an error, it
//! only means its first use decodes lazily.
//!
//! Fighters and weapons count as a whole, because hits and key presses can put them in almost any
//! frame. Projectiles and effects run from the frame they are spawned in, so only the frames that
//! can follow it count. That matters: one object often holds the voices, the music or the effects
//! of the whole roster and a battle uses a few of them.

use crate::asset_db::{id_of, AssetDb};
use crate::dat_loader::{FileDef, FrameDef};
use crate::stage_dat::{PhaseIr, StageCatalog};
use lf2_core::{
    FileIdx, BANDIT_DAT, BROKEN_WEAPON_DAT, ETC_DAT, HUNTER_DAT, ITR_CATCH, ITR_CATCH_INJURED,
    ITR_HEAL, MARK_DAT, STAGE_HERO_IDS, STAGE_META_BANDIT_HUNTER_ID, STAGE_META_HERO_ID,
    STAGE_META_MARK_BANDIT_HUNTER_ID, TYPE_ATTACK, TYPE_CRIMINAL,
};
use std::collections::{BTreeSet, VecDeque};

/// `opoint` kind that puts the new object into the hand of the one spawning it.
const OPOINT_HELD: u32 = 2;

/// What is known about a battle when it is about to start.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PrewarmSeeds {
    /// The objects already placed in the world, with the frame each of them is in.
    pub objects: Vec<(FileIdx, u32)>,
    /// Objects that may join later (battle-mode troops, survival waves) by id, with the frame they
    /// start in.
    pub spawns: Vec<(u32, u32)>,
    /// Stages the battle may run through, in play order.
    pub stages: Vec<u32>,
}

/// Everything a battle may draw or play, in the order it is likely to be needed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PrewarmSet {
    pub files: Vec<FileIdx>,
    /// Sprite sheets by file and position in [`FileDef::sheets`].
    pub sheets: Vec<(FileIdx, usize)>,
    /// Item sound ids (indices into [`AssetDb::sound_paths`]).
    pub sounds: Vec<u32>,
    /// Ids the data refers to but the edition does not ship. For a guest they are what
    /// [`FileDef::id`] would be.
    pub missing_ids: Vec<u32>,
}

impl PrewarmSet {
    pub fn compute(db: &AssetDb, seeds: &PrewarmSeeds) -> Self {
        let mut walk = Walk::new(db);
        for &(idx, frame) in &seeds.objects {
            walk.enter(idx, frame);
        }
        for &(id, frame) in &seeds.spawns {
            walk.add_spawn_id(id, frame);
        }
        let mut scripted = false;
        for &sid in &seeds.stages {
            scripted |= db.lua_stage_ids.contains_key(&sid);
            for phase in db.stages.get(sid).iter().flat_map(|st| &st.phases) {
                for (id, frame) in phase_spawns(phase) {
                    walk.add_spawn_id(id, frame);
                }
            }
        }
        // Hit effects, weapon shards and random weapon drops can show up in any battle.
        // They are those of the edition being played, whoever fights.
        walk.add_id(None, ETC_DAT);
        walk.add_id(None, BROKEN_WEAPON_DAT);
        for file in &db.files {
            if db.ruleset.is_sky_drop_allowed(file.id) {
                walk.add_id(None, file.id);
            }
        }
        walk.close(scripted);
        walk.finish()
    }

    #[inline]
    pub fn contains(&self, idx: FileIdx) -> bool {
        self.files.contains(&idx)
    }
}

/// Stages one battle runs through when it starts at `first`: the rest of its chapter, then the
/// following chapters. Mirrors the stage-clear progression in `WorldState`.
pub fn stage_chain(catalog: &StageCatalog, first: u32) -> Vec<u32> {
    let mut chain = Vec::new();
    let mut next = catalog.get(first).map(|_| first);
    while let Some(sid) = next {
        chain.push(sid);
        next = catalog
            .next_in_chapter(sid)
            .or_else(|| catalog.next_chapter(sid));
    }
    chain
}

/// What a stage phase places, in the form [`PrewarmSeeds::spawns`] takes.
pub fn phase_spawns(phase: &PhaseIr) -> impl Iterator<Item = (u32, u32)> + '_ {
    let enemies = phase.enemies.iter();
    enemies.map(|enemy| (enemy.id, enemy.act.max(0) as u32))
}

/// How much of one file the battle can reach.
#[derive(Clone, Default)]
struct Reach {
    file: bool,
    /// All frames. They may be shown with a picture offset, so every sheet counts as well.
    whole: bool,
    /// By position in [`crate::SparseFrameTable::frames`].
    frames: Vec<bool>,
}

struct Walk<'a> {
    db: &'a AssetDb,
    reach: Vec<Reach>,
    /// Frames still to look at, by position in the frame table of their file.
    queue: VecDeque<(FileIdx, usize)>,
    files: Vec<FileIdx>,
    missing: BTreeSet<u32>,
}

impl<'a> Walk<'a> {
    fn new(db: &'a AssetDb) -> Self {
        Self {
            db,
            reach: vec![Reach::default(); db.files.len()],
            queue: VecDeque::new(),
            files: Vec::new(),
            missing: BTreeSet::new(),
        }
    }

    /// Marks a file as used without saying which of its frames are.
    fn touch(&mut self, idx: FileIdx) -> Option<&'a FileDef> {
        let file = self.db.file(idx)?;
        let reach = self.reach.get_mut(idx.as_usize())?;
        if !std::mem::replace(&mut reach.file, true) {
            reach.frames = vec![false; file.frames.frames.len()];
            self.files.push(idx);
            self.visit_file(idx, file);
        }
        Some(file)
    }

    fn add_file(&mut self, idx: FileIdx) {
        let Some(file) = self.touch(idx) else {
            return;
        };
        if !std::mem::replace(&mut self.reach[idx.as_usize()].whole, true) {
            (0..file.frames.frames.len()).for_each(|dense| self.add_frame(idx, dense));
        }
    }

    /// Adds an object that starts in `frame`, or the whole file if it cannot be told where it goes
    /// from there.
    fn enter(&mut self, idx: FileIdx, frame: u32) {
        let Some(file) = self.touch(idx) else {
            return;
        };
        let runs_by_itself = matches!(file.obj_type, TYPE_ATTACK | TYPE_CRIMINAL);
        if !runs_by_itself || self.db.lua_entity_ids.contains_key(&file.id) {
            self.add_file(idx);
        } else if let Some(&dense) = file.frames.lut.get(frame as usize) {
            // In the air, an undefined frame gives way to this one.
            let blank = file.frames.is_blank(frame as usize);
            let dense = if blank { file.frames.lut[212] } else { dense };
            self.add_frame(idx, usize::from(dense));
        }
    }

    /// Undefined frames are out of range here and add nothing.
    fn add_frame(&mut self, idx: FileIdx, dense: usize) {
        if let Some(seen) = self.reach[idx.as_usize()].frames.get_mut(dense) {
            if !std::mem::replace(seen, true) {
                self.queue.push_back((idx, dense));
            }
        }
    }

    /// The object that the edition being played or a guest calls `id`.
    fn look_up(&mut self, guest: Option<u8>, id: u32) -> Option<FileIdx> {
        let found = self.db.file_idx_in(guest, id);
        if found.is_none() {
            self.missing.insert(id_of(guest, id).unwrap_or(id));
        }
        found
    }

    fn enter_id(&mut self, guest: Option<u8>, id: u32, frame: u32) {
        if let Some(idx) = self.look_up(guest, id) {
            self.enter(idx, frame);
        }
    }

    fn add_id(&mut self, guest: Option<u8>, id: u32) {
        if let Some(idx) = self.look_up(guest, id) {
            self.add_file(idx);
        }
    }

    /// Adds a stage spawn id, expanding the meta ids that pick a unit at random.
    fn add_spawn_id(&mut self, id: u32, frame: u32) {
        match id {
            STAGE_META_HERO_ID => {
                let heroes = STAGE_HERO_IDS.iter();
                heroes.for_each(|&hero| self.add_id(None, hero));
            }
            STAGE_META_BANDIT_HUNTER_ID | STAGE_META_MARK_BANDIT_HUNTER_ID => {
                self.add_id(None, BANDIT_DAT);
                self.add_id(None, HUNTER_DAT);
                if id == STAGE_META_MARK_BANDIT_HUNTER_ID {
                    self.add_id(None, MARK_DAT);
                }
            }
            _ => {
                // `act` only applies to fighters and hostages, see `StageRuntime::spawn_unit`.
                let file = self.db.file_by_id(id);
                let projectile = file.is_some_and(|(_, file)| file.obj_type == TYPE_ATTACK);
                self.enter_id(None, id, if projectile { 0 } else { frame });
            }
        }
    }

    fn close(&mut self, mut scripted: bool) {
        let mut scripts_added = false;
        loop {
            while let Some((idx, dense)) = self.queue.pop_front() {
                if let Some(file) = self.db.file(idx) {
                    self.visit_frame(idx, file, &file.frames.frames[dense]);
                }
            }
            self.add_fusions();
            // Scripts spawn by name at run time, so any of them may bring in any other.
            let lua = &self.db.lua_entity_ids;
            scripted |= !lua.is_empty() && lua.keys().any(|&id| self.has_id(None, id));
            if scripted && !scripts_added {
                scripts_added = true;
                let ids: BTreeSet<u32> = lua.keys().copied().collect();
                ids.into_iter().for_each(|id| self.add_id(None, id));
            }
            if self.queue.is_empty() {
                break;
            }
        }
    }

    /// Objects that come with the file, whatever frame it is in.
    fn visit_file(&mut self, idx: FileIdx, file: &FileDef) {
        if let Some(traits) = self.db.traits.get(idx.as_usize()) {
            if let Some((id, _)) = traits.energy_convert.converts_energy_balls_to {
                self.add_id(file.guest, id);
            }
            if let Some(debris) = &traits.shatter_debris {
                self.add_id(file.guest, debris.debris_file_id);
            }
            if let Some(id) = traits.transform_policy.revert_on_round_end_to {
                self.add_id(file.guest, id);
            }
        }
    }

    fn visit_frame(&mut self, idx: FileIdx, file: &FileDef, frame: &FrameDef) {
        if let Some(id) = frame.opoint_id() {
            if frame.opoint.kind == OPOINT_HELD {
                // Its frames are picked by whoever holds it, see `weaponact`.
                self.add_id(file.guest, id);
            } else {
                self.enter_id(file.guest, id, frame.opoint.action);
            }
        }
        let by_rule = frame.ids_by_rule(file.obj_type);
        by_rule.for_each(|id| self.add_id(file.guest, id));
        if !self.reach[idx.as_usize()].whole {
            following_frames(file, frame, |next| self.enter(idx, next));
        }
    }

    /// A fusion result can only appear once both partners are around.
    fn add_fusions(&mut self) {
        let db = self.db;
        let guests = db.guests.iter().enumerate();
        let guests = guests.map(|(n, ruleset)| (Some(n as u8), ruleset));
        for (guest, ruleset) in [(None, &db.ruleset)].into_iter().chain(guests) {
            if let Some((a, b, result)) = ruleset.firzen_fusion {
                if self.has_id(guest, a) && self.has_id(guest, b) {
                    self.add_id(guest, result);
                }
            }
        }
    }

    fn has_id(&self, guest: Option<u8>, id: u32) -> bool {
        self.db
            .file_idx_in(guest, id)
            .and_then(|idx| self.reach.get(idx.as_usize()))
            .is_some_and(|reach| reach.file)
    }

    fn finish(self) -> PrewarmSet {
        let mut sheets = Vec::new();
        let mut sounds = Vec::new();
        let mut heard = BTreeSet::new();
        let mut hear = |id: i32| {
            if let Ok(sid) = u32::try_from(id) {
                if (sid as usize) < self.db.sound_paths.len() && heard.insert(sid) {
                    sounds.push(sid);
                }
            }
        };
        for &idx in &self.files {
            let Some(file) = self.db.file(idx) else {
                continue;
            };
            let reach = &self.reach[idx.as_usize()];
            let frames = || {
                let all = file.frames.frames.iter().zip(&reach.frames);
                all.filter(|(_, &seen)| seen).map(|(frame, _)| frame)
            };
            hear(file.weapon_hit_sound_id);
            hear(file.weapon_drop_sound_id);
            hear(file.weapon_broken_sound_id);
            frames().for_each(|frame| hear(frame.sound_id));
            let shown: BTreeSet<usize> = if reach.whole {
                (0..file.sheets.len()).collect()
            } else {
                frames().filter_map(|f| sheet_of(file, f.pic)).collect()
            };
            sheets.extend(shown.into_iter().map(|sheet| (idx, sheet)));
        }
        PrewarmSet {
            files: self.files,
            sheets,
            sounds,
            missing_ids: self.missing.into_iter().collect(),
        }
    }
}

/// Reports the frames a projectile or an effect in `frame` can get to by itself or by touching
/// something. Mirrors the frame changes in `lf2-gameplay` for these object types.
fn following_frames(file: &FileDef, frame: &FrameDef, mut enter: impl FnMut(u32)) {
    match frame.next.unsigned_abs() {
        0 => {}
        999 => enter(0),
        next => enter(next),
    }
    // Taken when its life runs out or it cannot pay for the frame.
    if frame.hit_d > 0 {
        enter(frame.hit_d);
    }
    for body in frame.bdys(&file.frames) {
        [20, 30, 40].into_iter().for_each(&mut enter);
        // A hostage continues where its body says once it is freed.
        if file.obj_type == TYPE_CRIMINAL && body.kind > 1000 {
            enter(0);
            enter(body.kind - 1000);
        }
    }
    for attack in frame.itrs(&file.frames) {
        match frame.state {
            1002 => (0..16).for_each(&mut enter),
            3000 => enter(10),
            3005 | 3006 => enter(20),
            _ => {}
        }
        match attack.kind {
            ITR_HEAL if attack.dvx >= 0 => enter(attack.dvx as u32),
            ITR_CATCH | ITR_CATCH_INJURED => enter(attack.catching_act_1),
            _ => {}
        }
    }
    // Whoever it holds may break free.
    if frame.cpoint.kind == 1 {
        enter(0);
    }
    match frame.hit_fa {
        2 => [1, 3, 5].into_iter().for_each(enter),
        4 | 7 => enter(60),
        14 => {
            let at = u32::from(frame.frame_id);
            enter(at + 50);
            enter(at.wrapping_sub(50));
        }
        _ => {}
    }
}

/// The sheet that holds picture `pic`, the first one as in the renderer.
fn sheet_of(file: &FileDef, pic: u32) -> Option<usize> {
    let pic = i64::from(pic);
    file.sheets.iter().position(|sheet| {
        let cells = i64::from(sheet.row) * i64::from(sheet.col);
        let start = i64::from(sheet.start_idx);
        (start..start + cells).contains(&pic)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dat_loader::FrameDef;
    use crate::ruleset::EditionRuleset;
    use crate::stage_dat::{EnemySpawnIr, StageIr};
    use lf2_core::{
        Edition, BAT_CHASE_DAT, FIREN_DAT, FIRZEN_DAT, FREEZE_BALL_DAT, FREEZE_DAT, LOUISE_EX_DAT,
        LOUIS_ARMOUR_DAT, LOUIS_DAT, LOUIS_WRISTER_DAT, TYPE_CHARACTER,
    };

    const OBJECT: u32 = 3;

    fn add(db: &mut AssetDb, id: u32, obj_type: u32, frames: Vec<FrameDef>) -> FileIdx {
        add_of(db, None, id, obj_type, frames)
    }

    fn add_of(
        db: &mut AssetDb,
        guest: Option<u8>,
        id: u32,
        obj_type: u32,
        frames: Vec<FrameDef>,
    ) -> FileIdx {
        let mut file = FileDef::new(id, obj_type);
        (file.guest, file.id) = (guest, id_of(guest, id).unwrap());
        for (n, mut frame) in frames.into_iter().enumerate() {
            frame.frame_id = n as u16;
            file.frames.lut[n] = n as u16;
            file.frames.frames.push(frame);
        }
        let idx = FileIdx(db.files.len() as u16);
        let ruleset = guest.map_or(db.ruleset, |guest| db.guests[usize::from(guest)]);
        db.traits.push(ruleset.derive_traits(&file));
        db.file_id_map.insert(file.id, idx);
        db.files.push(file);
        idx
    }

    fn spawns(oid: u32) -> FrameDef {
        let mut frame = FrameDef::default();
        frame.opoint.kind = 1;
        frame.opoint.oid = oid;
        frame
    }

    fn state(state: u32) -> FrameDef {
        FrameDef {
            state,
            ..Default::default()
        }
    }

    fn opcode(hit_fa: u32) -> FrameDef {
        FrameDef {
            hit_fa,
            ..Default::default()
        }
    }

    fn ids(db: &AssetDb, set: &PrewarmSet) -> BTreeSet<u32> {
        let ids = set.files.iter().map(|&i| db.file(i).unwrap().id);
        ids.collect()
    }

    fn from_file(db: &AssetDb, idx: FileIdx) -> PrewarmSet {
        let seeds = PrewarmSeeds {
            objects: vec![(idx, 0)],
            ..Default::default()
        };
        PrewarmSet::compute(db, &seeds)
    }

    #[test]
    fn opoints_are_followed_transitively_and_cycles_end() {
        let mut db = AssetDb::empty(Edition::Vanilla);
        let hero = add(&mut db, 1, TYPE_CHARACTER, vec![spawns(300)]);
        add(&mut db, 300, OBJECT, vec![spawns(301)]);
        add(&mut db, 301, OBJECT, vec![spawns(302), spawns(300)]);
        add(&mut db, 302, OBJECT, vec![spawns(302)]);
        add(&mut db, 303, OBJECT, vec![spawns(1)]);
        let set = from_file(&db, hero);
        assert_eq!(ids(&db, &set), BTreeSet::from([1, 300, 301, 302]));
        assert_eq!(set.files[0], hero, "the chosen fighter comes first");
    }

    #[test]
    fn missing_references_are_reported_and_skipped() {
        let mut db = AssetDb::empty(Edition::Vanilla);
        let hero = add(&mut db, 1, TYPE_CHARACTER, vec![spawns(777), state(8888)]);
        let set = from_file(&db, hero);
        assert_eq!(ids(&db, &set), BTreeSet::from([1]));
        assert!(set.missing_ids.contains(&777) && set.missing_ids.contains(&888));
        // An index beyond the file table is ignored too.
        assert!(from_file(&db, FileIdx(99)).files.is_empty());
    }

    #[test]
    fn an_opoint_needs_both_a_kind_and_an_id() {
        let mut db = AssetDb::empty(Edition::Vanilla);
        let mut inert = spawns(300);
        inert.opoint.kind = 0;
        let hero = add(&mut db, 1, TYPE_CHARACTER, vec![inert]);
        add(&mut db, 300, OBJECT, vec![]);
        assert_eq!(ids(&db, &from_file(&db, hero)), BTreeSet::from([1]));
    }

    #[test]
    fn transform_states_add_their_targets() {
        let mut db = AssetDb::empty(Edition::Vanilla);
        let frames = vec![state(4060), state(8061), state(9995), state(9996)];
        let hero = add(&mut db, 1, TYPE_CHARACTER, frames);
        for id in [60, 61, LOUIS_DAT, LOUISE_EX_DAT] {
            add(&mut db, id, TYPE_CHARACTER, vec![]);
        }
        add(&mut db, LOUIS_ARMOUR_DAT, OBJECT, vec![]);
        add(&mut db, LOUIS_WRISTER_DAT, OBJECT, vec![]);
        let want = [
            1,
            60,
            61,
            LOUISE_EX_DAT,
            LOUIS_DAT,
            LOUIS_ARMOUR_DAT,
            LOUIS_WRISTER_DAT,
        ];
        assert_eq!(ids(&db, &from_file(&db, hero)), BTreeSet::from(want));
    }

    #[test]
    fn homing_opcodes_count_for_objects_but_not_for_characters() {
        let mut db = AssetDb::empty(Edition::Vanilla);
        let hero = add(&mut db, 1, TYPE_CHARACTER, vec![opcode(8)]);
        let ball = add(&mut db, 300, OBJECT, vec![opcode(8)]);
        add(&mut db, BAT_CHASE_DAT, OBJECT, vec![]);
        assert_eq!(ids(&db, &from_file(&db, hero)), BTreeSet::from([1]));
        let want = BTreeSet::from([300, BAT_CHASE_DAT]);
        assert_eq!(ids(&db, &from_file(&db, ball)), want);
    }

    #[test]
    fn fusion_needs_both_partners() {
        let mut db = AssetDb::empty(Edition::Vanilla);
        let firen = add(&mut db, FIREN_DAT, TYPE_CHARACTER, vec![]);
        let freeze = add(&mut db, FREEZE_DAT, TYPE_CHARACTER, vec![]);
        add(&mut db, FIRZEN_DAT, TYPE_CHARACTER, vec![spawns(300)]);
        add(&mut db, 300, OBJECT, vec![]);
        add(&mut db, FREEZE_BALL_DAT, OBJECT, vec![]);
        assert!(!ids(&db, &from_file(&db, firen)).contains(&FIRZEN_DAT));
        let seeds = PrewarmSeeds {
            objects: vec![(firen, 0), (freeze, 0)],
            ..Default::default()
        };
        let both = ids(&db, &PrewarmSet::compute(&db, &seeds));
        assert!(both.contains(&FIRZEN_DAT) && both.contains(&300));
    }

    #[test]
    fn a_guest_brings_what_its_own_edition_says() {
        let mut db = AssetDb::empty(Edition::Ntsd);
        db.guests = vec![EditionRuleset::for_edition(Edition::Kate3)];
        let guest = Some(0);
        let (fire, ice, both) = db.guests[0].firzen_fusion.unwrap();
        for id in [LOUIS_DAT, LOUISE_EX_DAT, fire, ice, both] {
            add(&mut db, id, TYPE_CHARACTER, vec![]);
        }
        for id in [300, BAT_CHASE_DAT, ETC_DAT, BROKEN_WEAPON_DAT] {
            add(&mut db, id, OBJECT, vec![]);
            add_of(&mut db, guest, id, OBJECT, vec![opcode(8)]);
        }
        add_of(&mut db, guest, LOUIS_DAT, TYPE_CHARACTER, vec![]);
        let louis = add_of(&mut db, guest, LOUISE_EX_DAT, TYPE_CHARACTER, vec![]);
        let frames = vec![spawns(300), spawns(777), state(8000 + LOUIS_DAT)];
        let hero = add_of(&mut db, guest, 1, TYPE_CHARACTER, frames);
        let [fire, ice, _] =
            [fire, ice, both].map(|id| add_of(&mut db, guest, id, TYPE_CHARACTER, vec![]));

        // Whoever fights, hits and broken weapons look as in the edition being played.
        let with_effects = |ids: &[u32]| {
            let ids = ids.iter().map(|id| lf2_core::GUEST_ID_SPAN + id);
            ids.chain([ETC_DAT, BROKEN_WEAPON_DAT])
                .collect::<BTreeSet<u32>>()
        };
        let set = from_file(&db, hero);
        let want = with_effects(&[1, 300, BAT_CHASE_DAT, LOUIS_DAT]);
        assert_eq!(ids(&db, &set), want);
        assert_eq!(set.missing_ids, [100_777]);
        // NTSD does not turn anybody back into Louis and fuses nobody.
        let want = with_effects(&[LOUIS_DAT, LOUISE_EX_DAT]);
        assert_eq!(ids(&db, &from_file(&db, louis)), want);
        let seeds = PrewarmSeeds {
            objects: vec![(fire, 0), (ice, 0)],
            ..Default::default()
        };
        let set = PrewarmSet::compute(&db, &seeds);
        assert!(ids(&db, &set).contains(&(lf2_core::GUEST_ID_SPAN + both)));
    }

    #[test]
    fn effects_and_droppable_weapons_are_always_included() {
        for (edition, milk) in [(Edition::Vanilla, true), (Edition::Ntsd, false)] {
            let mut db = AssetDb::empty(edition);
            for id in [100, lf2_core::MILK_DAT, 200, ETC_DAT, BROKEN_WEAPON_DAT] {
                add(&mut db, id, 1, vec![]);
            }
            let got = ids(&db, &PrewarmSet::compute(&db, &PrewarmSeeds::default()));
            assert!(got.contains(&100) && got.contains(&ETC_DAT));
            assert!(got.contains(&BROKEN_WEAPON_DAT) && !got.contains(&200));
            assert_eq!(got.contains(&lf2_core::MILK_DAT), milk, "{edition:?}");
        }
    }

    fn stage(id: u32, phases: &[&[u32]]) -> StageIr {
        let enemy = |&id: &u32| EnemySpawnIr {
            id,
            ..Default::default()
        };
        let phase = |enemies: &&[u32]| PhaseIr {
            enemies: enemies.iter().map(enemy).collect(),
            ..Default::default()
        };
        StageIr {
            id,
            phases: phases.iter().map(phase).collect(),
            ..Default::default()
        }
    }

    #[test]
    fn stage_enemies_of_every_phase_and_meta_ids_are_expanded() {
        let mut db = AssetDb::empty(Edition::Vanilla);
        for id in (1..=11).chain([30, 31, 32, 33]) {
            add(&mut db, id, TYPE_CHARACTER, vec![]);
        }
        let seeds = |sid| PrewarmSeeds {
            stages: vec![sid],
            ..Default::default()
        };
        db.stages.stages.insert(0, stage(0, &[&[33], &[3000]]));
        db.stages.stages.insert(1, stage(1, &[&[3001]]));
        db.stages.stages.insert(2, stage(2, &[&[1000]]));
        let got = |sid| ids(&db, &PrewarmSet::compute(&db, &seeds(sid)));
        assert_eq!(got(0), BTreeSet::from([30, 31, 33]));
        assert_eq!(got(1), BTreeSet::from([30, 31, 32]));
        assert_eq!(got(2), BTreeSet::from(STAGE_HERO_IDS));
        assert_eq!(got(9), BTreeSet::new(), "an unknown stage adds nothing");
    }

    /// Changes to single frames, by frame number.
    type Edits<'a> = &'a [(usize, fn(&mut FrameDef))];

    /// A file whose frames each have a sound of their own, equal to the frame number.
    fn voices(db: &mut AssetDb, id: u32, obj_type: u32, edit: Edits) {
        db.sound_paths = (0..100).map(|n| format!("data/{n}.wav")).collect();
        let sound = |n| FrameDef {
            sound_id: n,
            next: 999,
            ..Default::default()
        };
        let idx = add(db, id, obj_type, (0..100).map(sound).collect());
        for &(n, change) in edit {
            change(&mut db.files[idx.as_usize()].frames.frames[n]);
        }
    }

    fn fires(oid: u32, action: u32) -> FrameDef {
        let mut frame = spawns(oid);
        frame.opoint.action = action;
        frame
    }

    fn sounds(set: &PrewarmSet) -> BTreeSet<u32> {
        set.sounds.iter().copied().collect()
    }

    #[test]
    fn a_projectile_counts_from_the_frame_it_is_spawned_in() {
        let mut db = AssetDb::empty(Edition::Vanilla);
        let hero = add(&mut db, 1, TYPE_CHARACTER, vec![fires(300, 50)]);
        let edit: Edits = &[
            (50, |f| f.next = -51),
            (51, |f| (f.next, f.hit_d) = (1000, 70)),
            (70, |f| f.hit_fa = 7),
            (60, |f| f.next = 61),
            (99, |f| f.opoint = spawns(301).opoint),
        ];
        voices(&mut db, 300, TYPE_ATTACK, edit);
        add(&mut db, 301, TYPE_ATTACK, vec![]);
        let set = from_file(&db, hero);
        assert_eq!(sounds(&set), BTreeSet::from([0, 50, 51, 60, 61, 70]));
        assert_eq!(ids(&db, &set), BTreeSet::from([1, 300]), "99 is not used");
        // A held object and a weapon may end up in any frame.
        db.files[0].frames.frames[0].opoint.kind = OPOINT_HELD;
        assert_eq!(from_file(&db, hero).sounds.len(), 100);
        db.files[0].frames.frames[0].opoint.kind = 1;
        db.files[1].obj_type = lf2_core::TYPE_LIGHT_WEAPON;
        assert_eq!(from_file(&db, hero).sounds.len(), 100);
    }

    #[test]
    fn an_undefined_frame_continues_in_212() {
        let mut db = AssetDb::empty(Edition::Vanilla);
        let hero = add(&mut db, 1, TYPE_CHARACTER, vec![fires(300, 350)]);
        voices(&mut db, 300, TYPE_ATTACK, &[(90, |f| f.next = 1000)]);
        assert!(from_file(&db, hero).sounds.is_empty());
        db.files[1].frames.lut[212] = 90;
        assert_eq!(from_file(&db, hero).sounds, [90]);
    }

    #[test]
    fn hits_send_a_projectile_to_their_fixed_frames() {
        let mut db = AssetDb::empty(Edition::Vanilla);
        let hero = add(&mut db, 1, TYPE_CHARACTER, vec![fires(300, 50)]);
        voices(&mut db, 300, TYPE_ATTACK, &[(50, |f| f.state = 3000)]);
        assert_eq!(sounds(&from_file(&db, hero)), BTreeSet::from([0, 50]));
        let frames = &mut db.files[1].frames;
        frames.itrs.push(Default::default());
        frames.bdys.push(Default::default());
        frames.frames[50].itr_range = 0..1;
        assert_eq!(sounds(&from_file(&db, hero)), BTreeSet::from([0, 10, 50]));
        db.files[1].frames.frames[50].bdy_range = 0..1;
        let want = BTreeSet::from([0, 10, 20, 30, 40, 50]);
        assert_eq!(sounds(&from_file(&db, hero)), want);
        let frames = &mut db.files[1].frames;
        (frames.itrs[0].kind, frames.itrs[0].dvx) = (ITR_HEAL, 90);
        assert!(sounds(&from_file(&db, hero)).contains(&90));
        let frames = &mut db.files[1].frames;
        (frames.itrs[0].kind, frames.itrs[0].catching_act_1) = (ITR_CATCH, 80);
        assert!(sounds(&from_file(&db, hero)).contains(&80));
    }

    #[test]
    fn a_hostage_counts_from_its_stage_frame_and_can_be_freed() {
        let mut db = AssetDb::empty(Edition::Vanilla);
        let edit: Edits = &[(30, |f| (f.next, f.bdy_range) = (31, 0..1))];
        voices(&mut db, 300, TYPE_CRIMINAL, edit);
        db.files[0].frames.bdys.push(crate::Bdy {
            kind: 1080,
            ..Default::default()
        });
        let mut st = stage(0, &[&[300]]);
        st.phases[0].enemies[0].act = 30;
        db.stages.stages.insert(0, st);
        let seeds = PrewarmSeeds {
            stages: vec![0],
            ..Default::default()
        };
        let set = PrewarmSet::compute(&db, &seeds);
        assert_eq!(sounds(&set), BTreeSet::from([0, 20, 30, 31, 40, 80]));
        // Projectiles placed by a stage start in frame 0 instead.
        db.files[0].obj_type = TYPE_ATTACK;
        let set = PrewarmSet::compute(&db, &seeds);
        assert_eq!(sounds(&set), BTreeSet::from([0]));
    }

    #[test]
    fn only_the_sheets_of_used_frames_count_for_projectiles() {
        let mut db = AssetDb::empty(Edition::Vanilla);
        let hero = add(&mut db, 1, TYPE_CHARACTER, vec![fires(300, 1)]);
        voices(
            &mut db,
            300,
            TYPE_ATTACK,
            &[(1, |f| (f.pic, f.next) = (12, 1))],
        );
        let sheet = |start_idx| crate::SpriteSheetDesc {
            start_idx,
            end_idx: start_idx + 9,
            w: 8,
            h: 8,
            row: 5,
            col: 2,
            path: format!("sprite/{start_idx}.bmp"),
        };
        for file in &mut db.files {
            file.sheets = vec![sheet(0), sheet(10), sheet(20)];
        }
        let ball = FileIdx(1);
        let sheets = from_file(&db, hero).sheets;
        assert_eq!(sheets, [(hero, 0), (hero, 1), (hero, 2), (ball, 1)]);
    }

    #[test]
    fn stage_chain_follows_the_clear_progression() {
        let mut catalog = StageCatalog::default();
        for id in [0, 1, 2, 10, 11, 40, 50, 51] {
            catalog.stages.insert(id, stage(id, &[]));
        }
        assert_eq!(stage_chain(&catalog, 0), [0, 1, 2, 10, 11]);
        assert_eq!(stage_chain(&catalog, 11), [11]);
        assert_eq!(stage_chain(&catalog, 40), [40], "survival is never entered");
        assert_eq!(stage_chain(&catalog, 7), [] as [u32; 0]);
    }

    #[test]
    fn one_scripted_object_brings_in_every_script() {
        let mut db = AssetDb::empty(Edition::Vanilla);
        let plain = add(&mut db, 1, TYPE_CHARACTER, vec![]);
        let scripted = add(&mut db, 10_000, TYPE_CHARACTER, vec![]);
        add(&mut db, 10_001, OBJECT, vec![spawns(300)]);
        add(&mut db, 300, OBJECT, vec![]);
        db.lua_entity_ids.insert(10_000, "a".into());
        db.lua_entity_ids.insert(10_001, "b".into());
        assert_eq!(ids(&db, &from_file(&db, plain)), BTreeSet::from([1]));
        let want = BTreeSet::from([10_000, 10_001, 300]);
        assert_eq!(ids(&db, &from_file(&db, scripted)), want);
    }

    #[test]
    fn sounds_come_from_frames_and_weapon_headers_once() {
        let mut db = AssetDb::empty(Edition::Vanilla);
        db.sound_paths = (0..5).map(|n| format!("data/{n}.wav")).collect();
        let sound = |sound_id| FrameDef {
            sound_id,
            ..Default::default()
        };
        let hero = add(&mut db, 1, TYPE_CHARACTER, vec![sound(3), sound(-1)]);
        db.files[0].frames.frames.push(sound(3));
        db.files[0].frames.frames.push(sound(9)); // beyond the table
        db.files[0].weapon_broken_sound_id = 4;
        assert_eq!(from_file(&db, hero).sounds, [4, 3]);
    }
}
