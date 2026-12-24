//! Endless Survival Mode manager & curtain transition state machine (`0x00436fc0`, `0x00437220`).

use crate::object::ObjectPool;
use lf2_core::{Edition, ObjSlot, BAT_DAT, FIRZEN_DAT, JULIAN_DAT, KNIGHT_DAT, LOUISE_EX_DAT};
use lf2_data::{EnemySpawnIr, StageCatalog};

/// Survival mode difficulty levels (`_DAT_00450c30`).
#[repr(i32)]
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq, Hash)]
pub enum SurvivalDifficulty {
    /// Difficult: `+100 HP` per wave clear.
    Difficult = 0,
    /// Normal: `+150 HP` per wave clear.
    #[default]
    Normal = 1,
    /// Easy: `+200 HP` per wave clear.
    Easy = 2,
}

impl SurvivalDifficulty {
    #[inline]
    pub const fn from_i32(v: i32) -> Self {
        match v {
            v if v <= 0 => Self::Difficult,
            1 => Self::Normal,
            _ => Self::Easy,
        }
    }
}

/// Generated or `stage.dat`-backed Survival wave specification.
#[derive(Clone, Debug, PartialEq)]
pub struct SurvivalWaveSpec {
    pub wave_number: u32,
    pub is_boss_wave: bool,
    pub bgm: String,
    pub spawns: Vec<EnemySpawnIr>,
    pub total_enemies: u32,
}

/// What the ending screen shows after a tick of [`SurvivalRuntime::update_curtain_step`].
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct CurtainView {
    /// Page of `ENDING.bmp`, or `None` while the screen is still black.
    pub page: Option<usize>,
    /// Height of each of the 13 black strips over the page, `0` once it is open.
    pub strip_height: i32,
    /// Whether the blinking arrow asks for the next page.
    pub arrow: bool,
}

/// Complete, rollback-safe Endless Survival Mode runtime (`survival_manager_t`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SurvivalRuntime {
    pub current_wave: u32,
    pub difficulty: SurvivalDifficulty,
    /// Transition curtain state (`DAT_00451b28`, finished at `5`).
    pub curtain_state: i32,
    /// Transition curtain wipe progress (`DAT_00451b24`, `0..=13`).
    pub curtain_wipe: i32,
    /// Transition curtain wait ticks (`DAT_00451b20`).
    pub curtain_wait: i32,
    /// Curtain animation tick (`DAT_00451b2c`, `% 10`).
    pub anim_tick: i32,
}

impl Default for SurvivalRuntime {
    fn default() -> Self {
        Self::new(SurvivalDifficulty::Normal)
    }
}

impl SurvivalRuntime {
    pub fn new(difficulty: SurvivalDifficulty) -> Self {
        Self {
            current_wave: 1,
            difficulty,
            curtain_state: 0,
            curtain_wipe: 0,
            curtain_wait: 0,
            anim_tick: 0,
        }
    }

    pub fn reset(&mut self) {
        self.current_wave = 1;
        self.curtain_state = 0;
        self.curtain_wipe = 0;
        self.curtain_wait = 0;
        self.anim_tick = 0;
    }

    pub fn advance_wave(&mut self) {
        self.current_wave += 1;
    }

    /// 1:1 with `0x00436FC0`: `(difficulty + 2) * 50`.
    #[inline]
    pub const fn calculate_heal_amount(&self) -> i32 {
        (self.difficulty as i32 + 2) * 50
    }

    /// 1:1 with `0x00436FC0` & `0x00437860`: heals survivors / revives fallen players at `5 HP`,
    /// restores MP to `500`, and resets knockdown/running frame ranges.
    pub fn apply_wave_clear_vitals(&self, pool: &mut ObjectPool, player_slots: &[ObjSlot]) {
        let heal_bonus = self.calculate_heal_amount();
        for &slot in player_slots {
            if !slot.is_valid() || !pool.exists[slot.as_usize()] {
                continue;
            }
            let player = &mut pool.slots[slot.as_usize()];
            if player.hp < 1 {
                player.hp = 5;
                player.dark_hp = 5;
                player.mp = 500;
            } else {
                player.hp = (player.hp + heal_bonus).min(player.max_hp);
                player.dark_hp = player.hp;
                player.mp = 500;
            }

            if player.frame_id1 > 8 && player.frame_id1 < 12 {
                player.frame_id1 = 0;
            }
            if player.frame_id1 > 15 && player.frame_id1 < 19 {
                player.frame_id1 = 12;
            }
        }
    }

    #[inline]
    pub const fn is_boss_milestone(wave_number: u32) -> bool {
        wave_number > 0 && wave_number.is_multiple_of(10)
    }

    pub fn get_milestone_bgm(wave_number: u32) -> String {
        if !Self::is_boss_milestone(wave_number) {
            let cycle = ((wave_number.saturating_sub(1)) / 5) % 4 + 1;
            return format!("bgm\\stage{cycle}.wma");
        }
        if wave_number >= 50 || wave_number.is_multiple_of(20) {
            "bgm\\boss2.wma".to_string()
        } else {
            "bgm\\boss1.wma".to_string()
        }
    }

    /// Procedural / fallback wave generator (wave-50+ boss falls back to `38` in `Edition::Kate1`).
    pub fn generate_wave(&self, edition: Edition, wave_number: u32) -> SurvivalWaveSpec {
        let is_boss_wave = Self::is_boss_milestone(wave_number);
        let bgm = Self::get_milestone_bgm(wave_number);
        let hp_mult = 1.0 + f64::from(wave_number.saturating_sub(1)) * 0.05;
        let bonus_fodder = wave_number / 5;

        let mut spawns = vec![
            EnemySpawnIr {
                id: 30,
                hp: (60.0 * hp_mult) as i32,
                times: 2 + bonus_fodder,
                ratio: 1.0,
                spawn_x: 650,
                ..Default::default()
            },
            EnemySpawnIr {
                id: 31,
                hp: (75.0 * hp_mult) as i32,
                times: 1 + (wave_number / 6),
                ratio: 1.0,
                spawn_x: 720,
                ..Default::default()
            },
        ];

        if wave_number >= 3 {
            spawns.push(EnemySpawnIr {
                id: 1 + (wave_number % 5),
                hp: (120.0 * hp_mult) as i32,
                times: 1 + (wave_number / 8),
                ratio: 1.2,
                spawn_x: 680,
                ..Default::default()
            });
        }

        if wave_number >= 6 {
            spawns.push(EnemySpawnIr {
                id: KNIGHT_DAT,
                hp: (200.0 * hp_mult) as i32,
                times: 1 + (wave_number / 10),
                ratio: 1.5,
                spawn_x: 750,
                ..Default::default()
            });
        }

        if is_boss_wave {
            let milestone_tier = wave_number / 10;
            let boss_hp_scale = 1.0 + f64::from(milestone_tier) * 0.25;
            let (boss_id, boss_hp) = match milestone_tier {
                1 => (FIRZEN_DAT, (500.0 * boss_hp_scale) as i32),
                2 => (LOUISE_EX_DAT, (700.0 * boss_hp_scale) as i32),
                3 => (BAT_DAT, (900.0 * boss_hp_scale) as i32),
                4 => (FIRZEN_DAT, (1100.0 * boss_hp_scale) as i32),
                _ => {
                    // survival_ver1_boss_id_fallback_p5: in Kate1 (ver1), Julian is 38 (ID 52 absent)
                    let id = if edition == Edition::Kate1 {
                        38
                    } else {
                        JULIAN_DAT
                    };
                    (id, (1500.0 * boss_hp_scale) as i32)
                }
            };
            spawns.push(EnemySpawnIr {
                id: boss_id,
                hp: boss_hp,
                times: 1,
                is_boss: true,
                role: 2,
                spawn_x: 700,
                ..Default::default()
            });
        }

        let total_enemies = spawns.iter().map(|s| s.times).sum();
        SurvivalWaveSpec {
            wave_number,
            is_boss_wave,
            bgm,
            spawns,
            total_enemies,
        }
    }

    /// Loads wave from `stage.dat` `<stage> id: 50`, falling back to `generate_wave`.
    pub fn generate_wave_from_stage_data(
        &self,
        edition: Edition,
        catalog: &StageCatalog,
        wave_number: u32,
    ) -> SurvivalWaveSpec {
        if let Some(s50) = catalog.get(50) {
            if wave_number >= 1 && (wave_number as usize) <= s50.phases.len() {
                let phase = &s50.phases[(wave_number - 1) as usize];
                let bgm = if !phase.music.is_empty() {
                    phase.music.clone()
                } else {
                    Self::get_milestone_bgm(wave_number)
                };
                let total_enemies = phase.enemies.iter().map(|s| s.times).sum();
                return SurvivalWaveSpec {
                    wave_number,
                    is_boss_wave: Self::is_boss_milestone(wave_number),
                    bgm,
                    spawns: phase.enemies.clone(),
                    total_enemies,
                };
            }
        }
        self.generate_wave(edition, wave_number)
    }

    pub fn format_hud(&self) -> String {
        format!("Survival Stage: {}", self.current_wave)
    }

    pub fn format_replay_filename(
        year: i32,
        month: i32,
        day: i32,
        hour: i32,
        minute: i32,
        second: i32,
    ) -> String {
        format!("{year:04}{month:02}{day:02}_{hour:02}{minute:02}{second:02}_Survival.lfr")
    }

    #[inline]
    pub const fn is_curtain_finished(&self) -> bool {
        self.curtain_state == 5
    }

    /// The picture `0x00437220` paints in the same call that advances the state machine.
    pub fn curtain_view(&self) -> CurtainView {
        let page = self.curtain_state as usize;
        let (page, strip_height) = match (self.curtain_wipe, self.curtain_wait) {
            // The page has just closed, and the state already names the next one.
            (0, _) => (page.checked_sub(1), 12),
            (13, wait) => (Some(page), (wait - 1).max(0)),
            (wipe, _) => (Some(page), 13 - wipe),
        };
        CurtainView {
            page,
            strip_height,
            arrow: self.curtain_wipe == 13 && self.curtain_wait == 0 && self.anim_tick < 5,
        }
    }

    /// 1:1 Lift of `0x00437220` Survival game-over / stage-clear curtain state machine.
    pub fn update_curtain_step(&mut self, action_key_pressed: bool) {
        self.anim_tick = (self.anim_tick + 1) % 10;

        if matches!(
            self.difficulty,
            SurvivalDifficulty::Normal | SurvivalDifficulty::Easy
        ) {
            if self.curtain_state == 1 {
                self.curtain_state = 2;
            }
        } else if self.curtain_state == 0 {
            self.curtain_state = 1;
        }

        if self.curtain_wipe < 13 {
            self.curtain_wipe += 1;
        } else if self.curtain_wait == 0 {
            if action_key_pressed {
                self.curtain_wait = 1;
            }
        } else if self.curtain_wait > 0 {
            self.curtain_wait += 1;
            if self.curtain_wait > 12 {
                self.curtain_state += 1;
                self.curtain_wipe = 0;
                self.curtain_wait = 0;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Shows the ending until it finishes. The key goes down once per page, `reading` ticks after
    /// the page has opened.
    fn ending(difficulty: SurvivalDifficulty, reading: usize) -> Vec<CurtainView> {
        let mut run = SurvivalRuntime::new(difficulty);
        assert_eq!(run.curtain_view().page, None, "black before the first page");
        let (mut views, mut open) = (Vec::new(), 0);
        while !run.is_curtain_finished() {
            assert!(views.len() < 1000, "the ending must finish");
            open = if run.curtain_wipe == 13 && run.curtain_wait == 0 {
                open + 1
            } else {
                0
            };
            run.update_curtain_step(open > reading);
            views.push(run.curtain_view());
        }
        views
    }

    #[test]
    fn ending_pages_depend_on_the_difficulty() {
        for (difficulty, expected) in [
            (SurvivalDifficulty::Easy, [0, 2, 3, 4]),
            (SurvivalDifficulty::Normal, [0, 2, 3, 4]),
            (SurvivalDifficulty::Difficult, [1, 2, 3, 4]),
        ] {
            let mut pages: Vec<usize> = ending(difficulty, 3)
                .iter()
                .map(|view| view.page.expect("a page"))
                .collect();
            pages.dedup();
            assert_eq!(pages, expected, "{difficulty:?}");
        }
    }

    #[test]
    fn every_page_opens_blinks_and_closes() {
        let views = ending(SurvivalDifficulty::Normal, 20);
        // 13 ticks to open, 20 to read, the tick of the press and 12 to close.
        assert_eq!(views.len(), 4 * 46);
        for (n, page) in views.chunks(46).enumerate() {
            let strips: Vec<i32> = page.iter().map(|view| view.strip_height).collect();
            let expected: Vec<i32> = (0..=12).rev().chain([0; 21]).chain(1..=12).collect();
            assert_eq!(strips, expected, "page {n}");
            assert!(page.iter().all(|view| view.page == page[0].page));

            for (tick, view) in page.iter().enumerate() {
                let blink = (46 * n + tick + 1) % 10 < 5;
                assert_eq!(view.arrow, (12..33).contains(&tick) && blink, "tick {tick}");
            }
        }
    }
}
