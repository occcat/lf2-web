//! The championships (`0x00432ab0`, `0x00434ab0`): the 1-on-1 and 2-on-2 brackets.
//!
//! [`WorldState::tournament_mgr`](crate::WorldState) is the only bracket there is. The ladder on
//! screen shows and advances it, and the end of a match enters the result.

use lf2_core::{Lf2Prng, GUEST_ID_SPAN};
use lf2_data::RosterEntry;

const SEATS: usize = 8;
/// The first seats have keys on this computer, one set for each local player.
const SEATS_WITH_KEYS: usize = 4;

#[repr(u32)]
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq, Hash)]
pub enum TournamentMatchType {
    #[default]
    OneOnOne = 0,
    TwoOnTwo = 1,
}

impl TournamentMatchType {
    /// The number of contestants in a match.
    const fn contestants(self) -> usize {
        match self {
            Self::OneOnOne => 2,
            Self::TwoOnTwo => 4,
        }
    }
}

#[repr(i32)]
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq, Hash)]
pub enum TournamentRound {
    #[default]
    Preliminary = 0,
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
    Shuffle = 0x17,
    Autofill = 0x18,
    Ladder = 0x19,
    MatchSelect = 0x1A,
    ControllerAssign = 0x1B,
    Victory = 0x1D,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TournamentContestant {
    pub slot_id: i32,
    /// `-1` denotes Random until autofilled.
    pub char_id: i32,
    pub controller: TournamentController,
    pub hp: i32,
    pub max_hp: i32,
    /// `0x00451384`: 2 more for each match won and 1 more for the one lost. The champion has 7.
    pub progress: i32,
    pub is_boss: bool,
    pub name: String,
}

impl TournamentContestant {
    pub fn set_character(&mut self, char_id: i32, name: &str) {
        self.char_id = char_id;
        // The number in the edition that the character comes from. Nobody of a Lua mod has one from the
        // span on, see `AssetDb::register_lua_entity`, and neither has anybody of the five editions.
        self.is_boss = char_id % GUEST_ID_SPAN as i32 / 10 == 5;
        self.name = name.to_string();
    }
}

/// Who has a seat in a match.
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub struct TournamentSeat {
    pub contestant: i32,
    /// `Object::transformed_to_id`. Whoever could turn into somebody at the end of a match still can
    /// in the next one (`0x0044d0a0`).
    pub transformed_to_id: i32,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TournamentMatch {
    pub match_id: i32,
    pub round: TournamentRound,
    pub team1_slots: Vec<i32>,
    pub team2_slots: Vec<i32>,
    /// Empty if only computers play, because nobody sees that match.
    pub seats: [Option<TournamentSeat>; SEATS],
    pub is_cpu_vs_cpu: bool,
    pub completed: bool,
    pub winner_team: i32,
}

impl Default for TournamentMatch {
    fn default() -> Self {
        Self {
            match_id: 0,
            round: TournamentRound::Preliminary,
            team1_slots: Vec::new(),
            team2_slots: Vec::new(),
            seats: [None; SEATS],
            is_cpu_vs_cpu: true,
            completed: false,
            winner_team: -1,
        }
    }
}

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
            match_type: TournamentMatchType::OneOnOne,
            difficulty: TournamentDifficulty::Normal,
            current_round: TournamentRound::Preliminary,
            contestants: Vec::new(),
            seed_order: Vec::new(),
            match_history: Vec::new(),
        };
        mgr.init(TournamentMatchType::OneOnOne, 8);
        mgr
    }

    /// Starts a new bracket. The difficulty stays.
    pub fn init(&mut self, match_type: TournamentMatchType, contestant_count: usize) {
        self.match_type = match_type;
        self.state = TournamentState::Reset;

        let count = match match_type {
            TournamentMatchType::TwoOnTwo => {
                if contestant_count == 8 {
                    self.current_round = TournamentRound::SemiFinal;
                    8
                } else {
                    self.current_round = TournamentRound::Preliminary;
                    16
                }
            }
            TournamentMatchType::OneOnOne => {
                let c = match contestant_count {
                    4 | 8 | 16 => contestant_count,
                    _ => 8,
                };
                self.current_round = if c == 4 {
                    TournamentRound::SemiFinal
                } else {
                    TournamentRound::Preliminary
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
    fn assign_seats(&self, playing: &[i32]) -> [Option<TournamentSeat>; SEATS] {
        let mut seats = [None; SEATS];
        let mut others = Vec::new();
        let mut computers = Vec::new();
        for &contestant in playing {
            let seat = TournamentSeat {
                contestant,
                transformed_to_id: self.transformed_to_id(contestant),
            };
            match self.human_number(contestant as usize) {
                Some(number @ 1..=SEATS_WITH_KEYS) => seats[number - 1] = Some(seat),
                Some(_) => others.push(seat),
                None => computers.push(seat),
            }
        }
        for taken in others.into_iter().chain(computers) {
            if let Some(seat) = seats.iter_mut().find(|seat| seat.is_none()) {
                *seat = Some(taken);
            }
        }
        seats
    }

    fn transformed_to_id(&self, contestant: i32) -> i32 {
        let seats = self.match_history.iter().rev().flat_map(|m| m.seats);
        seats
            .flatten()
            .find(|seat| seat.contestant == contestant)
            .map_or(-1, |seat| seat.transformed_to_id)
    }

    /// State `0x17`: 50 random swaps.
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

    /// State `0x18`: gives a character to everybody who left it to chance. Nobody gets one that is
    /// already taken, unless there are none left.
    pub fn autofill_randoms(&mut self, candidates: &[&RosterEntry], rng: &mut Lf2Prng) {
        for i in 0..self.contestants.len() {
            if self.contestants[i].char_id >= 0 {
                continue;
            }
            let taken = |id: u32| self.contestants.iter().any(|c| c.char_id == id as i32);
            let mut free: Vec<&RosterEntry> = candidates.to_vec();
            free.retain(|entry| !taken(entry.id));
            if free.is_empty() {
                free = candidates.to_vec();
            }
            let pick = rng.next(0xf9, free.len() as i32) as usize;
            if let Some(entry) = free.get(pick) {
                self.contestants[i].set_character(entry.id as i32, &entry.name);
            }
        }
        self.state = TournamentState::Autofill;
    }

    /// The health a computer has left after a match that nobody sees.
    fn simulated_hp(&self, hp: i32, rng: &mut Lf2Prng) -> i32 {
        let (salt, step) = match self.match_type {
            TournamentMatchType::OneOnOne => (0xfc, 12),
            TournamentMatchType::TwoOnTwo => (0x107, 18),
        };
        let loss = self.difficulty as i32 * step;
        ((rng.next(salt, loss + 15) - loss + 85) * hp / 100).max(1)
    }

    /// Finds the next match of the round, or of the next one after its last.
    pub fn find_next_match(&mut self) -> Option<TournamentMatch> {
        if self.is_finished() {
            return None;
        }

        let round = self.current_round;
        let needed = self.match_type.contestants();
        let playing: Vec<i32> = self
            .seed_order
            .iter()
            .copied()
            .filter(|&slot| self.contestants[slot as usize].progress == round as i32)
            .take(needed)
            .collect();
        if playing.len() == needed {
            let is_cpu_vs_cpu = playing
                .iter()
                .all(|&slot| self.human_number(slot as usize).is_none());
            self.state = if is_cpu_vs_cpu {
                TournamentState::MatchSelect
            } else {
                TournamentState::ControllerAssign
            };
            let (team1, team2) = playing.split_at(needed / 2);
            return Some(TournamentMatch {
                match_id: (self.match_history.len() + 1) as i32,
                round,
                team1_slots: team1.to_vec(),
                team2_slots: team2.to_vec(),
                seats: if is_cpu_vs_cpu {
                    [None; SEATS]
                } else {
                    self.assign_seats(&playing)
                },
                is_cpu_vs_cpu,
                ..TournamentMatch::default()
            });
        }

        self.advance_round_if_needed();
        if !self.is_finished() && self.current_round != round {
            return self.find_next_match();
        }
        None
    }

    /// State `0x1A`: decides a match between computers. A boss beats a team without one.
    pub fn simulate_cpu_match(&mut self, m: TournamentMatch, rng: &mut Lf2Prng) {
        let has_boss = |team: &[i32]| {
            team.iter()
                .any(|&slot| self.contestants[slot as usize].is_boss)
        };
        let winner_team = match (has_boss(&m.team1_slots), has_boss(&m.team2_slots)) {
            (true, false) => 1,
            (false, true) => 2,
            _ => rng.next(0xfa, 2) + 1,
        };
        let winners = if winner_team == 1 {
            &m.team1_slots
        } else {
            &m.team2_slots
        };
        for &slot in winners {
            let hp = self.contestants[slot as usize].hp;
            self.contestants[slot as usize].hp = self.simulated_hp(hp, rng);
        }
        self.complete_match(m, winner_team);
    }

    /// Enters the winner of a match (`1` or `2`) into the bracket.
    pub fn complete_match(&mut self, mut m: TournamentMatch, winner_team: i32) {
        for (team, slots) in [(1, &m.team1_slots), (2, &m.team2_slots)] {
            for &slot in slots {
                let c = &mut self.contestants[slot as usize];
                c.progress += if team == winner_team { 2 } else { 1 };
                if c.progress == 6 {
                    c.progress = 7;
                }
            }
        }
        m.completed = true;
        m.winner_team = winner_team;
        self.match_history.push(m);
        self.state = TournamentState::Ladder;
        self.advance_round_if_needed();
    }

    fn advance_round_if_needed(&mut self) {
        if self.is_finished() {
            self.current_round = TournamentRound::Champion;
            self.state = TournamentState::Victory;
            return;
        }

        let left = self
            .contestants
            .iter()
            .filter(|c| c.progress == self.current_round as i32)
            .count();
        if left < self.match_type.contestants() {
            self.current_round = match self.current_round {
                TournamentRound::Preliminary => TournamentRound::SemiFinal,
                TournamentRound::SemiFinal => TournamentRound::Final,
                last => last,
            };
        }
    }

    /// Everyone who won the final: two in the 2 on 2 championship.
    pub fn champions(&self) -> impl Iterator<Item = &TournamentContestant> {
        self.contestants.iter().filter(|c| c.progress == 7)
    }

    pub fn is_finished(&self) -> bool {
        self.champions().next().is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MODES: [TournamentMatchType; 2] =
        [TournamentMatchType::OneOnOne, TournamentMatchType::TwoOnTwo];

    fn roster(ids: &[u32]) -> Vec<RosterEntry> {
        let entry = |&id: &u32| RosterEntry {
            id,
            name: format!("Fighter {id}"),
            dat_file: String::new(),
            head_f: String::new(),
            head_s: String::new(),
        };
        ids.iter().map(entry).collect()
    }

    /// Eight computers, the first of them with the given characters.
    fn computers(match_type: TournamentMatchType, first: &[i32]) -> TournamentManager {
        let mut mgr = TournamentManager::new();
        mgr.init(match_type, 8);
        for (contestant, &id) in mgr.contestants.iter_mut().zip(first) {
            contestant.set_character(id, "");
        }
        mgr
    }

    #[test]
    fn nobody_gets_a_character_that_is_taken() {
        let mut rng = Lf2Prng::new();
        let roster = roster(&[1, 2, 4, 5, 6, 7, 8, 11]);
        let mut mgr = computers(TournamentMatchType::OneOnOne, &[5]);
        mgr.autofill_randoms(&roster.iter().collect::<Vec<_>>(), &mut rng);
        let mut ids: Vec<_> = mgr.contestants.iter().map(|c| c.char_id).collect();
        assert_eq!(ids[0], 5);
        assert_eq!(
            mgr.contestants[3].name,
            format!("Fighter {}", mgr.contestants[3].char_id)
        );
        ids.sort_unstable();
        assert_eq!(ids, [1, 2, 4, 5, 6, 7, 8, 11]);

        // With too few of them there is still one for everybody.
        let mut mgr = computers(TournamentMatchType::OneOnOne, &[]);
        mgr.autofill_randoms(&[&roster[0], &roster[1]], &mut rng);
        assert!(mgr.contestants.iter().all(|c| matches!(c.char_id, 1 | 2)));
    }

    #[test]
    fn computers_play_until_there_is_a_champion() {
        for (match_type, matches) in MODES.into_iter().zip([7, 3]) {
            let mut rng = Lf2Prng::new();
            // Julian beats everybody who is no boss.
            let mut mgr = computers(match_type, &[1, 1, 1, 52, 1, 1, 1, 1]);
            mgr.shuffle_bracket(&mut rng);
            let mut rounds = Vec::new();
            while let Some(m) = mgr.find_next_match() {
                assert_eq!((m.is_cpu_vs_cpu, m.seats), (true, [None; SEATS]));
                rounds.push(m.round);
                mgr.simulate_cpu_match(m, &mut rng);
            }
            assert_eq!(rounds.len(), matches);
            assert!(rounds.is_sorted_by_key(|&round| round as i32));
            assert_eq!(mgr.state, TournamentState::Victory);
            assert_eq!(mgr.contestants[3].progress, 7);
            assert!((1..500).contains(&mgr.contestants[3].hp));
        }
    }

    /// Original: `0x00434ab0` in state `0x7e` asks whether there is a boss, not how many.
    #[test]
    fn two_bosses_are_not_better_than_one() {
        let winners = |first: &[i32]| -> Vec<i32> {
            let mut rng = Lf2Prng::new();
            let mut one = || {
                let mut mgr = computers(TournamentMatchType::TwoOnTwo, first);
                let m = mgr.find_next_match().unwrap();
                mgr.simulate_cpu_match(m, &mut rng);
                mgr.match_history[0].winner_team
            };
            (0..40).map(|_| one()).collect()
        };
        assert!(winners(&[52, 1, 1, 1]).iter().all(|&team| team == 1));
        assert!(winners(&[1, 1, 1, 50]).iter().all(|&team| team == 2));
        for both in [[52, 50, 1, 51], [1, 1, 1, 1]] {
            let winners = winners(&both);
            assert!(winners.contains(&1) && winners.contains(&2), "{both:?}");
        }
    }

    /// Original: `(random(d * step + 15) - d * step + 85) * hp / 100`, step 12 or 18.
    #[test]
    fn a_match_between_computers_costs_health() {
        let mut rng = Lf2Prng::new();
        for (match_type, difficulty, percent) in [
            (TournamentMatchType::OneOnOne, 0, 85..=99),
            (TournamentMatchType::OneOnOne, 2, 61..=99),
            (TournamentMatchType::TwoOnTwo, 0, 85..=99),
            (TournamentMatchType::TwoOnTwo, 2, 49..=99),
        ] {
            let mut mgr = computers(match_type, &[]);
            mgr.difficulty = TournamentDifficulty::from_i32(difficulty);
            let left: Vec<i32> = (0..2000).map(|_| mgr.simulated_hp(100, &mut rng)).collect();
            assert_eq!(left.iter().min(), Some(percent.start()));
            assert_eq!(left.iter().max(), Some(percent.end()));
        }
    }

    #[test]
    fn a_seat_belongs_to_the_number_of_the_human() {
        let mut mgr = computers(TournamentMatchType::TwoOnTwo, &[]);
        for human in [1, 2, 3, 5, 6] {
            mgr.contestants[human].controller = TournamentController::Human;
        }
        let sitting = |playing: &[i32]| -> Vec<Option<i32>> {
            let seats = mgr.assign_seats(playing);
            seats.map(|seat| seat.map(|s| s.contestant)).to_vec()
        };
        let none = [None; 4];
        // Wherever they are in the bracket.
        for playing in [[0, 1, 2, 4], [4, 2, 0, 1]] {
            let first = playing.into_iter().find(|c| [0, 4].contains(c));
            let last = playing.into_iter().rfind(|c| [0, 4].contains(c));
            assert_eq!(
                sitting(&playing),
                [&[Some(1), Some(2), first, last][..], &none].concat()
            );
        }
        // The fifth human takes the first keys that nobody uses.
        assert_eq!(
            sitting(&[6, 5, 0, 1]),
            [&[Some(1), Some(6), Some(0), Some(5)][..], &none].concat()
        );
    }
}
