//! Character selection (`SceneId::CharSelect`): the players choose fighters and teams, then say how
//! many computers join and choose for each of them, and set the match options.
//!
//! Parity: `lf2.exe` `0x00429730`.

use crate::input::InputState;
use crate::scenes::{
    cycle_difficulty_value, standard_heroes, step_roster_index, CharSlotUi, HostAction, SceneId,
};
use lf2_core::{ControlConfig, CtrlAction, GameMode, Lf2Prng, UiSoundId, VirtualKey};
use lf2_data::{BackgroundDef, RosterEntry};
use lf2_render::Rect;

/// Phase of `SceneId::CharSelect` (serialized as `charPhase` in `state_json`).
#[repr(u8)]
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq, Hash)]
pub enum CharSelectPhase {
    #[default]
    Players = 0,
    CpuCount = 1,
    Computers = 2,
    MatchOptions = 3,
    /// Battle mode: the armies are being set up on their own page, before the options.
    Armies = 4,
}

impl CharSelectPhase {
    #[inline]
    pub const fn as_i32(self) -> i32 {
        self as i32
    }
}

/// What a seat is doing.
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum SeatStep {
    Empty,
    /// A computer whose turn has not come yet.
    Waiting,
    Fighter,
    Team,
    Ready,
}

/// How much health the fighters of a versus match can start with. The first is the original's.
pub const START_HP_CHOICES: [i32; 4] = [500, 1000, 2000, 5000];

/// How much taller the panel of the match options is with the row for the health.
pub const HP_ROW_H: i32 = 0x18;

/// Rows of the match options. The original has the first six, from top to bottom, which are
/// painted on its panel. [`Self::Hp`] is a row of this port, for versus matches only: the panel
/// opens up for it between the difficulty and the exit.
#[repr(u8)]
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum MatchOption {
    Fight,
    ResetAll,
    ResetRandom,
    Arena,
    Difficulty,
    Exit,
    Hp,
}

impl MatchOption {
    pub const ALL: [Self; 7] = [
        Self::Fight,
        Self::ResetAll,
        Self::ResetRandom,
        Self::Arena,
        Self::Difficulty,
        Self::Exit,
        Self::Hp,
    ];

    /// Where the row lights up while it is chosen.
    pub const fn area(self) -> Rect {
        match self {
            Self::Fight => Rect::new(0x5c, 0x10, 0x7e, 0x15),
            Self::ResetAll => Rect::new(0x40, 0x27, 0xba, 0x15),
            Self::ResetRandom => Rect::new(0x28, 0x40, 0xeb, 0x15),
            Self::Arena => Rect::new(0x0f, 0x57, 0x117, 0x16),
            Self::Difficulty => Rect::new(0x25, 0x6f, 0xe4, 0x16),
            Self::Exit => Rect::new(0x65, 0x89, 0x6f, 0x13),
            Self::Hp => Rect::new(0x0f, 0x88, 0x117, 0x16),
        }
    }

    /// The rows from top to bottom, with the one for the health or as in the original.
    pub fn rows(hp_row: bool) -> &'static [Self] {
        const WITH_HP: [MatchOption; 7] = [
            MatchOption::Fight,
            MatchOption::ResetAll,
            MatchOption::ResetRandom,
            MatchOption::Arena,
            MatchOption::Difficulty,
            MatchOption::Hp,
            MatchOption::Exit,
        ];
        if hp_row {
            &WITH_HP
        } else {
            &Self::ALL[..6]
        }
    }

    /// The row `delta` below this one among `rows`, which go round. A row that is not among
    /// them, left from a mode that has it, counts as the last one.
    fn step(self, delta: i32, rows: &[Self]) -> Self {
        let last = rows.len() - 1;
        let at = rows.iter().position(|row| *row == self).unwrap_or(last);
        rows[(at as i32 + delta).rem_euclid(rows.len() as i32) as usize]
    }
}

/// Seats that people at this machine can take. The keys of each are set on the controls screen.
const LOCAL_SEATS: usize = 4;
/// Ticks for others to join in, once everybody who has joined is ready.
const COUNTDOWN: i32 = 150;
/// What Jump takes off the countdown.
const HURRY: i32 = 30;

#[derive(Clone, Debug)]
pub struct CharSelectScene {
    pub phase: CharSelectPhase,
    pub cpu_count: i32,
    pub option: MatchOption,
    pub selected_mode: GameMode,
    /// `-1` = Random, `99` = built-in Lee On Road arena, or manifest background ID.
    pub selected_bg_id: i32,
    pub arena_choice_idx: i32,
    /// `0..=5` for Stage 1..5 & Survival, or `100..=199` for direct substage (`choice - 100`).
    pub selected_stage_choice: i32,
    /// `2 = Easy`, `1 = Normal`, `0 = Difficult`, `-1 = CRAZY!` (when `lf2.net` unlocked).
    pub difficulty: i32,
    /// The health that the fighters of a versus match start with, one of [`START_HP_CHOICES`].
    /// The other modes do not look at it.
    pub start_hp: i32,
    /// Who takes part. Team 0 is "Independent": against everybody else.
    pub slots: [CharSlotUi; 8],
    /// Seats that have their fighter and choose a team now.
    choosing_team: [bool; 8],
    /// Seats whose fighter was drawn by lot, which "Reset Random" draws again.
    drawn: [bool; 8],
    /// The computer that the players choose for.
    computer: usize,
    countdown: i32,
    last_mouse: (i16, i16),
}

impl Default for CharSelectScene {
    fn default() -> Self {
        Self::new()
    }
}

impl CharSelectScene {
    pub fn new() -> Self {
        Self {
            phase: CharSelectPhase::Players,
            cpu_count: 0,
            option: MatchOption::ResetRandom,
            selected_mode: GameMode::Vs,
            selected_bg_id: -1,
            arena_choice_idx: 0,
            selected_stage_choice: 0,
            difficulty: 1,
            start_hp: START_HP_CHOICES[0],
            slots: [CharSlotUi::default(); 8],
            choosing_team: [false; 8],
            drawn: [false; 8],
            computer: 0,
            countdown: COUNTDOWN,
            last_mouse: (-1, -1),
        }
    }

    /// Authentic 4×2 portrait card anchor (`0x00429730`):
    /// `card_x = 147 + col * 153`, `card_y = 94 + row * 212`.
    #[inline]
    pub const fn card_pos(slot_idx: usize) -> (i32, i32) {
        let col = (slot_idx % 4) as i32;
        let row = (slot_idx / 4) as i32;
        (147 + col * 153, 94 + row * 212)
    }

    /// Frame around the number `count` in the question for the computers.
    pub const fn count_area(count: i32) -> Rect {
        Rect::new(0x118 + 30 * count, 0x11b, 0x15, 0x15)
    }

    /// Begins the selection for `mode`. A versus match starts with the teams chosen last time.
    pub fn enter(&mut self, mode: GameMode) {
        self.selected_mode = mode;
        for (seat, slot) in self.slots.iter_mut().enumerate() {
            let team = match mode {
                GameMode::Stage => 1,
                GameMode::Battle => 1 + seat as i32 / 4,
                _ => slot.team,
            };
            *slot = CharSlotUi {
                team,
                ..CharSlotUi::default()
            };
        }
        self.drawn = [false; 8];
        self.clear_seats();
    }

    /// Everybody leaves, and the players choose from the start.
    fn clear_seats(&mut self) {
        for (slot, drawn) in self.slots.iter_mut().zip(&mut self.drawn) {
            slot.joined = false;
            slot.is_ready = false;
            slot.is_human = false;
            if std::mem::take(drawn) {
                slot.roster_idx = 0;
            }
        }
        self.phase = CharSelectPhase::Players;
        self.choosing_team = [false; 8];
        self.countdown = COUNTDOWN;
        self.last_mouse = (-1, -1);
    }

    /// Shows the match options, with everybody still in their seats. A mouse that does not move
    /// leaves the chosen one alone.
    pub fn show_options(&mut self, chosen: MatchOption, mouse: (i16, i16)) {
        self.phase = CharSelectPhase::MatchOptions;
        self.option = chosen;
        self.last_mouse = mouse;
    }

    /// Resets arena/stage selection defaults (used during edition hot-reload).
    pub fn reset_edition_choices(&mut self) {
        self.selected_bg_id = -1;
        self.arena_choice_idx = 0;
        self.selected_stage_choice = 0;
        self.slots = [CharSlotUi::default(); 8];
        self.drawn = [false; 8];
        self.clear_seats();
    }

    pub fn seat_step(&self, seat: usize) -> SeatStep {
        let slot = &self.slots[seat];
        if !slot.joined {
            SeatStep::Empty
        } else if slot.is_ready {
            SeatStep::Ready
        } else if !slot.is_human && seat != self.computer {
            SeatStep::Waiting
        } else if self.choosing_team[seat] {
            SeatStep::Team
        } else {
            SeatStep::Fighter
        }
    }

    /// Seconds until nobody can join any more. They run once everyone who joined is ready.
    pub fn seconds_left(&self) -> Option<i32> {
        let counting = self.phase == CharSelectPhase::Players && self.countdown < COUNTDOWN;
        counting.then_some(self.countdown / 30 + 1)
    }

    /// The fewest and the most computers that can join. A match needs two sides, except on a stage.
    pub fn cpu_range(&self) -> (i32, i32) {
        let humans = || self.slots.iter().filter(|s| s.joined && s.is_human);
        let mut sides = 0;
        let mut teams = [false; 5];
        for slot in humans() {
            let known = &mut teams[slot.team.clamp(0, 4) as usize];
            sides += i32::from(slot.team == 0 || !*known);
            *known = true;
        }
        let least = i32::from(self.selected_mode != GameMode::Stage && sides < 2);
        (least, 8 - humans().count() as i32)
    }

    /// Clears all seats for a demo, whose fighters are drawn when the match begins.
    pub fn enter_demo(&mut self) {
        self.enter(GameMode::Demo);
        self.slots = [CharSlotUi::default(); 8];
    }

    /// Returns selectable background IDs: `[-1 (Random), 99 (Lee On Road), manifest IDs != 99...]`.
    pub fn selectable_bg_ids(backgrounds: &[BackgroundDef]) -> Vec<i32> {
        let listed = backgrounds.iter().map(|bg| bg.id).filter(|&id| id != 99);
        [-1, 99].into_iter().chain(listed).collect()
    }

    /// Whether the match options have the row for the health, which only a versus match has.
    pub fn has_hp_row(&self) -> bool {
        self.selected_mode == GameMode::Vs
    }

    /// The rows of the match options that the chosen mode has, from top to bottom.
    pub fn option_rows(&self) -> &'static [MatchOption] {
        MatchOption::rows(self.has_hp_row())
    }

    /// Where a row lights up in the chosen mode. The row for the health pushes the exit down.
    pub fn option_area(&self, option: MatchOption) -> Rect {
        let mut area = option.area();
        if option == MatchOption::Exit && self.has_hp_row() {
            area.y += HP_ROW_H;
        }
        area
    }

    /// Goes to the next (`1`) or the previous (`-1`) of [`START_HP_CHOICES`].
    pub fn cycle_start_hp(&mut self, delta: i32) {
        let count = START_HP_CHOICES.len() as i32;
        let at = START_HP_CHOICES.iter().position(|hp| *hp == self.start_hp);
        let next = (at.unwrap_or(0) as i32 + delta).rem_euclid(count);
        self.start_hp = START_HP_CHOICES[next as usize];
    }

    /// Cycles match difficulty (`Easy -> Normal -> Difficult [-> CRAZY! if lf2.net]`).
    pub fn cycle_difficulty(&mut self, delta: i32, lf2net_unlocked: bool) {
        self.difficulty = cycle_difficulty_value(self.difficulty, delta, lf2net_unlocked);
    }

    /// Cycles stage choice (`0..=5`, normalizing direct `100..=199` choices first) or VS arena ID.
    pub fn cycle_arena_or_stage(&mut self, delta: i32, backgrounds: &[BackgroundDef]) {
        let dir = if delta >= 0 { 1 } else { -1 };
        if self.selected_mode == GameMode::Stage {
            let base_c = if self.selected_stage_choice >= 100 {
                ((self.selected_stage_choice - 100) / 10).clamp(0, 5)
            } else {
                self.selected_stage_choice
            };
            self.selected_stage_choice = (base_c + dir).rem_euclid(6);
            return;
        }
        let ids = Self::selectable_bg_ids(backgrounds);
        if ids.is_empty() {
            return;
        }
        let count = ids.len() as i32;
        self.arena_choice_idx = (self.arena_choice_idx + dir).rem_euclid(count);
        self.selected_bg_id = ids[self.arena_choice_idx as usize];
    }

    /// Resolves `selected_stage_choice` (`0..=5` or `100..=199`) to a `stage.dat` stage ID.
    #[inline]
    pub const fn resolved_stage_id(&self) -> u32 {
        if self.selected_stage_choice >= 100 {
            (self.selected_stage_choice - 100) as u32
        } else {
            let clamped = if self.selected_stage_choice < 0 {
                0
            } else if self.selected_stage_choice > 5 {
                5
            } else {
                self.selected_stage_choice
            };
            (clamped * 10) as u32
        }
    }

    /// Name of the chosen stage or background.
    pub fn arena_name<'a>(&self, backgrounds: &'a [BackgroundDef]) -> std::borrow::Cow<'a, str> {
        if self.selected_mode == GameMode::Stage {
            return match self.selected_stage_choice {
                direct @ 100.. => format!("{}-{}", (direct - 100) / 10 + 1, direct % 10 + 1).into(),
                stage @ ..=4 => (stage + 1).to_string().into(),
                _ => "Survival".into(),
            };
        }
        let known = backgrounds.iter().find(|bg| bg.id == self.selected_bg_id);
        match (self.selected_bg_id, known) {
            (-1, _) => "Random".into(),
            (_, Some(bg)) => bg.name.as_str().into(),
            _ => "Lee On Road".into(),
        }
    }

    /// Steps the selection by one tick.
    pub fn update(
        &mut self,
        input: &mut InputState,
        ctrl: &ControlConfig,
        roster: &[RosterEntry],
        backgrounds: &[BackgroundDef],
        prng: &mut Lf2Prng,
    ) -> Vec<HostAction> {
        // The other menus go by the keys that were down when they were last asked.
        input.poll_menu_input_for_slots(ctrl, &self.slots);
        let mouse = (input.mouse_x, input.mouse_y);
        let pointer = Pointer {
            x: i32::from(mouse.0),
            y: i32::from(mouse.1),
            moved: mouse != self.last_mouse,
            clicked: input.is_mouse_lbutton_just_pressed(),
        };
        self.last_mouse = mouse;

        let choices = Choices {
            roster,
            backgrounds,
            lf2net_unlocked: input.cheat_lf2net,
        };
        let mut actions = Vec::new();
        let keys = self.shared_keys(input, ctrl);
        match self.phase {
            CharSelectPhase::Players => {
                self.update_players(input, ctrl, &choices, &pointer, &mut actions);
            }
            CharSelectPhase::CpuCount => {
                self.update_count(keys, &choices, prng, &pointer, &mut actions);
            }
            CharSelectPhase::Computers => {
                self.update_computer(keys, &choices, prng, &pointer, &mut actions);
            }
            CharSelectPhase::MatchOptions => {
                self.update_options(keys, &choices, prng, &pointer, &mut actions);
            }
            CharSelectPhase::Armies => {}
        }
        actions
    }

    /// Everybody who joined can press the keys that count for all.
    fn shared_keys(&self, input: &InputState, ctrl: &ControlConfig) -> Keys {
        let players = || {
            let seats = 0..LOCAL_SEATS;
            seats.filter(|&seat| self.slots[seat].joined && self.slots[seat].is_human)
        };
        let pressed =
            |action| players().any(|seat| input.is_player_key_just_pressed(ctrl, seat, action));
        let back = || players().any(|seat| steps_back(input, ctrl, seat));
        Keys {
            up: pressed(CtrlAction::Up) || input.is_vk_just_pressed(VirtualKey::Up),
            down: pressed(CtrlAction::Down) || input.is_vk_just_pressed(VirtualKey::Down),
            left: pressed(CtrlAction::Left) || input.is_vk_just_pressed(VirtualKey::Left),
            right: pressed(CtrlAction::Right) || input.is_vk_just_pressed(VirtualKey::Right),
            attack: pressed(CtrlAction::Attack) || input.is_vk_just_pressed(VirtualKey::Return),
            jump: pressed(CtrlAction::Jump)
                || input.is_vk_just_pressed(VirtualKey::Escape)
                || back(),
        }
    }

    fn update_players(
        &mut self,
        input: &InputState,
        ctrl: &ControlConfig,
        choices: &Choices<'_>,
        pointer: &Pointer,
        actions: &mut Vec<HostAction>,
    ) {
        let mut sound = |id| actions.push(HostAction::PlayUiSound(id));
        let nobody = self.slots.iter().all(|slot| !slot.joined);
        let mut leave = nobody && input.is_vk_just_pressed(VirtualKey::Escape);
        let mut hurry = false;
        for seat in 0..LOCAL_SEATS {
            let pressed = |action| input.is_player_key_just_pressed(ctrl, seat, action);
            let (x, y) = Self::card_pos(seat);
            let clicked = pointer.clicks(Rect::new(x, y, 120, 185));
            let keys = Keys {
                up: pressed(CtrlAction::Up),
                down: pressed(CtrlAction::Down),
                left: pressed(CtrlAction::Left),
                right: pressed(CtrlAction::Right),
                attack: pressed(CtrlAction::Attack) || clicked,
                jump: pressed(CtrlAction::Jump) || steps_back(input, ctrl, seat),
            };
            match self.seat_step(seat) {
                SeatStep::Empty if keys.attack => {
                    self.slots[seat].joined = true;
                    self.slots[seat].is_human = true;
                    sound(UiSoundId::Join);
                }
                SeatStep::Empty => leave |= nobody && keys.jump,
                SeatStep::Fighter if keys.attack => {
                    self.confirm_fighter(seat);
                    sound(UiSoundId::Join);
                }
                SeatStep::Fighter if keys.jump => {
                    self.slots[seat].joined = false;
                    sound(UiSoundId::Cancel);
                }
                SeatStep::Fighter => self.step_fighter(seat, keys, choices),
                SeatStep::Team if keys.attack => {
                    self.slots[seat].is_ready = true;
                    sound(UiSoundId::Join);
                }
                SeatStep::Team if keys.jump => {
                    self.choosing_team[seat] = false;
                    sound(UiSoundId::Cancel);
                }
                SeatStep::Team => self.step_team(seat, keys),
                SeatStep::Ready if keys.jump && self.countdown == COUNTDOWN => {
                    self.reopen(seat);
                    sound(UiSoundId::Cancel);
                }
                SeatStep::Ready => hurry |= keys.jump || clicked,
                SeatStep::Waiting => {}
            }
        }

        if leave {
            sound(UiSoundId::Cancel);
            actions.push(HostAction::ChangeScene(SceneId::ModeSelect));
            return;
        }
        let mut joined = self.slots.iter().filter(|slot| slot.joined).peekable();
        if joined.peek().is_none() || !joined.all(|slot| slot.is_ready) {
            self.countdown = COUNTDOWN;
            return;
        }
        self.countdown -= 1 + if hurry { HURRY } else { 0 };
        if self.countdown <= 0 {
            self.ask_for_computers();
        }
    }

    fn ask_for_computers(&mut self) {
        let (least, most) = self.cpu_range();
        if !(least..=most).contains(&self.cpu_count) {
            self.cpu_count = least;
        }
        self.phase = CharSelectPhase::CpuCount;
    }

    fn update_count(
        &mut self,
        keys: Keys,
        choices: &Choices<'_>,
        prng: &mut Lf2Prng,
        pointer: &Pointer,
        actions: &mut Vec<HostAction>,
    ) {
        let (least, most) = self.cpu_range();
        let hovered = (least..=most).find(|&n| pointer.over(Self::count_area(n)));
        if let Some(count) = hovered.filter(|_| pointer.moved || pointer.clicked) {
            self.cpu_count = count;
        }
        let step = i32::from(keys.right) - i32::from(keys.left);
        self.cpu_count = least + (self.cpu_count + step - least).rem_euclid(most - least + 1);
        if !(keys.attack || hovered.is_some() && pointer.clicked) {
            return;
        }

        actions.push(HostAction::PlayUiSound(UiSoundId::Ok));
        let free = self.slots.iter_mut().filter(|slot| !slot.joined);
        for slot in free.take(self.cpu_count as usize) {
            slot.joined = true;
            slot.is_human = false;
            slot.is_ready = false;
        }
        self.choosing_team = [false; 8];
        match self.next_computer() {
            Some(seat) => {
                self.computer = seat;
                self.phase = CharSelectPhase::Computers;
            }
            None => self.finish(0xd7, choices.roster, prng, actions),
        }
    }

    /// The first computer that has not been chosen yet.
    fn next_computer(&self) -> Option<usize> {
        (0..8).find(|&seat| {
            let slot = &self.slots[seat];
            slot.joined && !slot.is_human && !slot.is_ready
        })
    }

    fn update_computer(
        &mut self,
        keys: Keys,
        choices: &Choices<'_>,
        prng: &mut Lf2Prng,
        pointer: &Pointer,
        actions: &mut Vec<HostAction>,
    ) {
        let mut sound = |id| actions.push(HostAction::PlayUiSound(id));
        let seat = self.computer;
        let (x, y) = Self::card_pos(seat);
        let confirm = keys.attack || pointer.clicks(Rect::new(x, y, 120, 185));
        if self.choosing_team[seat] {
            if confirm {
                sound(UiSoundId::Join);
                self.slots[seat].is_ready = true;
            } else if keys.jump {
                sound(UiSoundId::Cancel);
                self.choosing_team[seat] = false;
            } else {
                self.step_team(seat, keys);
            }
        } else if confirm {
            sound(UiSoundId::Join);
            self.confirm_fighter(seat);
        } else if keys.jump {
            sound(UiSoundId::Cancel);
            self.previous_computer();
        } else {
            self.step_fighter(seat, keys, choices);
        }

        if !self.slots[seat].is_ready {
            return;
        }
        if let Some(next) = self.next_computer() {
            // After one drawn by lot, the next one is as well unless the players choose.
            if self.slots[seat].roster_idx == 0 {
                self.slots[next].roster_idx = 0;
            }
            self.computer = next;
        } else {
            let draw = if self.selected_mode == GameMode::Stage {
                0xd8
            } else {
                0xd9
            };
            self.finish(draw, choices.roster, prng, actions);
        }
    }

    /// Goes back to the computer before this one, or to the question how many there are.
    fn previous_computer(&mut self) {
        let is_computer = |slot: &CharSlotUi| slot.joined && !slot.is_human;
        if let Some(seat) = (0..self.computer).rfind(|&seat| is_computer(&self.slots[seat])) {
            self.computer = seat;
            self.reopen(seat);
            return;
        }
        for slot in self.slots.iter_mut().filter(|slot| is_computer(slot)) {
            slot.joined = false;
        }
        self.phase = CharSelectPhase::CpuCount;
    }

    /// Lets a seat that is ready choose again, beginning with the last thing it chose.
    fn reopen(&mut self, seat: usize) {
        self.slots[seat].is_ready = false;
        self.choosing_team[seat] = self.selected_mode != GameMode::Stage;
    }

    fn step_fighter(&mut self, seat: usize, keys: Keys, choices: &Choices<'_>) {
        let chosen = &mut self.slots[seat].roster_idx;
        if keys.right || keys.left {
            let step = if keys.right { 1 } else { -1 };
            *chosen = step_roster_index(choices.roster, *chosen, step, choices.lf2net_unlocked);
        } else if keys.up {
            *chosen = 0;
        }
    }

    /// The fighter is chosen. On a stage everybody is on the same side.
    fn confirm_fighter(&mut self, seat: usize) {
        if self.selected_mode == GameMode::Stage {
            self.slots[seat].is_ready = true;
            return;
        }
        self.choosing_team[seat] = true;
        if !(0..=4).contains(&self.slots[seat].team) {
            self.slots[seat].team = 0;
        }
        if !self.may_join(seat, self.slots[seat].team) {
            self.move_team(seat, 1);
        }
    }

    fn step_team(&mut self, seat: usize, keys: Keys) {
        if keys.right || keys.left {
            self.move_team(seat, if keys.right { 1 } else { -1 });
        }
    }

    fn move_team(&mut self, seat: usize, step: i32) {
        let team = self.slots[seat].team;
        let next = (1..=5)
            .map(|n| (team + n * step).rem_euclid(5))
            .find(|&next| self.may_join(seat, next));
        self.slots[seat].team = next.unwrap_or(team);
    }

    /// Whether `team` is open to a seat. The last computer cannot join the only side there is, or
    /// the match would be over before it begins.
    fn may_join(&self, seat: usize, team: i32) -> bool {
        if self.selected_mode == GameMode::Battle && !matches!(team, 1 | 2) {
            return false;
        }
        let others = || {
            (self.slots.iter().enumerate())
                .filter(|&(other, slot)| other != seat && slot.joined)
                .map(|(_, slot)| slot)
        };
        let last = !self.slots[seat].is_human && others().all(|slot| slot.is_ready);
        !last || team == 0 || others().any(|slot| slot.team != team)
    }

    /// Everybody has chosen.
    fn finish(
        &mut self,
        draw: u32,
        roster: &[RosterEntry],
        prng: &mut Lf2Prng,
        actions: &mut Vec<HostAction>,
    ) {
        self.drawn = self.slots.map(|slot| slot.roster_idx == 0);
        self.draw_fighters(draw, roster, prng);
        self.option = MatchOption::ResetRandom;
        self.phase = CharSelectPhase::MatchOptions;
        if self.selected_mode == GameMode::Battle {
            actions.push(HostAction::EnterBattleSetup);
        }
    }

    /// Draws a fighter by lot for the seats that wanted it, empty ones too. No two are the same,
    /// as long as there are enough of them.
    fn draw_fighters(&mut self, draw: u32, roster: &[RosterEntry], prng: &mut Lf2Prng) {
        for seat in (0..8).filter(|&seat| self.drawn[seat]) {
            let mut heroes = standard_heroes(roster);
            if heroes.len() > 8 {
                heroes.retain(|hero| self.slots.iter().all(|slot| slot.roster_idx != *hero));
            }
            let pick = prng.next(draw, heroes.len() as i32) as usize;
            if let Some(&hero) = heroes.get(pick) {
                self.slots[seat].roster_idx = hero;
            }
        }
    }

    fn update_options(
        &mut self,
        keys: Keys,
        choices: &Choices<'_>,
        prng: &mut Lf2Prng,
        pointer: &Pointer,
        actions: &mut Vec<HostAction>,
    ) {
        let rows = self.option_rows();
        let hovered = rows
            .iter()
            .copied()
            .find(|option| pointer.over(self.option_area(*option)));
        if let Some(option) = hovered.filter(|_| pointer.moved || pointer.clicked) {
            self.option = option;
        }
        let step = i32::from(keys.down) - i32::from(keys.up);
        self.option = self.option.step(step, rows);

        // Left and right have nothing to do with the chosen row.
        let step = i32::from(keys.right) - i32::from(keys.left);
        if step != 0 {
            actions.push(HostAction::ChangeMusic(step));
        }
        let clicked = hovered.is_some() && pointer.clicked;
        let mut sound = |id| actions.push(HostAction::PlayUiSound(id));
        let battle = self.selected_mode == GameMode::Battle;
        if !keys.attack && !clicked {
            // Back to the armies (`0x00438B40`).
            if battle && keys.jump {
                sound(UiSoundId::Cancel);
                self.phase = CharSelectPhase::Armies;
            }
            return;
        }
        match self.option {
            MatchOption::Arena => {
                self.cycle_arena_or_stage(1, choices.backgrounds);
                sound(UiSoundId::Ok);
            }
            MatchOption::Difficulty => {
                // Battle mode has no CRAZY! (`0x00438B40`).
                self.cycle_difficulty(1, choices.lf2net_unlocked && !battle);
                sound(UiSoundId::Ok);
            }
            MatchOption::Fight => {
                sound(UiSoundId::Ok);
                actions.push(HostAction::ChangeScene(SceneId::Loading));
            }
            MatchOption::ResetAll => {
                sound(UiSoundId::Ok);
                self.clear_seats();
                if battle {
                    (self.selected_bg_id, self.arena_choice_idx) = (-1, 0);
                }
            }
            MatchOption::ResetRandom => {
                sound(UiSoundId::Ok);
                let draw = if battle { 0x122 } else { 0xea };
                self.draw_fighters(draw, choices.roster, prng);
            }
            MatchOption::Exit => {
                sound(UiSoundId::Ok);
                actions.push(HostAction::ChangeScene(SceneId::ModeSelect));
            }
            MatchOption::Hp => {
                self.cycle_start_hp(1);
                sound(UiSoundId::Ok);
            }
        }
    }
}

/// Whether a player takes a step back with a gamepad. They do it with the same buttons in every menu,
/// while on the keyboard this page has a key of its own for it.
fn steps_back(input: &InputState, ctrl: &ControlConfig, seat: usize) -> bool {
    input.is_pad_just_pressed(ctrl, seat, CtrlAction::Defend)
}

/// What there is to choose from.
struct Choices<'a> {
    roster: &'a [RosterEntry],
    backgrounds: &'a [BackgroundDef],
    lf2net_unlocked: bool,
}

/// Keys that were pressed in this tick.
#[derive(Copy, Clone)]
struct Keys {
    up: bool,
    down: bool,
    left: bool,
    right: bool,
    attack: bool,
    jump: bool,
}

struct Pointer {
    x: i32,
    y: i32,
    moved: bool,
    clicked: bool,
}

impl Pointer {
    fn over(&self, area: Rect) -> bool {
        (area.x..area.x + area.w).contains(&self.x) && (area.y..area.y + area.h).contains(&self.y)
    }

    fn clicks(&self, area: Rect) -> bool {
        self.clicked && self.over(area)
    }
}
