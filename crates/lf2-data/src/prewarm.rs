//! Which assets a battle may touch, derived from the loaded data alone.
//!
//! The set starts from the objects a battle begins with and grows until nothing new turns up:
//! `opoint` children, homing opcodes, transform states, fusion results, stage enemies. The rules
//! mirror the spawn and transform sites in `lf2-gameplay`. A file missing here is not an error, it
//! only means its first use decodes lazily.

use crate::asset_db::AssetDb;
use crate::dat_loader::FileDef;
use crate::stage_dat::StageCatalog;
use lf2_core::{
    FileIdx, BANDIT_DAT, BAT_CHASE_DAT, BROKEN_WEAPON_DAT, ETC_DAT, FIREN_FLAME_DAT,
    FIRZEN_CHASEF_DAT, FIRZEN_CHASEI_DAT, FREEZE_COLUMN_DAT, HUNTER_DAT, JAN_CHASEH_DAT,
    JAN_CHASE_DAT, JULIAN_BALL_DAT, LOUISE_EX_DAT, LOUIS_ARMOUR_DAT, LOUIS_DAT, LOUIS_WRISTER_DAT,
    MARK_DAT, STAGE_HERO_IDS, STAGE_META_BANDIT_HUNTER_ID, STAGE_META_HERO_ID,
    STAGE_META_MARK_BANDIT_HUNTER_ID, TYPE_CHARACTER,
};
use std::collections::{BTreeSet, VecDeque};

/// What is known about a battle when it is about to start.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PrewarmSeeds {
    /// Files of the objects already placed in the world.
    pub files: Vec<FileIdx>,
    /// Object ids that may join later (battle-mode troops, survival waves).
    pub ids: Vec<u32>,
    /// Stages the battle may run through, in play order.
    pub stages: Vec<u32>,
}

/// Everything a battle may draw or play, in the order it is likely to be needed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PrewarmSet {
    pub files: Vec<FileIdx>,
    /// Item sound ids (indices into [`AssetDb::sound_paths`]).
    pub sounds: Vec<u32>,
    /// Ids the data refers to but the edition does not ship.
    pub missing_ids: Vec<u32>,
}

impl PrewarmSet {
    pub fn compute(db: &AssetDb, seeds: &PrewarmSeeds) -> Self {
        let mut walk = Walk::new(db);
        for &idx in &seeds.files {
            walk.add_file(idx);
        }
        for &id in &seeds.ids {
            walk.add_spawn_id(id);
        }
        let mut scripted = false;
        for &sid in &seeds.stages {
            scripted |= db.lua_stage_ids.contains_key(&sid);
            for phase in db.stages.get(sid).iter().flat_map(|st| &st.phases) {
                for enemy in &phase.enemies {
                    walk.add_spawn_id(enemy.id);
                }
            }
        }
        // Hit effects, weapon shards and random weapon drops can show up in any battle.
        walk.add_id(ETC_DAT);
        walk.add_id(BROKEN_WEAPON_DAT);
        for file in &db.files {
            if db.ruleset.is_sky_drop_allowed(file.id) {
                walk.add_id(file.id);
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
    let mut sid = first;
    while catalog.get(sid).is_some() && !chain.contains(&sid) {
        chain.push(sid);
        let next_chapter = (sid / 10 + 1) * 10;
        sid = if catalog.get(sid + 1).is_none() && next_chapter < 50 {
            next_chapter
        } else {
            sid + 1
        };
    }
    chain
}

struct Walk<'a> {
    db: &'a AssetDb,
    seen: Vec<bool>,
    queue: VecDeque<FileIdx>,
    files: Vec<FileIdx>,
    missing: BTreeSet<u32>,
}

impl<'a> Walk<'a> {
    fn new(db: &'a AssetDb) -> Self {
        Self {
            db,
            seen: vec![false; db.files.len()],
            queue: VecDeque::new(),
            files: Vec::new(),
            missing: BTreeSet::new(),
        }
    }

    fn add_file(&mut self, idx: FileIdx) {
        if let Some(seen) = self.seen.get_mut(idx.as_usize()) {
            if !std::mem::replace(seen, true) {
                self.queue.push_back(idx);
                self.files.push(idx);
            }
        }
    }

    fn add_id(&mut self, id: u32) {
        match self.db.file_idx_by_id(id) {
            Some(idx) => self.add_file(idx),
            None => {
                self.missing.insert(id);
            }
        }
    }

    /// Adds a stage spawn id, expanding the meta ids that pick a unit at random.
    fn add_spawn_id(&mut self, id: u32) {
        match id {
            STAGE_META_HERO_ID => STAGE_HERO_IDS.iter().for_each(|&hero| self.add_id(hero)),
            STAGE_META_BANDIT_HUNTER_ID | STAGE_META_MARK_BANDIT_HUNTER_ID => {
                self.add_id(BANDIT_DAT);
                self.add_id(HUNTER_DAT);
                if id == STAGE_META_MARK_BANDIT_HUNTER_ID {
                    self.add_id(MARK_DAT);
                }
            }
            _ => self.add_id(id),
        }
    }

    fn close(&mut self, mut scripted: bool) {
        let mut scripts_added = false;
        loop {
            while let Some(idx) = self.queue.pop_front() {
                if let Some(file) = self.db.file(idx) {
                    scripted |= self.db.lua_entity_ids.contains_key(&file.id);
                    self.visit(idx, file);
                }
            }
            self.add_fusions();
            // Scripts spawn by name at run time, so any of them may bring in any other.
            if scripted && !scripts_added {
                scripts_added = true;
                let ids: BTreeSet<u32> = self.db.lua_entity_ids.keys().copied().collect();
                ids.into_iter().for_each(|id| self.add_id(id));
            }
            if self.queue.is_empty() {
                break;
            }
        }
    }

    fn visit(&mut self, idx: FileIdx, file: &FileDef) {
        let is_char = file.obj_type == TYPE_CHARACTER;
        for frame in &file.frames.frames {
            if frame.opoint.kind > 0 && frame.opoint.oid > 0 {
                self.add_id(frame.opoint.oid);
            }
            // `hit_Fa` is an input combo on characters and a homing opcode on everything else.
            if !is_char {
                let spawned: &[u32] = match frame.hit_fa {
                    5 => &[JAN_CHASEH_DAT],
                    6 => &[JAN_CHASE_DAT],
                    8 => &[BAT_CHASE_DAT],
                    9 => &[FIRZEN_CHASEF_DAT, FIRZEN_CHASEI_DAT],
                    11 => &[FIREN_FLAME_DAT, FIRZEN_CHASEF_DAT, FREEZE_COLUMN_DAT],
                    13 => &[JULIAN_BALL_DAT],
                    _ => &[],
                };
                spawned.iter().for_each(|&id| self.add_id(id));
            }
            match frame.state {
                4000..=4999 => self.add_id(frame.state - 4000),
                8000..=8999 => self.add_id(frame.state - 8000),
                9995 if is_char => self.add_id(LOUISE_EX_DAT),
                9996 if is_char => {
                    self.add_id(LOUIS_ARMOUR_DAT);
                    self.add_id(LOUIS_WRISTER_DAT);
                }
                _ => {}
            }
        }
        if file.id == LOUISE_EX_DAT && self.db.ruleset.revert_louis_ex_round_end {
            self.add_id(LOUIS_DAT);
        }
        if let Some(traits) = self.db.traits.get(idx.as_usize()) {
            if let Some((id, _)) = traits.energy_convert.converts_energy_balls_to {
                self.add_id(id);
            }
            if let Some(debris) = &traits.shatter_debris {
                self.add_id(debris.debris_file_id);
            }
            if let Some(id) = traits.transform_policy.revert_on_round_end_to {
                self.add_id(id);
            }
        }
    }

    /// A fusion result can only appear once both partners are around.
    fn add_fusions(&mut self) {
        if let Some((a, b, result)) = self.db.ruleset.firzen_fusion {
            if self.has_id(a) && self.has_id(b) {
                self.add_id(result);
            }
        }
    }

    fn has_id(&self, id: u32) -> bool {
        self.db
            .file_idx_by_id(id)
            .and_then(|idx| self.seen.get(idx.as_usize()))
            .is_some_and(|&seen| seen)
    }

    fn finish(self) -> PrewarmSet {
        let mut sounds = Vec::new();
        let mut heard = BTreeSet::new();
        let mut add = |id: i32| {
            if let Ok(sid) = u32::try_from(id) {
                if (sid as usize) < self.db.sound_paths.len() && heard.insert(sid) {
                    sounds.push(sid);
                }
            }
        };
        for file in self.files.iter().filter_map(|&idx| self.db.file(idx)) {
            add(file.weapon_hit_sound_id);
            add(file.weapon_drop_sound_id);
            add(file.weapon_broken_sound_id);
            file.frames.frames.iter().for_each(|f| add(f.sound_id));
        }
        PrewarmSet {
            files: self.files,
            sounds,
            missing_ids: self.missing.into_iter().collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dat_loader::FrameDef;
    use crate::stage_dat::{EnemySpawnIr, PhaseIr, StageIr};
    use lf2_core::{Edition, FIREN_DAT, FIRZEN_DAT, FREEZE_BALL_DAT, FREEZE_DAT};

    const OBJECT: u32 = 3;

    fn add(db: &mut AssetDb, id: u32, obj_type: u32, frames: Vec<FrameDef>) -> FileIdx {
        let mut file = FileDef::new(id, obj_type);
        for (n, mut frame) in frames.into_iter().enumerate() {
            frame.frame_id = n as u16;
            file.frames.lut[n] = n as u16;
            file.frames.frames.push(frame);
        }
        let idx = FileIdx(db.files.len() as u16);
        db.traits.push(db.ruleset.derive_traits(&file));
        db.file_id_map.insert(id, idx);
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
            files: vec![idx],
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
            files: vec![firen, freeze],
            ..Default::default()
        };
        let both = ids(&db, &PrewarmSet::compute(&db, &seeds));
        assert!(both.contains(&FIRZEN_DAT) && both.contains(&300));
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
