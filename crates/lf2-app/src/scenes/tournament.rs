//! 1on1 / 2on2 Championship Tournament bracket state machine & scene (`SceneId::Tournament`).
//!
//! Parity: `lf2.exe` `0x00432AB0` (1on1), `0x00434AB0` (2on2), 50-swap PRNG shuffle,
//! boss-advantage CPU simulation with authentic HP degradation, survivor `slot_hp[8]`,
//! and `YYYYMMDD_HHMMSS_<1on1|2on2>_<Prelminar|SemiFinal|Final>.lfr` replay naming.

use crate::input::InputState;
use crate::scenes::{cycle_difficulty_value, step_roster_index, CharSlotUi, HostAction, SceneId};
use lf2_core::{ControlConfig, CtrlAction, GameMode, Lf2Prng, UiSoundId, VirtualKey};
use lf2_data::RosterEntry;

const SEATS: usize = 8;
/// The first seats have keys on this computer, one set for each local player.
const SEATS_WITH_KEYS: usize = 4;

#[repr(u8)]
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq, Hash)]
pub enum TournamentMatchType {
    #[default]
    OneOnOne = 0,
    TwoOnTwo = 1,
}

#[repr(i32)]
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq, Hash)]
pub enum TournamentRound {
    #[default]
    Prelminar = 0,
    SemiFinal = 2,
    Final = 4,
    Champion = 7,
}

#[repr(i32)]
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq, Hash)]
pub enum TournamentDifficulty {
    Crazy = -1,
    Difficult = 0,
    #[default]
    Normal = 1,
    Easy = 2,
}

impl TournamentDifficulty {
    #[inline]
    pub const fn from_i32(v: i32) -> Self {
        match v {
            -1 => Self::Crazy,
            0 => Self::Difficult,
            2 => Self::Easy,
            _ => Self::Normal,
        }
    }
}

#[repr(u8)]
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq, Hash)]
pub enum TournamentController {
    Human = 0,
    #[default]
    Computer = 1,
}

#[repr(u8)]
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq, Hash)]
pub enum TournamentState {
    #[default]
    Reset = 0x14,
    Select = 0x15,
    Shuffle = 0x17,
    Autofill = 0x18,
    Ladder = 0x19,
    MatchSelect = 0x1A,
    ControllerAssign = 0x1B,
    Victory = 0x1D,
}

/// Deterministic wall-clock timestamp used for `.lfr` tournament replay filenames.
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub struct ReplayTimestamp {
    pub year: i32,
    pub month: u32,
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
}

impl Default for ReplayTimestamp {
    fn default() -> Self {
        Self {
            year: 2026,
            month: 1,
            day: 1,
            hour: 0,
            minute: 0,
            second: 0,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TournamentContestant {
    pub slot_id: i32,
    /// `-1` denotes Random until autofilled.
    pub char_id: i32,
    pub controller: TournamentController,
    pub hp: i32,
    pub max_hp: i32,
    pub progress: i32,
    pub is_boss: bool,
    pub name: String,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct TournamentMatch {
    pub match_id: i32,
    pub round: TournamentRound,
    pub team1_slots: Vec<i32>,
    pub team2_slots: Vec<i32>,
    pub is_cpu_vs_cpu: bool,
    pub completed: bool,
    pub winner_team: i32,
    pub replay_filename: String,
}

#[derive(Clone, Debug)]
pub struct TournamentManager {
    pub match_type: TournamentMatchType,
    pub state: TournamentState,
    pub current_round: TournamentRound,
    pub difficulty: TournamentDifficulty,
    pub contestants: Vec<TournamentContestant>,
    pub seed_order: Vec<i32>,
    pub match_history: Vec<TournamentMatch>,
}

impl Default for TournamentManager {
    fn default() -> Self {
        let mut mgr = Self {
            match_type: TournamentMatchType::OneOnOne,
            state: TournamentState::Reset,
            current_round: TournamentRound::Prelminar,
            difficulty: TournamentDifficulty::Normal,
            contestants: Vec::new(),
            seed_order: Vec::new(),
            match_history: Vec::new(),
        };
        mgr.init(TournamentMatchType::OneOnOne, 8);
        mgr
    }
}

impl TournamentManager {
    pub fn new() -> Self {
        Self::default()
    }

    /// Initializes an 8-slot or 16-slot 1on1/2on2 championship bracket (`0x00432AB0` / `0x00434AB0`).
    pub fn init(&mut self, match_type: TournamentMatchType, contestant_count: usize) {
        self.match_type = match_type;
        self.state = TournamentState::Reset;

        let count = match match_type {
            TournamentMatchType::TwoOnTwo => {
                if contestant_count == 8 {
                    self.current_round = TournamentRound::SemiFinal;
                    8
                } else {
                    self.current_round = TournamentRound::Prelminar;
                    16
                }
            }
            TournamentMatchType::OneOnOne => {
                let c = if matches!(contestant_count, 4 | 8 | 16) {
                    contestant_count
                } else {
                    8
                };
                self.current_round = if c == 4 {
                    TournamentRound::SemiFinal
                } else {
                    TournamentRound::Prelminar
                };
                c
            }
        };

        let initial_progress = self.current_round as i32;
        self.contestants.clear();
        self.contestants.reserve(count);
        self.seed_order.clear();
        self.seed_order.reserve(count);

        for i in 0..count {
            self.contestants.push(TournamentContestant {
                slot_id: i as i32,
                char_id: -1,
                controller: TournamentController::Computer,
                hp: 500,
                max_hp: 500,
                progress: initial_progress,
                is_boss: false,
                name: format!("Contestant {}", i + 1),
            });
            self.seed_order.push(i as i32);
        }

        self.match_history.clear();
    }

    pub fn init_2on2(&mut self, contestant_count: usize) {
        self.init(TournamentMatchType::TwoOnTwo, contestant_count);
    }

    pub fn set_contestant(
        &mut self,
        slot: usize,
        char_id: i32,
        controller: TournamentController,
        is_boss: bool,
        name: &str,
    ) {
        if let Some(c) = self.contestants.get_mut(slot) {
            c.char_id = char_id;
            c.controller = controller;
            c.is_boss = is_boss;
            if !name.is_empty() {
                c.name = name.to_string();
            }
        }
    }

    /// The number of a human among all humans of the championship, from 1, or `None` for a computer
    /// (`0x00451364`). The bracket does not change it.
    pub fn human_number(&self, contestant: usize) -> Option<usize> {
        let is_human = |c: &TournamentContestant| c.controller == TournamentController::Human;
        let upto = self.contestants.get(..=contestant)?;
        is_human(upto.last()?).then(|| upto.iter().filter(|c| is_human(c)).count())
    }

    /// Who sits where in a match, by seat.
    ///
    /// The seat decides about the keys, so it must not depend on the place in the bracket. In the
    /// original a human takes the seat whose attack key they press before the match, and
    /// `0x004512d0` remembers the place of whoever sits there. The port does not ask: human N of
    /// the championship has the seat and the keys of player N. Those beyond the fourth have no keys
    /// of their own and get the first ones that nobody else in the match uses. Computers then take
    /// the seats that are left, as in the original.
    pub fn assign_seats(&self, m: &TournamentMatch) -> [Option<usize>; SEATS] {
        let mut seats = [None; SEATS];
        let mut others = Vec::new();
        let mut computers = Vec::new();
        for &slot in m.team1_slots.iter().chain(&m.team2_slots) {
            let contestant = slot as usize;
            match self.human_number(contestant) {
                Some(number @ 1..=SEATS_WITH_KEYS) => seats[number - 1] = Some(contestant),
                Some(_) => others.push(contestant),
                None => computers.push(contestant),
            }
        }
        for contestant in others.into_iter().chain(computers) {
            if let Some(seat) = seats.iter_mut().find(|seat| seat.is_none()) {
                *seat = Some(contestant);
            }
        }
        seats
    }

    /// Authentic 50-swap PRNG bracket shuffle (`0x00432AB0` State 0x17: `lf2_random(0xf7/0xf8)`).
    pub fn shuffle_bracket(&mut self, prng: &mut Lf2Prng) {
        let count = self.seed_order.len();
        if count < 2 {
            return;
        }
        for _ in 0..50 {
            let s1 = prng.next(0xf7, count as i32) as usize;
            let s2 = prng.next(0xf8, count as i32) as usize;
            self.seed_order.swap(s1, s2);
        }
        self.state = TournamentState::Shuffle;
    }

    /// Autofills unassigned (`char_id < 0`) slots using `lf2_random(0xfe)`, excluding `id == 99`.
    pub fn autofill_randoms(&mut self, available_character_ids: &[i32], prng: &mut Lf2Prng) {
        let filtered: Vec<i32> = available_character_ids
            .iter()
            .copied()
            .filter(|&id| id > 0 && id != 99)
            .collect();
        if filtered.is_empty() {
            return;
        }
        for c in &mut self.contestants {
            if c.char_id < 0 {
                let idx = prng.next(0xfe, filtered.len() as i32) as usize;
                c.char_id = filtered[idx];
                c.is_boss = c.char_id >= 50;
            }
        }
        self.state = TournamentState::Autofill;
    }

    /// Authentic State 0x1A CPU HP degradation formula:
    /// `((lf2_random(0xfc, diff * 12 + 15) - diff * 12 + 85) * hp) / 100`, clamped `>= 1`.
    pub fn calculate_cpu_degraded_hp(
        current_hp: i32,
        difficulty: TournamentDifficulty,
        prng: &mut Lf2Prng,
    ) -> i32 {
        let mut diff = difficulty as i32;
        if diff < -1 {
            diff = 0;
        }
        let range = (diff * 12 + 15).max(1);
        let roll = prng.next(0xfc, range);
        let degraded = ((roll - diff * 12 + 85) * current_hp) / 100;
        degraded.max(1)
    }

    /// Finds the next pending match in the current round (advancing the round if needed).
    pub fn find_next_match(&mut self, ts: ReplayTimestamp) -> Option<TournamentMatch> {
        if self.is_finished() {
            return None;
        }

        let target_progress = self.current_round as i32;
        let needed = match self.match_type {
            TournamentMatchType::OneOnOne => 2,
            TournamentMatchType::TwoOnTwo => 4,
        };

        let mut found_slots = Vec::with_capacity(needed);
        for &slot in &self.seed_order {
            if self.contestants[slot as usize].progress == target_progress {
                found_slots.push(slot);
                if found_slots.len() == needed {
                    break;
                }
            }
        }

        if found_slots.len() == needed {
            let (team1_slots, team2_slots) = match self.match_type {
                TournamentMatchType::OneOnOne => (vec![found_slots[0]], vec![found_slots[1]]),
                TournamentMatchType::TwoOnTwo => (
                    vec![found_slots[0], found_slots[1]],
                    vec![found_slots[2], found_slots[3]],
                ),
            };
            let is_cpu_vs_cpu = team1_slots.iter().chain(team2_slots.iter()).all(|&s| {
                self.contestants[s as usize].controller == TournamentController::Computer
            });

            let m = TournamentMatch {
                match_id: (self.match_history.len() + 1) as i32,
                round: self.current_round,
                team1_slots,
                team2_slots,
                is_cpu_vs_cpu,
                completed: false,
                winner_team: -1,
                replay_filename: self.generate_replay_filename(self.current_round, ts),
            };
            self.state = if is_cpu_vs_cpu {
                TournamentState::MatchSelect
            } else {
                TournamentState::ControllerAssign
            };
            return Some(m);
        }

        self.advance_round_if_needed();
        if !self.is_finished() && (self.current_round as i32) != target_progress {
            return self.find_next_match(ts);
        }
        None
    }

    /// Simulates a CPU vs CPU match with authentic boss advantage and HP degradation.
    pub fn simulate_cpu_match(&mut self, m: &mut TournamentMatch, prng: &mut Lf2Prng) -> bool {
        if m.team1_slots.is_empty() || m.team2_slots.is_empty() {
            return false;
        }

        let winner_team = match self.match_type {
            TournamentMatchType::OneOnOne => {
                let b1 = self.contestants[m.team1_slots[0] as usize].is_boss;
                let b2 = self.contestants[m.team2_slots[0] as usize].is_boss;
                match (b1, b2) {
                    (true, false) => 1,
                    (false, true) => 2,
                    (true, true) => {
                        if prng.next(0xfb, 2) == 0 {
                            1
                        } else {
                            2
                        }
                    }
                    (false, false) => {
                        if prng.next(0xfa, 2) == 0 {
                            1
                        } else {
                            2
                        }
                    }
                }
            }
            TournamentMatchType::TwoOnTwo => {
                let bc1 = m
                    .team1_slots
                    .iter()
                    .filter(|&&s| self.contestants[s as usize].is_boss)
                    .count();
                let bc2 = m
                    .team2_slots
                    .iter()
                    .filter(|&&s| self.contestants[s as usize].is_boss)
                    .count();
                if bc1 > bc2 {
                    1
                } else if bc2 > bc1 {
                    2
                } else if prng.next(0xfa, 2) == 0 {
                    1
                } else {
                    2
                }
            }
        };

        let (winning, losing) = if winner_team == 1 {
            (&m.team1_slots, &m.team2_slots)
        } else {
            (&m.team2_slots, &m.team1_slots)
        };

        let diff = self.difficulty;
        for &s in winning {
            let c = &mut self.contestants[s as usize];
            c.progress += 2;
            if c.progress == 6 {
                c.progress = 7;
            }
            c.hp = Self::calculate_cpu_degraded_hp(c.hp, diff, prng);
        }
        for &s in losing {
            self.contestants[s as usize].progress += 1;
        }

        m.completed = true;
        m.winner_team = winner_team;
        self.match_history.push(m.clone());
        self.advance_round_if_needed();
        true
    }

    /// Commits a human battle outcome and persists survivor HPs (`State 0x1C`).
    pub fn complete_human_match(
        &mut self,
        m: &mut TournamentMatch,
        winner_team: i32,
        survivor_hps: &[i32],
    ) {
        if winner_team != 1 && winner_team != 2 {
            return;
        }
        let (winning, losing) = if winner_team == 1 {
            (&m.team1_slots, &m.team2_slots)
        } else {
            (&m.team2_slots, &m.team1_slots)
        };

        for (i, &s) in winning.iter().enumerate() {
            let c = &mut self.contestants[s as usize];
            c.progress += 2;
            if c.progress == 6 {
                c.progress = 7;
            }
            if let Some(&hp) = survivor_hps.get(i) {
                if hp > 0 {
                    c.hp = hp;
                }
            }
        }
        for &s in losing {
            self.contestants[s as usize].progress += 1;
        }

        m.completed = true;
        m.winner_team = winner_team;
        self.match_history.push(m.clone());
        self.advance_round_if_needed();
    }

    fn advance_round_if_needed(&mut self) {
        if self.contestants.iter().any(|c| c.progress == 7) {
            self.current_round = TournamentRound::Champion;
            self.state = TournamentState::Victory;
            return;
        }

        let current_level = self.current_round as i32;
        let count_at_current = self
            .contestants
            .iter()
            .filter(|c| c.progress == current_level)
            .count();
        let needed = match self.match_type {
            TournamentMatchType::OneOnOne => 2,
            TournamentMatchType::TwoOnTwo => 4,
        };

        if count_at_current < needed {
            match self.current_round {
                TournamentRound::Prelminar => {
                    self.current_round = TournamentRound::SemiFinal;
                    self.state = TournamentState::MatchSelect;
                }
                TournamentRound::SemiFinal => {
                    self.current_round = TournamentRound::Final;
                    self.state = TournamentState::MatchSelect;
                }
                _ => {}
            }
        }
    }

    pub fn champion_slot(&self) -> Option<i32> {
        self.contestants
            .iter()
            .find(|c| c.progress == 7)
            .map(|c| c.slot_id)
    }

    #[inline]
    pub fn is_finished(&self) -> bool {
        self.champion_slot().is_some()
    }

    /// Formats authentic replay filename preserving LF2's `"Prelminar"` spelling:
    /// `YYYYMMDD_HHMMSS_<1on1|2on2>_<Prelminar|SemiFinal|Final|Champion>.lfr`.
    pub fn generate_replay_filename(&self, round: TournamentRound, ts: ReplayTimestamp) -> String {
        let mode_tag = match self.match_type {
            TournamentMatchType::OneOnOne => "1on1",
            TournamentMatchType::TwoOnTwo => "2on2",
        };
        let round_tag = match round {
            TournamentRound::Prelminar => "Prelminar",
            TournamentRound::SemiFinal => "SemiFinal",
            TournamentRound::Final => "Final",
            TournamentRound::Champion => "Champion",
        };
        format!(
            "{:04}{:02}{:02}_{:02}{:02}{:02}_{}_{}.lfr",
            ts.year, ts.month, ts.day, ts.hour, ts.minute, ts.second, mode_tag, round_tag
        )
    }
}

/// Interactive Championship Tournament scene controller wrapping [`TournamentManager`]
/// and survivor `slot_hp[8]`.
#[derive(Clone, Debug)]
pub struct TournamentScene {
    pub mgr: TournamentManager,
    pub selected_mode: GameMode,
    pub cursor: i32,
    pub active_match: Option<TournamentMatch>,
    /// The contestant in each seat of `active_match`.
    pub seats: [Option<usize>; SEATS],
    /// The health that each seat starts `active_match` with (`1..=500`).
    pub slot_hp: [i32; SEATS],
    pub difficulty: i32,
}

impl Default for TournamentScene {
    fn default() -> Self {
        Self::new()
    }
}

impl TournamentScene {
    pub fn new() -> Self {
        Self {
            mgr: TournamentManager::new(),
            selected_mode: GameMode::OneOnOne,
            cursor: 0,
            active_match: None,
            seats: [None; SEATS],
            slot_hp: [500; SEATS],
            difficulty: 1,
        }
    }

    pub fn enter(&mut self, mode: GameMode, roster: &[RosterEntry], p1_name: &str) {
        self.selected_mode = if mode == GameMode::TwoOnTwo {
            GameMode::TwoOnTwo
        } else {
            GameMode::OneOnOne
        };
        if self.selected_mode == GameMode::TwoOnTwo {
            self.mgr.init_2on2(8);
        } else {
            self.mgr.init(TournamentMatchType::OneOnOne, 8);
        }

        let p1_label = if p1_name.is_empty() { "P1" } else { p1_name };
        self.mgr
            .set_contestant(0, 1, TournamentController::Human, false, p1_label);
        for i in 1..self.mgr.contestants.len() {
            let name = roster
                .get(i)
                .or_else(|| roster.get(1))
                .map(|r| r.name.as_str())
                .unwrap_or("Random");
            self.mgr
                .set_contestant(i, -1, TournamentController::Computer, false, name);
        }

        self.mgr.state = TournamentState::Select;
        self.cursor = 0;
        self.active_match = None;
        self.seats = [None; SEATS];
        self.slot_hp = [500; SEATS];
    }

    /// Advances to the next tournament match: simulates CPU vs CPU immediately, or prepares
    /// `slots` + survivor `slot_hp` and emits `ChangeScene(Loading)` for human matches.
    pub fn step_next_match(
        &mut self,
        roster: &[RosterEntry],
        slots: &mut [CharSlotUi; 8],
        prng: &mut Lf2Prng,
        ts: ReplayTimestamp,
    ) -> (bool, Vec<HostAction>) {
        if self.mgr.is_finished() {
            self.mgr.state = TournamentState::Victory;
            return (false, Vec::new());
        }

        let Some(mut m) = self.mgr.find_next_match(ts) else {
            self.mgr.state = TournamentState::Victory;
            return (false, Vec::new());
        };

        if m.is_cpu_vs_cpu {
            self.mgr.simulate_cpu_match(&mut m, prng);
            self.active_match = None;
            self.mgr.state = if self.mgr.is_finished() {
                TournamentState::Victory
            } else {
                TournamentState::Ladder
            };
            return (true, Vec::new());
        }

        let find_roster_idx = |char_id: i32| -> usize {
            roster
                .iter()
                .enumerate()
                .skip(1)
                .find(|(_, e)| e.id as i32 == char_id)
                .map(|(idx, _)| idx)
                .unwrap_or(1.min(roster.len().saturating_sub(1)))
        };

        // Human match handoff -> configure slots preserving survivor HP
        self.seats = self.mgr.assign_seats(&m);
        for (seat, slot) in slots.iter_mut().enumerate() {
            let contestant = self.seats[seat].map(|idx| &self.mgr.contestants[idx]);
            slot.joined = contestant.is_some();
            slot.is_ready = contestant.is_some();
            slot.is_human = contestant.is_some_and(|c| c.controller == TournamentController::Human);
            self.slot_hp[seat] = contestant.map_or(500, |c| c.hp.clamp(1, 500));
            if let Some(c) = contestant {
                slot.roster_idx = find_roster_idx(c.char_id);
                slot.team = if m.team1_slots.contains(&c.slot_id) {
                    1
                } else {
                    2
                };
            }
        }

        self.active_match = Some(m);
        self.difficulty = self.mgr.difficulty as i32;
        (true, vec![HostAction::ChangeScene(SceneId::Loading)])
    }

    /// `active_match` for the simulation, which only reports the winner and their health. It knows
    /// fighters by their seats, so these replace the contestants.
    pub fn match_by_seats(&self) -> Option<lf2_gameplay::TournamentMatch> {
        let m = self.active_match.as_ref()?;
        let seats_of = |team: &[i32]| -> Vec<i32> {
            team.iter()
                .filter_map(|&slot| self.seats.iter().position(|&c| c == Some(slot as usize)))
                .map(|seat| seat as i32)
                .collect()
        };
        Some(lf2_gameplay::TournamentMatch {
            team1_slots: seats_of(&m.team1_slots),
            team2_slots: seats_of(&m.team2_slots),
            is_cpu_vs_cpu: false,
            ..Default::default()
        })
    }

    /// Enters the result of `active_match` into the bracket.
    pub fn finish_match(&mut self, winner_team: i32, survivor_hps: &[i32]) {
        let Some(mut m) = self.active_match.take() else {
            return;
        };
        self.mgr
            .complete_human_match(&mut m, winner_team, survivor_hps);
        self.mgr.state = if self.mgr.is_finished() {
            TournamentState::Victory
        } else {
            TournamentState::Ladder
        };
    }

    /// Steps the Tournament scene UI by one tick.
    pub fn update(
        &mut self,
        input: &mut InputState,
        ctrl: &ControlConfig,
        roster: &[RosterEntry],
        slots: &mut [CharSlotUi; 8],
        prng: &mut Lf2Prng,
        ts: ReplayTimestamp,
    ) -> Vec<HostAction> {
        let mut actions = Vec::new();
        let trig = input.poll_menu_input_for_slots(ctrl, slots);
        let k_up = trig.up || input.is_any_player_key_just_pressed(ctrl, CtrlAction::Up);
        let k_down = trig.down || input.is_any_player_key_just_pressed(ctrl, CtrlAction::Down);
        let k_left = trig.left || input.is_any_player_key_just_pressed(ctrl, CtrlAction::Left);
        let k_right = trig.right || input.is_any_player_key_just_pressed(ctrl, CtrlAction::Right);
        let k_attack =
            trig.attack || input.is_any_player_key_just_pressed(ctrl, CtrlAction::Attack);
        let k_jump = trig.jump
            || input.is_any_player_key_just_pressed(ctrl, CtrlAction::Jump)
            || input.is_vk_just_pressed(VirtualKey::Tab);
        let k_defend = trig.defend
            || input.is_any_player_key_just_pressed(ctrl, CtrlAction::Defend)
            || input.is_vk_just_pressed(VirtualKey::Escape);

        if self.mgr.state == TournamentState::Victory {
            if k_attack || k_defend || input.is_mouse_lbutton_just_pressed() {
                actions.push(HostAction::PlayUiSound(UiSoundId::Ok));
                actions.push(HostAction::ChangeScene(SceneId::ModeSelect));
            }
            return actions;
        }

        let c_count = (self.mgr.contestants.len() as i32).clamp(1, 16);
        let lf2net = input.cheat_lf2net;

        if self.mgr.state == TournamentState::Select {
            if k_up {
                self.cursor = (self.cursor + c_count) % (c_count + 1);
                actions.push(HostAction::PlayUiSound(UiSoundId::Ok));
            } else if k_down {
                self.cursor = (self.cursor + 1) % (c_count + 1);
                actions.push(HostAction::PlayUiSound(UiSoundId::Ok));
            }

            let mx = input.mouse_x as i32;
            let my = input.mouse_y as i32;
            let lclick = input.is_mouse_lbutton_just_pressed();
            let mut clicked_row: Option<i32> = None;
            if (120..=674).contains(&mx) && c_count <= 8 {
                for i in 0..c_count {
                    let ry = 76 + i * 44;
                    if my >= ry && my <= ry + 36 {
                        if lclick {
                            self.cursor = i;
                            clicked_row = Some(i);
                        }
                        break;
                    }
                }
            }
            let clicked_start = lclick && (260..=534).contains(&mx) && (460..=494).contains(&my);
            if clicked_start {
                self.cursor = c_count;
            }

            if self.cursor < c_count {
                let c = &mut self.mgr.contestants[self.cursor as usize];
                let click_toggle_ctrl = clicked_row.is_some() && mx < 245;
                let click_cycle_char = clicked_row.is_some() && mx >= 245;
                if k_jump || click_toggle_ctrl {
                    c.controller = if c.controller == TournamentController::Human {
                        TournamentController::Computer
                    } else {
                        TournamentController::Human
                    };
                    actions.push(HostAction::PlayUiSound(UiSoundId::Ok));
                }
                if k_left || k_right || click_cycle_char {
                    let dir = if k_left && !k_right && !click_cycle_char {
                        -1
                    } else {
                        1
                    };
                    let cur_ridx = roster
                        .iter()
                        .enumerate()
                        .skip(1)
                        .find(|(_, e)| e.id as i32 == c.char_id)
                        .map(|(i, _)| i)
                        .unwrap_or(0);
                    let next_ridx = step_roster_index(roster, cur_ridx, dir, lf2net);
                    if next_ridx == 0 {
                        c.char_id = -1;
                        c.name = "Random".into();
                        c.is_boss = false;
                    } else if let Some(entry) = roster.get(next_ridx) {
                        c.char_id = entry.id as i32;
                        c.name = entry.name.clone();
                        c.is_boss = c.char_id >= 50;
                    }
                    actions.push(HostAction::PlayUiSound(UiSoundId::Ok));
                }
            }

            if (k_attack && self.cursor == c_count) || clicked_start {
                let std_ids: Vec<i32> = roster
                    .iter()
                    .filter(|e| e.id > 0 && e.id != 99 && (e.id < 30 || lf2net))
                    .map(|e| e.id as i32)
                    .collect();
                self.mgr.autofill_randoms(&std_ids, prng);
                self.mgr.shuffle_bracket(prng);
                self.mgr.state = TournamentState::Ladder;
                actions.push(HostAction::PlayUiSound(UiSoundId::Pass));
                return actions;
            }

            if k_defend {
                actions.push(HostAction::PlayUiSound(UiSoundId::Cancel));
                actions.push(HostAction::ChangeScene(SceneId::ModeSelect));
            }
            return actions;
        }

        // Ladder / MatchSelect / ControllerAssign
        if k_left || k_right {
            self.difficulty =
                cycle_difficulty_value(self.difficulty, if k_right { 1 } else { -1 }, lf2net);
            self.mgr.difficulty = TournamentDifficulty::from_i32(self.difficulty.clamp(0, 2));
            actions.push(HostAction::PlayUiSound(UiSoundId::Ok));
        }
        if k_attack || input.is_mouse_lbutton_just_pressed() {
            actions.push(HostAction::PlayUiSound(UiSoundId::Pass));
            let (_, step_acts) = self.step_next_match(roster, slots, prng, ts);
            actions.extend(step_acts);
            return actions;
        }
        if k_defend {
            actions.push(HostAction::PlayUiSound(UiSoundId::Cancel));
            actions.push(HostAction::ChangeScene(SceneId::ModeSelect));
        }
        actions
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scenes::default_fallback_roster;

    #[test]
    fn tournament_1on1_shuffle_autofill_excludes_99_and_completes_bracket() {
        let mut prng = Lf2Prng::new();
        let mut mgr = TournamentManager::new();
        mgr.init(TournamentMatchType::OneOnOne, 8);
        assert_eq!(mgr.current_round, TournamentRound::Prelminar);

        // Give slot 0 boss Julian (52), leave rest random
        mgr.set_contestant(0, 52, TournamentController::Computer, true, "Julian");
        mgr.autofill_randoms(&[1, 2, 4, 5, 99], &mut prng);
        for c in &mgr.contestants {
            assert_ne!(c.char_id, 99, "id 99 must never be autofilled");
            assert!(c.char_id > 0);
        }

        mgr.shuffle_bracket(&mut prng);
        let ts = ReplayTimestamp {
            year: 2026,
            month: 12,
            day: 24,
            hour: 1,
            minute: 2,
            second: 3,
        };
        assert_eq!(
            mgr.generate_replay_filename(TournamentRound::Prelminar, ts),
            "20261224_010203_1on1_Prelminar.lfr"
        );

        // Run all 7 matches of an 8-player 1on1 CPU bracket
        let mut matches = 0;
        while let Some(mut m) = mgr.find_next_match(ts) {
            assert!(mgr.simulate_cpu_match(&mut m, &mut prng));
            matches += 1;
        }
        assert_eq!(matches, 7);
        assert!(mgr.is_finished());
        // Boss Julian must win every match against non-bosses and suffer HP degradation
        assert_eq!(mgr.champion_slot(), Some(0));
        assert!(mgr.contestants[0].hp >= 1 && mgr.contestants[0].hp <= 500);
    }

    #[test]
    fn tournament_2on2_starts_at_semifinal_and_carries_survivor_hp() {
        let mut prng = Lf2Prng::new();
        let roster = default_fallback_roster();
        let mut scene = TournamentScene::new();
        scene.enter(GameMode::TwoOnTwo, &roster, "DavisP1");
        assert_eq!(scene.mgr.current_round, TournamentRound::SemiFinal);
        let ts = ReplayTimestamp::default();
        assert_eq!(
            scene
                .mgr
                .generate_replay_filename(TournamentRound::SemiFinal, ts),
            "20260101_000000_2on2_SemiFinal.lfr"
        );

        // Set custom HP on slot 0 (human) and autofill
        scene.mgr.contestants[0].hp = 312;
        scene
            .mgr
            .autofill_randoms(&[1, 2, 4, 5, 6, 7, 8, 11], &mut prng);
        scene.mgr.state = TournamentState::Ladder;

        let mut slots = CharSlotUi::default_char_select_slots();
        let (ok, acts) = scene.step_next_match(&roster, &mut slots, &mut prng, ts);
        assert!(ok);
        assert!(acts.contains(&HostAction::ChangeScene(SceneId::Loading)));
        // Survivor HP 312 must be carried into slot_hp[0]
        assert_eq!(scene.slot_hp[0], 312);
    }
}
