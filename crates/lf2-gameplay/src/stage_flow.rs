//! How a match in stage mode goes from phase to phase, from stage to stage and from chapter to
//! chapter (`0x00437860` and `0x00436FC0`).
//!
//! * A phase is over once no enemy exists any more. The next one begins a tick later, wherever the
//!   players are, and moves the right bound.
//! * After the last phase the right side of the arena opens. When everybody in the player slots who
//!   is alive has passed the bound, shutters close, the next stage of the chapter is set up behind
//!   them, and they open again.
//! * The last stage of a chapter has no exit. "STAGE CLEAR!" and the scores appear, and after a key
//!   the next chapter begins like a new match. After the last chapter comes the ending.

use lf2_core::{Edition, GameMode, ObjSlot, UiSoundId, MAX_OBJECTS, TYPE_CHARACTER};
use lf2_data::AssetDb;

use crate::stage::{StageRuntime, FIRST_DYNAMIC_SLOT};
use crate::survival::SurvivalDifficulty;
use crate::world::{WorldEvent, WorldState, FIRST_COMPUTER_SLOT, MUSIC_STOPS_AT};

/// Slots of the fighters the players chose, their computer allies included.
const FIGHTER_SLOTS: std::ops::Range<usize> = 0..20;
/// Those of them that belong to humans.
const PLAYER_SLOTS: std::ops::Range<usize> = 0..FIRST_COMPUTER_SLOT;

/// [`WorldState::stage_banner_counter`] when a stage begins: the title stays for so many ticks.
const TITLE_TICKS: i32 = 70;
/// The counter while the arrow blinks. It is lit when the tens are odd. After a phase it runs from
/// `ARROW_FIRST` to `ARROW_END` once; at the exit of a stage it goes on from `ARROW_AGAIN`.
const ARROW_FIRST: i32 = 169;
const ARROW_AGAIN: i32 = 280;
const ARROW_AGAIN_END: i32 = 201;
const ARROW_END: i32 = 101;

/// [`WorldState::stage_shutter`] closes over this many ticks and opens over as many.
const SHUTTER_TICKS: i32 = 10;
/// How many clones per fighter come along to the next stage.
const CLONES_KEPT: i32 = 2;
/// "STAGE CLEAR!" stays for so many ticks.
const STAGE_CLEAR_TICKS: i32 = 90;

/// NTSD: the clay bird (206) that the last phase of stage 1-1 sets as time bombs, see
/// [`WorldState::call_off_time_bombs`].
const NTSD_TIME_BOMB: u32 = 206;
/// The frames in which it waits (`BOMB`, 850 ticks, and `BOMB2`, 780) and the one after each, in
/// which it goes off.
const NTSD_TIME_BOMB_FRAMES: [u32; 4] = [135, 136, 145, 146];

/// What `0x00437860` painted over the battle in the last tick.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StageOverlay {
    /// "STAGE 1-2", or "SURVIVAL STAGE".
    pub title: bool,
    /// The arrow that points to the right.
    pub go: bool,
    /// "STAGE CLEAR!"
    pub stage_clear: bool,
    /// Height of each of the black bars between two stages. They touch at 43.
    pub shutter: i32,
    /// Between two chapters the screen stays black for a while.
    pub blackout: bool,
}

/// How long the players wait at an open exit for computers who do not come (30 s). After that the next
/// stage begins, and the computers start it at the left like everybody else.
///
/// In two runs of 625 matches with computers the last one arrived after 398 ticks at most. The slowest
/// fighter needs 750 for the widest stage. Computers who had not come after 900 never did.
pub const LATE_COMPUTER_TICKS: u16 = 900;

/// How long computers who are on their own may go on without anybody getting hurt (100 s). After that
/// the match is lost, as if they had fallen too.
///
/// In 3820 games of all editions without this limit such a truce ended by itself after 1715 ticks at
/// most. In the matches above one ended after 3544, but that match came to a stop for good soon after.
/// The others lasted as long as the matches did.
pub const IDLE_COMPUTER_TICKS: u16 = 3000;

/// Counts how long the computers on the side of the players hold up a stage.
///
/// Both limits are safeguards of the port, not rules of the original, see
/// `docs/original-parity.md`. A stage goes on only when everybody has reached the exit, and it is
/// lost only when everybody has fallen. Players whose computers do neither can only leave.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ComputerTeam {
    /// Ticks towards [`LATE_COMPUTER_TICKS`].
    pub late: u16,
    /// Ticks towards [`IDLE_COMPUTER_TICKS`]. Stays there for as long as the computers are alone.
    pub idle: u16,
}

const fn bar_height(ticks: i32) -> i32 {
    ticks * 43 / SHUTTER_TICKS
}

impl WorldState {
    /// Starts a Stage (or Survival, stages `50..60`). Its first units come on in the first tick,
    /// and so does its music, see [`Self::stage_has_own_music`].
    pub fn start_stage(&mut self, stage_id: u32) {
        self.mode = GameMode::Stage;
        self.is_survival_stage = stage_id / 10 == 5;
        self.stage_runtime.set_difficulty(self.difficulty);
        let humans = self.slots.iter().filter(|s| s.joined && s.is_human).count();
        self.stage_runtime
            .set_human_player_count(humans.max(1) as i32);
        self.stage_runtime
            .set_bg_bounds(self.bg_width, self.bg_zmin, self.bg_zmax);
        self.survival_runtime.difficulty =
            SurvivalDifficulty::from_i32(self.difficulty.clamp(0, 2));
        self.survival_runtime.reset();

        self.stage_camera_bound = 0;
        self.stage_player_x_bound = 0;
        self.stage_shutter = 0;
        self.stage_fade = 0;
        self.enter_stage(stage_id);
    }

    /// Whether the first phase of `stage_id` brings its own music. Otherwise the stage starts with
    /// that of its chapter.
    pub fn stage_has_own_music(&self, db: &AssetDb, stage_id: u32) -> bool {
        let phases = db.stages.get(stage_id).map(|stage| &stage.phases);
        match phases.and_then(|phases| phases.first()) {
            Some(phase) => !phase.music.is_empty(),
            None => self.is_survival_stage,
        }
    }

    fn enter_stage(&mut self, stage_id: u32) {
        self.stage_runtime.enter_stage(stage_id);
        self.stage_exit_open = false;
        self.computer_team = ComputerTeam::default();
        self.stage_banner_counter = TITLE_TICKS;
        self.camera_x = 0;
        self.camera_vx = 0;
    }

    /// The part of `0x00437860` that is not drawing. Runs after the fighting and before
    /// the frames advance.
    ///
    /// The `original_parity` example runs both through every chapter and compares each tick.
    pub fn step_stage(&mut self, db: &AssetDb) {
        self.stage_overlay = StageOverlay::default();
        if self.stage_fade > 0 {
            self.step_chapter_change(db);
            return;
        }
        if !self.stage_runtime.phase_spawned || self.stage_runtime.phase_clear {
            self.enter_next_phase(db);
        }
        if self.stage_runtime.phase_spawned {
            self.stage_runtime
                .tick_active_spawns(&mut self.pool, db, &mut self.rng);
            self.call_off_time_bombs(db);
            self.step_title_and_arrow(db);
            self.step_exit(db);
        }
        self.hold_reserves(db);
    }

    /// NTSD: takes the time bombs away once everybody they were set for is beaten.
    ///
    /// The last phase of stage 1-1 is a race. Three impostors come on together with clay birds that
    /// wait, and Kakashi says to defeat the impostors before the bombs go off. After 780 ticks one of
    /// the birds leaves a hidden character that hits everybody on the ground for 999 every 21 ticks
    /// and never stops, and after 850 the others blow up. Whoever is too slow loses the match, which
    /// is kept as it is.
    ///
    /// The original lets the birds wait on when the impostors have fallen in time (`0x00437860`
    /// knows nothing of them). Players who are still on their way to the exit at tick 780 fall there,
    /// are taken to stage 1-2 as the fallen are, get up with a part of their HP, and fall for good 79
    /// ticks later: the hidden character is a character, so `0x00436FC0` took it along. With the
    /// data of NTSD the battle loop of 2.0a does just that, see `docs/original-parity.md`.
    ///
    /// Nobody is beaten before the units of every entry came on, and nobody on the side of the
    /// enemies has HP left. Helpers of their moves count while they last, which is a few ticks.
    fn call_off_time_bombs(&mut self, db: &AssetDb) {
        if db.edition != Edition::Ntsd {
            return;
        }
        let waits = |world: &Self, slot: usize| {
            let object = &world.pool.slots[slot];
            world.pool.exists[slot]
                && NTSD_TIME_BOMB_FRAMES.contains(&object.frame_id1)
                && (db.file(object.file_idx)).is_some_and(|file| file.id == NTSD_TIME_BOMB)
        };
        let bombs = FIRST_DYNAMIC_SLOT..MAX_OBJECTS;
        if !bombs.clone().any(|slot| waits(self, slot)) {
            return;
        }
        let queue = &self.stage_runtime.active_queue;
        let more_to_come = queue
            .iter()
            .any(|entry| entry.unit_state.spawned_count < entry.total);
        let somebody_stands = (FIRST_DYNAMIC_SLOT..MAX_OBJECTS).any(|slot| {
            StageRuntime::is_enemy(&self.pool, db, slot) && self.pool.slots[slot].hp > 0
        });
        if more_to_come || somebody_stands {
            return;
        }
        for slot in bombs {
            if waits(self, slot) {
                self.pool.exists[slot] = false;
            }
        }
    }

    /// Generated Survival waves never end.
    fn has_next_phase(&self, db: &AssetDb) -> bool {
        self.is_survival_stage || self.stage_runtime.next_phase(&db.stages).is_some()
    }

    /// Begins the next phase, if the stage has one.
    pub(crate) fn enter_next_phase(&mut self, db: &AssetDb) {
        if !self.has_next_phase(db) {
            return;
        }
        let first = !self.stage_runtime.phase_spawned;
        if self.is_survival_stage && !first {
            self.survival_runtime.advance_wave();
        }

        let (pool, rng) = (&mut self.pool, &mut self.rng);
        let (from_file, mut music) = self.stage_runtime.enter_next_phase(pool, db, rng);
        if from_file {
            let phase = self.stage_runtime.current_phase(&db.stages);
            let bound = phase.map_or(0, |phase| phase.bound);
            self.stage_player_x_bound = bound;
            self.stage_camera_bound = bound - 794;
        }
        if !from_file {
            let wave = self.survival_runtime.current_wave;
            let wave = self.survival_runtime.generate_wave(db.edition, wave);
            self.stage_runtime
                .spawn_custom_wave(pool, db, rng, &wave.spawns);
            music = Some(wave.bgm);
        }
        if let Some(music) = music {
            self.world_events.push(WorldEvent::BgmPlay(music));
        }

        self.stage_exit_open = false;
        if self.is_survival_stage {
            self.revive_fallen_fighters();
        }
    }

    /// Survival gives the fallen another chance with every wave. Nobody is healed.
    fn revive_fallen_fighters(&mut self) {
        for slot in FIGHTER_SLOTS {
            let fighter = &mut self.pool.slots[slot];
            if self.pool.exists[slot] && fighter.hp < 1 {
                fighter.dark_hp = fighter.dark_hp.max(5);
                fighter.hp = 5;
                fighter.mp = 500;
                fighter.x = 100;
                fighter.x_position = 100.0;
            }
        }
        self.call_off_the_end();
    }

    /// Everybody is on their feet again, so the match that was as good as lost goes on like any other.
    ///
    /// The original keeps the count (`0x00437860`), which the port does not follow on purpose. Behind
    /// the score board nobody sees the fight, and F7 is out of order. This happens when somebody who
    /// joined on the way gets up after the last player fell and wins the stage.
    fn call_off_the_end(&mut self) {
        if self.round_counter >= MUSIC_STOPS_AT {
            self.world_events.push(WorldEvent::BgmPause(false));
        }
        self.round_counter = 0;
    }

    fn step_title_and_arrow(&mut self, db: &AssetDb) {
        let runtime = &self.stage_runtime;
        if runtime.phase_clear && self.stage_banner_counter == 0 && !self.stage_exit_open {
            let last = !self.has_next_phase(db);
            // No arrow when the next enemies come to the same place. In the original the counter
            // ends up at -1 then, and a later exit would never open. Only ver3 has such stages.
            let phases = db.stages.get(runtime.current_stage_id).map(|s| &s.phases);
            let next = phases.and_then(|all| all.get(runtime.current_phase as usize + 1));
            if last || next.is_some_and(|phase| phase.bound != runtime.bound) {
                self.stage_banner_counter = ARROW_FIRST;
            }
            if last {
                self.stage_exit_open = true;
                self.stage_player_x_bound = 0;
            }
        } else if (1..100).contains(&self.stage_banner_counter) {
            self.stage_overlay.title = true;
            self.stage_banner_counter -= 1;
        }

        if (ARROW_END..300).contains(&self.stage_banner_counter) {
            let lit = self.stage_banner_counter / 10 % 2 == 1;
            if lit && self.stage_banner_counter % 10 == 0 && self.stage_banner_counter < 200 {
                self.world_events.push(WorldEvent::UiSound(UiSoundId::Ok));
            }
            self.stage_overlay.go = lit;
            self.stage_banner_counter -= 1;
            if [ARROW_END, ARROW_AGAIN_END].contains(&self.stage_banner_counter) {
                self.stage_banner_counter = if self.stage_exit_open { ARROW_AGAIN } else { 0 };
            }
        }
    }

    fn step_exit(&mut self, db: &AssetDb) {
        let stage_id = self.stage_runtime.current_stage_id;
        if self.stage_exit_open && self.stage_shutter == 0 {
            if db.stages.next_in_chapter(stage_id).is_none() {
                self.finish_chapter();
                return;
            }
            if !self.everybody_left(db) && !self.computers_are_too_late(db) {
                return;
            }
            self.stage_shutter = 1;
        }

        let ticks = self.stage_shutter;
        if (1..=SHUTTER_TICKS).contains(&ticks) {
            self.stage_overlay.shutter = bar_height(ticks);
            self.stage_shutter += 1;
            if ticks == SHUTTER_TICKS {
                if let Some(next) = db.stages.next_in_chapter(stage_id) {
                    self.go_to_next_stage(db, next);
                }
            }
        } else if ticks > SHUTTER_TICKS {
            self.stage_overlay.shutter = bar_height(2 * SHUTTER_TICKS + 1 - ticks);
            self.stage_shutter = (ticks + 1) % (2 * SHUTTER_TICKS + 1);
        }
    }

    /// Whether every fighter who is alive has reached the bound of the last phase. True as well when
    /// nobody is alive any more.
    fn everybody_left(&self, db: &AssetDb) -> bool {
        self.all_left(db, FIGHTER_SLOTS)
    }

    /// Counts the ticks in which nobody but computers is missing at the exit.
    fn computers_are_too_late(&mut self, db: &AssetDb) -> bool {
        self.computer_team.late = if self.all_left(db, PLAYER_SLOTS) {
            self.computer_team.late.saturating_add(1)
        } else {
            0
        };
        self.computer_team.late >= LATE_COMPUTER_TICKS
    }

    fn all_left(&self, db: &AssetDb, slots: std::ops::Range<usize>) -> bool {
        // Kate's third edition has bounds beyond the background, where nobody can get.
        let exit = self.stage_runtime.bound.min(self.bg_width);
        slots.into_iter().all(|slot| {
            let fighter = &self.pool.slots[slot];
            !self.is_character(db, slot) || fighter.hp <= 0 || fighter.x >= exit
        })
    }

    /// Whether every player has fallen, but not everybody on their side. False in a match without
    /// players.
    fn computers_are_alone(&self, db: &AssetDb) -> bool {
        let stands = |slot: usize| self.pool.slots[slot].hp > 0;
        let is_player = |&slot: &usize| self.is_character(db, slot);
        let mut players = PLAYER_SLOTS.filter(is_player).peekable();
        players.peek().is_some()
            && !players.any(stands)
            && (0..MAX_OBJECTS).any(|slot| {
                let team = self.pool.slots[slot].team;
                (1..40).contains(&team) && team != 5 && stands(slot) && self.is_character(db, slot)
            })
    }

    /// What all characters have lost so far, if computers fight on their own in this stage.
    pub(crate) fn injuries_without_players(&self, db: &AssetDb) -> Option<u32> {
        (self.mode == GameMode::Stage && self.computers_are_alone(db)).then(|| {
            (0..MAX_OBJECTS)
                .filter(|&slot| self.is_character(db, slot))
                .fold(0, |sum, slot| {
                    self.pool.slots[slot].hp_lost.wrapping_add(sum)
                })
        })
    }

    /// Counts for [`IDLE_COMPUTER_TICKS`]. `before` are the injuries at the start of the tick. Those
    /// who come and go with injuries count as a fight as well.
    pub(crate) fn watch_computers_without_players(&mut self, db: &AssetDb, before: Option<u32>) {
        let now = self.injuries_without_players(db);
        // The way to the exit has a limit of its own, and the scores wait for a key.
        let waiting = self.stage_exit_open || self.stage_runtime.cleared;
        let idle = &mut self.computer_team.idle;
        if now.is_none() {
            *idle = 0;
        } else if *idle < IDLE_COMPUTER_TICKS {
            *idle = if now == before && !waiting {
                *idle + 1
            } else {
                0
            };
        }
    }

    fn is_character(&self, db: &AssetDb, slot: usize) -> bool {
        let file = db.file(self.pool.slots[slot].file_idx);
        self.pool.exists[slot] && file.is_some_and(|file| file.obj_type == TYPE_CHARACTER)
    }

    /// `0x00436FC0`: everybody who is still there starts the next stage at the left, healed a little.
    fn go_to_next_stage(&mut self, db: &AssetDb, stage_id: u32) {
        let healing = (self.difficulty + 2) * 50;
        for slot in 0..MAX_OBJECTS {
            if !self.is_character(db, slot) {
                continue;
            }
            let x = 50 + self.rng.next(0x10d, 30);
            let z = self.bg_zmin + self.rng.next(0x10e, self.bg_zmax - self.bg_zmin);
            let object = &mut self.pool.slots[slot];
            (object.x, object.x_position) = (x, f64::from(x));
            (object.z, object.z_position) = (z, f64::from(z));
            object.dark_hp = (object.dark_hp + healing).min(object.max_hp);
            object.hp = object.dark_hp;
            object.mp = 500;
            // Nobody arrives running or carrying something heavy at a run.
            object.frame_id1 = match object.frame_id1 {
                9..=11 => 0,
                16..=18 => 12,
                frame => frame,
            };
        }
        for object in self.pool.slots.iter_mut() {
            (object.ai_target_x, object.ai_target_z) = (-1000, -1000);
        }

        // Allies come along, and so does what somebody holds. Everything else stays behind.
        let mut clones = [0; FIGHTER_SLOTS.end];
        for slot in FIGHTER_SLOTS.end..MAX_OBJECTS {
            let object = &self.pool.slots[slot];
            let left_behind =
                self.pool.exists[slot] && !self.is_character(db, slot) && object.weapon_type >= 0;
            // Slots of clones that are gone already count as well, as they do in the original.
            let owner = usize::try_from(object.clone).ok();
            let count = owner.and_then(|owner| clones.get_mut(owner));
            let too_many = count.filter(|_| !left_behind).is_some_and(|count| {
                *count += 1;
                *count > CLONES_KEPT
            });
            if left_behind || too_many {
                self.pool.exists[slot] = false;
            }
        }
        self.call_off_the_end();
        self.enter_stage(stage_id);
    }

    /// "STAGE CLEAR!" The match counts as over now; `step_mode_progression` waits for a key.
    fn finish_chapter(&mut self) {
        if !self.stage_runtime.cleared {
            self.stage_runtime.mark_stage_cleared();
        }
        if self.round_counter == 1 {
            self.world_events.push(WorldEvent::BgmPause(true));
            self.world_events.push(WorldEvent::UiSound(UiSoundId::Pass));
        }
        self.stage_overlay.stage_clear = self.round_counter < STAGE_CLEAR_TICKS;
        self.stage_exit_open = false;
        self.stage_banner_counter = 0;
        self.stage_shutter = 0;
    }

    /// The screen goes black, then the next chapter begins, or the ending.
    fn step_chapter_change(&mut self, db: &AssetDb) {
        self.round_counter = 0;
        let ticks = self.stage_fade - 1;
        if ticks < SHUTTER_TICKS {
            self.stage_overlay.shutter = bar_height(ticks);
        } else {
            self.stage_overlay.blackout = true;
        }
        self.stage_fade += 1;
        if ticks < 2 * SHUTTER_TICKS {
            return;
        }

        self.stage_fade = 0;
        if let Some(next) = db.stages.next_chapter(self.stage_runtime.current_stage_id) {
            self.start_chapter(db, next);
        } else {
            self.stage_overlay = StageOverlay::default();
            self.curtain_active = true;
            self.survival_runtime.reset();
            // A pause takes up to two ticks to begin. In the original one that begins now never ends.
            if self.pause_req == 1 || self.pause_next == 1 {
                (self.pause_req, self.pause_next) = (0, 0);
                self.battle_paused = false;
                self.world_events.push(WorldEvent::BgmPause(false));
            }
        }
    }

    /// A chapter begins like a new match (`0x00429730`): the same fighters, but with full HP and
    /// without the allies and weapons they had found.
    fn start_chapter(&mut self, db: &AssetDb, stage_id: u32) {
        self.revert_forms(db);
        let bg_index = (stage_id / 10).min(5) as usize + 1;
        if let Some(bg) = db.backgrounds.get(bg_index) {
            self.set_background(bg, bg_index);
            self.world_events
                .push(WorldEvent::BackgroundChanged { bg_index });
        }

        for slot in 0..MAX_OBJECTS {
            let stays = FIGHTER_SLOTS.contains(&slot) && self.is_character(db, slot);
            self.pool.exists[slot] = stays;
            if !stays {
                continue;
            }
            // The draw for the place in other modes happens here too.
            self.rng.next(0xdd, self.bg_width / 2);
            let z = self.bg_zmin + self.rng.next(0xde, self.bg_zmax - self.bg_zmin);
            let object = &mut self.pool.slots[slot];
            let (file_idx, team, owner) = (object.file_idx, object.team, object.owner);
            object.reset();
            (object.file_idx, object.team, object.owner) = (file_idx, team, owner);
            object.weapon_hp = db.file(file_idx).map_or(0, |file| file.weapon_hp);
            object.blink_time = 75;
            object.mp = 500;
            (object.z, object.z_position) = (z, f64::from(z));
        }
        for slot in FIGHTER_SLOTS {
            if self.pool.exists[slot] {
                let x = 50 + self.rng.next(0xdf, 30);
                let object = &mut self.pool.slots[slot];
                (object.x, object.x_position) = (x, f64::from(x));
                self.pool.clear_vrest_for_slot(ObjSlot(slot as u16));
            }
        }

        self.start_stage(stage_id);
        if !self.stage_has_own_music(db, stage_id) {
            self.world_events
                .push(WorldEvent::BgmStageDefault(stage_id / 10 + 1));
        }
    }

    /// While no fighter is alive, allies do not come back either. Negative reserves are on hold.
    fn hold_reserves(&mut self, db: &AssetDb) {
        let ally = |world: &Self, slot: usize| {
            world.is_character(db, slot) && world.pool.slots[slot].team != 5
        };
        let anybody = FIGHTER_SLOTS
            .into_iter()
            .any(|slot| ally(self, slot) && self.pool.slots[slot].hp > 0);
        for slot in 0..MAX_OBJECTS {
            let reserve = self.pool.slots[slot].reserve;
            let flip = if anybody { reserve < 0 } else { reserve >= 2 };
            if flip && ally(self, slot) {
                self.pool.slots[slot].reserve = -reserve;
            }
        }
    }
}
