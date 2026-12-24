//! Championship Tournament Mode (`0x00432ab0`, `0x00434ab0`), 1-on-1 & 2-on-2 brackets.

use lf2_core::{Edition, Lf2Prng};
use lf2_data::AssetDb;

#[repr(u32)]
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq, Hash)]
pub enum TournamentMatchType {
    #[default]
    Match1On1 = 0,
    Match2On2 = 1,
}

#[repr(i32)]
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq, Hash)]
pub enum TournamentRound {
    #[default]
    Preliminar = 0,
    SemiFinal = 2,
    Final = 4,
    Champion = 7,
}

#[repr(i32)]
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq, Hash)]
pub enum TournamentDifficulty {
    Difficult = 0,
    #[default]
    Normal = 1,
    Easy = 2,
}

#[repr(i32)]
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq, Hash)]
pub enum TournamentController {
    #[default]
    Computer = 0,
    Human = 1,
}

#[repr(i32)]
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq, Hash)]
pub enum TournamentState {
    #[default]
    Idle = 0x00,
    Reset = 0x14,
    Select = 0x15,
    Confirm = 0x16,
    Shuffle = 0x17,
    Autofill = 0x18,
    Ladder = 0x19,
    MatchSelect = 0x1A,
    ControllerAssign = 0x1B,
    MatchComplete = 0x1C,
    Victory = 0x1D,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TournamentContestant {
    pub slot_id: i32,
    pub char_id: i32,
    pub controller: TournamentController,
    pub hp: i32,
    pub max_hp: i32,
    pub progress: i32,
    pub is_boss: bool,
    pub name: String,
}

impl Default for TournamentContestant {
    fn default() -> Self {
        Self {
            slot_id: 0,
            char_id: -1,
            controller: TournamentController::Computer,
            hp: 500,
            max_hp: 500,
            progress: 0,
            is_boss: false,
            name: String::new(),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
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

impl Default for TournamentMatch {
    fn default() -> Self {
        Self {
            match_id: 0,
            round: TournamentRound::Preliminar,
            team1_slots: Vec::new(),
            team2_slots: Vec::new(),
            is_cpu_vs_cpu: true,
            completed: false,
            winner_team: -1,
            replay_filename: String::new(),
        }
    }
}

/// 1:1 Lift of `tournament_manager_t` (`0x00432ab0` / `0x00434ab0`).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TournamentManager {
    pub state: TournamentState,
    pub match_type: TournamentMatchType,
    pub difficulty: TournamentDifficulty,
    pub current_round: TournamentRound,
    pub contestants: Vec<TournamentContestant>,
    pub seed_order: Vec<i32>,
    pub match_history: Vec<TournamentMatch>,
}

impl Default for TournamentManager {
    fn default() -> Self {
        Self::new()
    }
}

impl TournamentManager {
    pub fn new() -> Self {
        let mut mgr = Self {
            state: TournamentState::Idle,
            match_type: TournamentMatchType::Match1On1,
            difficulty: TournamentDifficulty::Normal,
            current_round: TournamentRound::Preliminar,
            contestants: Vec::new(),
            seed_order: Vec::new(),
            match_history: Vec::new(),
        };
        mgr.init(TournamentMatchType::Match1On1, 8);
        mgr
    }

    /// 1:1 Lift of `0x00432ab0` bracket initialization.
    pub fn init(&mut self, match_type: TournamentMatchType, contestant_count: usize) {
        self.match_type = match_type;
        self.state = TournamentState::Reset;

        let count = match match_type {
            TournamentMatchType::Match2On2 => {
                if contestant_count == 8 {
                    self.current_round = TournamentRound::SemiFinal;
                    8
                } else {
                    self.current_round = TournamentRound::Preliminar;
                    16
                }
            }
            TournamentMatchType::Match1On1 => {
                let c = match contestant_count {
                    4 | 8 | 16 => contestant_count,
                    _ => 8,
                };
                self.current_round = if c == 4 {
                    TournamentRound::SemiFinal
                } else {
                    TournamentRound::Preliminar
                };
                c
            }
        };

        let initial_progress = self.current_round as i32;
        self.contestants = (0..count)
            .map(|i| TournamentContestant {
                slot_id: i as i32,
                char_id: -1,
                controller: TournamentController::Computer,
                hp: 500,
                max_hp: 500,
                progress: initial_progress,
                is_boss: false,
                name: format!("Contestant {}", i + 1),
            })
            .collect();
        self.seed_order = (0..count as i32).collect();
        self.match_history.clear();
    }

    /// 1:1 Lift of `0x00434ab0`.
    pub fn init_2on2(&mut self, contestant_count: usize) {
        self.init(TournamentMatchType::Match2On2, contestant_count);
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

    /// 1:1 State `0x17`: 50 random swap iterations via `Lf2Prng` (`0xf7`, `0xf8`).
    pub fn shuffle_bracket(&mut self, rng: &mut Lf2Prng) {
        let count = self.seed_order.len() as i32;
        if count < 2 {
            return;
        }
        for _ in 0..50 {
            let s1 = rng.next(0xf7, count) as usize;
            let s2 = rng.next(0xf8, count) as usize;
            self.seed_order.swap(s1, s2);
        }
        self.state = TournamentState::Shuffle;
    }

    /// 1:1 State `0x18`: fills unassigned random slots (`char_id < 0`), excluding `id == 99`
    /// (and NTSD hidden summon helpers `{33, 39, 55}` when using `edition`).
    pub fn autofill_randoms(
        &mut self,
        available_character_ids: &[i32],
        edition: Edition,
        rng: &mut Lf2Prng,
    ) {
        let filtered: Vec<i32> = available_character_ids
            .iter()
            .copied()
            .filter(|&id| id != 99 && !(edition == Edition::Ntsd && matches!(id, 33 | 39 | 55)))
            .collect();
        if filtered.is_empty() {
            return;
        }
        for contestant in &mut self.contestants {
            if contestant.char_id < 0 {
                let idx = rng.next(0xfe, filtered.len() as i32) as usize;
                contestant.char_id = filtered[idx];
            }
        }
        self.state = TournamentState::Autofill;
    }

    /// Convenience helper using `AssetDb::tournament_candidates()`.
    pub fn autofill_from_asset_db(&mut self, db: &AssetDb, rng: &mut Lf2Prng) {
        let ids: Vec<i32> = db
            .tournament_candidates()
            .into_iter()
            .map(|r| r.id as i32)
            .collect();
        self.autofill_randoms(&ids, db.edition, rng);
    }

    /// 1:1 State `0x1A` HP degradation math (`0xfc`).
    pub fn calculate_cpu_degraded_hp(
        current_hp: i32,
        difficulty: TournamentDifficulty,
        rng: &mut Lf2Prng,
    ) -> i32 {
        let diff = (difficulty as i32).max(0);
        let roll = rng.next(0xfc, diff * 12 + 15);
        let degraded = ((roll - diff * 12 + 85) * current_hp) / 100;
        degraded.max(1)
    }

    pub fn find_next_match(&mut self) -> Option<TournamentMatch> {
        if self.is_tournament_finished() {
            return None;
        }

        let target_progress = self.current_round as i32;
        let needed = match self.match_type {
            TournamentMatchType::Match1On1 => 2,
            TournamentMatchType::Match2On2 => 4,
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
                TournamentMatchType::Match1On1 => (vec![found_slots[0]], vec![found_slots[1]]),
                TournamentMatchType::Match2On2 => (
                    vec![found_slots[0], found_slots[1]],
                    vec![found_slots[2], found_slots[3]],
                ),
            };
            let is_cpu_vs_cpu = team1_slots.iter().chain(team2_slots.iter()).all(|&s| {
                self.contestants[s as usize].controller == TournamentController::Computer
            });
            self.state = if is_cpu_vs_cpu {
                TournamentState::MatchSelect
            } else {
                TournamentState::ControllerAssign
            };
            return Some(TournamentMatch {
                match_id: (self.match_history.len() + 1) as i32,
                round: self.current_round,
                team1_slots,
                team2_slots,
                is_cpu_vs_cpu,
                completed: false,
                winner_team: -1,
                replay_filename: self.format_replay_filename(
                    self.current_round,
                    2026,
                    1,
                    1,
                    0,
                    0,
                    0,
                ),
            });
        }

        self.advance_round_if_needed();
        if !self.is_tournament_finished() && (self.current_round as i32) != target_progress {
            return self.find_next_match();
        }
        None
    }

    /// 1:1 State `0x1A` CPU vs CPU boss advantage & HP degradation simulation.
    pub fn simulate_cpu_match(
        &mut self,
        match_info: &mut TournamentMatch,
        rng: &mut Lf2Prng,
    ) -> bool {
        if match_info.team1_slots.is_empty() || match_info.team2_slots.is_empty() {
            return false;
        }

        let winner_team = match self.match_type {
            TournamentMatchType::Match1On1 => {
                let b1 = self.contestants[match_info.team1_slots[0] as usize].is_boss;
                let b2 = self.contestants[match_info.team2_slots[0] as usize].is_boss;
                if b1 && !b2 {
                    1
                } else if !b1 && b2 {
                    2
                } else if b1 && b2 {
                    if rng.next(0xfb, 2) == 0 {
                        1
                    } else {
                        2
                    }
                } else if rng.next(0xfa, 2) == 0 {
                    1
                } else {
                    2
                }
            }
            TournamentMatchType::Match2On2 => {
                let bc1 = match_info
                    .team1_slots
                    .iter()
                    .filter(|&&s| self.contestants[s as usize].is_boss)
                    .count();
                let bc2 = match_info
                    .team2_slots
                    .iter()
                    .filter(|&&s| self.contestants[s as usize].is_boss)
                    .count();
                if bc1 > bc2 {
                    1
                } else if bc2 > bc1 {
                    2
                } else if rng.next(0xfa, 2) == 0 {
                    1
                } else {
                    2
                }
            }
        };

        let (winning_slots, losing_slots) = if winner_team == 1 {
            (&match_info.team1_slots, &match_info.team2_slots)
        } else {
            (&match_info.team2_slots, &match_info.team1_slots)
        };

        for &s in winning_slots {
            let c = &mut self.contestants[s as usize];
            c.progress += 2;
            if c.progress == 6 {
                c.progress = 7;
            }
            c.hp = Self::calculate_cpu_degraded_hp(c.hp, self.difficulty, rng);
        }
        for &s in losing_slots {
            self.contestants[s as usize].progress += 1;
        }

        match_info.completed = true;
        match_info.winner_team = winner_team;
        self.match_history.push(match_info.clone());
        self.advance_round_if_needed();
        true
    }

    /// 1:1 State `0x1C` human match completion handler (saves survivor HP).
    pub fn complete_human_match(
        &mut self,
        match_info: &mut TournamentMatch,
        winner_team: i32,
        survivor_hps: &[i32],
    ) {
        if winner_team != 1 && winner_team != 2 {
            return;
        }
        let (winning_slots, losing_slots) = if winner_team == 1 {
            (&match_info.team1_slots, &match_info.team2_slots)
        } else {
            (&match_info.team2_slots, &match_info.team1_slots)
        };

        for (i, &s) in winning_slots.iter().enumerate() {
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
        for &s in losing_slots {
            self.contestants[s as usize].progress += 1;
        }

        match_info.completed = true;
        match_info.winner_team = winner_team;
        self.match_history.push(match_info.clone());
        self.advance_round_if_needed();
    }

    fn advance_round_if_needed(&mut self) {
        if self.contestants.iter().any(|c| c.progress == 7) {
            self.current_round = TournamentRound::Champion;
            self.state = TournamentState::Victory;
            return;
        }

        let cur_level = self.current_round as i32;
        let count_at_current = self
            .contestants
            .iter()
            .filter(|c| c.progress == cur_level)
            .count();
        let needed = match self.match_type {
            TournamentMatchType::Match1On1 => 2,
            TournamentMatchType::Match2On2 => 4,
        };
        if count_at_current < needed {
            match self.current_round {
                TournamentRound::Preliminar => {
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

    pub fn is_tournament_finished(&self) -> bool {
        self.champion_slot().is_some()
    }

    /// Authentic LF2 tournament replay filename (preserving original `"Prelminar"` spelling).
    #[allow(clippy::too_many_arguments)]
    pub fn format_replay_filename(
        &self,
        round: TournamentRound,
        year: i32,
        month: i32,
        day: i32,
        hour: i32,
        minute: i32,
        second: i32,
    ) -> String {
        let mode_str = match self.match_type {
            TournamentMatchType::Match1On1 => "1on1",
            TournamentMatchType::Match2On2 => "2on2",
        };
        let round_str = match round {
            TournamentRound::Preliminar => "Prelminar",
            TournamentRound::SemiFinal => "SemiFinal",
            TournamentRound::Final => "Final",
            TournamentRound::Champion => "Champion",
        };
        format!(
            "{year:04}{month:02}{day:02}_{hour:02}{minute:02}{second:02}_{mode_str}_{round_str}.lfr"
        )
    }
}
