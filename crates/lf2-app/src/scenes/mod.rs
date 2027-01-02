//! All 10 LF2 scenes (`SceneId` `0..=9`), shared host callbacks, slot UI state, and roster helpers.
//!
//! What a click may do is the same on every page: it acts on what it is on, a line of a menu or a
//! button. A click on the empty part of a page does nothing, and above all it is not a way back:
//! back is Escape, the key to defend, "Back" of a gamepad, or a button that says so.

pub mod battle_setup;
pub mod char_select;
pub mod demo;
pub mod mode_select;
pub mod net_lobby;
pub(crate) mod net_places;
pub mod options;
pub mod replay_browser;
pub mod title;
pub mod tournament;

use crate::scenes::options::OptionsSubstate;
use lf2_core::{ControlConfig, GameMode, Lf2Prng, UiSoundId, RANDOM_ROSTER_ID};
use lf2_data::{AssetDb, BackgroundDef, RosterEntry};

/// The 10 canonical LF2 application scenes (`0..=9`), matching `app_t::scene_t` and `state_json.scene`.
#[repr(u8)]
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq, Hash)]
pub enum SceneId {
    #[default]
    Title = 0,
    ModeSelect = 1,
    CharSelect = 2,
    Loading = 3,
    Battle = 4,
    Options = 5,
    Tournament = 6,
    BattleSetup = 7,
    NetLobby = 8,
    ReplayBrowser = 9,
}

impl SceneId {
    #[inline]
    pub const fn as_i32(self) -> i32 {
        self as i32
    }

    #[inline]
    pub const fn from_i32(v: i32) -> Option<Self> {
        match v {
            0 => Some(Self::Title),
            1 => Some(Self::ModeSelect),
            2 => Some(Self::CharSelect),
            3 => Some(Self::Loading),
            4 => Some(Self::Battle),
            5 => Some(Self::Options),
            6 => Some(Self::Tournament),
            7 => Some(Self::BattleSetup),
            8 => Some(Self::NetLobby),
            9 => Some(Self::ReplayBrowser),
            _ => None,
        }
    }

    /// Whether the software cursor (`LF2_CURSOR.bmp`) should be drawn over this scene.
    #[inline]
    pub const fn shows_cursor(self) -> bool {
        !matches!(self, Self::Loading | Self::Battle)
    }

    /// Whether `humanPlayers` in `state_json` reports joined human slots (`2, 3, 4, 6, 7`).
    #[inline]
    pub const fn tracks_human_slots(self) -> bool {
        matches!(
            self,
            Self::CharSelect | Self::Loading | Self::Battle | Self::Tournament | Self::BattleSetup
        )
    }
}

/// One of the 8 character selection / battle participant slots.
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq)]
pub struct CharSlotUi {
    pub joined: bool,
    pub is_ready: bool,
    pub is_human: bool,
    /// 0 stands for a fighter drawn by lot.
    pub roster_idx: usize,
    /// 0 is "Independent", on nobody's side.
    pub team: i32,
}

/// Host-agnostic side-effect commands emitted by scene state machines.
///
/// Decouples scene logic from concrete Web (`lf2-wasm`), Desktop (`lf2-desktop`), audio, and
/// rendering implementations.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum HostAction {
    PlayUiSound(UiSoundId),
    /// Chooses the next (`1`) or the previous (`-1`) music for the matches.
    ChangeMusic(i32),
    /// Silence until something else plays music.
    StopMusic,
    ChangeScene(SceneId),
    /// "Game Start" was chosen. See `Lf2App::set_random_seed`.
    RefillRandomTable,
    EnterOptions(OptionsSubstate),
    EnterTournament(GameMode),
    EnterBattleSetup,
    EnterNetLobby,
    StartDemoBattle,
    /// Title row 1 ("Network Game") on Web builds -> `window.__lf2OpenOnline()`.
    OpenOnline,
    /// Title row 4 ("Official Website") on Web builds -> `window.__lf2ShowKateModal()`.
    ShowKateModal,
    ToggleFullscreen,
    /// See [`options::OptionsUi::interpolation`].
    ToggleInterpolation,
    SaveControlConfig(Box<ControlConfig>),
    RequestQuit,
    StartReplay(String),
    NetStartHost {
        port: u16,
    },
    NetConnectClient {
        ip: String,
        port: u16,
    },
    NetCancelAndExit,
    /// Something to do with an online room, see [`net_lobby::RoomCommand`].
    Room(net_lobby::RoomCommand),
}

/// The heroes that everybody may pick from the start. Guests follow the numbers of their own edition.
#[inline]
pub const fn is_standard_hero(entry: &RosterEntry) -> bool {
    let id = entry.original_id();
    entry.id != RANDOM_ROSTER_ID && id >= 1 && id <= 29
}

/// Authentic LF2 roster visibility gating (standard heroes unless `lf2.net` unlocked).
#[inline]
pub const fn is_roster_entry_selectable(entry: &RosterEntry, lf2net_unlocked: bool) -> bool {
    entry.id == RANDOM_ROSTER_ID || lf2net_unlocked || is_standard_hero(entry)
}

/// Roster indices of the heroes that "Random" and demo matches choose from, those of guests
/// included.
pub fn standard_heroes(roster: &[RosterEntry]) -> Vec<usize> {
    let heroes = roster.iter().enumerate().skip(1);
    heroes
        .filter(|(_, entry)| is_standard_hero(entry))
        .map(|(idx, _)| idx)
        .collect()
}

/// The arena that "Random" stands for: any but the templates for people who make their own, or the
/// built-in one.
///
/// The original never draws the last three of the list (`0x00429730`), which are the templates in
/// all editions but NTSD. That one has no templates, and three proper arenas at the end.
pub fn random_arena<'a>(rng: &mut Lf2Prng, db: &'a AssetDb) -> &'a BackgroundDef {
    let arenas = || {
        db.backgrounds
            .iter()
            .filter(|bg| !db.is_template_arena(bg.id))
    };
    let pick = rng.next(0xda, arenas().count() as i32 + 1);
    arenas().nth(pick as usize).unwrap_or(&db.default_arena)
}

/// Authentic LF2 difficulty display strings (`2=Easy, 1=Normal, 0=Difficult, -1=CRAZY!`).
#[inline]
pub const fn difficulty_name(diff: i32) -> &'static str {
    match diff {
        2 => "Easy",
        1 => "Normal",
        0 => "Difficult",
        -1 => "CRAZY!",
        _ => "Normal",
    }
}

/// Cycles difficulty through `[2, 1, 0]` (or `[2, 1, 0, -1]` when `lf2.net` is unlocked).
pub fn cycle_difficulty_value(current: i32, delta: i32, lf2net_unlocked: bool) -> i32 {
    const NORMAL_DIFFS: [i32; 3] = [2, 1, 0];
    const CRAZY_DIFFS: [i32; 4] = [2, 1, 0, -1];
    let table: &[i32] = if lf2net_unlocked {
        &CRAZY_DIFFS
    } else {
        &NORMAL_DIFFS
    };
    let cur_pos = table.iter().position(|&d| d == current).unwrap_or(1) as i32;
    let step = if delta >= 0 { 1 } else { -1 };
    let count = table.len() as i32;
    let next = (cur_pos + step).rem_euclid(count) as usize;
    table[next]
}

/// Steps `current_idx` across `roster` skipping locked characters unless `lf2net_unlocked`.
pub fn step_roster_index(
    roster: &[RosterEntry],
    current_idx: usize,
    delta: i32,
    lf2net_unlocked: bool,
) -> usize {
    if roster.is_empty() {
        return 0;
    }
    let count = roster.len() as i32;
    let mut idx = (current_idx as i32).rem_euclid(count);
    let dir = if delta >= 0 { 1 } else { -1 };
    for _ in 0..roster.len() {
        idx = (idx + dir).rem_euclid(count);
        if is_roster_entry_selectable(&roster[idx as usize], lf2net_unlocked) {
            return idx as usize;
        }
    }
    1.min(roster.len() - 1)
}

/// Fallback Vanilla LF2 v2.0a 24-entry roster (`Random` + 10 heroes + 10 minions + 3 bosses),
/// used when no dynamic `AssetDb` roster has been loaded yet.
pub fn default_fallback_roster() -> Vec<RosterEntry> {
    const ENTRIES: [(u32, &str, &str, &str, &str); 24] = [
        (
            RANDOM_ROSTER_ID,
            "Random",
            "data/davis.dat",
            "RFACE",
            "sprite/sys/davis_s.bmp",
        ),
        (
            11,
            "Davis",
            "data/davis.dat",
            "sprite/sys/davis_f.bmp",
            "sprite/sys/davis_s.bmp",
        ),
        (
            10,
            "Woody",
            "data/woody.dat",
            "sprite/sys/woody_f.bmp",
            "sprite/sys/woody_s.bmp",
        ),
        (
            9,
            "Dennis",
            "data/dennis.dat",
            "sprite/sys/dennis_f.bmp",
            "sprite/sys/dennis_s.bmp",
        ),
        (
            8,
            "Freeze",
            "data/freeze.dat",
            "sprite/sys/freeze_f.bmp",
            "sprite/sys/freeze_s.bmp",
        ),
        (
            7,
            "Firen",
            "data/firen.dat",
            "sprite/sys/firen_f.bmp",
            "sprite/sys/firen_s.bmp",
        ),
        (
            6,
            "Louis",
            "data/louis.dat",
            "sprite/sys/louis_f.bmp",
            "sprite/sys/louis_s.bmp",
        ),
        (
            5,
            "Rudolf",
            "data/rudolf.dat",
            "sprite/sys/rudolf_f.bmp",
            "sprite/sys/rudolf_s.bmp",
        ),
        (
            4,
            "Henry",
            "data/henry.dat",
            "sprite/sys/henry_f.bmp",
            "sprite/sys/henry_s.bmp",
        ),
        (
            2,
            "John",
            "data/john.dat",
            "sprite/sys/john_f.bmp",
            "sprite/sys/john_s.bmp",
        ),
        (
            1,
            "Deep",
            "data/deep.dat",
            "sprite/sys/deep_f.bmp",
            "sprite/sys/deep_s.bmp",
        ),
        (
            30,
            "Bandit",
            "data/bandit.dat",
            "sprite/sys/bandit_f.bmp",
            "sprite/sys/bandit_s.bmp",
        ),
        (
            31,
            "Hunter",
            "data/hunter.dat",
            "sprite/sys/hunter_f.bmp",
            "sprite/sys/hunter_s.bmp",
        ),
        (
            32,
            "Mark",
            "data/mark.dat",
            "sprite/sys/mark_f.bmp",
            "sprite/sys/mark_s.bmp",
        ),
        (
            33,
            "Jack",
            "data/jack.dat",
            "sprite/sys/jack_f.bmp",
            "sprite/sys/jack_s.bmp",
        ),
        (
            34,
            "Sorcerer",
            "data/sorcerer.dat",
            "sprite/sys/sorcerer_f.bmp",
            "sprite/sys/sorcerer_s.bmp",
        ),
        (
            35,
            "Monk",
            "data/monk.dat",
            "sprite/sys/monk_f.bmp",
            "sprite/sys/monk_s.bmp",
        ),
        (
            36,
            "Jan",
            "data/jan.dat",
            "sprite/sys/jan_f.bmp",
            "sprite/sys/jan_s.bmp",
        ),
        (
            37,
            "Knight",
            "data/knight.dat",
            "sprite/sys/knight_f.bmp",
            "sprite/sys/knight_s.bmp",
        ),
        (
            38,
            "Bat",
            "data/bat.dat",
            "sprite/sys/bat_f.bmp",
            "sprite/sys/bat_s.bmp",
        ),
        (
            39,
            "Justin",
            "data/justin.dat",
            "sprite/sys/justin_f.bmp",
            "sprite/sys/justin_s.bmp",
        ),
        (
            50,
            "LouisEX",
            "data/louisEX.dat",
            "sprite/sys/louisEX_f.bmp",
            "sprite/sys/louisEX_s.bmp",
        ),
        (
            51,
            "Firzen",
            "data/firzen.dat",
            "sprite/sys/firzen_f.bmp",
            "sprite/sys/firzen_s.bmp",
        ),
        (
            52,
            "Julian",
            "data/julian.dat",
            "sprite/sys/julian_f.bmp",
            "sprite/sys/julian_s.bmp",
        ),
    ];
    ENTRIES
        .into_iter()
        .map(|(id, name, dat, hf, hs)| RosterEntry {
            id,
            name: name.into(),
            dat_file: dat.into(),
            head_f: hf.into(),
            head_s: hs.into(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use lf2_core::Edition;
    use lf2_data::DataTxt;
    use lf2_testkit::dist::DistDir;
    use std::collections::BTreeSet;

    fn drawn(db: &AssetDb) -> BTreeSet<i32> {
        let mut rng = Lf2Prng::new();
        (0..2000).map(|_| random_arena(&mut rng, db).id).collect()
    }

    #[test]
    fn random_never_stands_for_a_template() {
        let mut db = AssetDb::empty(Edition::Vanilla);
        assert_eq!(drawn(&db), [99].into());
        db.manifest = DataTxt::parse(
            r"<background>
            id: 10 file: bg\sys\lf\bg.dat
            id: 11 file: bg\template\1\bg.dat
            id: 12 file: BG/Template/2/bg.dat
            id: 13 file: bg\sys\template.dat
            <background_end>",
            None,
        )
        .unwrap();
        db.backgrounds = (10..14)
            .map(|id| BackgroundDef {
                id,
                ..Default::default()
            })
            .collect();
        assert_eq!(drawn(&db), [10, 13, 99].into());
    }

    /// The original draws from all but the last three and then swaps one of these for the built-in
    /// arena. Without NTSD, which has no templates, that is the same choice.
    #[test]
    #[ignore = "needs local dist/ with all five editions (or LF2_DIST_DIR)"]
    fn random_arenas_of_the_real_editions() {
        let dist = DistDir::locate();
        for edition in Edition::ALL {
            let db = dist.load_edition_db(edition);
            let mut ids: BTreeSet<i32> = db.backgrounds.iter().map(|bg| bg.id).collect();
            if edition != Edition::Ntsd {
                for bg in db.backgrounds.iter().rev().take(3) {
                    ids.remove(&bg.id);
                }
            }
            ids.insert(99);
            assert_eq!(drawn(&db), ids, "{edition:?}");
        }
    }
}
