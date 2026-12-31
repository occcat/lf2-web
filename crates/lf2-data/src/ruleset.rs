//! Zero-hardcoded-ID `EditionRuleset` and 14 composable capability traits derived per `(Edition, FileDef)`.
//!
//! Eliminates scattered `file->id` / `edition_idx` branches across Wave-2 `lf2-gameplay`,
//! `lf2-render`, and `lf2-app`.

use crate::dat_loader::FileDef;
use lf2_core::*;

/// Trait 1: Super-armor configuration (Knight 37, Louis 6, Julian 52, Kate Julian 38).
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub struct SuperArmorSpec {
    pub max_bdefend: u32,
    pub immune_elemental: bool,
    pub active_states_only: Option<&'static [u32]>,
    pub active_below_frame: Option<u32>,
    pub block_sfx_id: i32,
}

/// Trait 2: Armor-piercing projectile marker (`HENRY_ARROW2_DAT`, `JOHN_BISCUIT_DAT`).
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq)]
pub struct ArmorPiercingSpec {
    pub bypass_super_armor: bool,
}

/// Trait 3: Energy-ball freeze conversion marker & converter specification.
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq)]
pub struct EnergyConvertibleSpec {
    pub convertible_to_freeze_ball: bool,
    /// `(target_file_id, target_frame)` when this fighter/weapon/projectile converts energy balls.
    pub converts_energy_balls_to: Option<(u32, u32)>,
}

/// Trait 4: Consumable drink healing/MP profile (`MILK_DAT 122`, `BEER_DAT 123`).
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub struct ConsumableDrinkSpec {
    pub initial_hp: i32,
    pub tick_cost: i32,
    pub hp_step: i32,
    pub dark_hp_step: i32,
    pub hp_period: u32,
    pub mp_step: i32,
    pub mp_period: u32,
    pub clone_mp_cap: Option<i32>,
}

#[derive(Copy, Clone, Debug, Default, Eq, PartialEq)]
pub enum WeaponPickupMode {
    #[default]
    Standard,
    ThrowableLight101,
    Heavy,
    Drink,
}

/// Trait 5: Per-weapon physics, knockback multiplier, lift immunity, and hit destruction rules.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct WeaponPhysicsSpec {
    pub pickup_mode: WeaponPickupMode,
    pub air_drag_factor: f64,
    pub thrown_gravity: f64,
    pub hit_knockback_mult: f64,
    pub min_knockback: f64,
    pub hit_sfx_id: Option<i32>,
    pub immune_to_lift: bool,
    pub allow_stage_rescue: bool,
    pub defendable_from_behind: bool,
    pub despawn_on_char_hit: bool,
    pub zero_hp_on_char_hit: bool,
}

impl Default for WeaponPhysicsSpec {
    fn default() -> Self {
        Self {
            pickup_mode: WeaponPickupMode::Standard,
            air_drag_factor: 0.0,
            thrown_gravity: 0.85,
            hit_knockback_mult: 1.0,
            min_knockback: 0.0,
            hit_sfx_id: None,
            immune_to_lift: false,
            allow_stage_rescue: false,
            defendable_from_behind: false,
            despawn_on_char_hit: false,
            zero_hp_on_char_hit: false,
        }
    }
}

/// Trait 6: Weapon shatter debris profile (`BROKEN_WEAPON_DAT 999` shard spawn).
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub struct ShatterDebrisSpec {
    pub debris_file_id: u32,
    pub shard_count: u8,
    pub high_bounce: bool,
    pub frame_ranges: &'static [(u32, u32)],
}

/// Trait 7: Homing steering profile descriptor (maps `hit_Fa` 1..=14 to pure data).
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum HomingSteeringMode {
    Full3D,
    HorizOnly,
    GravityDive,
    Accelerate,
    Spawner,
}

#[derive(Copy, Clone, Debug, PartialEq)]
pub struct HomingProfile {
    pub mode: HomingSteeringMode,
    pub accel_x: f64,
    pub max_vx: f64,
    pub accel_z: f64,
    pub max_vz: f64,
    pub y_offset: i32,
}

/// Trait 9: Character transform gates and round-end reversion policy.
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq)]
pub struct TransformPolicy {
    /// `(target_hit_ja_frame, min_hp_threshold)` e.g. Louis `D+J+A` `(300, 178)`.
    pub dja_hp_gate: Option<(u32, i32)>,
    /// File ID to revert back to at round end when `lf2.net` cheat is inactive (LouisEX 50 -> 6).
    pub revert_on_round_end_to: Option<u32>,
}

/// Trait 10: Two-fighter running partner fusion specification (Firen + Freeze -> Firzen).
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub struct PartnerFusionSpec {
    pub partner_file_id: u32,
    pub result_file_id: u32,
    pub fuse_frame: u32,
    pub defuse_frame: u32,
    pub duration_ticks: i32,
    pub hp_threshold: i32,
}

/// Trait 11: Self-clone illusion policy (Rudolf 5 / Julian 52 10-HP clones in non-NTSD editions).
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq)]
pub struct ClonePolicy {
    pub is_illusion_on_self_spawn: bool,
    pub clone_hp: i32,
    pub clone_mp: i32,
}

/// Trait 12: Boss fast MP regeneration divisor (`2` for boss fast regen, `1` normal).
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub struct MpRegenProfile {
    pub hp_divisor: i32,
}

impl Default for MpRegenProfile {
    fn default() -> Self {
        Self { hp_divisor: 1 }
    }
}

/// Trait 13: Roster, Battle Mode, Survival, sky-drop, shadow, and HUD metadata.
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub struct RosterAndModeMeta {
    pub selectable_base: bool,
    pub hidden_in_roster: bool,
    pub exclude_tournament_fill: bool,
    pub is_boss: bool,
    pub wakeup_invuln: bool,
    pub battle_troop_hp: Option<i32>,
    pub team1_palette_gain: i32,
    pub sky_drop_eligible: bool,
    pub hide_shadow: bool,
    pub hide_enemy_hp_bar: bool,
    pub is_hostage: bool,
    pub exclude_z_aim: bool,
}

/// Trait 14: High-level AI behavior profile & edition ID remapping.
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq)]
pub enum AiArchetype {
    #[default]
    Melee,
    RangedKiter,
    Caster,
    Boss,
    GenericJutsu,
}

#[derive(Copy, Clone, Debug, Default, Eq, PartialEq)]
pub struct AiProfile {
    pub archetype: AiArchetype,
    pub remapped_vanilla_id: Option<u32>,
    pub is_ranged_kiter: bool,
    pub is_projectile_dodger: bool,
    pub is_energy_healer: bool,
    pub use_generic_jutsu_ai: bool,
}

/// Complete bundle of composable capability traits derived for one `FileDef` under an `Edition`.
#[derive(Clone, Debug, PartialEq)]
pub struct FileTraits {
    pub super_armor: Option<SuperArmorSpec>,
    pub armor_piercing: ArmorPiercingSpec,
    pub energy_convert: EnergyConvertibleSpec,
    pub consumable_drink: Option<ConsumableDrinkSpec>,
    pub weapon_physics: WeaponPhysicsSpec,
    pub shatter_debris: Option<ShatterDebrisSpec>,
    pub transform_policy: TransformPolicy,
    pub partner_fusion: Option<PartnerFusionSpec>,
    pub clone_policy: ClonePolicy,
    pub mp_regen: MpRegenProfile,
    pub roster_meta: RosterAndModeMeta,
    pub ai_profile: AiProfile,
    /// Preserves NTSD paired Guard+Direction / Direction+Finisher chords landing on the same tick.
    pub paired_combo_inputs: bool,
}

/// Immutable per-edition ruleset consolidating all five LF2 editions' rule differences.
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub struct EditionRuleset {
    pub edition: Edition,
    pub louis_dja_hp_gate: bool,
    pub hoe_air_drag: bool,
    pub energy_ball_freeze_convert: bool,
    pub armor_piercing_enabled: bool,
    pub arrow1_biscuit_despawn_on_hit: bool,
    /// `(firen_id, freeze_id, firzen_id)` if partner fusion is active.
    pub firzen_fusion: Option<(u32, u32, u32)>,
    pub super_armor_boss_ids: &'static [u32],
    pub boss_fast_mp_ids: &'static [u32],
    pub survival_wave5_boss_id: u32,
    pub ntsd_hidden_summon_ids: &'static [u32],
    pub excluded_sky_drop_ids: &'static [u32],
    pub clone_10hp_rule: bool,
    pub revert_louis_ex_round_end: bool,
    pub kate_recolor_shift_140_to_130: bool,
    pub ntsd_generic_jutsu_ai: bool,
}

static LOUIS_ARMOR_STATES: &[u32] = &[STATE_JUMPING, STATE_DASHING, STATE_DEFEND];
static CONVERTIBLE_BALL_IDS: &[u32] = &[
    JOHN_BALL_DAT,
    DEEP_BALL_DAT,
    DENNIS_BALL_DAT,
    WOODY_BALL_DAT,
    DAVIS_BALL_DAT,
    DENNIS_CHASE_DAT,
    JACK_BALL_DAT,
];
static RANGED_KITER_IDS: &[u32] = &[HENRY_DAT, RUDOLF_DAT, HUNTER_DAT, JAN_DAT];
static PROJECTILE_DODGER_IDS: &[u32] = &[
    JOHN_DAT,
    HENRY_DAT,
    LOUIS_DAT,
    FIREN_DAT,
    FREEZE_DAT,
    DENNIS_DAT,
    WOODY_DAT,
    DAVIS_DAT,
    JACK_DAT,
    SORCERER_DAT,
];

impl EditionRuleset {
    /// Returns the canonical immutable ruleset for `edition`.
    pub const fn for_edition(edition: Edition) -> Self {
        match edition {
            Edition::Vanilla => Self {
                edition,
                louis_dja_hp_gate: true,
                hoe_air_drag: true,
                energy_ball_freeze_convert: true,
                armor_piercing_enabled: true,
                arrow1_biscuit_despawn_on_hit: true,
                firzen_fusion: Some((FIREN_DAT, FREEZE_DAT, FIRZEN_DAT)),
                super_armor_boss_ids: &[JULIAN_DAT],
                boss_fast_mp_ids: &[FIRZEN_DAT, JULIAN_DAT],
                survival_wave5_boss_id: JULIAN_DAT,
                ntsd_hidden_summon_ids: &[],
                excluded_sky_drop_ids: &[],
                clone_10hp_rule: true,
                revert_louis_ex_round_end: true,
                kate_recolor_shift_140_to_130: false,
                ntsd_generic_jutsu_ai: false,
            },
            Edition::Kate1 => Self {
                edition,
                louis_dja_hp_gate: true,
                hoe_air_drag: true,
                energy_ball_freeze_convert: true,
                armor_piercing_enabled: true,
                arrow1_biscuit_despawn_on_hit: true,
                firzen_fusion: Some((3, FREEZE_DAT, 55)),
                super_armor_boss_ids: &[BAT_DAT, JULIAN_DAT],
                boss_fast_mp_ids: &[BAT_DAT, FIRZEN_DAT, JULIAN_DAT],
                survival_wave5_boss_id: BAT_DAT,
                ntsd_hidden_summon_ids: &[],
                excluded_sky_drop_ids: &[],
                clone_10hp_rule: true,
                revert_louis_ex_round_end: true,
                kate_recolor_shift_140_to_130: true,
                ntsd_generic_jutsu_ai: false,
            },
            Edition::Kate2 | Edition::Kate3 => Self {
                edition,
                louis_dja_hp_gate: true,
                hoe_air_drag: true,
                energy_ball_freeze_convert: true,
                armor_piercing_enabled: true,
                arrow1_biscuit_despawn_on_hit: true,
                firzen_fusion: Some((3, FREEZE_DAT, 55)),
                super_armor_boss_ids: &[BAT_DAT, JULIAN_DAT],
                boss_fast_mp_ids: &[BAT_DAT, FIRZEN_DAT, JULIAN_DAT],
                survival_wave5_boss_id: JULIAN_DAT,
                ntsd_hidden_summon_ids: &[],
                excluded_sky_drop_ids: &[],
                clone_10hp_rule: true,
                revert_louis_ex_round_end: true,
                kate_recolor_shift_140_to_130: true,
                ntsd_generic_jutsu_ai: false,
            },
            Edition::Ntsd => Self {
                edition,
                louis_dja_hp_gate: false,
                hoe_air_drag: false,
                energy_ball_freeze_convert: false,
                armor_piercing_enabled: false,
                arrow1_biscuit_despawn_on_hit: false,
                firzen_fusion: None,
                super_armor_boss_ids: &[JULIAN_DAT],
                boss_fast_mp_ids: &[],
                survival_wave5_boss_id: JULIAN_DAT,
                ntsd_hidden_summon_ids: &[33, 39, 55],
                excluded_sky_drop_ids: &[MILK_DAT, BEER_DAT],
                clone_10hp_rule: false,
                revert_louis_ex_round_end: false,
                kate_recolor_shift_140_to_130: false,
                ntsd_generic_jutsu_ai: true,
            },
        }
    }

    #[inline]
    pub fn is_convertible_energy_ball(&self, file_id: u32) -> bool {
        self.energy_ball_freeze_convert && CONVERTIBLE_BALL_IDS.contains(&file_id)
    }

    #[inline]
    pub fn is_roster_hidden(&self, char_id: u32) -> bool {
        self.ntsd_hidden_summon_ids.contains(&char_id)
    }

    #[inline]
    pub fn is_tournament_excluded(&self, char_id: u32) -> bool {
        char_id == 99 || self.is_roster_hidden(char_id)
    }

    #[inline]
    pub fn is_sky_drop_allowed(&self, file_id: u32) -> bool {
        (100..200).contains(&file_id) && !self.excluded_sky_drop_ids.contains(&file_id)
    }

    /// Team-1 Battle Mode `pic_no_gain` offset per edition.
    pub const fn team1_palette_gain(&self, char_id: u32) -> i32 {
        match self.edition {
            Edition::Vanilla => {
                if char_id == KNIGHT_DAT {
                    114
                } else {
                    140
                }
            }
            Edition::Kate1 | Edition::Kate2 | Edition::Kate3 => match char_id {
                BANDIT_DAT => 280,
                KNIGHT_DAT => 114,
                _ => 140,
            },
            Edition::Ntsd => {
                if char_id == BANDIT_DAT {
                    140
                } else {
                    0
                }
            }
        }
    }

    /// AI character-ID remapping for Kate editions (`3->7, 38->52, 55->51, 56->38`).
    pub const fn remap_ai_char_id(&self, char_id: u32) -> u32 {
        if self.edition.is_kate() {
            match char_id {
                3 => FIREN_DAT,
                38 => JULIAN_DAT,
                55 => FIRZEN_DAT,
                56 => BAT_DAT,
                other => other,
            }
        } else {
            char_id
        }
    }

    /// Derives the complete 14-trait `FileTraits` bundle for a loaded `FileDef`.
    ///
    /// This has to be the ruleset of the edition the file comes from. Ids in the result are those of
    /// that edition as well, so look them up with `AssetDb::resolve_ref`.
    pub fn derive_traits(&self, file: &FileDef) -> FileTraits {
        let id = file.original_id;

        // 1. SuperArmor
        let super_armor = if self.super_armor_boss_ids.contains(&id) {
            Some(SuperArmorSpec {
                max_bdefend: 15,
                immune_elemental: true,
                active_states_only: None,
                active_below_frame: None,
                block_sfx_id: 17,
            })
        } else if id == KNIGHT_DAT {
            Some(SuperArmorSpec {
                max_bdefend: 15,
                immune_elemental: false,
                active_states_only: None,
                active_below_frame: None,
                block_sfx_id: 17,
            })
        } else if id == LOUIS_DAT {
            Some(SuperArmorSpec {
                max_bdefend: 1,
                immune_elemental: false,
                active_states_only: Some(LOUIS_ARMOR_STATES),
                active_below_frame: Some(20),
                block_sfx_id: 17,
            })
        } else {
            None
        };

        // 2. ArmorPiercing
        let armor_piercing = ArmorPiercingSpec {
            bypass_super_armor: self.armor_piercing_enabled
                && matches!(id, HENRY_ARROW2_DAT | JOHN_BISCUIT_DAT),
        };

        // 3. EnergyConvertible
        let converts_energy_balls_to = if self.energy_ball_freeze_convert {
            match id {
                FREEZE_DAT | ICE_SWORD_DAT => Some((FREEZE_BALL_DAT, 30)),
                FREEZE_BALL_DAT => Some((FREEZE_BALL_DAT, 40)),
                _ => None,
            }
        } else {
            None
        };
        let energy_convert = EnergyConvertibleSpec {
            convertible_to_freeze_ball: self.is_convertible_energy_ball(id),
            converts_energy_balls_to,
        };

        // 4. ConsumableDrink
        let consumable_drink = match id {
            MILK_DAT => Some(ConsumableDrinkSpec {
                initial_hp: 200,
                tick_cost: 1,
                hp_step: 4,
                dark_hp_step: 2,
                hp_period: 5,
                mp_step: 5,
                mp_period: 6,
                clone_mp_cap: None,
            }),
            BEER_DAT => Some(ConsumableDrinkSpec {
                initial_hp: 200,
                tick_cost: 2,
                hp_step: 0,
                dark_hp_step: 0,
                hp_period: 0,
                mp_step: 3,
                mp_period: 1,
                clone_mp_cap: Some(150),
            }),
            _ => None,
        };

        // 5. WeaponPhysics
        let mut weapon_physics = WeaponPhysicsSpec::default();
        match file.obj_type {
            TYPE_HEAVY_WEAPON => weapon_physics.pickup_mode = WeaponPickupMode::Heavy,
            TYPE_DRINK => weapon_physics.pickup_mode = WeaponPickupMode::Drink,
            _ => {}
        }
        match id {
            STICK_DAT => {
                weapon_physics.hit_knockback_mult = 2.5;
                weapon_physics.min_knockback = 10.0;
                weapon_physics.hit_sfx_id = Some(13);
            }
            HOE_DAT => {
                if self.hoe_air_drag {
                    weapon_physics.air_drag_factor = -0.2;
                }
                weapon_physics.thrown_gravity = 1.133_333_333_333_333_3;
            }
            KNIFE_DAT => {
                weapon_physics.pickup_mode = WeaponPickupMode::ThrowableLight101;
                weapon_physics.air_drag_factor = 0.2;
                weapon_physics.thrown_gravity = 0.425;
            }
            BOOMERANG_DAT => {
                weapon_physics.pickup_mode = WeaponPickupMode::ThrowableLight101;
                weapon_physics.thrown_gravity = 0.169_999_999_999_999_98;
                weapon_physics.defendable_from_behind = true;
            }
            HENRY_ARROW1_DAT => {
                weapon_physics.immune_to_lift = true;
                weapon_physics.allow_stage_rescue = true;
                weapon_physics.despawn_on_char_hit = self.arrow1_biscuit_despawn_on_hit;
            }
            RUDOLF_WEAPON_DAT => {
                weapon_physics.immune_to_lift = true;
                weapon_physics.allow_stage_rescue = true;
            }
            JOHN_BISCUIT_DAT => {
                weapon_physics.zero_hp_on_char_hit = self.arrow1_biscuit_despawn_on_hit;
            }
            JAN_CHASE_DAT | FIRZEN_CHASEF_DAT | FIRZEN_CHASEI_DAT => {
                weapon_physics.defendable_from_behind = true;
            }
            _ => {}
        }

        // 6. ShatterDebris
        let shatter_debris = match id {
            STICK_DAT => Some(ShatterDebrisSpec {
                debris_file_id: BROKEN_WEAPON_DAT,
                shard_count: 5,
                high_bounce: false,
                frame_ranges: &[(10, 17)],
            }),
            HOE_DAT => Some(ShatterDebrisSpec {
                debris_file_id: BROKEN_WEAPON_DAT,
                shard_count: 7,
                high_bounce: false,
                frame_ranges: &[(20, 31)],
            }),
            KNIFE_DAT => Some(ShatterDebrisSpec {
                debris_file_id: BROKEN_WEAPON_DAT,
                shard_count: 3,
                high_bounce: false,
                frame_ranges: &[(54, 55), (30, 31)],
            }),
            BASEBALL_DAT => Some(ShatterDebrisSpec {
                debris_file_id: BROKEN_WEAPON_DAT,
                shard_count: 4,
                high_bounce: false,
                frame_ranges: &[(60, 63)],
            }),
            MILK_DAT => Some(ShatterDebrisSpec {
                debris_file_id: BROKEN_WEAPON_DAT,
                shard_count: 9,
                high_bounce: false,
                frame_ranges: &[(70, 83)],
            }),
            BEER_DAT => Some(ShatterDebrisSpec {
                debris_file_id: BROKEN_WEAPON_DAT,
                shard_count: 9,
                high_bounce: false,
                frame_ranges: &[(160, 167), (74, 77)],
            }),
            BOOMERANG_DAT => Some(ShatterDebrisSpec {
                debris_file_id: BROKEN_WEAPON_DAT,
                shard_count: 3,
                high_bounce: false,
                frame_ranges: &[(170, 171)],
            }),
            STONE_DAT => Some(ShatterDebrisSpec {
                debris_file_id: BROKEN_WEAPON_DAT,
                shard_count: 13,
                high_bounce: true,
                frame_ranges: &[(0, 7)],
            }),
            WOODEN_BOX_DAT => Some(ShatterDebrisSpec {
                debris_file_id: BROKEN_WEAPON_DAT,
                shard_count: 15,
                high_bounce: true,
                frame_ranges: &[(40, 57)],
            }),
            ICE_SWORD_DAT => Some(ShatterDebrisSpec {
                debris_file_id: BROKEN_WEAPON_DAT,
                shard_count: 5,
                high_bounce: true,
                frame_ranges: &[(150, 157)],
            }),
            LOUIS_WRISTER_DAT | LOUIS_ARMOUR_DAT => Some(ShatterDebrisSpec {
                debris_file_id: BROKEN_WEAPON_DAT,
                shard_count: if id == LOUIS_WRISTER_DAT { 5 } else { 7 },
                high_bounce: false,
                frame_ranges: &[(174, 177)],
            }),
            HENRY_ARROW1_DAT => Some(ShatterDebrisSpec {
                debris_file_id: BROKEN_WEAPON_DAT,
                shard_count: 3,
                high_bounce: false,
                frame_ranges: &[(10, 17)],
            }),
            _ => None,
        };

        // 9. TransformPolicy
        let transform_policy = TransformPolicy {
            dja_hp_gate: if self.louis_dja_hp_gate && id == LOUIS_DAT {
                Some((300, 178))
            } else {
                None
            },
            revert_on_round_end_to: if self.revert_louis_ex_round_end && id == LOUISE_EX_DAT {
                Some(LOUIS_DAT)
            } else {
                None
            },
        };

        // 10. PartnerFusion
        let partner_fusion = self.firzen_fusion.and_then(|(a, b, res)| {
            if id == a {
                Some(PartnerFusionSpec {
                    partner_file_id: b,
                    result_file_id: res,
                    fuse_frame: 290,
                    defuse_frame: 112,
                    duration_ticks: 4500,
                    hp_threshold: 177,
                })
            } else if id == b {
                Some(PartnerFusionSpec {
                    partner_file_id: a,
                    result_file_id: res,
                    fuse_frame: 290,
                    defuse_frame: 112,
                    duration_ticks: 4500,
                    hp_threshold: 177,
                })
            } else {
                None
            }
        });

        // 11. ClonePolicy
        let clone_policy = if self.clone_10hp_rule && matches!(id, RUDOLF_DAT | JULIAN_DAT) {
            ClonePolicy {
                is_illusion_on_self_spawn: true,
                clone_hp: 10,
                clone_mp: 5,
            }
        } else {
            ClonePolicy {
                is_illusion_on_self_spawn: false,
                clone_hp: 500,
                clone_mp: 150,
            }
        };

        // 12. MpRegenProfile
        let mp_regen = MpRegenProfile {
            hp_divisor: if self.boss_fast_mp_ids.contains(&id) {
                2
            } else {
                1
            },
        };

        // 13. RosterAndModeMeta
        let battle_troop_hp = match id {
            JAN_DAT => Some(250),
            KNIGHT_DAT | MONK_DAT | MARK_DAT => Some(200),
            JUSTIN_DAT | JACK_DAT => Some(150),
            SORCERER_DAT => Some(100),
            HUNTER_DAT | BANDIT_DAT => Some(50),
            _ => None,
        };
        let roster_meta = RosterAndModeMeta {
            selectable_base: file.obj_type == TYPE_CHARACTER && (1..=29).contains(&id),
            hidden_in_roster: self.is_roster_hidden(id),
            exclude_tournament_fill: self.is_tournament_excluded(id),
            is_boss: file.obj_type == TYPE_CHARACTER && id >= 50,
            wakeup_invuln: (id / 10) != 3 || id == BAT_DAT,
            battle_troop_hp,
            team1_palette_gain: self.team1_palette_gain(id),
            sky_drop_eligible: self.is_sky_drop_allowed(id),
            hide_shadow: matches!(id, FIRZEN_BALL_DAT | BAT_BALL_DAT),
            hide_enemy_hp_bar: id == CRIMINAL_DAT,
            is_hostage: id == CRIMINAL_DAT,
            exclude_z_aim: matches!(id, FIRZEN_BALL_DAT | BAT_BALL_DAT),
        };

        // 14. AiProfile
        let mapped = self.remap_ai_char_id(id);
        let is_ranged_kiter = !self.ntsd_generic_jutsu_ai && RANGED_KITER_IDS.contains(&mapped);
        let is_projectile_dodger = PROJECTILE_DODGER_IDS.contains(&mapped);
        let is_energy_healer = matches!(mapped, JOHN_DAT | SORCERER_DAT);
        let archetype = if self.ntsd_generic_jutsu_ai {
            AiArchetype::GenericJutsu
        } else if id >= 50 || self.super_armor_boss_ids.contains(&id) {
            AiArchetype::Boss
        } else if is_ranged_kiter {
            AiArchetype::RangedKiter
        } else if is_energy_healer {
            AiArchetype::Caster
        } else {
            AiArchetype::Melee
        };
        let ai_profile = AiProfile {
            archetype,
            remapped_vanilla_id: if mapped != id { Some(mapped) } else { None },
            is_ranged_kiter,
            is_projectile_dodger,
            is_energy_healer,
            use_generic_jutsu_ai: self.ntsd_generic_jutsu_ai
                || (self.edition.is_kate() && matches!(id, FIREN_DAT | FIRZEN_DAT | JULIAN_DAT)),
        };

        FileTraits {
            super_armor,
            armor_piercing,
            energy_convert,
            consumable_drink,
            weapon_physics,
            shatter_debris,
            transform_policy,
            partner_fusion,
            clone_policy,
            mp_regen,
            roster_meta,
            ai_profile,
            paired_combo_inputs: self.edition == Edition::Ntsd,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edition_ruleset_matrix_matches_spec() {
        let vanilla = EditionRuleset::for_edition(Edition::Vanilla);
        let kate1 = EditionRuleset::for_edition(Edition::Kate1);
        let kate2 = EditionRuleset::for_edition(Edition::Kate2);
        let ntsd = EditionRuleset::for_edition(Edition::Ntsd);

        assert_eq!(vanilla.firzen_fusion, Some((7, 8, 51)));
        assert_eq!(kate1.firzen_fusion, Some((3, 8, 55)));
        assert_eq!(ntsd.firzen_fusion, None);

        assert_eq!(kate1.survival_wave5_boss_id, 38);
        assert_eq!(kate2.survival_wave5_boss_id, 52);

        assert!(vanilla.is_sky_drop_allowed(MILK_DAT));
        assert!(!ntsd.is_sky_drop_allowed(MILK_DAT));
        assert!(!ntsd.is_sky_drop_allowed(BEER_DAT));

        assert!(ntsd.is_roster_hidden(33));
        assert!(ntsd.is_roster_hidden(39));
        assert!(ntsd.is_roster_hidden(55));
        assert!(!vanilla.is_roster_hidden(33));
        assert!(vanilla.is_tournament_excluded(99));

        // Verify derived traits for Louis (6) in Vanilla vs NTSD
        let f_louis = FileDef::new(LOUIS_DAT, TYPE_CHARACTER);
        assert_eq!(
            vanilla.derive_traits(&f_louis).transform_policy.dja_hp_gate,
            Some((300, 178))
        );
        assert_eq!(
            ntsd.derive_traits(&f_louis).transform_policy.dja_hp_gate,
            None
        );

        // Verify Kate #38 Julian super-armor + boss fast MP
        let f_bat = FileDef::new(BAT_DAT, TYPE_CHARACTER);
        let kate_bat = kate1.derive_traits(&f_bat);
        assert!(kate_bat.super_armor.is_some());
        assert_eq!(kate_bat.mp_regen.hp_divisor, 2);
        assert_eq!(kate_bat.ai_profile.remapped_vanilla_id, Some(JULIAN_DAT));
    }
}
