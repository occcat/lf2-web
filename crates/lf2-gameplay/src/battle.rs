//! Battle Mode army configuration, skirmish simulation, and live reserve spawner (`0x00438b40`,
//! `0x00437860`, `0x0043a860`).

use crate::object::ObjectPool;
use lf2_core::{
    Edition, Lf2Prng, FACING_LEFT, FACING_RIGHT, MAX_OBJECTS, TYPE_CHARACTER, TYPE_CRIMINAL,
};
use lf2_data::AssetDb;
use std::collections::BTreeSet;

pub const BATTLE_MULTIPLIER_MIN: i32 = 100;
pub const BATTLE_MULTIPLIER_MAX: i32 = 300;
pub const BATTLE_MULTIPLIER_STEP: i32 = 50;

/// Battle mode troop archetypes (`0x00438B40`).
#[repr(i32)]
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq, Hash)]
pub enum BattleArchetype {
    None = 0,
    Inferior = 1,
    #[default]
    Balanced = 2,
    HeavyGiant = 3,
    CustomAllOut = 4,
    MeleeDominant = 5,
    RangedDominant = 6,
    RandomArmy = 7,
}

/// Per-unit-type deployment slot in an army.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct BattleUnitSlot {
    pub unit_id: i32,
    pub active_count: i32,
    pub reserve_count: i32,
    pub total_quota: i32,
    pub unit_hp: i32,
}

/// Battle army container.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BattleArmy {
    pub army_id: i32,
    pub team_id: i32,
    pub multiplier: i32,
    pub archetype: BattleArchetype,
    pub slots: Vec<BattleUnitSlot>,
    pub casualties: i32,
    pub target_max_active: i32,
}

impl Default for BattleArmy {
    fn default() -> Self {
        Self {
            army_id: 0,
            team_id: 1,
            multiplier: 100,
            archetype: BattleArchetype::Balanced,
            slots: Vec::new(),
            casualties: 0,
            target_max_active: 10,
        }
    }
}

impl BattleArmy {
    pub fn total_active(&self) -> i32 {
        self.slots.iter().map(|s| s.active_count).sum()
    }

    pub fn total_reserve(&self) -> i32 {
        self.slots.iter().map(|s| s.reserve_count).sum()
    }

    pub fn total_troops(&self) -> i32 {
        self.total_active() + self.total_reserve()
    }

    pub fn total_hp(&self) -> i32 {
        self.slots.iter().map(|s| s.active_count * s.unit_hp).sum()
    }

    pub fn is_annihilated(&self) -> bool {
        self.total_active() == 0 && self.total_reserve() == 0
    }
}

pub fn format_battle_multiplier(multiplier: i32) -> String {
    format!("x {}.{}", multiplier / 100, (multiplier % 100) / 10)
}

pub const fn cycle_battle_multiplier_next(current: i32) -> i32 {
    let next = current + BATTLE_MULTIPLIER_STEP;
    if next > BATTLE_MULTIPLIER_MAX {
        BATTLE_MULTIPLIER_MIN
    } else {
        next
    }
}

pub const fn cycle_battle_multiplier_prev(current: i32) -> i32 {
    let prev = current - BATTLE_MULTIPLIER_STEP;
    if prev < BATTLE_MULTIPLIER_MIN {
        BATTLE_MULTIPLIER_MAX
    } else {
        prev
    }
}

/// 1:1 Lift of `0x00438b40` squad active/reserve quota ratio arithmetic.
pub fn calculate_squad_quota(base_active: i32, base_total: i32, scale_or_mult: i32) -> (i32, i32) {
    let scaled_total = (base_total * scale_or_mult) / 3;
    let mut scaled_active = (base_active * scale_or_mult) / 3;
    if scaled_active < 1 && scaled_total > 0 {
        scaled_active = 1;
    }
    let reserve = (scaled_total - scaled_active).max(0);
    (scaled_active, reserve)
}

pub fn apply_archetype_preset(
    army: &mut BattleArmy,
    archetype: BattleArchetype,
    unit_type_count: usize,
) {
    army.archetype = archetype;
    army.slots.clear();
    army.slots
        .resize(unit_type_count, BattleUnitSlot::default());

    if archetype == BattleArchetype::None {
        for (i, slot) in army.slots.iter_mut().enumerate() {
            slot.unit_id = i as i32;
            slot.unit_hp = 500;
        }
        return;
    }

    match archetype {
        BattleArchetype::CustomAllOut => {
            for (i, slot) in army.slots.iter_mut().enumerate() {
                slot.unit_id = i as i32;
                slot.active_count = 2;
                slot.reserve_count = 30;
                slot.total_quota = 32;
                slot.unit_hp = 500;
            }
            if unit_type_count > 1 {
                army.slots[1].active_count = 1;
                army.slots[1].reserve_count = 15;
                army.slots[1].total_quota = 16;
            }
            if unit_type_count > 3 {
                army.slots[3].active_count = 3;
                army.slots[3].reserve_count = 3;
                army.slots[3].total_quota = 6;
            }
            if army.multiplier != 100 {
                for s in &mut army.slots {
                    s.active_count = (s.active_count * army.multiplier) / 100;
                    s.reserve_count = (s.reserve_count * army.multiplier) / 100;
                    if s.active_count < 1 && (s.active_count + s.reserve_count) > 0 {
                        s.active_count = 1;
                    }
                    s.total_quota = s.active_count + s.reserve_count;
                }
            }
        }
        BattleArchetype::MeleeDominant => {
            for (i, slot) in army.slots.iter_mut().enumerate() {
                slot.unit_id = i as i32;
                let (ba, bt, hp) = if i.is_multiple_of(2) {
                    (5, 15, 550)
                } else {
                    (2, 6, 400)
                };
                let (mut act, mut res) = calculate_squad_quota(ba, bt, 3);
                act = (act * army.multiplier) / 100;
                res = (res * army.multiplier) / 100;
                if act < 1 && (act + res) > 0 {
                    act = 1;
                }
                slot.active_count = act;
                slot.reserve_count = res;
                slot.total_quota = act + res;
                slot.unit_hp = hp;
            }
        }
        BattleArchetype::RangedDominant => {
            for (i, slot) in army.slots.iter_mut().enumerate() {
                slot.unit_id = i as i32;
                let (ba, bt, hp) = if i % 2 == 1 {
                    (6, 18, 400)
                } else {
                    (2, 6, 600)
                };
                let (mut act, mut res) = calculate_squad_quota(ba, bt, 3);
                act = (act * army.multiplier) / 100;
                res = (res * army.multiplier) / 100;
                if act < 1 && (act + res) > 0 {
                    act = 1;
                }
                slot.active_count = act;
                slot.reserve_count = res;
                slot.total_quota = act + res;
                slot.unit_hp = hp;
            }
        }
        BattleArchetype::RandomArmy => {
            for (i, slot) in army.slots.iter_mut().enumerate() {
                slot.unit_id = i as i32;
                let mut act = ((1 + (i as i32 % 4)) * army.multiplier) / 100;
                let res = ((3 + (i as i32 * 2)) * army.multiplier) / 100;
                if act < 1 && (act + res) > 0 {
                    act = 1;
                }
                slot.active_count = act;
                slot.reserve_count = res;
                slot.total_quota = act + res;
                slot.unit_hp = 500;
            }
        }
        BattleArchetype::Inferior | BattleArchetype::Balanced | BattleArchetype::HeavyGiant => {
            let (ba, bt, hp) = match archetype {
                BattleArchetype::Inferior => (6, 18, 300),
                BattleArchetype::HeavyGiant => (2, 6, 1000),
                _ => (3, 9, 500),
            };
            for (i, slot) in army.slots.iter_mut().enumerate() {
                slot.unit_id = i as i32;
                slot.unit_hp = hp;
                let (mut act, mut res) = calculate_squad_quota(ba, bt, 3);
                act = (act * army.multiplier) / 100;
                res = (res * army.multiplier) / 100;
                if act < 1 && (act + res) > 0 {
                    act = 1;
                }
                slot.active_count = act;
                slot.reserve_count = res;
                slot.total_quota = act + res;
            }
        }
        BattleArchetype::None => {}
    }
}

/// 1:1 Lift of `FUN_00438b40` authentic 10-slot Battle Mode preset table.
pub fn apply_authentic_battle_preset(army: &mut BattleArmy, preset_id: i32, scale_factor: i32) {
    army.slots.clear();
    army.slots.resize(10, BattleUnitSlot::default());
    for i in 0..10usize {
        let ii = i as i32;
        let (base_active, base_total) = match preset_id {
            1 => {
                if i < 2 {
                    (3, 15)
                } else {
                    (0, 0)
                }
            }
            2 => (1, 6),
            3 => {
                if i == 3 {
                    (3, 6)
                } else {
                    (0, 0)
                }
            }
            4 => (
                if i == 1 {
                    1
                } else if i == 3 {
                    3
                } else {
                    2
                },
                if i == 1 {
                    16
                } else if i == 3 {
                    6
                } else {
                    32
                },
            ),
            _ => (0, 0),
        };
        let (active, reserve) = calculate_squad_quota(base_active, base_total, scale_factor);
        army.slots[i] = BattleUnitSlot {
            unit_id: ii,
            active_count: active,
            reserve_count: reserve,
            total_quota: active + reserve,
            unit_hp: 500,
        };
    }
}

pub fn format_battle_status_hud(man_count: i32, hp: i32, reserve_count: i32) -> String {
    if reserve_count == 0 {
        format!("Man: {man_count:3}      HP: {hp:4}")
    } else {
        format!("Man: {man_count:3}      HP: {hp:4}     Reserve: {reserve_count:3}")
    }
}

pub fn format_stage_hud(stage_code: i32) -> String {
    format!("STAGE {}-{}", stage_code / 10 + 1, stage_code % 10 + 1)
}

pub fn format_survival_stage_hud(survival_stage: i32) -> String {
    format!("Survival Stage: {survival_stage}")
}

pub fn format_battle_replay_filename(
    year: i32,
    month: i32,
    day: i32,
    hour: i32,
    minute: i32,
    second: i32,
) -> String {
    format!("{year:04}{month:02}{day:02}_{hour:02}{minute:02}{second:02}_Battle.lfr")
}

pub fn format_battle_formation(formation: i32, ratio_mode: i32, defense: i32) -> String {
    let mut out = String::from(match formation {
        0 => "Zero",
        1 => "Balanced",
        2 => "Inferior",
        3 => "Ranged attack",
        4 => "Melee attack",
        5 => "Giant",
        6 => "Full",
        _ => "",
    });
    if (1..=5).contains(&formation) {
        match ratio_mode {
            0 => out.push_str("(S)"),
            1 => out.push_str("(M)"),
            2 => out.push_str("(L)"),
            _ => {}
        }
    }
    if defense != 100 {
        if formation != -1 {
            out.push_str("    ");
        }
        out.push_str(&format!(
            "Defense: {}.{}",
            defense / 100,
            (defense % 100) / 10
        ));
    }
    out
}

/// Battle Mode Skirmish & Annihilation Simulator (`battle_skirmish_simulator_t`).
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct BattleSkirmishRuntime {
    pub armies: Vec<BattleArmy>,
    pub battle_over: bool,
    pub winning_team: i32,
}

impl BattleSkirmishRuntime {
    pub fn new() -> Self {
        Self {
            armies: Vec::new(),
            battle_over: false,
            winning_team: -1,
        }
    }

    pub fn reset(&mut self) {
        self.armies.clear();
        self.battle_over = false;
        self.winning_team = -1;
    }

    pub fn add_army(&mut self, army: BattleArmy) {
        self.armies.push(army);
    }

    /// 1:1 Lift of `0x00437860` reinforcement replenishment.
    pub fn replenish_reinforcements(&mut self, army_idx: usize) -> i32 {
        let Some(army) = self.armies.get_mut(army_idx) else {
            return 0;
        };
        if army.total_reserve() == 0 {
            return 0;
        }
        let mut needed = army.target_max_active - army.total_active();
        if needed <= 0 {
            return 0;
        }
        let mut spawned = 0;
        for slot in &mut army.slots {
            while slot.reserve_count > 0 && needed > 0 {
                slot.reserve_count -= 1;
                slot.active_count += 1;
                spawned += 1;
                needed -= 1;
            }
            if needed <= 0 {
                break;
            }
        }
        spawned
    }

    pub fn record_casualty(&mut self, army_idx: usize, slot_idx: usize) {
        if let Some(army) = self.armies.get_mut(army_idx) {
            if let Some(slot) = army.slots.get_mut(slot_idx) {
                if slot.active_count > 0 {
                    slot.active_count -= 1;
                    army.casualties += 1;
                }
            }
        }
        self.replenish_reinforcements(army_idx);
    }

    pub fn step_simulation(&mut self) {
        if self.battle_over {
            return;
        }
        let mut active_teams = BTreeSet::new();
        for army in &self.armies {
            if !army.is_annihilated() {
                active_teams.insert(army.team_id);
            }
        }
        if active_teams.is_empty() {
            self.battle_over = true;
            self.winning_team = -1;
        } else if active_teams.len() == 1 {
            self.battle_over = true;
            self.winning_team = *active_teams.iter().next().unwrap();
        }
    }
}

/// Context for live Battle Mode Army HUD + Reserve Troop Spawner (`0x0043a860`).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BattleHudContext {
    pub slot_count: i32,
    pub unit_ids: [i32; 11],
    pub reserve_counts: [i32; 22],
    pub active_caps: [i32; 22],
    pub bg_width: i32,
    pub bg_zmin: i32,
    pub bg_zmax: i32,
    pub team1_kills_or_deaths: i32,
    pub team2_kills_or_deaths: i32,
    pub team1_formation: i32,
    pub team2_formation: i32,
    pub team1_ratio_mode: i32,
    pub team2_ratio_mode: i32,
    pub team1_defense: i32,
    pub team2_defense: i32,
    pub battle_over: i32,
}

impl Default for BattleHudContext {
    fn default() -> Self {
        Self {
            slot_count: 0,
            unit_ids: [0; 11],
            reserve_counts: [0; 22],
            active_caps: [0; 22],
            bg_width: 1600,
            bg_zmin: 320,
            bg_zmax: 480,
            team1_kills_or_deaths: 0,
            team2_kills_or_deaths: 0,
            team1_formation: 0,
            team2_formation: 0,
            team1_ratio_mode: 0,
            team2_ratio_mode: 0,
            team1_defense: 100,
            team2_defense: 100,
            battle_over: 0,
        }
    }
}

/// Output snapshot computed by `step_battle_mode_spawner_and_hud` (`0x0043a860`).
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct BattleHudResult {
    pub team1_men: i32,
    pub team2_men: i32,
    pub team1_hp: i32,
    pub team2_hp: i32,
    pub team1_reserve_total: i32,
    pub team2_reserve_total: i32,
    pub spawned_count: i32,
    pub team1_line: String,
    pub team2_line: String,
    pub team1_formation_line: String,
    pub team2_formation_line: String,
    pub team2_formation_x: i32,
}

/// Computes edition-specific `pic_no_gain` for Team-1 Battle Mode soldiers (`battle_hud_team1_pic_no_gain_p5`).
#[inline]
pub const fn battle_team1_pic_no_gain(edition: Edition, want_id: i32) -> i32 {
    match edition {
        Edition::Ntsd => {
            if want_id == 30 {
                140
            } else {
                0
            }
        }
        Edition::Kate1 | Edition::Kate2 | Edition::Kate3 if want_id == 30 => 280,
        _ => {
            if want_id == 0x25 {
                0x72
            } else {
                0x8c
            }
        }
    }
}

/// Pure simulation/HUD logic of `render_battle_mode_hud` (`0x0043a860`) without SDL coupling.
pub fn step_battle_mode_spawner_and_hud(
    pool: &mut ObjectPool,
    db: &AssetDb,
    rng: &mut Lf2Prng,
    ctx: &mut BattleHudContext,
) -> BattleHudResult {
    let mut res = BattleHudResult::default();
    let mut active_counts = [0i32; 22];

    for idx in 0..MAX_OBJECTS {
        if !pool.exists[idx] {
            continue;
        }
        let obj = &pool.slots[idx];
        let Some(file) = db.file(obj.file_idx) else {
            continue;
        };

        if obj.player_index > 0 && obj.player_index < 3 && idx > 19 {
            let team_idx = obj.player_index - 1;
            let fid = file.id as i32;
            if ((fid.wrapping_sub(0x1e) as u32) < 10 && fid != 0x26) || fid == 0x7a || fid == 0x7b {
                let sc = ctx.slot_count.clamp(0, 11);
                for slot in 0..sc {
                    if ctx.unit_ids[slot as usize] == fid {
                        let cell = team_idx * ctx.slot_count + slot;
                        if (0..22).contains(&cell) {
                            active_counts[cell as usize] += 1;
                        }
                    }
                }
            }
        }

        if file.obj_type == TYPE_CHARACTER && obj.hp > 0 {
            if obj.team == 1 {
                res.team1_men += 1;
                res.team1_hp += obj.hp;
            } else {
                res.team2_men += 1;
                res.team2_hp += obj.hp;
            }
        }
    }

    if ctx.slot_count > 0 {
        let sc = ctx.slot_count;
        for team_idx in 0..2i32 {
            let team_base = team_idx * sc;
            for slot in 0..sc.min(11) {
                let cell = team_base + slot;
                if !(0..22).contains(&cell) {
                    continue;
                }
                let want_id = ctx.unit_ids[slot as usize];

                // battle_hud_skip_ntsd_33_39_122_123_p6
                if db.edition == Edition::Ntsd && matches!(want_id, 33 | 39 | 122 | 123) {
                    ctx.reserve_counts[cell as usize] = 0;
                    continue;
                }

                if ctx.reserve_counts[cell as usize] > 0
                    && active_counts[cell as usize] < ctx.active_caps[cell as usize]
                {
                    let free_slot = (20..MAX_OBJECTS).find(|&cand| !pool.exists[cand]);
                    if let (Some(fs), Some((fidx, tpl))) = (
                        free_slot,
                        (want_id >= 0)
                            .then(|| db.file_by_id(want_id as u32))
                            .flatten(),
                    ) {
                        pool.exists[fs] = true;
                        let obj = &mut pool.slots[fs];
                        obj.reset();
                        obj.file_idx = fidx;
                        obj.weapon_hp = tpl.weapon_hp;

                        let z_span = ctx.bg_zmax - ctx.bg_zmin;
                        let rz = if z_span > 0 {
                            rng.next(0x128, z_span)
                        } else {
                            0
                        };
                        obj.z = rz + ctx.bg_zmin;
                        obj.x = if team_base == 0 {
                            if tpl.obj_type != TYPE_CHARACTER {
                                50
                            } else {
                                -100
                            }
                        } else if tpl.obj_type == TYPE_CHARACTER {
                            ctx.bg_width + 100
                        } else {
                            ctx.bg_width - 50
                        };
                        obj.x_position = f64::from(obj.x);
                        obj.z_position = f64::from(obj.z);

                        // Exact goto-equivalent HP + pic_no_gain assignment from 0x0043a860
                        let mut hp_val = 500;
                        let mut fallthrough_hp_table = false;
                        if team_base == 0 && tpl.obj_type == TYPE_CHARACTER {
                            obj.pic_no_gain = battle_team1_pic_no_gain(db.edition, want_id);
                            hp_val = 200;
                            fallthrough_hp_table = true;
                        } else if want_id == 0x24 {
                            hp_val = 0xfa;
                        } else {
                            if want_id == 0x25 || want_id == 0x23 || want_id == 0x20 {
                                hp_val = 200;
                            }
                            fallthrough_hp_table = true;
                        }
                        if fallthrough_hp_table {
                            if want_id == 0x27 || want_id == 0x21 {
                                hp_val = 0x96;
                            }
                            if want_id == 0x22 {
                                hp_val = 100;
                            } else {
                                if want_id == 0x1f || want_id == 0x1e {
                                    hp_val = 0x32;
                                }
                                if want_id == 0x7a {
                                    hp_val = 200;
                                }
                            }
                        }

                        obj.mp = 500;
                        obj.dark_hp = hp_val;
                        obj.hp = hp_val;
                        obj.max_hp = hp_val;
                        obj.owner = fs as i32;

                        if tpl.obj_type == TYPE_CHARACTER || tpl.obj_type == TYPE_CRIMINAL {
                            obj.blink_time = 0x14;
                            obj.facing = if ctx.bg_width / 2 < obj.x {
                                FACING_LEFT
                            } else {
                                FACING_RIGHT
                            };
                            obj.team = (team_idx + 1) as u32;
                            obj.player_index = team_idx + 1;
                            obj.y = -300;
                            obj.y_position = -300.0;
                            obj.z_velocity = 0.0;
                        } else {
                            obj.blink_time = 0;
                            obj.team = 0;
                            obj.player_index = team_idx + 1;
                            obj.y = -300;
                            obj.y_position = -300.0;
                        }
                        ctx.reserve_counts[cell as usize] -= 1;
                        res.spawned_count += 1;
                    }
                }
            }
        }
    }

    let mut reserve_totals = [0i32; 2];
    let trooploop = ctx.slot_count - 2;
    if trooploop > 0 && ctx.slot_count > 0 {
        for (t, total) in reserve_totals.iter_mut().enumerate() {
            let base = (t as i32) * ctx.slot_count;
            for i in 0..trooploop {
                let idx = base + i;
                if (0..22).contains(&idx) {
                    *total += ctx.reserve_counts[idx as usize];
                }
            }
        }
    }

    res.team1_reserve_total = reserve_totals[0];
    res.team2_reserve_total = reserve_totals[1];

    ctx.battle_over = 1;
    if reserve_totals[0] > 0 && reserve_totals[1] > 0 {
        ctx.battle_over = 0;
    }
    if res.team1_men > 0 && res.team2_men > 0 {
        ctx.battle_over = 0;
    }

    res.team1_line = format!(
        "Man: {:3}     HP: {:4}     Reserve: {:3}     Die: {:3}",
        res.team1_men, res.team1_hp, reserve_totals[0], ctx.team1_kills_or_deaths
    );
    res.team2_line = format!(
        "Man: {:3}     HP: {:4}     Reserve: {:3}     Die: {:3}",
        res.team2_men, res.team2_hp, reserve_totals[1], ctx.team2_kills_or_deaths
    );
    res.team1_formation_line =
        format_battle_formation(ctx.team1_formation, ctx.team1_ratio_mode, ctx.team1_defense);
    res.team2_formation_line =
        format_battle_formation(ctx.team2_formation, ctx.team2_ratio_mode, ctx.team2_defense);
    res.team2_formation_x = (res.team2_formation_line.len() as i32) * -8 + 0x311;

    res
}
