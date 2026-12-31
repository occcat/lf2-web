//! Pure-Rust 400-slot `ObjectPool` and `Object` state (zero `union`, zero raw pointers,
//! preserving all 3 critical unified shared-state fields and `a7a3cc7` sentinel fixes).

use crate::events::HitSpark;
use lf2_core::{FileIdx, ObjSlot, MAX_OBJECTS};
use lf2_lua::EntityVars;

/// Every speed of an object that the original has just built (`0x004061D0`), and all that the hits of
/// its first tick add to.
pub(crate) const NEWBORN_SPEED: f64 = 0.1;

/// How many ticks in a row an enemy without HP has been beyond the reach of the players, see
/// [`OUT_OF_REACH_TICKS`](crate::OUT_OF_REACH_TICKS).
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct OutOfReach(pub u16);

/// For how many ticks this has been one of the only enemies left, and nobody could hit any of them, see
/// [`UNTOUCHABLE_TICKS`](crate::UNTOUCHABLE_TICKS).
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Untouchable(pub u16);

/// For how many ticks a character on the ground has been in a move that only a landing ends, see
/// [`OVERDUE_LANDING_TICKS`](crate::OVERDUE_LANDING_TICKS).
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct OverdueLanding(pub u16);

/// For how many ticks a character has been in a frame that only a signal ends, see
/// [`LOST_SIGNAL_TICKS`](crate::LOST_SIGNAL_TICKS).
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct LostSignal(pub u16);

/// 0 for everybody whose HP F9 has not taken. For the others, one more than the ticks they have gone on
/// since then, see [`SWEPT_TICKS`](crate::SWEPT_TICKS).
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Swept(pub u16);

/// Single entity in the 400-slot LF2 world (`object_t`, 100% safe value semantics).
///
/// `Copy` lets the compiler move the whole pool with one `memcpy`. Field by field it takes three
/// times as long in Wasm, and an 8-frame rollback copies the pool nine times. Outside of that,
/// borrow a slot rather than copy it: changes to a copy do not reach the pool.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Object {
    /// How many objects this slot has held so far, this one included. Tells a new object from the one
    /// that was there before it.
    ///
    /// The simulation compares it with [`Self::master_births`] and does nothing else with it: two
    /// computers in a match may have counted from different numbers.
    pub births: u32,
    pub file_idx: FileIdx,

    pub move_counter: u32,
    /// Signed double-tap run timer (`run_counter` / `dash_counter`).
    pub dash_counter: i32,
    /// Unified shared field `U02 (@0x008)`: invincibility & blink timer (`!= 0` => invincible).
    pub blink_time: i32,

    pub x: i32,
    pub y: i32,
    pub z: i32,
    pub attacks: u32,

    pub pic_x_gain: f64,
    pub y_accl: f64,
    pub z_accl: f64,
    pub x_velocity: f64,
    pub y_velocity: f64,
    pub z_velocity: f64,
    pub x_position: f64,
    pub y_position: f64,
    pub z_position: f64,

    pub frame_id1: u32,
    pub frame_id2: u32,
    pub frame_id3: u32,
    pub frame_id4: u32,
    /// Frame that the walking cycle chose on this tick (`u32::MAX` = none). Only passes from the input
    /// of an object to its frame advance within the same tick.
    pub walk_frame: u32,
    pub facing: u8,

    pub cpoint_hurt: i32,
    pub wait_counter: i32,
    /// Slot index of victim being held (`-1` when not catching).
    pub cpoint_catcher: i32,
    /// Slot index of catcher holding this victim (`-1` when not caught).
    pub cpoint_caught: i32,
    pub cpoint_hold_timer: i32,

    pub weapon_type: i32,
    pub weapon_id: i32,
    pub holder_id: i32,

    pub fall: i32,
    pub shaking: i32,
    pub bdefend: i32,

    // Press countdown timers (0..=5)
    pub attack_press: i8,
    pub jump_press: i8,
    pub defend_press: i8,
    pub defend_lock: i8,
    pub right_press: i8,
    pub left_press: i8,
    pub up_press: i8,
    pub down_press: i8,

    // Previous-tick held inputs
    pub holding_up: bool,
    pub holding_down: bool,
    pub holding_left: bool,
    pub holding_right: bool,
    pub holding_attack: bool,
    pub holding_jump: bool,
    pub holding_defend: bool,

    // Current-tick active inputs
    pub click_up: bool,
    pub click_down: bool,
    pub click_left: bool,
    pub click_right: bool,
    pub click_attack: bool,
    pub click_jump: bool,
    pub click_defend: bool,

    // 9 special-move combo stage trackers (0..=3)
    pub click_dra: u8,
    pub click_dla: u8,
    pub click_dua: u8,
    pub click_dda: u8,
    pub click_drj: u8,
    pub click_dlj: u8,
    pub click_duj: u8,
    pub click_ddj: u8,
    pub click_dja: u8,

    pub curing_hp: i32,
    pub heal_timer: i32,

    pub flag_e8: u8,
    pub has_arest: u8,
    pub can_hit_flag: i8,
    pub flag_eb: u8,

    pub arest: i32,
    pub vrest_of_objects: [u8; MAX_OBJECTS],
    pub injured_of_attack: [i32; 20],
    pub itr_of_attack: [u8; 20],
    pub successful_attacks: i32,
    pub attackable_distance: i32,
    pub vulnerable_distance: i32,

    /// Slot of the master of a clone, or -1.
    pub clone: i32,
    /// [`Self::births`] of that slot when the clone came into being. The slot of a master who has
    /// left goes to the next object, which is not the master.
    pub master_births: u32,
    /// Unified shared field `U12 (@0x2F8)`: weapon thrower / deflected-team reference.
    /// Defaults to `None` (equivalent to C++ sentinel `1000`, NEVER `Some(ObjSlot(0))`!).
    pub thrower_slot: Option<ObjSlot>,

    pub hp: i32,
    pub dark_hp: i32,
    pub max_hp: i32,
    pub mp: i32,
    pub reserve: i32,
    pub join_reserve: i32,
    pub join_hp: i32,
    pub pic_no_gain: i32,
    pub weapon_hp: i32,
    pub thrown_injury: i32,
    pub uid: i32,

    /// Unified shared field `U16 (@0x328)`: `-1` = none, `1` = fused Firzen.
    pub fusion_state: i32,
    pub fusion_partner: Option<ObjSlot>,
    pub fusion_self_id: i32,
    pub fusion_partner_id: i32,
    pub firen_counter: u32,
    /// Rudolf copy transform target file ID (`-1` = unset, `a7a3cc7` / `b2e6307` fix).
    pub transformed_to_id: i32,

    pub armor_multiplier: u32,
    pub player_index: i32,
    pub total_attack: u32,
    pub hp_lost: u32,
    pub mp_used: u32,
    pub owner: i32,
    pub kills: u32,
    pub get_weapon_counter: u32,
    pub enemy: i32,
    pub team: u32,

    pub spark_count: usize,
    pub sparks: [HitSpark; 10],

    pub blocked_up: bool,
    pub blocked_down: bool,
    pub blocked_left: bool,
    pub blocked_right: bool,
    pub chase_target: i32,
    pub ai_target_x: i32,
    pub ai_target_z: i32,
    pub follow_order: i32,
    pub input_history: [i32; 5],
    pub out_of_reach: OutOfReach,
    pub untouchable: Untouchable,
    pub overdue_landing: OverdueLanding,
    pub lost_signal: LostSignal,
    /// Set by F9, and counts until the enemy falls.
    pub swept: Swept,

    /// Rollback-safe POD blackboard (`72 B`, `Copy`) for `lf2-lua` scripts (`self.vars`).
    pub vars: EntityVars,
    /// Inline POD UTF-8 tag for `ctx.find_tagged("boss")` (zero heap allocation).
    pub tag: [u8; 24],
    pub tag_len: u8,
    /// True once `lf2-lua`'s `on_spawn` hook has executed for this entity instance.
    pub lua_spawn_notified: bool,
    /// Last `frame_id1` delivered to `lf2-lua`'s `on_frame_enter` (`u32::MAX` = none).
    pub lua_last_frame_notified: u32,
}

impl Default for Object {
    fn default() -> Self {
        Self::new()
    }
}

impl Object {
    /// Initializes an `Object` matching `0x004061d0` (`object_init`) + `init_rudolf_copy_target`.
    pub fn new() -> Self {
        Self {
            births: 0,
            file_idx: FileIdx::NONE,
            move_counter: 0,
            dash_counter: 0,
            blink_time: 0,
            x: 0,
            y: 0,
            z: 0,
            attacks: 0,
            pic_x_gain: 0.0,
            y_accl: 0.0,
            z_accl: 0.0,
            x_velocity: 0.0,
            y_velocity: 0.0,
            z_velocity: 0.0,
            x_position: 0.0,
            y_position: 0.0,
            z_position: 0.0,
            frame_id1: 0,
            frame_id2: 0,
            frame_id3: 0,
            frame_id4: 0,
            walk_frame: u32::MAX,
            facing: 0,
            cpoint_hurt: 0,
            wait_counter: 0,
            cpoint_catcher: -1,
            cpoint_caught: -1,
            cpoint_hold_timer: 0,
            weapon_type: 0,
            weapon_id: 0,
            holder_id: 0,
            fall: 0,
            shaking: 0,
            bdefend: 0,
            attack_press: 0,
            jump_press: 0,
            defend_press: 0,
            defend_lock: 0,
            right_press: 0,
            left_press: 0,
            up_press: 0,
            down_press: 0,
            holding_up: false,
            holding_down: false,
            holding_left: false,
            holding_right: false,
            holding_attack: false,
            holding_jump: false,
            holding_defend: false,
            click_up: false,
            click_down: false,
            click_left: false,
            click_right: false,
            click_attack: false,
            click_jump: false,
            click_defend: false,
            click_dra: 0,
            click_dla: 0,
            click_dua: 0,
            click_dda: 0,
            click_drj: 0,
            click_dlj: 0,
            click_duj: 0,
            click_ddj: 0,
            click_dja: 0,
            curing_hp: 0,
            heal_timer: 0,
            flag_e8: 0,
            has_arest: 0,
            can_hit_flag: 0,
            flag_eb: 0,
            arest: 0,
            vrest_of_objects: [0; MAX_OBJECTS],
            injured_of_attack: [0; 20],
            itr_of_attack: [0; 20],
            successful_attacks: 0,
            attackable_distance: 1000,
            vulnerable_distance: 1000,
            clone: -1,
            master_births: 0,
            thrower_slot: None,
            hp: 500,
            dark_hp: 500,
            max_hp: 500,
            mp: 500,
            reserve: 0,
            join_reserve: 0,
            join_hp: 0,
            pic_no_gain: 0,
            weapon_hp: 1000,
            thrown_injury: 0,
            uid: -1,
            fusion_state: -1,
            fusion_partner: None,
            fusion_self_id: 0,
            fusion_partner_id: 0,
            firen_counter: 0,
            transformed_to_id: -1,
            armor_multiplier: 0,
            player_index: 0,
            total_attack: 0,
            hp_lost: 0,
            mp_used: 0,
            owner: -1,
            kills: 0,
            get_weapon_counter: 0,
            enemy: -1,
            team: 0,
            spark_count: 0,
            sparks: [HitSpark::default(); 10],
            blocked_up: false,
            blocked_down: false,
            blocked_left: false,
            blocked_right: false,
            chase_target: -1,
            ai_target_x: -1000,
            ai_target_z: -1000,
            follow_order: 0,
            input_history: [0; 5],
            out_of_reach: OutOfReach(0),
            untouchable: Untouchable(0),
            overdue_landing: OverdueLanding(0),
            lost_signal: LostSignal(0),
            swept: Swept(0),
            vars: EntityVars::new(),
            tag: [0; 24],
            tag_len: 0,
            lua_spawn_notified: false,
            lua_last_frame_notified: u32::MAX,
        }
    }

    /// Slot of the fighter who merged into this one and returns there when the fusion ends.
    #[inline]
    pub fn hidden_partner(&self) -> Option<usize> {
        self.fusion_partner
            .filter(|_| self.fusion_state >= 0)
            .map(ObjSlot::as_usize)
    }

    /// Sets the inline POD entity tag (truncated cleanly to 24 UTF-8 bytes).
    pub fn set_tag(&mut self, tag: &str) {
        self.tag = [0; 24];
        let mut len = 0usize;
        for ch in tag.chars() {
            let n = ch.len_utf8();
            if len + n > self.tag.len() {
                break;
            }
            ch.encode_utf8(&mut self.tag[len..len + n]);
            len += n;
        }
        self.tag_len = len as u8;
    }

    /// Clears the inline POD entity tag.
    #[inline]
    pub fn clear_tag(&mut self) {
        self.tag = [0; 24];
        self.tag_len = 0;
    }

    /// Returns the inline POD entity tag if non-empty.
    #[inline]
    pub fn tag_str(&self) -> Option<&str> {
        let len = (self.tag_len as usize).min(self.tag.len());
        if len == 0 {
            return None;
        }
        std::str::from_utf8(&self.tag[..len]).ok()
    }

    /// Resets this slot in-place with the `0x004061d0` defaults, at rest.
    pub fn reset(&mut self) {
        let births = self.births.wrapping_add(1);
        *self = Self {
            births,
            ..Self::new()
        };
    }

    /// Resets this slot for something that comes into being during the fight, with the speed that
    /// the original leaves it. Whoever releases it sets another, as a rule not in every direction.
    pub fn reset_newborn(&mut self) {
        self.reset();
        (self.x_velocity, self.y_velocity, self.z_velocity) =
            (NEWBORN_SPEED, NEWBORN_SPEED, NEWBORN_SPEED);
        (self.pic_x_gain, self.y_accl, self.z_accl) = (NEWBORN_SPEED, NEWBORN_SPEED, NEWBORN_SPEED);
    }

    /// The exact place, of which `x`, `y` and `z` are the whole pixels.
    pub(crate) fn exact_place(&self) -> [f64; 3] {
        [self.x_position, self.y_position, self.z_position]
    }

    pub(crate) fn set_exact_place(&mut self, place: [f64; 3]) {
        [self.x_position, self.y_position, self.z_position] = place;
    }

    /// Unified `U02 (@0x008)` invincibility check (`blink_time != 0`).
    #[inline]
    pub const fn is_invincible(&self) -> bool {
        self.blink_time != 0
    }

    /// Shifts current `click_*` inputs into `holding_*`.
    #[inline]
    pub fn latch_holding_from_click(&mut self) {
        self.holding_up = self.click_up;
        self.holding_down = self.click_down;
        self.holding_left = self.click_left;
        self.holding_right = self.click_right;
        self.holding_attack = self.click_attack;
        self.holding_jump = self.click_jump;
        self.holding_defend = self.click_defend;
    }

    /// Clears all 7 `click_*` buttons.
    #[inline]
    pub fn clear_clicks(&mut self) {
        self.click_up = false;
        self.click_down = false;
        self.click_left = false;
        self.click_right = false;
        self.click_attack = false;
        self.click_jump = false;
        self.click_defend = false;
    }

    /// Clears all 7 `*_press` combo window countdowns.
    #[inline]
    pub fn clear_press_timers(&mut self) {
        self.jump_press = 0;
        self.attack_press = 0;
        self.defend_press = 0;
        self.down_press = 0;
        self.up_press = 0;
        self.left_press = 0;
        self.right_press = 0;
    }
}

/// Fixed 400-slot entity pool preserving original LF2 slot index semantics (`0..8` humans,
/// `10..18` computers, `0..20` replay checksums, `10..400` projectiles, `20..400` stage/opoint,
/// `50..400` hit_Fa).
#[derive(Debug, PartialEq)]
pub struct ObjectPool {
    pub exists: [bool; MAX_OBJECTS],
    pub spawned_this_tick: [bool; MAX_OBJECTS],
    pub active_attackers: Vec<ObjSlot>,
    pub active_targets: Vec<ObjSlot>,
    pub slots: Box<[Object; MAX_OBJECTS]>,
}

impl Clone for ObjectPool {
    /// Heap-backed clone avoiding ~260 KiB `[Object; 400]` stack allocation in debug / wasm32.
    fn clone(&self) -> Self {
        let vec: Vec<Object> = self.slots.to_vec();
        let slots: Box<[Object; MAX_OBJECTS]> = vec
            .into_boxed_slice()
            .try_into()
            .expect("MAX_OBJECTS length");
        Self {
            exists: self.exists,
            spawned_this_tick: self.spawned_this_tick,
            active_attackers: self.active_attackers.clone(),
            active_targets: self.active_targets.clone(),
            slots,
        }
    }

    /// Copies in place, including what is left in unoccupied slots, without allocating.
    fn clone_from(&mut self, source: &Self) {
        // No `..`, so that a new field cannot be forgotten here.
        let Self {
            exists,
            spawned_this_tick,
            active_attackers,
            active_targets,
            slots,
        } = source;
        self.exists = *exists;
        self.spawned_this_tick = *spawned_this_tick;
        self.active_attackers.clone_from(active_attackers);
        self.active_targets.clone_from(active_targets);
        self.slots.copy_from_slice(&slots[..]);
    }
}

impl Default for ObjectPool {
    fn default() -> Self {
        Self::new()
    }
}

/// Goes through the occupied slots of a pool in order, like a loop over all 400 of them that skips the
/// others. It looks at a slot only when it gets there, so whatever comes and goes meanwhile counts.
#[derive(Clone, Copy, Debug)]
pub(crate) struct OccupiedSlots {
    next: usize,
}

impl OccupiedSlots {
    pub const fn from(first: usize) -> Self {
        Self { next: first }
    }

    /// Always inlined, although the web build is made for size: a crowd fills many slots in a row, and
    /// a call for each of them takes longer than to pass over the empty ones.
    #[inline(always)]
    pub fn next(&mut self, pool: &ObjectPool) -> Option<usize> {
        let mut slot = self.next;
        if slot < MAX_OBJECTS && !pool.exists[slot] {
            slot = pass_vacant(&pool.exists, slot);
        }
        self.next = slot + 1;
        (slot < MAX_OBJECTS).then_some(slot)
    }
}

/// The first occupied slot from `slot` on, or [`MAX_OBJECTS`].
#[inline(never)]
fn pass_vacant(exists: &[bool; MAX_OBJECTS], mut slot: usize) -> usize {
    const STEP: usize = 8;
    while slot < MAX_OBJECTS && !exists[slot] {
        let vacant = (exists.get(slot..slot + STEP)).is_some_and(|slots| slots == [false; STEP]);
        slot += if vacant { STEP } else { 1 };
    }
    slot
}

/// [`OccupiedSlots`] of a pool that does not change in the meantime.
pub(crate) struct Occupied<'a> {
    pool: &'a ObjectPool,
    slots: OccupiedSlots,
}

impl Iterator for Occupied<'_> {
    type Item = usize;

    #[inline(always)]
    fn next(&mut self) -> Option<usize> {
        self.slots.next(self.pool)
    }
}

impl ObjectPool {
    /// The occupied slots from `first` on.
    #[inline(always)]
    pub(crate) fn occupied_from(&self, first: usize) -> Occupied<'_> {
        Occupied {
            pool: self,
            slots: OccupiedSlots::from(first),
        }
    }

    pub fn new() -> Self {
        let vec: Vec<Object> = (0..MAX_OBJECTS).map(|_| Object::new()).collect();
        let slots: Box<[Object; MAX_OBJECTS]> = vec
            .into_boxed_slice()
            .try_into()
            .expect("MAX_OBJECTS length");
        Self {
            exists: [false; MAX_OBJECTS],
            spawned_this_tick: [false; MAX_OBJECTS],
            active_attackers: Vec::with_capacity(64),
            active_targets: Vec::with_capacity(64),
            slots,
        }
    }

    /// Clears existence masks and tick flags (`0x00419e40`).
    pub fn clear(&mut self) {
        self.exists = [false; MAX_OBJECTS];
        self.spawned_this_tick = [false; MAX_OBJECTS];
        self.active_attackers.clear();
        self.active_targets.clear();
    }

    /// Clears `vrest_of_objects[slot]` across all live entities (`app.cpp::clear_vrest_for_slot`).
    pub fn clear_vrest_for_slot(&mut self, slot: ObjSlot) {
        let idx = slot.as_usize();
        if idx >= MAX_OBJECTS {
            return;
        }
        for i in 0..MAX_OBJECTS {
            if self.exists[i] {
                self.slots[i].vrest_of_objects[idx] = 0;
            }
        }
    }

    #[inline]
    pub fn is_alive(&self, slot: ObjSlot) -> bool {
        let i = slot.as_usize();
        i < MAX_OBJECTS && self.exists[i]
    }

    #[inline]
    pub fn get(&self, slot: ObjSlot) -> Option<&Object> {
        let i = slot.as_usize();
        if i < MAX_OBJECTS && self.exists[i] {
            Some(&self.slots[i])
        } else {
            None
        }
    }

    #[inline]
    pub fn get_mut(&mut self, slot: ObjSlot) -> Option<&mut Object> {
        let i = slot.as_usize();
        if i < MAX_OBJECTS && self.exists[i] {
            Some(&mut self.slots[i])
        } else {
            None
        }
    }

    /// Safe mutable borrow of two distinct live slots via `slice::split_at_mut`.
    #[inline]
    pub fn pair_mut(&mut self, a: ObjSlot, b: ObjSlot) -> Option<(&mut Object, &mut Object)> {
        let (ia, ib) = (a.as_usize(), b.as_usize());
        if ia == ib
            || ia >= MAX_OBJECTS
            || ib >= MAX_OBJECTS
            || !self.exists[ia]
            || !self.exists[ib]
        {
            return None;
        }
        if ia < ib {
            let (l, r) = self.slots.split_at_mut(ib);
            Some((&mut l[ia], &mut r[0]))
        } else {
            let (l, r) = self.slots.split_at_mut(ia);
            Some((&mut r[0], &mut l[ib]))
        }
    }

    /// Safe mutable borrow of two distinct raw slots regardless of `exists` mask (used during fusion/defusion).
    #[inline]
    pub fn pair_mut_raw(&mut self, a: usize, b: usize) -> Option<(&mut Object, &mut Object)> {
        if a == b || a >= MAX_OBJECTS || b >= MAX_OBJECTS {
            return None;
        }
        if a < b {
            let (l, r) = self.slots.split_at_mut(b);
            Some((&mut l[a], &mut r[0]))
        } else {
            let (l, r) = self.slots.split_at_mut(a);
            Some((&mut r[0], &mut l[b]))
        }
    }

    /// Finds the lowest free slot in `start..MAX_OBJECTS`.
    #[inline]
    pub fn find_free_slot(&self, start: usize) -> Option<ObjSlot> {
        (start..MAX_OBJECTS)
            .find(|&i| !self.exists[i])
            .map(|i| ObjSlot(i as u16))
    }

    /// Counts live entities in the pool.
    #[inline]
    pub fn active_count(&self) -> usize {
        self.exists.iter().filter(|&&e| e).count()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lf2_core::VisualRng;

    /// Objects come and go in the course of a loop, behind it and ahead of it.
    #[test]
    fn occupied_slots_are_those_that_a_loop_over_all_would_find() {
        let mut noise = VisualRng::new(1);
        for occupied in [0, 1, 8, 40, 200, 400] {
            for first in [0, 3, 10, 20, 399, 400] {
                let mut pool = ObjectPool::new();
                for exists in &mut pool.exists {
                    *exists = noise.next_range(400) < occupied;
                }
                let all = (first..MAX_OBJECTS).filter(|&slot| pool.exists[slot]);
                assert!(pool.occupied_from(first).eq(all));

                // The slot that is filled or emptied while the loop is at `slot`.
                let changed_at = |slot: usize| (slot * 177 + 31) % MAX_OBJECTS;
                let mut expected = Vec::new();
                let mut plain = pool.clone();
                for slot in first..MAX_OBJECTS {
                    if plain.exists[slot] {
                        expected.push(slot);
                        plain.exists[changed_at(slot)] ^= true;
                    }
                }
                let mut found = Vec::new();
                let mut slots = OccupiedSlots::from(first);
                while let Some(slot) = slots.next(&pool) {
                    found.push(slot);
                    pool.exists[changed_at(slot)] ^= true;
                }
                assert_eq!(found, expected);
            }
        }
    }
}
