//! 1:1 Lift of LF2 AI decision tree & behavior synthesis across all 5 editions
//! (`0x004094b0`, `0x00403a40`, `0x00408cb0`, `0x004034f0`).

use crate::events::InputState;
use crate::object::{Object, ObjectPool};
use lf2_core::{
    Edition, FileIdx, Lf2Prng, ObjSlot, BASEBALL_DAT, BAT_DAT, BEER_DAT, BOOMERANG_DAT, DAVIS_DAT,
    DEEP_DAT, DENNIS_DAT, FACING_LEFT, FACING_RIGHT, FIREN_DAT, FIREN_FLAME_DAT, FIRZEN_DAT,
    FREEZE_COLUMN_DAT, FREEZE_DAT, HENRY_DAT, HOE_DAT, HUNTER_DAT, ICE_SWORD_DAT, JACK_DAT,
    JAN_DAT, JOHN_BALL_DAT, JOHN_DAT, JULIAN_DAT, JUSTIN_DAT, KNIFE_DAT, LOUISE_EX_DAT, LOUIS_DAT,
    MARK_DAT, MAX_FRAMES, MAX_OBJECTS, MILK_DAT, MONK_DAT, RUDOLF_DAT, SORCERER_DAT,
    STATE_ATTACKING, STATE_BROKEN_DEFEND, STATE_BURNING, STATE_CATCHING, STATE_DEFEND, STATE_DIZZY,
    STATE_DRINKING, STATE_FALLING, STATE_FIRE_RUN, STATE_ICE, STATE_INJURED_1, STATE_LYING,
    STATE_RUNNING, STATE_STANDING, STATE_WALKING, STICK_DAT, STONE_DAT, TYPE_CHARACTER,
    WOODEN_BOX_DAT, WOODY_DAT,
};
use lf2_data::{AssetDb, FileDef};

/// High-level AI difficulty enum (`ai_difficulty_t`).
#[repr(u32)]
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq, Hash)]
pub enum AiDifficulty {
    Easy = 0,
    #[default]
    Normal = 1,
    Crazy = 2,
}

impl AiDifficulty {
    #[inline]
    pub const fn to_binary(self) -> i32 {
        match self {
            Self::Crazy => -1,
            Self::Easy => 2,
            Self::Normal => 1,
        }
    }
}

/// Stage & match parameters read by `0x004094b0` / `0x00408cb0` / `0x00403a40`.
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub struct AiWorldParams {
    /// `0`: VS, `1`: Stage, `2`: 1on1, `3`: 2on2, `4`: Battle, `5`: Demo.
    pub mode: i32,
    /// `-1`: CRAZY!, `0`: Difficult, `1`: Normal, `2`: Easy.
    pub difficulty: i32,
    pub stage_width: i32,
    pub zboundary_min: i32,
    pub zboundary_max: i32,
    pub stage_bound: i32,
    pub stage_last_phase: i32,
    pub random_game: bool,
    pub unlock_chars: i32,
}

impl Default for AiWorldParams {
    fn default() -> Self {
        Self {
            mode: 0,
            difficulty: 1,
            stage_width: 2000,
            zboundary_min: 0,
            zboundary_max: 400,
            stage_bound: 2000,
            stage_last_phase: 0,
            random_game: false,
            unlock_chars: 0,
        }
    }
}

/// 1:1 Lift of `0x004061a0`: checks whether `b` is strictly between `a` and `c`.
#[inline]
pub const fn is_between(a: i32, b: i32, c: i32) -> bool {
    (a < b && b < c) || (c < b && b < a)
}

/// Whether an ally in a stage plays at their best, whatever the difficulty. Soldiers who changed sides
/// do not. They all belong to the edition being played, so among guests everybody who can be chosen is a
/// hero, by whatever number.
fn is_hero(db: &AssetDb, file: &FileDef) -> bool {
    file.original_id < 30
        || (file.guest.is_some() && db.roster.iter().any(|entry| entry.id == file.id))
}

/// The number by which somebody of `observer` knows an object of `seen`, or [`UNKNOWN`].
///
/// The rules of a computer player are written for the objects of 2.0a. NTSD gave most of their numbers to
/// something else. Its own characters go by the numbers all the same, as they always have. To anybody
/// else, what comes from NTSD is neither a danger nor a cure unless it is listed here.
fn number_known_to(db: &AssetDb, observer: FileIdx, seen: FileIdx) -> u32 {
    let (Some(by), Some(file)) = (db.file(observer), db.file(seen)) else {
        return UNKNOWN;
    };
    let id = file.original_id;
    let means_the_same = by.guest == file.guest
        || !db.home_edition(seen).is_ntsd()
        || matches!(
            id,
            STICK_DAT
                | HOE_DAT
                | KNIFE_DAT
                | BASEBALL_DAT
                | BOOMERANG_DAT
                | STONE_DAT
                | WOODEN_BOX_DAT
                | FIREN_FLAME_DAT
                | FREEZE_COLUMN_DAT
        );
    if means_the_same {
        id
    } else {
        UNKNOWN
    }
}

/// No object has this number.
const UNKNOWN: u32 = u32::MAX;

#[inline]
fn copy_and_clear_keys(obj: &mut Object) {
    obj.latch_holding_from_click();
    obj.clear_clicks();
}

#[inline]
fn is_low_health_self(obj: &Object) -> bool {
    (obj.hp < obj.dark_hp - 70 && obj.hp < 140) || (obj.hp < (obj.dark_hp * 3) / 5 && obj.hp >= 140)
}

#[inline]
fn far_from(a: &Object, b: &Object) -> bool {
    (a.z - b.z).abs() > 150 || (a.x - b.x).abs() > 240
}

#[inline]
fn edge_move(self_obj: &mut Object, target_x: i32, width_limit: i32) {
    if (target_x < 250 || target_x < self_obj.x) && target_x <= width_limit - 250 {
        self_obj.click_right = true;
        self_obj.holding_right = false;
    } else if target_x > width_limit - 250 || self_obj.x < target_x {
        self_obj.click_left = true;
        self_obj.holding_left = false;
    }
}

fn help_ally(pool: &mut ObjectPool, self_id: usize, dist: i32, z_close: i32) -> bool {
    let (self_wtype, self_f1, self_low, self_team, self_x, self_z, self_mp, self_facing) = {
        let s = &pool.slots[self_id];
        (
            s.weapon_type,
            s.frame_id1 as i32,
            is_low_health_self(s),
            s.team,
            s.x,
            s.z,
            s.mp,
            s.facing,
        )
    };

    if (self_wtype == 0 || self_f1 < 9) && !self_low && z_close == 0 {
        for j in 0..20usize {
            if j == self_id || !pool.exists[j] {
                continue;
            }
            let ally = &pool.slots[j];
            if ally.team != 0 && ally.team == self_team {
                let near_x = (ally.x - self_x).abs();
                if near_x < 250 {
                    let near_z = (ally.z - self_z).abs();
                    if near_z < 60
                        && self_mp > 350
                        && ((ally.hp < ally.dark_hp - 90 && ally.hp < 140)
                            || (ally.hp < (ally.dark_hp * 3) / 5 && ally.hp >= 140))
                        && ally.hp > 0
                        && near_z + near_x < dist / 3
                    {
                        let ally_x = ally.x;
                        let s = &mut pool.slots[self_id];
                        if self_x < ally_x {
                            s.click_right = true;
                            s.click_left = false;
                        } else {
                            s.click_right = false;
                            s.click_left = true;
                        }
                        if ((self_x < ally_x && self_facing == FACING_RIGHT)
                            || (ally_x < self_x && self_facing == FACING_LEFT))
                            || (ally_x - self_x).abs() < 5
                        {
                            s.click_duj = 3;
                        }
                        return true;
                    }
                }
            }
        }
    }
    false
}

/// Converts synthesized AI `click_*` and combo trigger stages into an `InputState`.
pub fn clicks_to_input_state(self_obj: &Object) -> InputState {
    let mut inp = InputState {
        up: self_obj.click_up,
        down: self_obj.click_down,
        left: self_obj.click_left,
        right: self_obj.click_right,
        attack: self_obj.click_attack,
        jump: self_obj.click_jump,
        defend: self_obj.click_defend,
    };
    if self_obj.click_dra == 3 {
        inp.defend = true;
        inp.right = true;
        inp.attack = true;
    }
    if self_obj.click_dla == 3 {
        inp.defend = true;
        inp.left = true;
        inp.attack = true;
    }
    if self_obj.click_dua == 3 {
        inp.defend = true;
        inp.up = true;
        inp.attack = true;
    }
    if self_obj.click_dda == 3 {
        inp.defend = true;
        inp.down = true;
        inp.attack = true;
    }
    if self_obj.click_drj == 3 {
        inp.defend = true;
        inp.right = true;
        inp.jump = true;
    }
    if self_obj.click_dlj == 3 {
        inp.defend = true;
        inp.left = true;
        inp.jump = true;
    }
    if self_obj.click_duj == 3 {
        inp.defend = true;
        inp.up = true;
        inp.jump = true;
    }
    if self_obj.click_ddj == 3 {
        inp.defend = true;
        inp.down = true;
        inp.jump = true;
    }
    if self_obj.click_dja == 3 {
        inp.defend = true;
        inp.jump = true;
        inp.attack = true;
    }
    inp
}

/// Finds the nearest living hostile character using `100_000` search radius (`ai_unbounded_nearest_dist_p6`).
pub fn ai_find_nearest_target(
    pool: &ObjectPool,
    db: &AssetDb,
    ai_slot: ObjSlot,
) -> Option<ObjSlot> {
    let ai_id = ai_slot.as_usize();
    if ai_id >= MAX_OBJECTS || !pool.exists[ai_id] {
        return None;
    }
    let self_obj = &pool.slots[ai_id];
    db.file(self_obj.file_idx)?;

    let mut best_target: Option<ObjSlot> = None;
    let mut best_dist = 100_000i32;

    for i in pool.occupied_from(0) {
        if i == ai_id {
            continue;
        }
        let cand = &pool.slots[i];
        let Some(cf) = db.file(cand.file_idx) else {
            continue;
        };
        let Some(cfr) = cf.frames.get_or_blank(cand.frame_id1 as usize) else {
            continue;
        };
        if cand.hp <= 0 || cand.team == self_obj.team || cf.obj_type != TYPE_CHARACTER {
            continue;
        }
        if cfr.state == STATE_LYING || cand.blink_time.abs() >= 3 {
            continue;
        }

        let d = (cand.z - self_obj.z).abs() + (cand.x - self_obj.x).abs();
        if d < best_dist {
            best_dist = d;
            best_target = Some(ObjSlot(i as u16));
        }
    }

    best_target
}

/// 1:1 Lift of `0x00403a40`: Character-specific special move evaluation across all 5 editions.
#[allow(clippy::too_many_arguments)]
pub fn ai_evaluate_character_special(
    pool: &mut ObjectPool,
    db: &AssetDb,
    rng: &mut Lf2Prng,
    target_id: usize,
    ai_id: usize,
    self_state: i32,
    target_state: i32,
    incoming_proj: i32,
    dist: i32,
    z_close: i32,
    width_limit: i32,
    edge_flag: i32,
    skill5: i32,
) -> bool {
    if target_id >= MAX_OBJECTS || ai_id >= MAX_OBJECTS {
        return false;
    }
    if rng.next(0x3c, skill5 + 1) > 0 {
        return false;
    }

    let (
        self_fidx,
        self_fid1,
        self_x,
        self_y,
        self_z,
        self_vx,
        self_hp,
        self_mp,
        self_facing,
        self_wtype,
        self_team,
    ) = {
        let s = &pool.slots[ai_id];
        (
            s.file_idx,
            s.frame_id1,
            s.x,
            s.y,
            s.z,
            s.x_velocity,
            s.hp,
            s.mp,
            s.facing,
            s.weapon_type,
            s.team,
        )
    };
    let (tgt_fidx, tgt_fid1, tgt_x, tgt_y, tgt_z, tgt_hp, tgt_mp) = {
        let t = &pool.slots[target_id];
        (t.file_idx, t.frame_id1, t.x, t.y, t.z, t.hp, t.mp)
    };

    let (Some(self_file), Some(tgt_file)) = (db.file(self_fidx), db.file(tgt_fidx)) else {
        return false;
    };
    let Some(cf) = self_file.frames.get_or_blank(self_fid1 as usize) else {
        return false;
    };

    let edition = db.home_edition(self_fidx);
    let raw_cid = self_file.original_id;
    let mut cid = raw_cid;
    let tid = number_known_to(db, self_fidx, tgt_fidx);
    let dx = (tgt_x - self_x).abs();
    let dz = (tgt_z - self_z).abs();
    let facing_toward = (self_facing == FACING_RIGHT && self_x < tgt_x)
        || (self_facing == FACING_LEFT && tgt_x < self_x);

    // ai_edition_aware_special_and_ntsd_jutsu_p6
    if edition.is_kate() {
        if raw_cid == 3 {
            cid = FIREN_DAT;
        } else if raw_cid == 38 {
            cid = JULIAN_DAT;
        } else if raw_cid == 55 {
            cid = FIRZEN_DAT;
        } else if raw_cid == 56 {
            cid = BAT_DAT;
        } else if matches!(raw_cid, 7 | 51 | 52) {
            if (self_state == STATE_STANDING as i32 || self_state == STATE_WALKING as i32)
                && target_state != STATE_LYING as i32
            {
                let frame_mp = |fid: u32| -> Option<i32> {
                    self_file.frames.get(fid as usize).map(|f| f.mp % 1000)
                };
                if cf.hit_fa > 0
                    && (cf.hit_fa as usize) < MAX_FRAMES
                    && dx > 70
                    && dx < 480
                    && dz < 35
                    && frame_mp(cf.hit_fa).is_some_and(|need| self_mp >= need)
                    && rng.next(0x56, 10) == 0
                {
                    let s = &mut pool.slots[ai_id];
                    if self_x < tgt_x {
                        s.click_dra = 3;
                    } else {
                        s.click_dla = 3;
                    }
                    return true;
                }
                if cf.hit_fj > 0
                    && (cf.hit_fj as usize) < MAX_FRAMES
                    && dx > 60
                    && dx < 380
                    && dz < 45
                    && frame_mp(cf.hit_fj).is_some_and(|need| self_mp >= need)
                    && rng.next(0x57, 12) == 0
                {
                    let s = &mut pool.slots[ai_id];
                    if self_x < tgt_x {
                        s.click_drj = 3;
                    } else {
                        s.click_dlj = 3;
                    }
                    return true;
                }
                if cf.hit_ua > 0
                    && (cf.hit_ua as usize) < MAX_FRAMES
                    && dx < 240
                    && dz < 45
                    && facing_toward
                    && frame_mp(cf.hit_ua).is_some_and(|need| self_mp >= need)
                    && rng.next(0x58, 12) == 0
                {
                    pool.slots[ai_id].click_dua = 3;
                    return true;
                }
                if cf.hit_uj > 0
                    && (cf.hit_uj as usize) < MAX_FRAMES
                    && dx < 180
                    && dz < 45
                    && frame_mp(cf.hit_uj).is_some_and(|need| self_mp >= need)
                    && rng.next(0x5b, 12) == 0
                {
                    pool.slots[ai_id].click_duj = 3;
                    return true;
                }
            }
            return false;
        }
    } else if edition == Edition::Ntsd {
        // 1) Release chakra charge (state 17) once MP is sufficient or enemy closes in
        if self_state == 17 {
            if self_mp >= 320 || dx < 190 || incoming_proj != 0 {
                let s = &mut pool.slots[ai_id];
                s.holding_attack = false;
                s.click_attack = true;
                return true;
            }
            return true;
        }
        // 2) Follow-up inputs on multi-stage jutsu stance frames
        if self_fid1 >= 120 && matches!(self_state, 3 | 9 | 15) {
            if cf.hit_d >= 140
                && self_file
                    .frames
                    .get(cf.hit_d as usize)
                    .is_some_and(|f| self_mp >= f.mp % 1000)
                && rng.next(0x61, 3) == 0
            {
                let s = &mut pool.slots[ai_id];
                s.holding_defend = false;
                s.click_defend = true;
                return true;
            }
            if cf.hit_j >= 140
                && self_file
                    .frames
                    .get(cf.hit_j as usize)
                    .is_some_and(|f| self_mp >= f.mp % 1000)
                && rng.next(0x62, 3) == 0
            {
                let s = &mut pool.slots[ai_id];
                s.holding_jump = false;
                s.click_jump = true;
                return true;
            }
            if cf.hit_a >= 140
                && self_file
                    .frames
                    .get(cf.hit_a as usize)
                    .is_some_and(|f| self_mp >= f.mp % 1000)
            {
                let s = &mut pool.slots[ai_id];
                s.holding_attack = false;
                s.click_attack = true;
                return true;
            }
        }
        // 3) Neutral jutsu triggers within active combat range (dx <= 420)
        if (self_state == STATE_STANDING as i32 || self_state == STATE_WALKING as i32)
            && target_state != STATE_LYING as i32
        {
            let can_cast = |fid: u32| -> bool {
                if fid == 0 {
                    return false;
                }
                let Some(tf) = self_file.frames.get(fid as usize) else {
                    return false;
                };
                let mp_need = if tf.mp > 0 { tf.mp % 1000 } else { 0 };
                let hp_need = if tf.mp >= 1000 {
                    (tf.mp / 1000) * 10
                } else {
                    0
                };
                self_mp >= mp_need && self_hp > hp_need + 40
            };
            if dx <= 420 && dz < 42 {
                if dx > 90 && can_cast(cf.hit_fa) && rng.next(0x65, 14) == 0 {
                    let s = &mut pool.slots[ai_id];
                    if self_x < tgt_x {
                        s.click_dra = 3;
                    } else {
                        s.click_dla = 3;
                    }
                    return true;
                }
                if dx > 75 && can_cast(cf.hit_fj) && rng.next(0x66, 14) == 0 {
                    let s = &mut pool.slots[ai_id];
                    if self_x < tgt_x {
                        s.click_drj = 3;
                    } else {
                        s.click_dlj = 3;
                    }
                    return true;
                }
                if dx < 320 && facing_toward && can_cast(cf.hit_ua) && rng.next(0x67, 14) == 0 {
                    pool.slots[ai_id].click_dua = 3;
                    return true;
                }
                if dx < 260 && facing_toward && can_cast(cf.hit_da) && rng.next(0x68, 16) == 0 {
                    pool.slots[ai_id].click_dda = 3;
                    return true;
                }
                if dx < 260 && facing_toward && can_cast(cf.hit_dj) && rng.next(0x69, 18) == 0 {
                    pool.slots[ai_id].click_ddj = 3;
                    return true;
                }
                if dx < 220 && facing_toward && can_cast(cf.hit_uj) && rng.next(0x6a, 18) == 0 {
                    pool.slots[ai_id].click_duj = 3;
                    return true;
                }
            } else if dx > 420
                && self_mp < 110
                && incoming_proj == 0
                && can_cast(cf.hit_ja)
                && self_file
                    .frames
                    .get(cf.hit_ja as usize)
                    .is_some_and(|f| f.state < 4000)
                && rng.next(0x6b, 35) == 0
            {
                pool.slots[ai_id].click_dja = 3;
                return true;
            }
        }
        return false;
    }

    if cid == JOHN_DAT {
        if rng.next(0x3d, 10) == 0 && self_mp > 350 && is_low_health_self(&pool.slots[ai_id]) {
            pool.slots[ai_id].click_ddj = 3;
            return true;
        }
        if dist < 10_000 && rng.next(0x3e, 30) == 0 && self_mp > 250 {
            pool.slots[ai_id].click_dua = 3;
            return true;
        }
        if matches!(
            tid,
            JOHN_DAT | DENNIS_DAT | WOODY_DAT | DAVIS_DAT | JACK_DAT | SORCERER_DAT
        ) {
            if rng.next(0x3f, 15) == 0
                && dx > 100
                && dx < 500
                && dz < 30
                && self_mp > 100
                && tgt_mp > 220
                && incoming_proj == 0
            {
                let s = &mut pool.slots[ai_id];
                if self_x < tgt_x {
                    s.click_drj = 3;
                } else {
                    s.click_dlj = 3;
                }
                return true;
            }
        } else if rng.next(0x40, 15) == 0
            && dx > 100
            && dx < 250
            && dz < 30
            && self_mp > 100
            && tgt_mp > 170
            && incoming_proj == 0
        {
            let s = &mut pool.slots[ai_id];
            if self_x < tgt_x {
                s.click_drj = 3;
            } else {
                s.click_dlj = 3;
            }
            return true;
        }
        if help_ally(pool, ai_id, dist, z_close) {
            return true;
        }
    }

    if cid == DEEP_DAT {
        if (260..=289).contains(&self_fid1) && dx < 100 && dz < 7 {
            if (tgt_y == 0 && self_y == 0 && rng.next(0x41, 3) == 0)
                || (tgt_y < 0 && self_y < 0 && rng.next(0x42, 7) == 0)
            {
                let s = &mut pool.slots[ai_id];
                s.click_attack = true;
                s.holding_attack = false;
                return true;
            }
            if (tgt_y < 0 && rng.next(0x43, 5) == 0) || rng.next(0x44, 30) == 0 {
                let s = &mut pool.slots[ai_id];
                if facing_toward {
                    s.click_jump = true;
                }
                s.holding_jump = false;
            }
            return true;
        }
        if rng.next(0x45, 7) == 0
            && dx < 150
            && dz < 8
            && self_mp > 150
            && ((rng.next(0x46, 10) == 0 && target_state != STATE_ATTACKING as i32)
                || (rng.next(0x47, 3) > 0
                    && (target_state == STATE_DIZZY as i32
                        || target_state == STATE_BROKEN_DEFEND as i32
                        || target_state == STATE_INJURED_1 as i32)))
        {
            let s = &mut pool.slots[ai_id];
            if self_x < tgt_x {
                s.click_drj = 3;
            } else {
                s.click_dlj = 3;
            }
            return true;
        }
        if rng.next(0x48, 7) == 0 && dx < 100 && dz < 7 && self_mp > 75 {
            if self_mp > 150
                && ((rng.next(0x49, 10) == 0 && target_state != STATE_ATTACKING as i32)
                    || (rng.next(0x4a, 3) > 0 && target_state == STATE_DIZZY as i32))
            {
                let s = &mut pool.slots[ai_id];
                if self_x < tgt_x {
                    s.click_drj = 3;
                } else {
                    s.click_dlj = 3;
                }
                return true;
            }
            pool.slots[ai_id].click_dda = 3;
            return true;
        }
    }

    if cid == HENRY_DAT {
        if self_mp > 360 && dx < 100 && dz < 70 && rng.next(0x4b, self_hp / 5 + 10) == 0 {
            pool.slots[ai_id].click_duj = 3;
            return true;
        }
        if rng.next(0x4c, 45) == 0 && dx > 100 && dx < 550 && dz < 20 && self_mp > 170 {
            let s = &mut pool.slots[ai_id];
            if self_x < tgt_x {
                s.click_drj = 3;
            } else {
                s.click_dlj = 3;
            }
            return true;
        }
        if rng.next(0x4d, 30) == 0
            && self_mp > 200
            && dx > 100
            && dx < 160
            && dz < 55
            && facing_toward
        {
            pool.slots[ai_id].click_dja = 3;
            return true;
        }
    }

    if cid == RUDOLF_DAT {
        if self_mp > 450 && dx > 100 && dz > 50 && rng.next(0x4e, 3) == 0 {
            if rng.next(0x4f, 2) == 0 {
                pool.slots[ai_id].click_duj = 3;
            } else {
                pool.slots[ai_id].click_ddj = 3;
            }
            return true;
        }
        if self_mp > 70 && dx > 100 && dx < 160 && dz < 8 && rng.next(0x50, 10) == 0 {
            let s = &mut pool.slots[ai_id];
            if self_x < tgt_x {
                s.click_drj = 3;
            } else {
                s.click_dlj = 3;
            }
            return true;
        }
        if rng.next(0x51, 30) == 0 && self_mp > 200 && dx > 100 && dx < 160 && dz < 55 {
            if self_facing == FACING_RIGHT && self_x < tgt_x {
                pool.slots[ai_id].click_dra = 3;
                return true;
            }
            if self_facing == FACING_LEFT && tgt_x < self_x {
                pool.slots[ai_id].click_dla = 3;
                return true;
            }
        }
    }

    if cid == LOUIS_DAT {
        if self_mp > 100 && dx > 80 && dx < 130 && dz < 30 && rng.next(0x52, 10) == 0 {
            let s = &mut pool.slots[ai_id];
            if self_x < tgt_x {
                s.click_drj = 3;
            } else {
                s.click_dlj = 3;
            }
            return true;
        }
        if self_mp > 100 && dx < 45 && dz < 5 && rng.next(0x53, 3) == 0 {
            pool.slots[ai_id].click_duj = 3;
            return true;
        }
        if self_state == STATE_CATCHING as i32 && rng.next(0x54, 8) == 0 {
            let s = &mut pool.slots[ai_id];
            s.click_jump = true;
            s.holding_jump = false;
        }
    }

    if cid == FIREN_DAT {
        if self_fid1 > 267
            && self_fid1 < 283
            && (target_state == STATE_FALLING as i32
                || target_state == STATE_INJURED_1 as i32
                || dx > 150
                || dz > 25
                || facing_toward)
        {
            let s = &mut pool.slots[ai_id];
            s.click_defend = true;
            s.holding_defend = false;
            return true;
        }
        if target_state != STATE_BURNING as i32 && target_state != STATE_LYING as i32 {
            if target_state != STATE_FALLING as i32
                && self_hp > 70
                && self_mp > 320
                && (dx > 50 || dz > 10)
                && dx < 85
                && tgt_hp < self_hp
                && dz < 35
                && rng.next(0x55, 5) == 0
            {
                pool.slots[ai_id].click_duj = 3;
                return true;
            }
            if target_state != STATE_FALLING as i32
                && self_mp > 200
                && dx > 100
                && dx < 370
                && dz < 60
                && rng.next(0x56, 20) == 0
            {
                let s = &mut pool.slots[ai_id];
                if self_x < tgt_x {
                    s.click_drj = 3;
                } else {
                    s.click_dlj = 3;
                }
                return true;
            }
        }
        if rng.next(0x57, 100) == 0 && dx > 240 && dx < 400 {
            let s = &mut pool.slots[ai_id];
            if self_x < tgt_x {
                s.click_drj = 3;
            } else {
                s.click_dlj = 3;
            }
            return true;
        }
        if target_state != STATE_BURNING as i32
            && target_state != STATE_LYING as i32
            && target_state != STATE_FALLING as i32
            && self_mp > 200
            && dx > 60
            && dx < 280
            && dz < 60
            && rng.next(0x58, 15) == 0
            && facing_toward
        {
            pool.slots[ai_id].click_ddj = 3;
            return true;
        }
        if (255..=261).contains(&self_fid1) {
            if (self_facing == FACING_RIGHT && (tgt_x + 120 < self_x || width_limit - 30 < self_x))
                || (self_facing == FACING_LEFT && (self_x < tgt_x - 120 || self_x < 30))
                || dz > 70
                || edge_flag == 1
            {
                let s = &mut pool.slots[ai_id];
                s.click_defend = true;
                s.holding_defend = false;
                return true;
            }
            let s = &mut pool.slots[ai_id];
            if facing_toward {
                if tgt_z <= self_z {
                    s.click_up = true;
                } else {
                    s.click_down = true;
                }
            } else if tgt_z < self_z {
                s.click_down = true;
            } else {
                s.click_up = true;
            }
        }
    }

    if cid == FREEZE_DAT {
        if target_state != STATE_ICE as i32
            && ((self_mp > 200 && dx < 400 && dz < 170 && rng.next(0x59, 250) == 0)
                || (target_state != STATE_LYING as i32
                    && self_mp > 200
                    && dx > 60
                    && dx < 280
                    && dz < 65
                    && rng.next(0x5a, 15) == 0))
        {
            let s = &mut pool.slots[ai_id];
            if self_x < tgt_x {
                s.click_drj = 3;
            } else {
                s.click_dlj = 3;
            }
            return true;
        }
        if target_state != STATE_LYING as i32
            && self_mp > 320
            && ((dx > 50 || dz > 7) || target_state == STATE_ICE as i32)
            && dx < 125
            && dz < 25
            && rng.next(0x5b, 3) == 0
            && facing_toward
        {
            pool.slots[ai_id].click_duj = 3;
            return true;
        }
        if rng.next(0x5c, 50) == 0 && self_wtype == 0 && self_mp > 200 && dx > 200 && dz > 50 {
            pool.slots[ai_id].click_ddj = 3;
            return true;
        }
    }

    if cid == DAVIS_DAT {
        if self_mp > 150 && dx < 280 && dz < 30 && rng.next(0x5d, 10) == 0 {
            if self_facing == FACING_RIGHT && self_x < tgt_x {
                pool.slots[ai_id].click_dda = 3;
                return true;
            }
            if self_facing == FACING_LEFT && tgt_x < self_x {
                if tgt_x <= self_x {
                    return true;
                }
                pool.slots[ai_id].click_dda = 3;
                return true;
            }
        }
        if cf.hit_j == 290 && tgt_y < 0 {
            let s = &mut pool.slots[ai_id];
            s.holding_jump = false;
            s.click_jump = true;
        }
        if rng.next(0x5e, 5) == 0
            || target_state == STATE_DIZZY as i32
            || target_state == STATE_BROKEN_DEFEND as i32
        {
            let dx_lead = ((self_vx as i32) - self_x + tgt_x).abs();
            if dx_lead < 100 && dz < 7 && self_mp > 200 && facing_toward {
                pool.slots[ai_id].click_dua = 3;
                return true;
            }
        }
    }

    if cid == WOODY_DAT {
        if self_mp > 100 && dx < 280 && dz < 25 && rng.next(0x5f, 10) == 0 {
            if self_facing == FACING_RIGHT && self_x < tgt_x {
                pool.slots[ai_id].click_dda = 3;
                return true;
            }
            if self_facing == FACING_LEFT && tgt_x < self_x {
                if tgt_x <= self_x {
                    return true;
                }
                pool.slots[ai_id].click_dda = 3;
                return true;
            }
        }
        if self_fid1 == 271 && tgt_y < 0 && target_state == STATE_FALLING as i32 {
            pool.slots[ai_id].click_dua = 3;
            return true;
        }
        if rng.next(0x60, 10) == 0
            || target_state == STATE_DIZZY as i32
            || target_state == STATE_BROKEN_DEFEND as i32
        {
            let dx_lead = ((self_vx as i32) - self_x + tgt_x).abs();
            if dx_lead < 80 && dz < 7 && facing_toward {
                pool.slots[ai_id].click_dua = 3;
                return true;
            }
        }
        if self_mp > 200
            && dx > 60
            && dx < 280
            && dz < 65
            && (rng.next(0x61, 15) == 0
                || (rng.next(0x62, 4) == 0
                    && (target_state == STATE_DIZZY as i32
                        || target_state == STATE_BROKEN_DEFEND as i32
                        || (target_state == STATE_FALLING as i32 && tgt_y < -40))))
        {
            let s = &mut pool.slots[ai_id];
            if self_x < tgt_x {
                s.click_drj = 3;
            } else {
                s.click_dlj = 3;
            }
            return true;
        }
        if self_hp < 250 && self_hp < tgt_hp + 50 && rng.next(99, 20) == 0 && self_mp > 75 {
            let mut best = -1i32;
            let mut best_idx = -1i32;
            for j in pool.occupied_from(0) {
                if j != ai_id {
                    let cand = &pool.slots[j];
                    if db
                        .file(cand.file_idx)
                        .is_some_and(|f| f.obj_type == TYPE_CHARACTER)
                        && cand.team == self_team
                        && tgt_hp < cand.hp
                    {
                        let d = (cand.z - self_z).abs() + (cand.x - self_x).abs();
                        if best < d {
                            best = d;
                            best_idx = j as i32;
                        }
                    }
                }
            }
            if best_idx != -1 && best > 300 && self_wtype == 0 {
                pool.slots[ai_id].click_ddj = 3;
            }
        }
        if tgt_hp < self_hp && rng.next(100, 70) == 0 && self_mp > 500 {
            pool.slots[ai_id].click_duj = 3;
        }
    }

    if cid == DENNIS_DAT {
        if rng.next(0x65, 10) == 0
            || target_state == STATE_DIZZY as i32
            || target_state == STATE_BROKEN_DEFEND as i32
        {
            let dx_lead = ((self_vx as i32) - self_x + tgt_x).abs();
            if dx_lead < 120 && dz < 7 && facing_toward {
                pool.slots[ai_id].click_dda = 3;
                return true;
            }
        }
        if (target_state != STATE_BURNING as i32
            && target_state != STATE_LYING as i32
            && target_state != STATE_FALLING as i32
            && self_mp > 200
            && dx > 75
            && dx < 370
            && dz < 60
            && rng.next(0x66, 13) == 0)
            || (rng.next(0x67, tgt_hp / 4 + 40) == 0 && dx > 150 && dx < 400)
        {
            let s = &mut pool.slots[ai_id];
            if self_x < tgt_x {
                s.click_drj = 3;
            } else {
                s.click_dlj = 3;
            }
            return true;
        }
        if dist < 10_000 && rng.next(0x68, 30) == 0 && self_mp > 150 {
            pool.slots[ai_id].click_dua = 3;
            return true;
        }
    }

    if cid == MARK_DAT {
        if (target_state != STATE_BURNING as i32
            && target_state != STATE_LYING as i32
            && target_state != STATE_FALLING as i32
            && self_mp > 200
            && dx < 270
            && dz < 60
            && rng.next(0x69, 60) == 0)
            || (rng.next(0x6a, tgt_hp / 4 + 40) == 0 && dx > 150 && dx < 400)
        {
            let s = &mut pool.slots[ai_id];
            if self_x < tgt_x {
                s.click_drj = 3;
            } else {
                s.click_dlj = 3;
            }
            return true;
        }
        if dx < 150 && dz < 40 && rng.next(0x6b, 15) == 0 {
            let s = &mut pool.slots[ai_id];
            if self_x < tgt_x {
                s.click_dra = 3;
            } else {
                s.click_dla = 3;
            }
            return true;
        }
    }

    if cid == JACK_DAT
        && (rng.next(0x6c, 5) == 0
            || target_state == STATE_DIZZY as i32
            || target_state == STATE_BROKEN_DEFEND as i32)
    {
        let dx_lead = ((self_vx as i32) - self_x + tgt_x).abs();
        if dx_lead < 60 && dz < 7 && self_mp > 150 && facing_toward {
            pool.slots[ai_id].click_dua = 3;
            return true;
        }
    }

    if cid == SORCERER_DAT {
        if rng.next(0x6d, 10) == 0 && self_mp > 350 && is_low_health_self(&pool.slots[ai_id]) {
            pool.slots[ai_id].click_ddj = 3;
            return true;
        }
        if help_ally(pool, ai_id, dist, z_close) {
            return true;
        }
    }

    if cid == LOUISE_EX_DAT {
        if rng.next(0x6e, 7) == 0 && dx < 500 && dx > 90 && dz < 4 && self_mp > 150 {
            if tgt_fid1 == 263 || tgt_fid1 == 264 {
                let s = &mut pool.slots[ai_id];
                s.holding_attack = false;
                s.click_attack = true;
            } else {
                let s = &mut pool.slots[ai_id];
                if self_x < tgt_x {
                    s.click_dra = 3;
                } else {
                    s.click_dla = 3;
                }
                return true;
            }
        }
        if rng.next(0x6f, 7) == 0 && dx < 100 && dz < 7 && self_mp > 75 {
            pool.slots[ai_id].click_dda = 3;
            return true;
        }
    }

    if cid == MONK_DAT && rng.next(0x70, 7) == 0 && dx < 650 && dx > 40 && dz < 4 && self_mp > 120 {
        let s = &mut pool.slots[ai_id];
        if self_x < tgt_x {
            s.click_dra = 3;
        } else {
            s.click_dla = 3;
        }
        return true;
    }

    if cid == JAN_DAT {
        if self_mp > 200 && rng.next(0x71, 5) == 0 {
            for j in 0..100usize {
                if pool.exists[j] {
                    let ally = &pool.slots[j];
                    if db
                        .file(ally.file_idx)
                        .is_some_and(|f| f.obj_type == TYPE_CHARACTER)
                        && ally.team == self_team
                        && (ally.hp < ally.dark_hp - 200
                            || (ally.hp < 200 && ally.hp < ally.dark_hp - 100))
                    {
                        pool.slots[ai_id].click_duj = 3;
                        return true;
                    }
                }
            }
            // With nobody to heal she lets this tick pass, as in the original.
            return true;
        }
        if self_mp > 260 && rng.next(0x72, 10) == 0 && dx < 650 && dz < 240 {
            pool.slots[ai_id].click_dua = 3;
            return true;
        }
    }

    if cid == BAT_DAT {
        if self_mp > 150 && rng.next(0x73, 5) == 0 && dx < 250 && dx > 130 && dz < 10 {
            let s = &mut pool.slots[ai_id];
            if self_x < tgt_x {
                s.click_drj = 3;
            } else {
                s.click_dlj = 3;
            }
            return true;
        }
        if self_mp > 200 && rng.next(0x74, 10) == 0 && dz < 10 {
            let s = &mut pool.slots[ai_id];
            if self_x < tgt_x {
                s.click_dra = 3;
            } else {
                s.click_dla = 3;
            }
            return true;
        }
        if self_mp > 200 && rng.next(0x75, 10) == 0 && (dx > 200 || dz < 250) {
            pool.slots[ai_id].click_duj = 3;
            return true;
        }
    }

    if cid == JUSTIN_DAT {
        if self_mp > 100 && rng.next(0x76, 3) == 0 && dx < 120 && facing_toward && dz < 10 {
            pool.slots[ai_id].click_dda = 3;
            return true;
        }
        if self_mp > 100 && rng.next(0x77, 7) == 0 && dx < 250 && dz < 10 {
            let s = &mut pool.slots[ai_id];
            if self_x < tgt_x {
                s.click_dra = 3;
            } else {
                s.click_dla = 3;
            }
            return true;
        }
    }

    if cid == JULIAN_DAT {
        if target_state == STATE_ATTACKING as i32
            && self_mp > 125
            && rng.next(0x78, 10) == 0
            && dx < 120
            && dz < 10
        {
            pool.slots[ai_id].click_dja = 3;
            return true;
        }
        if self_mp > 125 && rng.next(0x7b, 5) == 0 && dx < 100 && dz < 30 {
            if tgt_x <= self_x {
                return true;
            }
            pool.slots[ai_id].click_duj = 3;
            return true;
        }
        if self_mp > 125 && rng.next(0x7c, 14) == 0 && dx < 700 && dz < 150 {
            let s = &mut pool.slots[ai_id];
            if self_x < tgt_x {
                s.click_dra = 3;
            } else {
                s.click_dla = 3;
            }
            return true;
        }
        if self_mp > 125 && rng.next(0x7d, 5) == 0 && dz < 20 {
            let s = &mut pool.slots[ai_id];
            if self_x < tgt_x {
                s.click_drj = 3;
            } else {
                s.click_dlj = 3;
            }
            return true;
        }
        if rng.next(0x7e, 5) == 0
            || target_state == STATE_DIZZY as i32
            || target_state == STATE_BROKEN_DEFEND as i32
        {
            let dx_lead = ((self_vx as i32) - self_x + tgt_x).abs();
            if dx_lead < 100 && dz < 7 && self_mp < 100 && facing_toward {
                pool.slots[ai_id].click_dua = 3;
                return true;
            }
        }
    }

    if cid != FIRZEN_DAT {
        return false;
    }

    if self_fid1 > 265 && self_fid1 < 280 && (dz > 13 || tgt_file.obj_type != TYPE_CHARACTER) {
        let s = &mut pool.slots[ai_id];
        s.holding_defend = false;
        s.click_defend = true;
        return true;
    }
    if self_mp > 300 && rng.next(0x7f, 10) == 0 && dx < 300 && dz < 200 {
        pool.slots[ai_id].click_duj = 3;
        return true;
    }
    if self_mp > 300 && rng.next(0x80, 10) == 0 && dx < 950 {
        pool.slots[ai_id].click_dua = 3;
        return true;
    }
    if rng.next(0x81, 5) == 0 && self_mp > 250 && dx < 1200 && dx > 40 && dz < 13 {
        let s = &mut pool.slots[ai_id];
        if self_x < tgt_x {
            s.click_drj = 3;
        } else {
            s.click_dlj = 3;
        }
        return true;
    }
    false
}

/// 1:1 Lift of `0x00408cb0`: Held weapon / drink AI decision.
#[allow(clippy::too_many_arguments)]
pub fn ai_evaluate_weapon_decision(
    pool: &mut ObjectPool,
    db: &AssetDb,
    rng: &mut Lf2Prng,
    target_id: usize,
    ai_id: usize,
    self_state: i32,
    target_state: i32,
    z_close: i32,
    incoming_proj: i32,
    width_limit: i32,
    edge_flag: i32,
    skill3: i32,
    skill5: i32,
    skill15: i32,
    params: &AiWorldParams,
) -> i32 {
    if target_id >= MAX_OBJECTS || ai_id >= MAX_OBJECTS {
        return 0;
    }
    if rng.next(0x28, skill3 + 1) > 0 {
        return 0;
    }

    let (
        self_fidx,
        self_wid,
        self_x,
        self_z,
        self_vx,
        self_team,
        self_follow,
        self_blink,
        self_facing,
        self_mp,
    ) = {
        let s = &pool.slots[ai_id];
        (
            s.file_idx,
            s.weapon_id,
            s.x,
            s.z,
            s.x_velocity,
            s.team,
            s.follow_order,
            s.blink_time,
            s.facing,
            s.mp,
        )
    };
    if self_wid < 0 || (self_wid as usize) >= MAX_OBJECTS {
        return 0;
    }
    let (tgt_fidx, tgt_x, tgt_z, tgt_team) = {
        let t = &pool.slots[target_id];
        (t.file_idx, t.x, t.z, t.team)
    };
    let weapon_fidx = pool.slots[self_wid as usize].file_idx;
    if [self_fidx, tgt_fidx, weapon_fidx]
        .iter()
        .any(|&fidx| db.file(fidx).is_none())
    {
        return 0;
    }

    let wid = number_known_to(db, self_fidx, weapon_fidx);
    let mut ally_in_line = false;
    for i in 0..20usize {
        if i != ai_id && pool.exists[i] {
            let ally = &pool.slots[i];
            if let Some(af) = db.file(ally.file_idx) {
                if let Some(afr) = af.frames.get_or_blank(ally.frame_id1 as usize) {
                    // Original binary 0x00408D46 checks target->team == self->team alongside ally->team != 0
                    if ally.team != 0
                        && tgt_team == self_team
                        && ally.hp > 0
                        && afr.state != STATE_LYING
                        && ally.blink_time.abs() < 3
                        && (ally.z - self_z).abs() < 15
                        && is_between(self_x, ally.x, tgt_x)
                    {
                        ally_in_line = true;
                    }
                }
            }
        }
    }

    if self_state == STATE_RUNNING as i32 && rng.next(0x29, skill3 + 5) == 0 {
        let s = &mut pool.slots[ai_id];
        if ally_in_line {
            s.click_jump = true;
        } else {
            s.click_attack = true;
        }
    }

    if matches!(
        wid,
        STICK_DAT | HOE_DAT | KNIFE_DAT | BASEBALL_DAT | BOOMERANG_DAT
    ) {
        let dx_lead = ((tgt_x + (self_vx as i32) * -2) - self_x).abs();
        let dz = (tgt_z - self_z).abs();
        if dx_lead < 115
            && dz < 6
            && rng.next(0x2a, skill3 + 3) == 0
            && target_state != STATE_LYING as i32
        {
            pool.slots[ai_id].click_attack = true;
        }
        if wid == BOOMERANG_DAT && rng.next(0x2b, skill15 + 30) == 0 {
            pool.slots[ai_id].click_attack = true;
        }
        if rng.next(0x2c, skill3 + 5) == 0
            && (self_follow == 0
                || ((self_z - tgt_z).abs() <= 150 && (self_x - tgt_x).abs() <= 240))
        {
            let raw_dx = (tgt_x - self_x).abs();
            if raw_dx < 600 && dz < 20 {
                let s = &mut pool.slots[ai_id];
                if self_x < tgt_x && edge_flag == 0 {
                    s.click_right = true;
                    s.holding_right = false;
                }
                if tgt_x < self_x {
                    s.click_left = true;
                    s.holding_left = false;
                }
            }
        }
    }

    if (wid == STONE_DAT || wid == WOODEN_BOX_DAT) && !ally_in_line {
        let dx_lead = ((tgt_x + (self_vx as i32) * -2) - self_x).abs();
        let dz = (tgt_z - self_z).abs();
        if dx_lead < 300
            && dz < 6
            && rng.next(0x2d, skill5 + 7) == 0
            && target_state != STATE_LYING as i32
        {
            pool.slots[ai_id].click_attack = true;
        }
    }

    if wid != MILK_DAT && wid != BEER_DAT {
        return 1;
    }

    pool.slots[ai_id].clear_clicks();

    if self_state == STATE_DRINKING as i32 && z_close == 1 && incoming_proj == 0 && self_blink != 0
    {
        pool.slots[ai_id].click_defend = true;
        return 0;
    }

    if self_follow != 0 && ((self_z - tgt_z).abs() > 150 || (self_x - tgt_x).abs() > 240) {
        return 0;
    }

    if params.zboundary_min + 30 <= tgt_z && (tgt_z < params.zboundary_max - 30 || self_z < tgt_z) {
        pool.slots[ai_id].click_up = true;
    } else {
        pool.slots[ai_id].click_down = true;
    }

    if tgt_x < 400 && self_x < 200 {
        pool.slots[ai_id].click_right = true;
        if rng.next(0x2e, skill3 + 7) == 0 {
            pool.slots[ai_id].holding_right = false;
        }
        if rng.next(0x2f, skill3 + 5) == 0 && self_state == STATE_RUNNING as i32 {
            pool.slots[ai_id].click_jump = true;
            return 0;
        }
    } else if width_limit - 400 < tgt_x && width_limit - 200 < self_x {
        pool.slots[ai_id].click_left = true;
        if rng.next(0x30, skill3 + 7) == 0 {
            pool.slots[ai_id].holding_left = false;
        }
        if rng.next(0x31, skill3 + 5) == 0 && self_state == STATE_RUNNING as i32 {
            pool.slots[ai_id].click_jump = true;
            return 0;
        }
    } else {
        let dx = (tgt_x - self_x).abs();
        if dx < 350 && (tgt_z - self_z).abs() < 70 {
            if self_x < tgt_x {
                pool.slots[ai_id].click_left = true;
                if rng.next(0x32, skill3 + 4) == 0 {
                    pool.slots[ai_id].holding_left = false;
                }
            }
            if self_x < tgt_x {
                return 0;
            }
            pool.slots[ai_id].click_right = true;
            if rng.next(0x33, skill3 + 4) == 0 {
                pool.slots[ai_id].holding_right = false;
            }
            return 0;
        }
        if self_state == STATE_RUNNING as i32 {
            if self_facing == FACING_RIGHT {
                pool.slots[ai_id].click_left = true;
            }
            if self_facing == FACING_LEFT {
                pool.slots[ai_id].click_right = true;
                return 0;
            }
        } else if rng.next(0x34, 5) == 0 {
            if incoming_proj == 0 {
                let cid = number_known_to(db, weapon_fidx, self_fidx);
                if (cid == JOHN_DAT || cid == SORCERER_DAT)
                    && self_mp > 150
                    && rng.next(0x35, skill3 + 3) > 0
                {
                    let s = &mut pool.slots[ai_id];
                    if self_x < tgt_x {
                        s.click_drj = 3;
                    } else {
                        s.click_dlj = 3;
                    }
                    return 1;
                }
            }
            pool.slots[ai_id].click_attack = true;
        }
    }
    0
}

/// 1:1 Lift of `0x004034f0`: AI combat dodge / evasive roll & follow-up punch.
#[allow(clippy::too_many_arguments)]
pub fn ai_evaluate_dodge(
    pool: &mut ObjectPool,
    db: &AssetDb,
    rng: &mut Lf2Prng,
    target_id: usize,
    ai_id: usize,
    target_state: i32,
    hazard_right: i32,
    hazard_left: i32,
    skill3: i32,
    skill5: i32,
) -> i32 {
    if target_id >= MAX_OBJECTS || ai_id >= MAX_OBJECTS {
        return 0;
    }
    let (self_fidx, self_x, self_z, self_vx, self_facing, self_fid1) = {
        let s = &pool.slots[ai_id];
        (
            s.file_idx,
            s.x,
            s.z,
            s.x_velocity,
            s.facing,
            s.frame_id1 as i32,
        )
    };
    let (tgt_fidx, tgt_x, tgt_z, tgt_vx) = {
        let t = &pool.slots[target_id];
        (t.file_idx, t.x, t.z, t.x_velocity)
    };
    let (Some(self_file), Some(_)) = (db.file(self_fidx), db.file(tgt_fidx)) else {
        return 0;
    };

    let cid = self_file.original_id;
    let dx_self_lead = ((tgt_x - (self_vx as i32) * 2) - self_x).abs();
    let dx_target_lead = ((tgt_x + (tgt_vx as i32) * 2) - self_x).abs();
    let dz = (tgt_z - self_z).abs();

    // The original asks `(id != 4 && id != 5 && id != 31) || id != 36` first, which is always true:
    // Henry, Rudolf, Hunter and Jan strike at close range like everybody else.
    if dx_self_lead < 80
        && dz < 5
        && rng.next(0x37, skill3 + 3) == 0
        && target_state != STATE_LYING as i32
    {
        pool.slots[ai_id].click_attack = true;
    }

    if hazard_right != 0 && self_x < tgt_x {
        return 0;
    }
    if hazard_left != 0 && tgt_x < self_x {
        return 0;
    }
    if rng.next(0x38, skill3 + 1) != 0 {
        return 0;
    }

    if matches!(
        cid,
        JOHN_DAT
            | HENRY_DAT
            | LOUIS_DAT
            | FIREN_DAT
            | FREEZE_DAT
            | DENNIS_DAT
            | WOODY_DAT
            | DAVIS_DAT
            | JACK_DAT
            | SORCERER_DAT
    ) {
        if dx_target_lead > 100
            && dx_target_lead < 900
            && dz < 5
            && rng.next(0x39, skill3 + 10) == 0
            && target_state != STATE_LYING as i32
        {
            pool.slots[ai_id].click_defend = true;
        }
        if dx_target_lead > 90 {
            let facing_ok = (self_facing == FACING_RIGHT && self_x < tgt_x)
                || (self_facing == FACING_LEFT && tgt_x < self_x);
            if facing_ok
                && (self_fid1 == 110 || self_fid1 > 234)
                && dz < 13
                && target_state != STATE_LYING as i32
            {
                let s = &mut pool.slots[ai_id];
                s.holding_right = false;
                s.holding_left = false;
                s.holding_attack = false;
                if self_x < tgt_x {
                    s.click_right = true;
                } else {
                    s.click_left = true;
                }
                if cid == SORCERER_DAT && rng.next(0x3a, 2) == 0 {
                    s.click_jump = true;
                } else {
                    s.click_attack = true;
                }
            }
        }
    }

    if cid == DEEP_DAT {
        if dx_target_lead > 100
            && dx_target_lead < 300
            && dz < 5
            && rng.next(0x3b, skill5 + 10) == 0
            && target_state != STATE_LYING as i32
        {
            pool.slots[ai_id].click_defend = true;
        }
        if dx_target_lead > 90 {
            let facing_ok = (self_facing == FACING_RIGHT && self_x < tgt_x)
                || (self_facing == FACING_LEFT && tgt_x < self_x);
            if facing_ok
                && (self_fid1 == 110 || self_fid1 > 234)
                && dz < 7
                && target_state != STATE_LYING as i32
            {
                let s = &mut pool.slots[ai_id];
                s.holding_right = false;
                s.holding_left = false;
                s.holding_attack = false;
                if self_x < tgt_x {
                    s.click_right = true;
                } else {
                    s.click_left = true;
                }
                s.click_attack = true;
            }
        }
    }

    1
}

/// 1:1 Lift of `0x004094b0`: Master AI controller synthesizing keys, combos, target retention,
/// hazard evasion, item pickup, character specials, kiting, and dodge.
pub fn ai_control_object(
    pool: &mut ObjectPool,
    db: &AssetDb,
    rng: &mut Lf2Prng,
    ai_slot: ObjSlot,
    params: &AiWorldParams,
) {
    let ai_id = ai_slot.as_usize();
    if ai_id >= MAX_OBJECTS || !pool.exists[ai_id] {
        return;
    }
    let self_fidx = pool.slots[ai_id].file_idx;
    let Some(self_file) = db.file(self_fidx) else {
        return;
    };
    let self_edition = db.home_edition(self_fidx);
    let self_is_ntsd = self_edition.is_ntsd();
    let self_fid1 = pool.slots[ai_id].frame_id1;
    let Some(self_frame) = self_file.frames.get_or_blank(self_fid1 as usize) else {
        return;
    };

    let mode = params.mode;

    // 1. Stage "GO!" advance scroll override
    if mode == 1 && params.stage_last_phase == 1 {
        let s = &mut pool.slots[ai_id];
        copy_and_clear_keys(s);
        s.click_right = true;
        s.holding_right = false;
        if s.blocked_right {
            s.holding_attack = false;
            s.click_attack = true;
        }
        return;
    }

    // 2. Skill calculation & waypoint navigation
    let skill = if params.random_game
        || (mode == 1 && pool.slots[ai_id].team != 5 && (ai_id < 20 || is_hero(db, self_file)))
        || params.difficulty < 0
    {
        0
    } else {
        params.difficulty
    };
    let skill3 = skill * 3;
    let skill5 = skill * 5;
    let skill15 = skill * 15;
    let skill20 = skill * 20;

    if pool.slots[ai_id].ai_target_x > -1000 {
        let state = self_frame.state;
        let s = &mut pool.slots[ai_id];
        copy_and_clear_keys(s);
        if s.x > s.ai_target_x + 6 {
            s.click_left = true;
            if s.x > s.ai_target_x + 250 && rng.next(0x11, skill3 + 3) == 0 {
                s.holding_left = false;
            }
            if s.x < s.ai_target_x + 100 && state == STATE_RUNNING && s.facing == FACING_LEFT {
                s.click_right = true;
            }
        } else if s.x < s.ai_target_x - 6 {
            s.click_right = true;
            if s.x < s.ai_target_x - 250 && rng.next(0x12, skill3 + 3) == 0 {
                s.holding_right = false;
            }
            if s.x > s.ai_target_x - 100 && state == STATE_RUNNING && s.facing == FACING_RIGHT {
                s.click_left = true;
            }
        }
        if s.z < s.ai_target_z - 3 {
            s.click_down = true;
        } else if s.z > s.ai_target_z + 3 {
            s.click_up = true;
        }
        if s.blocked_right || s.blocked_left {
            s.holding_attack = false;
            s.click_attack = true;
        }
        if (s.ai_target_z - s.z).abs() <= 90 && (s.ai_target_x - s.x).abs() <= 90 {
            s.ai_target_x = -1000;
            s.ai_target_z = -1000;
        }
        return;
    }

    // 3. Width limit & ally/edge evaluation
    let width_limit = if params.stage_bound > 0 {
        params.stage_bound
    } else if params.stage_width > 0 {
        params.stage_width
    } else {
        794
    };
    // ai_ctrl_unbounded_dist_p6
    let mut nearest_distance = 100_000i32;
    let mut moving_distance = 100_000i32;
    let mut special_distance = 100_000i32;
    let mut target_id = -1i32;
    let mut close_target = 0i32;
    let mut team_count = 0i32;
    let mut strongest = false;
    let mut needs_help = false;
    let mut cautious = false;
    let mut edge_flag = 0i32;

    let (
        self_team,
        self_hp,
        self_max_hp,
        self_x,
        self_z,
        self_clone,
        self_mp,
        self_wtype,
        self_follow,
    ) = {
        let s = &pool.slots[ai_id];
        (
            s.team,
            s.hp,
            s.max_hp,
            s.x,
            s.z,
            s.clone,
            s.mp,
            s.weapon_type,
            s.follow_order,
        )
    };

    if (mode == 1 || mode == 4) && self_team != 5 {
        strongest = !((self_max_hp * 4) / 5 < self_hp || self_max_hp - 130 < self_hp);
        for j in pool.occupied_from(0) {
            if j != ai_id {
                let ally = &pool.slots[j];
                if ally.hp > 0
                    && db
                        .file(ally.file_idx)
                        .is_some_and(|f| f.obj_type == TYPE_CHARACTER)
                    && ally.team == self_team
                {
                    if ally.hp < self_hp {
                        strongest = false;
                    }
                    team_count += 1;
                }
            }
        }
        needs_help = self_hp > 430 || self_max_hp - 130 < self_hp;
        for j in pool.occupied_from(0) {
            if j != ai_id {
                let ally = &pool.slots[j];
                if ally.hp > 0
                    && db
                        .file(ally.file_idx)
                        .is_some_and(|f| f.obj_type == TYPE_CHARACTER)
                    && ally.team == self_team
                    && ally.hp < self_hp - 200
                {
                    needs_help = true;
                }
            }
        }
        if mode == 1 {
            let mut best_x = -1i32;
            let mut best_z = 0i32;
            for j in 0..10usize {
                if j != ai_id && pool.exists[j] {
                    let p = &pool.slots[j];
                    if p.hp > 0
                        && db
                            .file(p.file_idx)
                            .is_some_and(|f| f.obj_type == TYPE_CHARACTER)
                        && best_x < p.x
                    {
                        best_x = p.x;
                        best_z = p.z;
                    }
                }
            }
            if best_x > -1 {
                if best_x < self_x && ((self_z - best_z).abs() / 2 - best_x) + self_x > 200 {
                    edge_flag = 1;
                }
                if best_x + 400 < self_x {
                    edge_flag = 2;
                }
            }
        }
        if team_count == 0 {
            strongest = false;
        }
    }

    if self_clone > -1 {
        needs_help = true;
        cautious = true;
    }
    if self_mp > 250 {
        cautious = true;
    }
    if mode == 1 && self_team == 1 {
        cautious = true;
    }
    if ai_id >= 20 && mode == 4 {
        cautious = true;
    }

    // 4. Target acquisition Pass 1
    for i in pool.occupied_from(0) {
        if i == ai_id {
            continue;
        }
        let cand = &pool.slots[i];
        let Some(cf) = db.file(cand.file_idx) else {
            continue;
        };
        let Some(cfr) = cf.frames.get_or_blank(cand.frame_id1 as usize) else {
            continue;
        };
        let cstate = cfr.state;
        let eligible = cf.obj_type == TYPE_CHARACTER
            || (cstate == 3000
                && ((self_x < cand.x && cand.x_velocity < 0.0)
                    || (cand.x < self_x && cand.x_velocity > 0.0)));
        if !eligible {
            continue;
        }
        let hostile = !(cand.team == self_team || (mode == 1 && self_team != 5 && cand.team != 5));
        if hostile && cand.hp > 0 && cstate != STATE_LYING && cand.blink_time.abs() < 3 {
            let d = (cand.z - self_z).abs() + (cand.x - self_x).abs();
            if d < nearest_distance {
                nearest_distance = d;
                target_id = i as i32;
            }
        }
    }

    if target_id >= 0 && (pool.slots[target_id as usize].z - self_z).abs() < 15 {
        close_target = 1;
    }

    // 5. Target acquisition Pass 2 (lying / blinking nearby enemy when not catching)
    if self_frame.state != STATE_CATCHING {
        for i in pool.occupied_from(0) {
            if i == ai_id {
                continue;
            }
            let cand = &pool.slots[i];
            let Some(cf) = db.file(cand.file_idx) else {
                continue;
            };
            let Some(cfr) = cf.frames.get_or_blank(cand.frame_id1 as usize) else {
                continue;
            };
            let hostile =
                !(cand.team == self_team || (mode == 1 && self_team != 5 && cand.team != 5));
            if hostile && cand.hp > 0 && (cfr.state == STATE_LYING || cand.blink_time.abs() >= 3) {
                let dz_c = (cand.z - self_z).abs();
                let dx_c = (cand.x - self_x).abs();
                if dz_c + dx_c < moving_distance && dz_c < 40 && dx_c < 250 {
                    target_id = i as i32;
                    moving_distance = dz_c + dx_c;
                }
            }
        }
    }

    // 6. Sticky target retention (ai_sticky_enemy_hostility_gate_p6)
    let prev = pool.slots[ai_id].enemy;
    let prev_valid = prev >= 0
        && (prev as usize) < MAX_OBJECTS
        && (prev as usize) != ai_id
        && pool.exists[prev as usize];
    let keep_prev = if prev_valid {
        let p = &pool.slots[prev as usize];
        let prev_hostile = !(p.team == self_team || (mode == 1 && self_team != 5 && p.team != 5));
        prev_hostile
            && p.hp > 0
            && rng.next(0x13, 30) > 0
            && db
                .file(p.file_idx)
                .is_some_and(|f| f.obj_type == TYPE_CHARACTER)
    } else {
        false
    };
    if keep_prev {
        target_id = prev;
    } else {
        pool.slots[ai_id].enemy = target_id;
    }

    copy_and_clear_keys(&mut pool.slots[ai_id]);
    let saved_target = target_id;

    if target_id >= 0 {
        // 7. Hazard & item scan (20..399)
        let (mut right, mut left, mut deeper, mut shallower) = (0i32, 0i32, 0i32, 0i32);
        let (mut danger_aligned, mut danger_near, mut found) = (0i32, 0i32, 0i32);

        for k in pool.occupied_from(20) {
            let obj = &pool.slots[k];
            let Some(of) = db.file(obj.file_idx) else {
                continue;
            };
            let Some(ofr) = of.frames.get_or_blank(obj.frame_id1 as usize) else {
                continue;
            };
            let oid = number_known_to(db, self_fidx, obj.file_idx);
            let ostate = ofr.state;

            let mut john_hazard = false;
            if oid == JOHN_BALL_DAT {
                let tenth = (obj.frame_id1 as i32) / 10;
                let healer = matches!(
                    number_known_to(db, obj.file_idx, self_fidx),
                    JOHN_DAT | SORCERER_DAT
                );
                if (tenth == 6 && obj.team != self_team)
                    || (tenth == 5
                        && healer
                        && (self_max_hp - 70 <= self_hp || self_max_hp - 200 <= self_hp)
                        && ((self_max_hp * 3) / 5 <= self_hp || self_hp < self_max_hp - 200)
                        && obj.team == self_team)
                {
                    john_hazard = true;
                }
            }
            if john_hazard {
                let dz_o = (obj.z - self_z).abs();
                danger_near = 1;
                if dz_o < 25 {
                    let dx_o = (obj.x - self_x).abs();
                    if dx_o < 150 {
                        danger_aligned = 1;
                        if dz_o < 20 {
                            if dx_o < 180 {
                                if self_z < obj.z {
                                    deeper = 1;
                                } else {
                                    shallower = 1;
                                }
                            }
                            if self_x < obj.x {
                                right = 1;
                            } else {
                                left = 1;
                            }
                        }
                    }
                }
            }

            if (oid == FIREN_FLAME_DAT && ostate == STATE_BURNING)
                || (oid == FREEZE_COLUMN_DAT && (150..=170).contains(&obj.frame_id1))
            {
                if (obj.x - self_x).abs() < 80 {
                    if self_z + 20 < obj.z {
                        deeper = 1;
                    } else if obj.z < self_z - 20 {
                        shallower = 1;
                    }
                }
                if (obj.z - self_z).abs() < 20 {
                    if self_x + 100 < obj.x {
                        right = 1;
                    } else if obj.x < self_x - 100 {
                        left = 1;
                    }
                }
            }

            let mut skip = false;
            if found == 0 {
                if close_target == 0 && danger_near == 0 {
                    let d_item = (obj.z - self_z).abs() + (obj.x - self_x).abs();
                    if self_wtype == 0
                        && d_item < nearest_distance * 2
                        && d_item < special_distance
                        && (oid / 100 == 1 || oid == ICE_SWORD_DAT)
                        && obj.weapon_type == 0
                        && (ostate == 1004 || ostate == 2004)
                        && !(needs_help && oid == MILK_DAT)
                        && !(cautious && oid == BEER_DAT)
                        && !(self_follow == 1 && oid != MILK_DAT)
                    {
                        target_id = k as i32;
                        special_distance = d_item;
                    }
                }
            } else if found > 1 {
                skip = true;
            }

            if !skip {
                if oid == JOHN_BALL_DAT
                    && (obj.frame_id1 as i32) / 10 == 5
                    && (obj.x - self_x).abs() < 300
                    && (obj.z - self_z).abs() < 90
                    && obj.team == self_team
                {
                    if is_low_health_self(&pool.slots[ai_id]) {
                        target_id = k as i32;
                    }
                    found = 1;
                }
                if strongest && oid == MILK_DAT && ostate == 1004 && self_wtype == 0 {
                    target_id = k as i32;
                    found = 1;
                }
            }
        }

        if danger_near == 1 {
            target_id = saved_target;
        }

        if target_id >= 0 && (target_id as usize) < MAX_OBJECTS {
            let tidx = target_id as usize;
            let tgt_fidx = pool.slots[tidx].file_idx;
            let tgt_info = db.file(tgt_fidx).and_then(|tf| {
                tf.frames
                    .get_or_blank(pool.slots[tidx].frame_id1 as usize)
                    .map(|tfr| {
                        (
                            number_known_to(db, self_fidx, tgt_fidx),
                            tf.obj_type,
                            pool.slots[tidx].state_in(pool.slots[tidx].frame_id1, tfr.state) as i32,
                            pool.slots[tidx].x,
                            pool.slots[tidx].z,
                            pool.slots[tidx].x_velocity,
                            pool.slots[tidx].hp,
                            pool.slots[tidx].blink_time,
                            pool.slots[tidx].facing,
                        )
                    })
            });

            if let Some((
                tgt_file_id,
                tgt_type,
                target_state,
                tgt_x,
                tgt_z,
                tgt_vx,
                tgt_hp,
                tgt_blink,
                tgt_facing,
            )) = tgt_info
            {
                let self_slot = &pool.slots[ai_id];
                let self_state = self_slot.state_in(self_slot.frame_id1, self_frame.state) as i32;
                let cid = self_file.original_id;

                // Obstacle breaker attack
                if rng.next(0x14, skill5 + 8) == 0 {
                    let s = &mut pool.slots[ai_id];
                    if s.blocked_up || s.blocked_down || s.blocked_left || s.blocked_right {
                        s.holding_attack = false;
                        s.click_attack = true;
                    }
                }

                // Defend oncoming flying ball
                if target_state == 3000 {
                    let s = &mut pool.slots[ai_id];
                    if self_state != STATE_DEFEND as i32
                        && rng.next(0x15, skill3) == 0
                        && ((s.x < tgt_x && tgt_x < s.x + 200 && tgt_vx < 0.0)
                            || (tgt_x < s.x && s.x - 200 < tgt_x && tgt_vx > 0.0))
                    {
                        s.holding_defend = false;
                        s.click_defend = true;
                    }
                    if s.x < tgt_x && s.facing == FACING_LEFT {
                        s.click_right = true;
                    }
                    if tgt_x < s.x && s.facing == FACING_RIGHT {
                        s.click_left = true;
                    }
                    return;
                }

                // Follow/stay order drinking & braking
                if self_follow == 1 {
                    let wslot = pool.slots[ai_id].weapon_id;
                    if self_wtype > 0 && wslot >= 0 && (wslot as usize) < MAX_OBJECTS {
                        let weapon_fidx = pool.slots[wslot as usize].file_idx;
                        let wid = number_known_to(db, self_fidx, weapon_fidx);
                        if wid == MILK_DAT || wid == BEER_DAT {
                            let s = &mut pool.slots[ai_id];
                            s.holding_attack = false;
                            s.click_attack = true;
                            return;
                        }
                    }
                    let s = &mut pool.slots[ai_id];
                    if s.x < tgt_x && s.facing == FACING_LEFT {
                        s.click_right = true;
                    }
                    if tgt_x < s.x && s.facing == FACING_RIGHT {
                        s.click_left = true;
                    }
                    if self_state == STATE_RUNNING as i32 {
                        if s.facing == FACING_LEFT {
                            s.click_right = true;
                        }
                        if s.facing == FACING_RIGHT {
                            s.click_left = true;
                        }
                    }
                }

                let tgt_far = far_from(&pool.slots[ai_id], &pool.slots[tidx]);

                // Item pickup
                if target_state == 1004 || target_state == 2004 {
                    if !(self_follow != 0
                        && tgt_far
                        && tgt_file_id != MILK_DAT
                        && tgt_file_id != BEER_DAT)
                    {
                        let s = &mut pool.slots[ai_id];
                        if s.x > tgt_x + 6 {
                            s.click_left = true;
                            if s.x > tgt_x + 250 && rng.next(0x16, skill3 + 3) == 0 {
                                s.holding_left = false;
                            }
                            if s.x < tgt_x + 100
                                && self_state == STATE_RUNNING as i32
                                && s.facing == FACING_LEFT
                            {
                                s.click_right = true;
                            }
                        } else if s.x < tgt_x - 6 {
                            if edge_flag == 0 {
                                s.click_right = true;
                            }
                            if s.x < tgt_x - 250
                                && rng.next(0x17, skill3 + 3) == 0
                                && edge_flag == 0
                            {
                                s.holding_right = false;
                            }
                            if s.x > tgt_x - 100
                                && self_state == STATE_RUNNING as i32
                                && s.facing == FACING_RIGHT
                            {
                                s.click_left = true;
                            }
                        }
                        if s.z < tgt_z - 3 {
                            s.click_down = true;
                        } else if tgt_z < s.z - 3 {
                            s.click_up = true;
                        }
                    }
                    let s = &mut pool.slots[ai_id];
                    if (tgt_z - s.z).abs() <= 3 && (tgt_x - s.x).abs() <= 6 {
                        s.holding_attack = false;
                        s.click_attack = true;
                    }
                    return;
                }

                // Wait nearby if target is lying / blinking
                if !(self_follow != 0 && tgt_far)
                    && (target_state == STATE_LYING as i32 || tgt_blink.abs() >= 3)
                {
                    let s = &mut pool.slots[ai_id];
                    if width_limit - 30 < tgt_x {
                        s.click_left = true;
                        s.holding_left = false;
                        return;
                    }
                    if tgt_x < 30 {
                        s.click_right = true;
                        s.holding_right = false;
                        return;
                    }
                    if (tgt_z - s.z).abs() > 45 && (tgt_x - s.x).abs() > 350 {
                        return;
                    }
                    if s.x < tgt_x {
                        s.click_left = true;
                        if rng.next(0x18, skill20 + 35) == 0 {
                            s.holding_left = false;
                        }
                    } else {
                        s.click_right = true;
                        if rng.next(0x19, skill20 + 35) == 0 {
                            s.holding_right = false;
                        }
                    }
                    if tgt_z < s.z || tgt_z < params.zboundary_min + 10 {
                        s.click_down = true;
                    } else {
                        s.click_up = true;
                    }
                    return;
                }

                // Walk into friendly John healing ball
                if tgt_file_id == JOHN_BALL_DAT {
                    let s = &mut pool.slots[ai_id];
                    if tgt_x > s.x + 7 {
                        s.click_right = true;
                    } else if tgt_x < s.x - 7 {
                        s.click_left = true;
                    }
                    if tgt_z > s.z + 2 {
                        s.click_down = true;
                    } else if tgt_z < s.z - 2 {
                        s.click_up = true;
                    }
                    return;
                }

                // Character-specific special moves (0x00403A40)
                if ai_evaluate_character_special(
                    pool,
                    db,
                    rng,
                    tidx,
                    ai_id,
                    self_state,
                    target_state,
                    danger_aligned,
                    nearest_distance,
                    close_target,
                    width_limit,
                    edge_flag,
                    skill5,
                ) {
                    return;
                }

                // Approach / Keep distance
                if !(self_follow != 0 && tgt_far) {
                    let s_facing = pool.slots[ai_id].facing;
                    if (right == 1 || edge_flag == 1)
                        && self_state == STATE_RUNNING as i32
                        && s_facing == FACING_RIGHT
                    {
                        pool.slots[ai_id].click_left = true;
                    }
                    if left == 1 && self_state == STATE_RUNNING as i32 && s_facing == FACING_LEFT {
                        pool.slots[ai_id].click_right = true;
                    }

                    // ai_abs_kite_and_ntsd_melee_approach_p6
                    let is_ranged_archer =
                        !self_is_ntsd && matches!(cid, HENRY_DAT | RUDOLF_DAT | HUNTER_DAT);
                    let keep_dist = is_ranged_archer
                        || (mode == 1
                            && tgt_type == TYPE_CHARACTER
                            && ai_id >= 20
                            && self_team != 5
                            && (tgt_hp > self_hp * 2 || (self_hp <= 100 && self_max_hp > 100)));

                    if keep_dist {
                        let s = &mut pool.slots[ai_id];
                        if (tgt_x > s.x + 170
                            || ((tgt_x > s.x + 150
                                || (self_state == STATE_DEFEND as i32 && tgt_x > s.x))
                                && s.facing == FACING_LEFT))
                            && right == 0
                            && edge_flag == 0
                        {
                            s.click_right = true;
                            if rng.next(0x1a, skill20 + 35) == 0 {
                                s.holding_right = false;
                            }
                        }
                        if (tgt_x < s.x - 170
                            || ((tgt_x < s.x - 150
                                || (self_state == STATE_DEFEND as i32 && tgt_x < s.x))
                                && s.facing == FACING_RIGHT))
                            && left == 0
                        {
                            s.click_left = true;
                            if rng.next(0x1b, skill20 + 35) == 0 {
                                s.holding_left = false;
                            }
                        }
                    } else if self_state != STATE_FIRE_RUN as i32 {
                        let s = &mut pool.slots[ai_id];
                        if (tgt_x > s.x + 60 || (tgt_x > s.x && s.facing == FACING_LEFT))
                            && right == 0
                            && (edge_flag == 0 || s.facing == FACING_LEFT)
                        {
                            s.click_right = true;
                            if rng.next(0x1c, skill20 + 35) == 0 {
                                s.holding_right = false;
                            }
                        }
                        if (tgt_x < s.x - 60 || (tgt_x < s.x && s.facing == FACING_RIGHT))
                            && left == 0
                        {
                            s.click_left = true;
                            if rng.next(0x1d, skill20 + 35) == 0 {
                                s.holding_left = false;
                            }
                        }
                    }

                    let dir_hazard = right == 1 || left == 1;
                    let s = &mut pool.slots[ai_id];
                    if ((tgt_z > s.z + 3 && danger_aligned == 0) || (dir_hazard && shallower == 1))
                        && deeper == 0
                        && self_state != STATE_FIRE_RUN as i32
                    {
                        s.click_down = true;
                    }
                    if ((tgt_z < s.z - 3 && danger_aligned == 0) || (dir_hazard && deeper == 1))
                        && shallower == 0
                        && self_state != STATE_FIRE_RUN as i32
                    {
                        s.click_up = true;
                    }
                }

                // Held weapon / drink decision (0x00408CB0)
                if self_wtype > 0
                    && ai_evaluate_weapon_decision(
                        pool,
                        db,
                        rng,
                        tidx,
                        ai_id,
                        self_state,
                        target_state,
                        close_target,
                        danger_aligned,
                        width_limit,
                        edge_flag,
                        skill3,
                        skill5,
                        skill15,
                        params,
                    ) == 0
                {
                    return;
                }

                // Reactive defend
                if rng.next(0x1e, skill * 7 + 10) == 0
                    && (target_state == STATE_ATTACKING as i32 || target_state / 100 == 3)
                    && (tgt_z - self_z).abs() < 9
                    && ((tgt_facing == FACING_RIGHT && tgt_x < self_x)
                        || (tgt_facing == FACING_LEFT && self_x < tgt_x))
                {
                    pool.slots[ai_id].click_defend = true;
                }

                // Random jump
                if !(self_follow != 0 && tgt_far)
                    && rng.next(0x1f, (skill * 5 + 10) * 2) < 3
                    && rng.next(0x20, 20) < 3
                    && target_state != STATE_LYING as i32
                {
                    pool.slots[ai_id].click_jump = true;
                }

                let archer_or_ninja =
                    !self_is_ntsd && matches!(cid, HENRY_DAT | RUDOLF_DAT | HUNTER_DAT);
                let self_vx_i = pool.slots[ai_id].x_velocity as i32;
                if !(archer_or_ninja && target_state != STATE_DIZZY as i32)
                    && ((tgt_x - self_vx_i * 2) - self_x).abs() < 80
                    && (tgt_z - self_z).abs() < 5
                    && rng.next(0x21, skill3 + 3) == 0
                    && target_state != STATE_LYING as i32
                {
                    pool.slots[ai_id].click_attack = true;
                }

                // Ranged attacks & corner kite. 0x004094B0 takes no absolute value of the distance in
                // x, so whoever stands to the right of the target backs off however far it is.
                let too_close = tgt_x - self_x < 100 && (tgt_z - self_z).abs() < 80;
                let mut face_attack = false;
                if self_wtype == 0 && target_state == STATE_DIZZY as i32 && archer_or_ninja {
                    if ((tgt_x - self_vx_i * 2) - self_x).abs() < 350
                        && (tgt_z - self_z).abs() < 5
                        && rng.next(0x22, skill3 + 3) == 0
                    {
                        face_attack = true;
                    }
                } else if self_wtype == 0
                    && target_state != STATE_DIZZY as i32
                    && (archer_or_ninja || (!self_is_ntsd && cid == JAN_DAT))
                {
                    let kite = too_close && rng.next(0x23, skill3 + 2) == 0;
                    if kite && self_state != STATE_DEFEND as i32 {
                        if !(self_follow != 0 && tgt_far) {
                            edge_move(&mut pool.slots[ai_id], tgt_x, width_limit);
                        }
                        if !(self_follow != 0 && tgt_far) && rng.next(0x24, 17) == 0 {
                            pool.slots[ai_id].click_jump = true;
                        }
                    } else if ((tgt_x - self_vx_i * 2) - self_x).abs() < 300
                        && (tgt_z - self_z).abs() < 5
                        && rng.next(0x25, skill3 + 3) == 0
                        && target_state != STATE_LYING as i32
                    {
                        face_attack = true;
                    }
                } else if (tgt_hp > self_hp * 2 || (self_hp <= 100 && self_max_hp > 100))
                    && mode == 1
                    && tgt_type == TYPE_CHARACTER
                    && ai_id >= 20
                    && self_team != 5
                {
                    let kite = too_close && rng.next(0x26, skill3 + 2) == 0;
                    if kite && self_state != STATE_DEFEND as i32 {
                        if !(self_follow != 0 && tgt_far) {
                            edge_move(&mut pool.slots[ai_id], tgt_x, width_limit);
                        }
                        if !(self_follow != 0 && tgt_far) && rng.next(0x27, 17) == 0 {
                            pool.slots[ai_id].click_jump = true;
                        }
                    }
                }

                if face_attack {
                    let s = &mut pool.slots[ai_id];
                    if (s.x < tgt_x && s.facing == FACING_RIGHT)
                        || (tgt_x <= s.x && s.facing == FACING_LEFT)
                    {
                        s.click_attack = true;
                    }
                }

                // Combat dodge / roll & follow-up punch (0x004034F0)
                ai_evaluate_dodge(
                    pool,
                    db,
                    rng,
                    tidx,
                    ai_id,
                    target_state,
                    right,
                    left,
                    skill3,
                    skill5,
                );
                return;
            }
        }
    }

    // 8. No-target edge fallback & special-move cancel (Firen / Dennis / Mark)
    if edge_flag == 1 {
        pool.slots[ai_id].click_left = true;
    }

    // ai_no_target_cancel_edition_gate_p6
    if !self_is_ntsd {
        let mut self_cid = self_file.original_id;
        if self_edition.is_kate() && self_cid == 3 {
            self_cid = FIREN_DAT;
        } else if self_edition.is_kate() && self_cid == 7 {
            self_cid = 0;
        }
        let f1 = pool.slots[ai_id].frame_id1 as i32;
        if (self_cid == FIREN_DAT && (255..=261).contains(&f1))
            || (self_cid == DENNIS_DAT && (280..=290).contains(&f1))
            || (self_cid == MARK_DAT && (240..=245).contains(&f1))
        {
            pool.slots[ai_id].click_defend = true;
        }
    }
}

/// Bat in Kate's editions, who has another number than in 2.0a.
const KATE_BAT_ID: u32 = 56;
/// The frames his beam repeats. Defend leads out of all of them.
const KATE_BAT_BEAM: std::ops::RangeInclusive<u32> = 244..=251;
/// Katian in Kate's second and third edition.
const KATIAN_ID: u32 = 52;
/// The frame in which she holds somebody. It is the only one of its kind that neither weakens her
/// grip nor hurts the one she holds, so it can last for ever.
const KATIAN_HOLD: u32 = 121;
/// In every tick one chance in this many to end the move, so it lasts a second on average.
const END_MOVE_ODDS: i32 = 30;

/// Evaluates AI behavior and returns synthesized `InputState`.
pub fn ai_evaluate_behavior(
    pool: &mut ObjectPool,
    db: &AssetDb,
    rng: &mut Lf2Prng,
    ai_slot: ObjSlot,
    difficulty: AiDifficulty,
) -> InputState {
    let ai_id = ai_slot.as_usize();
    if ai_id >= MAX_OBJECTS || !pool.exists[ai_id] {
        return InputState::default();
    }
    if db.file(pool.slots[ai_id].file_idx).is_none()
        || pool.slots[ai_id].hp <= 0
        || pool.slots[ai_id].fall > 0
    {
        return InputState::default();
    }
    let params = AiWorldParams {
        difficulty: difficulty.to_binary(),
        ..Default::default()
    };
    ai_control_object(pool, db, rng, ai_slot, &params);
    clicks_to_input_state(&pool.slots[ai_id])
}

/// Presses the key that ends a move which Kate's characters keep up until then.
///
/// The original picks the special moves of a computer by the number of its character and knows none
/// of Kate's numbers. [`ai_evaluate_character_special`] fills that gap, and with the moves the
/// computer needs to know how to end them. Otherwise it goes on for good and nobody else can act.
/// `edition` is the one that the character comes from.
pub(crate) fn ai_end_endless_move(
    object: &mut Object,
    edition: Edition,
    file: &FileDef,
    rng: &mut Lf2Prng,
) {
    if !edition.is_kate() {
        return;
    }
    // Bat's beam costs 1.3 MP a tick, which is less than he recovers when his HP is low.
    if file.original_id == KATE_BAT_ID
        && KATE_BAT_BEAM.contains(&object.frame_id1)
        && rng.next(0x63, END_MOVE_ODDS) == 0
    {
        object.click_defend = true;
        object.holding_defend = false;
        object.click_attack = false;
        object.click_jump = false;
    }
    // Whom Katian holds never slips from her hands. Computers strike a target within 80, but at the
    // edge of the stage the one she holds stays behind and the distance grows beyond that.
    if file.original_id == KATIAN_ID
        && object.frame_id1 == KATIAN_HOLD
        && rng.next(0x64, END_MOVE_ODDS) == 0
    {
        object.click_attack = true;
        object.holding_attack = false;
        object.click_defend = false;
        object.click_jump = false;
    }
}
