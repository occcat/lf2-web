//! LF2 editions, typed slot/file handles, entity/file IDs, animation states, ITR kinds,
//! attack effects, and Win32 virtual keys.

/// Supported LF2 editions / mod families.
#[repr(u8)]
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub enum Edition {
    #[default]
    Vanilla = 0,
    Kate1 = 1,
    Kate2 = 2,
    Kate3 = 3,
    Ntsd = 4,
}

impl Edition {
    pub const ALL: [Edition; 5] = [
        Edition::Vanilla,
        Edition::Kate1,
        Edition::Kate2,
        Edition::Kate3,
        Edition::Ntsd,
    ];

    #[inline]
    pub const fn from_index(idx: i32) -> Self {
        match idx {
            0 => Edition::Vanilla,
            1 => Edition::Kate1,
            2 => Edition::Kate2,
            3 => Edition::Kate3,
            4 => Edition::Ntsd,
            _ => Edition::Kate1,
        }
    }

    #[inline]
    pub const fn as_index(self) -> i32 {
        self as i32
    }

    #[inline]
    pub const fn as_str(self) -> &'static str {
        match self {
            Edition::Vanilla => "vanilla",
            Edition::Kate1 => "ver1",
            Edition::Kate2 => "ver2",
            Edition::Kate3 => "ver3",
            Edition::Ntsd => "ntsd",
        }
    }

    /// The edition [`Self::as_str`] names.
    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|edition| edition.as_str() == key)
    }

    #[inline]
    pub const fn is_vanilla(self) -> bool {
        matches!(self, Edition::Vanilla)
    }

    #[inline]
    pub const fn is_kate(self) -> bool {
        matches!(self, Edition::Kate1 | Edition::Kate2 | Edition::Kate3)
    }

    #[inline]
    pub const fn is_ntsd(self) -> bool {
        matches!(self, Edition::Ntsd)
    }
}

/// Dense index into `AssetDb::files` (replaces raw `file_t*` pointers for 64-bit / wasm32 parity).
#[derive(Copy, Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub struct FileIdx(pub u16);

impl FileIdx {
    pub const NONE: Self = Self(u16::MAX);

    /// Whether it stands for an object at all, not whether that object is loaded.
    #[inline]
    pub const fn is_valid(self) -> bool {
        self.0 != Self::NONE.0
    }

    #[inline]
    pub const fn as_usize(self) -> usize {
        self.0 as usize
    }
}

/// Slot index into the fixed 400-slot `ObjectPool`.
#[derive(Copy, Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub struct ObjSlot(pub u16);

impl ObjSlot {
    pub const NONE: Self = Self(u16::MAX);

    #[inline]
    pub const fn is_valid(self) -> bool {
        (self.0 as usize) < MAX_OBJECTS
    }

    #[inline]
    pub const fn as_usize(self) -> usize {
        self.0 as usize
    }
}

// ============================================================================
// Core Engine Capacities & Timing
// ============================================================================

pub const MAX_OBJECTS: usize = 400;
/// Objects the original loads from one `data.txt`. Every edition that takes part has as many.
pub const MAX_FILES: usize = 512;
pub const MAX_FRAMES: usize = 400;
pub const MAX_ITRS_PER_FRAME: usize = 5;
pub const MAX_BDYS_PER_FRAME: usize = 5;
pub const MAX_BMP_SHEETS: usize = 10;
/// Sounds the original remembers for the objects. Every edition that takes part has as many.
pub const MAX_SOUND_SLOTS: usize = 512;
pub const MAX_CONTROL_PLAYERS: usize = 4;
pub const KEYS_PER_PLAYER: usize = 11;
pub const RANDOM_ROSTER_ID: u32 = 0xFFFF_FFFF;
/// Objects of the first guest edition have their original id plus this, those of the second guest
/// plus twice this. Original ids are below it.
pub const GUEST_ID_SPAN: u32 = 100_000;

pub const WINDOW_WIDTH: i32 = 794;
pub const WINDOW_HEIGHT: i32 = 550;
pub const TICK_STEP_MENU_MS: u32 = 3;
pub const TICK_STEP_BATTLE_MS: u32 = 33;
pub const MAX_ACCUMULATOR_LAG_MS: u32 = 100;
pub const FRAME_COUNTER_MODULO: u32 = 60;

// ============================================================================
// Character, Weapon, Projectile & Meta File IDs
// ============================================================================

pub const TEMPLATE_DAT: u32 = 0;
pub const DEEP_DAT: u32 = 1;
pub const JOHN_DAT: u32 = 2;
pub const HENRY_DAT: u32 = 4;
pub const RUDOLF_DAT: u32 = 5;
pub const LOUIS_DAT: u32 = 6;
pub const FIREN_DAT: u32 = 7;
pub const FREEZE_DAT: u32 = 8;
pub const DENNIS_DAT: u32 = 9;
pub const WOODY_DAT: u32 = 10;
pub const DAVIS_DAT: u32 = 11;
pub const BANDIT_DAT: u32 = 30;
pub const HUNTER_DAT: u32 = 31;
pub const MARK_DAT: u32 = 32;
pub const JACK_DAT: u32 = 33;
pub const SORCERER_DAT: u32 = 34;
pub const MONK_DAT: u32 = 35;
pub const JAN_DAT: u32 = 36;
pub const KNIGHT_DAT: u32 = 37;
pub const BAT_DAT: u32 = 38;
pub const JUSTIN_DAT: u32 = 39;
pub const LOUISE_EX_DAT: u32 = 50;
pub const FIRZEN_DAT: u32 = 51;
pub const JULIAN_DAT: u32 = 52;

// Weapons & Items
pub const STICK_DAT: u32 = 100;
pub const HOE_DAT: u32 = 101;
pub const KNIFE_DAT: u32 = 120;
pub const BASEBALL_DAT: u32 = 121;
pub const MILK_DAT: u32 = 122;
pub const BEER_DAT: u32 = 123;
pub const BOOMERANG_DAT: u32 = 124;
pub const STONE_DAT: u32 = 150;
pub const WOODEN_BOX_DAT: u32 = 151;
pub const LOUIS_WRISTER_DAT: u32 = 217;
pub const LOUIS_ARMOUR_DAT: u32 = 218;
pub const CRIMINAL_DAT: u32 = 300;

// Projectiles & Special Attacks
pub const JOHN_BALL_DAT: u32 = 200;
pub const HENRY_ARROW1_DAT: u32 = 201;
pub const RUDOLF_WEAPON_DAT: u32 = 202;
pub const DEEP_BALL_DAT: u32 = 203;
pub const HENRY_WIND_DAT: u32 = 204;
pub const DENNIS_BALL_DAT: u32 = 205;
pub const WOODY_BALL_DAT: u32 = 206;
pub const DAVIS_BALL_DAT: u32 = 207;
pub const HENRY_ARROW2_DAT: u32 = 208;
pub const FREEZE_BALL_DAT: u32 = 209;
pub const FIREN_BALL_DAT: u32 = 210;
pub const FIREN_FLAME_DAT: u32 = 211;
pub const FREEZE_COLUMN_DAT: u32 = 212;
pub const ICE_SWORD_DAT: u32 = 213;
pub const JOHN_BISCUIT_DAT: u32 = 214;
pub const DENNIS_CHASE_DAT: u32 = 215;
pub const JACK_BALL_DAT: u32 = 216;
pub const JAN_CHASEH_DAT: u32 = 219;
pub const JAN_CHASE_DAT: u32 = 220;
pub const FIRZEN_CHASEF_DAT: u32 = 221;
pub const FIRZEN_CHASEI_DAT: u32 = 222;
pub const FIRZEN_BALL_DAT: u32 = 223;
pub const BAT_BALL_DAT: u32 = 224;
pub const BAT_CHASE_DAT: u32 = 225;
pub const JUSTIN_BALL_DAT: u32 = 226;
pub const JULIAN_BALL_DAT: u32 = 228;
pub const JULIAN_BALL2_DAT: u32 = 229;
pub const ETC_DAT: u32 = 998;
pub const BROKEN_WEAPON_DAT: u32 = 999;

// Stage Meta-Spawn IDs
pub const STAGE_META_HERO_ID: u32 = 1000;
pub const STAGE_META_BANDIT_HUNTER_ID: u32 = 3000;
pub const STAGE_META_MARK_BANDIT_HUNTER_ID: u32 = 3001;
/// Fighters that `STAGE_META_HERO_ID` draws from, in their initial order.
pub const STAGE_HERO_IDS: [u32; 10] = [1, 2, 4, 5, 6, 11, 9, 10, 8, 7];

// ============================================================================
// Entity / File Types & Facing
// ============================================================================

pub const TYPE_CHARACTER: u32 = 0;
pub const TYPE_LIGHT_WEAPON: u32 = 1;
pub const TYPE_HEAVY_WEAPON: u32 = 2;
pub const TYPE_ATTACK: u32 = 3;
pub const TYPE_THROW_WEAPON: u32 = 4;
pub const TYPE_CRIMINAL: u32 = 5;
pub const TYPE_DRINK: u32 = 6;

#[repr(u32)]
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq, Hash)]
pub enum EntityType {
    #[default]
    Character = 0,
    LightWeapon = 1,
    HeavyWeapon = 2,
    Attack = 3,
    ThrowWeapon = 4,
    Criminal = 5,
    Drink = 6,
}

impl EntityType {
    #[inline]
    pub const fn from_u32(v: u32) -> Option<Self> {
        match v {
            0 => Some(Self::Character),
            1 => Some(Self::LightWeapon),
            2 => Some(Self::HeavyWeapon),
            3 => Some(Self::Attack),
            4 => Some(Self::ThrowWeapon),
            5 => Some(Self::Criminal),
            6 => Some(Self::Drink),
            _ => None,
        }
    }
}

pub const FACING_RIGHT: u8 = 0;
pub const FACING_LEFT: u8 = 1;

// ============================================================================
// Animation States (Binary-Verified Naming: Dizzy=16, Burning=18, FireRun=19)
// ============================================================================

pub const STATE_STANDING: u32 = 0;
pub const STATE_WALKING: u32 = 1;
pub const STATE_RUNNING: u32 = 2;
pub const STATE_ATTACKING: u32 = 3;
pub const STATE_JUMPING: u32 = 4;
pub const STATE_DASHING: u32 = 5;
pub const STATE_ROWING: u32 = 6;
pub const STATE_DEFEND: u32 = 7;
pub const STATE_BROKEN_DEFEND: u32 = 8;
pub const STATE_CATCHING: u32 = 9;
pub const STATE_PICKED_CAUGHT: u32 = 10;
pub const STATE_INJURED_1: u32 = 11;
pub const STATE_FALLING: u32 = 12;
pub const STATE_ICE: u32 = 13;
pub const STATE_LYING: u32 = 14;
pub const STATE_INJURED_2: u32 = 15;
/// Binary-verified Dizzy / DOP state (`ITR_CATCH_INJURED` checks `state == 16`).
pub const STATE_DIZZY: u32 = 16;
pub const STATE_DRINKING: u32 = 17;
pub const STATE_BURNING: u32 = 18;
/// Binary-verified Firen fire-run steering state (`state == 19`).
pub const STATE_FIRE_RUN: u32 = 19;

pub const STATE_AIR_DASH: u32 = 100;
pub const STATE_STEERING_DASH: u32 = 301;
pub const STATE_TELEPORT_ENEMY: u32 = 400;
pub const STATE_TELEPORT_ALLY: u32 = 401;
pub const STATE_RUDOLF_TRANSFORM_GATE: u32 = 500;
pub const STATE_RUDOLF_TRANSFORM_COMMIT: u32 = 501;
pub const STATE_BROKEN_WEAPON: u32 = 999;

pub const STATE_LIGHT_WEAPON_AIR: u32 = 1000;
pub const STATE_LIGHT_WEAPON_HELD: u32 = 1001;
pub const STATE_LIGHT_WEAPON_THROWN: u32 = 1002;
pub const STATE_LIGHT_WEAPON_GROUND: u32 = 1004;
pub const STATE_SELF_HEAL: u32 = 1700;
pub const STATE_HEAVY_WEAPON_AIR: u32 = 2000;
pub const STATE_HEAVY_WEAPON_GROUND: u32 = 2004;
pub const STATE_BALL_FLYING: u32 = 3000;
pub const STATE_BALL_MULTI: u32 = 3003;
pub const STATE_BALL_PIERCING: u32 = 3005;
pub const STATE_BALL_SEMI_PIERCING: u32 = 3006;
pub const STATE_TRANSFORM_BASE: u32 = 4000;
pub const STATE_TRANSFORM_END: u32 = 4999;
pub const STATE_TRANSFORM_RECOLOR_BASE: u32 = 8000;
pub const STATE_TRANSFORM_RECOLOR_END: u32 = 8999;
pub const STATE_LOUIS_EX_TRANSFORM: u32 = 9995;
pub const STATE_LOUIS_ARMOR_BURST: u32 = 9996;
pub const STATE_SCREEN_SPACE_VFX: u32 = 9997;
pub const STATE_SELF_DESPAWN: u32 = 9998;

// Teleport Targets
pub const TELEPORT_TO_ENEMY: u32 = 1;
pub const TELEPORT_TO_TEAM: u32 = 2;

// ============================================================================
// ITR Kinds (0..=16) & Attack Effects
// ============================================================================

pub const ITR_NORMAL_ATTACK: u32 = 0;
pub const ITR_CATCH_INJURED: u32 = 1;
pub const ITR_PICK_UP_WEAPON: u32 = 2;
pub const ITR_CATCH: u32 = 3;
pub const ITR_THROWN: u32 = 4;
pub const ITR_WEAPON_STRENGTH: u32 = 5;
pub const ITR_SUPER_PUNCH: u32 = 6;
pub const ITR_ROWING_PICK: u32 = 7;
pub const ITR_HEAL: u32 = 8;
pub const ITR_FORCEFIELD: u32 = 9;
pub const ITR_FLUTE: u32 = 10;
pub const ITR_FLOAT: u32 = 11;
pub const ITR_FREEZE: u32 = 14;
pub const ITR_WHIRLWIND_ICE: u32 = 15;
pub const ITR_WHIRLWIND_WIND: u32 = 16;

pub const EFFECT_PUNCH: u32 = 0;
pub const EFFECT_BLEED: u32 = 1;
pub const EFFECT_FIRE: u32 = 2;
pub const EFFECT_ICE: u32 = 3;
pub const EFFECT_SHINING: u32 = 4;
pub const EFFECT_FIRE_NO_SOUND: u32 = 20;
pub const EFFECT_FIRE_JULIAN: u32 = 21;
pub const EFFECT_FIRE_EXPLODE: u32 = 22;
pub const EFFECT_FIRE_EXPLODE_ALT: u32 = 23;
pub const EFFECT_FREEZE: u32 = 30;

// ============================================================================
// Game Modes, UI Sounds & Control Actions
// ============================================================================

#[repr(u32)]
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq, Hash)]
pub enum GameMode {
    #[default]
    Vs = 0,
    Stage = 1,
    OneOnOne = 2,
    TwoOnTwo = 3,
    Battle = 4,
    Demo = 5,
    Playback = 6,
    Quit = 7,
}

impl GameMode {
    #[inline]
    pub const fn from_u32(v: u32) -> Option<Self> {
        match v {
            0 => Some(Self::Vs),
            1 => Some(Self::Stage),
            2 => Some(Self::OneOnOne),
            3 => Some(Self::TwoOnTwo),
            4 => Some(Self::Battle),
            5 => Some(Self::Demo),
            6 => Some(Self::Playback),
            7 => Some(Self::Quit),
            _ => None,
        }
    }
}

#[repr(u32)]
#[derive(Copy, Clone, Debug, Eq, PartialEq, Hash)]
pub enum UiSoundId {
    Join = 700,
    Ok = 701,
    Cancel = 702,
    Pass = 703,
    End = 704,
}

#[repr(usize)]
#[derive(Copy, Clone, Debug, Eq, PartialEq, Hash)]
pub enum CtrlAction {
    Up = 1,
    Down = 2,
    Left = 3,
    Right = 4,
    Attack = 5,
    Jump = 6,
    Defend = 7,
}

// ============================================================================
// Win32 Virtual Keys (Parity: lf2.exe 0x00422B00 / 0x00422F60)
// ============================================================================

#[repr(u8)]
#[derive(Copy, Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub enum VirtualKey {
    Backspace = 0x08,
    Tab = 0x09,
    Return = 0x0D,
    Shift = 0x10,
    Control = 0x11,
    Menu = 0x12,
    Pause = 0x13,
    CapsLock = 0x14,
    Escape = 0x1B,
    Space = 0x20,
    PageUp = 0x21,
    PageDown = 0x22,
    End = 0x23,
    Home = 0x24,
    Left = 0x25,
    Up = 0x26,
    Right = 0x27,
    Down = 0x28,
    Insert = 0x2D,
    Delete = 0x2E,
    Key0 = 0x30,
    Key1 = 0x31,
    Key2 = 0x32,
    Key3 = 0x33,
    Key4 = 0x34,
    Key5 = 0x35,
    Key6 = 0x36,
    Key7 = 0x37,
    Key8 = 0x38,
    Key9 = 0x39,
    A = 0x41,
    B = 0x42,
    C = 0x43,
    D = 0x44,
    E = 0x45,
    F = 0x46,
    G = 0x47,
    H = 0x48,
    I = 0x49,
    J = 0x4A,
    K = 0x4B,
    L = 0x4C,
    M = 0x4D,
    N = 0x4E,
    O = 0x4F,
    P = 0x50,
    Q = 0x51,
    R = 0x52,
    S = 0x53,
    T = 0x54,
    U = 0x55,
    V = 0x56,
    W = 0x57,
    X = 0x58,
    Y = 0x59,
    Z = 0x5A,
    Numpad0 = 0x60,
    Numpad1 = 0x61,
    Numpad2 = 0x62,
    Numpad3 = 0x63,
    Numpad4 = 0x64,
    Numpad5 = 0x65,
    Numpad6 = 0x66,
    Numpad7 = 0x67,
    Numpad8 = 0x68,
    Numpad9 = 0x69,
    Multiply = 0x6A,
    Add = 0x6B,
    Separator = 0x6C,
    Subtract = 0x6D,
    Decimal = 0x6E,
    Divide = 0x6F,
    F1 = 0x70,
    F2 = 0x71,
    F3 = 0x72,
    F4 = 0x73,
    F5 = 0x74,
    F6 = 0x75,
    F7 = 0x76,
    F8 = 0x77,
    F9 = 0x78,
    F10 = 0x79,
    F11 = 0x7A,
    F12 = 0x7B,
    Oem1 = 0xBA,
    OemPlus = 0xBB,
    OemComma = 0xBC,
    OemMinus = 0xBD,
    OemPeriod = 0xBE,
    Oem2 = 0xBF,
    Oem3 = 0xC0,
    Oem4 = 0xDB,
    Oem5 = 0xDC,
    Oem6 = 0xDD,
    Oem7 = 0xDE,
}

impl VirtualKey {
    #[inline]
    pub const fn as_u8(self) -> u8 {
        self as u8
    }

    #[inline]
    pub const fn as_i32(self) -> i32 {
        self as i32
    }

    pub const fn from_u8(code: u8) -> Option<Self> {
        match code {
            0x08 => Some(Self::Backspace),
            0x09 => Some(Self::Tab),
            0x0D => Some(Self::Return),
            0x10 => Some(Self::Shift),
            0x11 => Some(Self::Control),
            0x12 => Some(Self::Menu),
            0x13 => Some(Self::Pause),
            0x14 => Some(Self::CapsLock),
            0x1B => Some(Self::Escape),
            0x20 => Some(Self::Space),
            0x21 => Some(Self::PageUp),
            0x22 => Some(Self::PageDown),
            0x23 => Some(Self::End),
            0x24 => Some(Self::Home),
            0x25 => Some(Self::Left),
            0x26 => Some(Self::Up),
            0x27 => Some(Self::Right),
            0x28 => Some(Self::Down),
            0x2D => Some(Self::Insert),
            0x2E => Some(Self::Delete),
            0x30 => Some(Self::Key0),
            0x31 => Some(Self::Key1),
            0x32 => Some(Self::Key2),
            0x33 => Some(Self::Key3),
            0x34 => Some(Self::Key4),
            0x35 => Some(Self::Key5),
            0x36 => Some(Self::Key6),
            0x37 => Some(Self::Key7),
            0x38 => Some(Self::Key8),
            0x39 => Some(Self::Key9),
            0x41 => Some(Self::A),
            0x42 => Some(Self::B),
            0x43 => Some(Self::C),
            0x44 => Some(Self::D),
            0x45 => Some(Self::E),
            0x46 => Some(Self::F),
            0x47 => Some(Self::G),
            0x48 => Some(Self::H),
            0x49 => Some(Self::I),
            0x4A => Some(Self::J),
            0x4B => Some(Self::K),
            0x4C => Some(Self::L),
            0x4D => Some(Self::M),
            0x4E => Some(Self::N),
            0x4F => Some(Self::O),
            0x50 => Some(Self::P),
            0x51 => Some(Self::Q),
            0x52 => Some(Self::R),
            0x53 => Some(Self::S),
            0x54 => Some(Self::T),
            0x55 => Some(Self::U),
            0x56 => Some(Self::V),
            0x57 => Some(Self::W),
            0x58 => Some(Self::X),
            0x59 => Some(Self::Y),
            0x5A => Some(Self::Z),
            0x60 => Some(Self::Numpad0),
            0x61 => Some(Self::Numpad1),
            0x62 => Some(Self::Numpad2),
            0x63 => Some(Self::Numpad3),
            0x64 => Some(Self::Numpad4),
            0x65 => Some(Self::Numpad5),
            0x66 => Some(Self::Numpad6),
            0x67 => Some(Self::Numpad7),
            0x68 => Some(Self::Numpad8),
            0x69 => Some(Self::Numpad9),
            0x6A => Some(Self::Multiply),
            0x6B => Some(Self::Add),
            0x6C => Some(Self::Separator),
            0x6D => Some(Self::Subtract),
            0x6E => Some(Self::Decimal),
            0x6F => Some(Self::Divide),
            0x70 => Some(Self::F1),
            0x71 => Some(Self::F2),
            0x72 => Some(Self::F3),
            0x73 => Some(Self::F4),
            0x74 => Some(Self::F5),
            0x75 => Some(Self::F6),
            0x76 => Some(Self::F7),
            0x77 => Some(Self::F8),
            0x78 => Some(Self::F9),
            0x79 => Some(Self::F10),
            0x7A => Some(Self::F11),
            0x7B => Some(Self::F12),
            0xBA => Some(Self::Oem1),
            0xBB => Some(Self::OemPlus),
            0xBC => Some(Self::OemComma),
            0xBD => Some(Self::OemMinus),
            0xBE => Some(Self::OemPeriod),
            0xBF => Some(Self::Oem2),
            0xC0 => Some(Self::Oem3),
            0xDB => Some(Self::Oem4),
            0xDC => Some(Self::Oem5),
            0xDD => Some(Self::Oem6),
            0xDE => Some(Self::Oem7),
            _ => None,
        }
    }

    /// Parity: 0x00422B00 (`get_key_name`)
    pub fn key_name(key_code: i32) -> String {
        match key_code {
            0x20 => "Space".into(),
            0x0D => "Enter".into(),
            0x41..=0x5A => (key_code as u8 as char).to_string(),
            0x60..=0x69 => format!("Keypad: {}", (b'0' + (key_code - 0x60) as u8) as char),
            0x6B => "Keypad: +".into(),
            0x6D => "Keypad: -".into(),
            0x6A => "Keypad: *".into(),
            0x6F => "Keypad: /".into(),
            0x6E => "Keypad: .".into(),
            0x30..=0x39 => (key_code as u8 as char).to_string(),
            0xBD => "-".into(),
            0xBB => "=".into(),
            0xDB => "[".into(),
            0xDD => "]".into(),
            0xBA => ";".into(),
            0xDE => "'".into(),
            0xDC => "\\".into(),
            0xBC => ",".into(),
            0xBE => ".".into(),
            0xBF => "/".into(),
            0xC0 => "`".into(),
            0x11 => "Ctrl".into(),
            0x10 => "Shift".into(),
            0x09 => "Tab".into(),
            0x08 => "Backspace".into(),
            0x2D => "Insert".into(),
            0x2E => "Delete".into(),
            0x24 => "Home".into(),
            0x23 => "End".into(),
            0x21 => "PageUp".into(),
            0x22 => "PageDown".into(),
            0x26 => "Up".into(),
            0x25 => "Left".into(),
            0x28 => "Down".into(),
            0x27 => "Right".into(),
            0x14 => "CapsLock".into(),
            1000..=1015 => format!("Btn {}", key_code - 1000 + 1),
            _ => "none".into(),
        }
    }

    /// Parity: 0x00422F60 (`vk_to_ascii`)
    pub fn vk_to_ascii(key_code: i32, shift_down: bool, caps_lock: bool) -> Option<char> {
        if key_code == 0x20 {
            return Some(' ');
        }
        if (0x41..=0x5A).contains(&key_code) {
            let upper = shift_down ^ caps_lock;
            let b = if upper {
                key_code as u8
            } else {
                (key_code + 0x20) as u8
            };
            return Some(b as char);
        }
        if (0x60..=0x69).contains(&key_code) {
            return Some((b'0' + (key_code - 0x60) as u8) as char);
        }
        match key_code {
            0x6B => return Some('+'),
            0x6D => return Some('-'),
            0x6A => return Some('*'),
            0x6F => return Some('/'),
            0x6E => return Some('.'),
            _ => {}
        }
        if shift_down {
            match key_code {
                0xBD => Some('_'),
                0xBB => Some('+'),
                0xDB => Some('{'),
                0xDD => Some('}'),
                0xBA => Some(':'),
                0xDE => Some('"'),
                0xDC => Some('|'),
                0xBC => Some('<'),
                0xBE => Some('>'),
                0xBF => Some('?'),
                0xC0 => Some('~'),
                0x31 => Some('!'),
                0x32 => Some('@'),
                0x33 => Some('#'),
                0x34 => Some('$'),
                0x35 => Some('%'),
                0x36 => Some('^'),
                0x37 => Some('&'),
                0x38 => Some('*'),
                0x39 => Some('('),
                0x30 => Some(')'),
                _ => None,
            }
        } else {
            match key_code {
                0xBD => Some('-'),
                0xBB => Some('='),
                0xDB => Some('['),
                0xDD => Some(']'),
                0xBA => Some(';'),
                0xDE => Some('\''),
                0xDC => Some('\\'),
                0xBC => Some(','),
                0xBE => Some('.'),
                0xBF => Some('/'),
                0xC0 => Some('`'),
                0x30..=0x39 => Some(key_code as u8 as char),
                _ => None,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edition_roundtrip_and_predicates() {
        for ed in Edition::ALL {
            assert_eq!(Edition::from_index(ed.as_index()), ed);
            assert_eq!(Edition::from_key(ed.as_str()), Some(ed));
        }
        assert_eq!(Edition::from_key("kate1"), None);
        assert!(Edition::Vanilla.is_vanilla());
        assert!(Edition::Kate1.is_kate() && Edition::Kate2.is_kate() && Edition::Kate3.is_kate());
        assert!(Edition::Ntsd.is_ntsd());
        assert_eq!(STATE_DIZZY, 16);
        assert_eq!(STATE_BURNING, 18);
        assert_eq!(STATE_FIRE_RUN, 19);
    }

    #[test]
    fn virtual_key_names_and_ascii() {
        assert_eq!(VirtualKey::from_u8(0x6B), Some(VirtualKey::Add));
        assert_eq!(VirtualKey::key_name(VirtualKey::Add.as_i32()), "Keypad: +");
        assert_eq!(
            VirtualKey::key_name(VirtualKey::Numpad8.as_i32()),
            "Keypad: 8"
        );
        assert_eq!(
            VirtualKey::vk_to_ascii(VirtualKey::A.as_i32(), false, false),
            Some('a')
        );
        assert_eq!(
            VirtualKey::vk_to_ascii(VirtualKey::A.as_i32(), true, false),
            Some('A')
        );
        assert_eq!(
            VirtualKey::vk_to_ascii(VirtualKey::OemPeriod.as_i32(), false, false),
            Some('.')
        );
    }
}
