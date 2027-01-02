//! Pixel-faithful rendering pipeline for all 9 non-battle LF2 scenes (`Title`, `ModeSelect`,
//! `CharSelect`, `Loading`, `Options`, `Tournament`, `BattleSetup`, `NetLobby`,
//! `ReplayBrowser`), software cursor, and bottom-left volume/recording OSD overlays.
//!
//! Parity: `patched_src/app/{app.cpp, options.cpp, tournament.cpp, hud_overlays.cpp}`.

use crate::devices::{pad_button, pad_button_name, Device};
use crate::input::InputState;
use crate::option_label::{draw_label, HP_LABEL, HP_LABEL_PLAIN};
use crate::room_label::{draw_room_text, room_text_width};
use crate::scenes::battle_setup::{
    format_battle_multiplier, layout, BattleSetupScene, ROW_DEFENSE, ROW_FIGHT, ROW_FORMATION,
    ROW_TEAM,
};
use crate::scenes::char_select::{
    CharSelectPhase, CharSelectScene, MatchOption, SeatStep, HP_ROW_H,
};
use crate::scenes::mode_select::{ModeSelectScene, MODE_LABELS, VISIBLE_MODES};
use crate::scenes::net_lobby::{
    NetLobbyScene, NetLobbyState, RoomItem, RoomRow, RoomSeat, RoomSeatState, RoomView, SeatWay,
    LOBBY_ITEMS, LOBBY_ITEM_STEP, LOBBY_ITEM_Y, ROOM_CODE_LEN, ROOM_SEATS,
};
use crate::scenes::net_places::{
    room_line, room_rule_areas, room_seat_line, room_seat_pos, InputSpot, INPUT_LEFT, INPUT_WIDTH,
    ROOM_LEFT, ROOM_LINES, ROOM_PAGE_UP, ROOM_RIGHT,
};
use crate::scenes::options::{
    device_box, key_box, name_box, player_column, OptionsSubstate, OptionsUi, BACK_BUTTON,
    CANCEL_BUTTON, DEFAULTS_BUTTON, FULLSCREEN_BUTTON, INTERPOLATION_BOX, KEY_ROWS, SAVE_BUTTON,
};
use crate::scenes::replay_browser::ReplayBrowserScene;
use crate::scenes::title::{about_lines, TitleScene, TITLE_ITEMS};
use crate::scenes::tournament::{row_y, TournamentScene, ROW_H, ROW_W, ROW_X};
use crate::scenes::{difficulty_name, CharSlotUi, SceneId};
use crate::MenuRouter;
use lf2_audio::{bgm_track_name, BGM_TRACK_OFF};
use lf2_core::{
    ControlConfig, Edition, GameMode, MemoryVfs, VirtualKey, WINDOW_HEIGHT, WINDOW_WIDTH,
};
use lf2_data::{BackgroundDef, RosterEntry};
use lf2_gameplay::{TournamentManager, TournamentMatchType, TournamentRound, TournamentState};
use lf2_render::{Lf2Renderer, Rect};

const ACTION_LABELS: [&str; 7] = ["UP", "DOWN", "LEFT", "RIGHT", "ATTACK", "JUMP", "DEFEND"];

const MC5_TITLE_UNSEL_RECTS: [Rect; 5] = [
    Rect::new(41, 19, 190, 18),
    Rect::new(24, 48, 224, 20),
    Rect::new(18, 80, 236, 20),
    Rect::new(29, 112, 218, 19),
    Rect::new(20, 142, 233, 19),
];

const TITLE_SEL_RECTS: [Rect; 5] = [
    Rect::new(562, 111, 190, 18),
    Rect::new(545, 140, 224, 20),
    Rect::new(539, 172, 236, 20),
    Rect::new(298, 5, 218, 19),
    Rect::new(289, 35, 233, 19),
];

const MC3_MODE_RECTS: [Rect; 8] = [
    Rect::new(33, 332, 208, 20), // 0: VS mode (1px inset avoids NTSD alignment grid line)
    Rect::new(19, 359, 236, 22), // 1: Stage / Mission mode
    Rect::new(1, 386, 273, 21),  // 2: 1 on 1 Championship
    Rect::new(1, 413, 273, 22),  // 3: 2 on 2 Championship
    Rect::new(34, 439, 204, 22), // 4: Battle mode / War
    Rect::new(43, 467, 186, 21), // 5: Demo
    Rect::new(1, 494, 275, 23),  // 6: Playback Recording
    Rect::new(56, 522, 163, 21), // 7: Quit
];

const MC3_UNSEL_RECTS: [Rect; 8] = [
    Rect::new(68, 118, 165, 18),
    Rect::new(54, 145, 194, 18),
    Rect::new(18, 172, 266, 22),
    Rect::new(18, 198, 266, 20),
    Rect::new(53, 226, 193, 18),
    Rect::new(84, 252, 134, 18),
    Rect::new(426, 515, 256, 23),
    Rect::new(91, 307, 119, 19),
];

/// Pulsing loading screen state (`0x004242E0`, `hud_overlays.cpp:395-405`).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LoadingRenderState {
    pub filename: String,
    /// Cycles `0..10`: `< 2` -> `0xff6464`, `5..8` -> `0xffffff`, otherwise `0xffb4b4`.
    pub pulse_phase: i32,
    pub text_color_rgb24: u32,
}

impl Default for LoadingRenderState {
    fn default() -> Self {
        Self {
            filename: String::new(),
            pulse_phase: 0,
            text_color_rgb24: 0x00FF_B4B4,
        }
    }
}

impl LoadingRenderState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set_filename(&mut self, filename: impl Into<String>) {
        self.filename = filename.into();
    }

    /// Advances the 10-step authentic pulsing text color (`0x004242E0`).
    pub fn step_pulse(&mut self) -> u32 {
        self.pulse_phase = (self.pulse_phase + 1) % 10;
        self.text_color_rgb24 = if self.pulse_phase < 2 {
            0x00FF_6464
        } else if (5..8).contains(&self.pulse_phase) {
            0x00FF_FFFF
        } else {
            0x00FF_B4B4
        };
        self.text_color_rgb24
    }
}

/// Bottom-left recording status toast (`0x004028A0`, `app.cpp:4515-4550`).
#[repr(u8)]
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq, Hash)]
pub enum RecordingNotifyKind {
    #[default]
    Idle = 0,
    Started = 1,
    Saved = 2,
    Canceled = 3,
}

/// Tracks active recording toast state and timer alongside the F11/F12 volume OSD.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct RecordingNotifyState {
    pub kind: RecordingNotifyKind,
    pub timer: i32,
    pub filename: String,
    pub last_text: String,
    pub last_bgr: u32,
}

impl RecordingNotifyState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn notify_started(&mut self, filename: impl Into<String>) {
        self.kind = RecordingNotifyKind::Started;
        self.timer = 0;
        self.filename = filename.into();
    }

    pub fn notify_saved(&mut self, filename: impl Into<String>) {
        self.kind = RecordingNotifyKind::Saved;
        self.timer = 0;
        self.filename = filename.into();
    }

    pub fn notify_canceled(&mut self) {
        self.kind = RecordingNotifyKind::Canceled;
        self.timer = 0;
    }

    /// Advances the recording notification timer (`0xf0` auto-clear, double-increment on `Canceled`).
    pub fn tick(&mut self, battle_paused: bool) {
        if self.kind != RecordingNotifyKind::Idle && !battle_paused {
            self.timer += 1;
            if self.timer > 0xF0 {
                self.timer = 0;
                self.kind = RecordingNotifyKind::Idle;
                return;
            }
            if self.kind == RecordingNotifyKind::Canceled {
                self.timer += 1;
            }
        }
    }
}

/// Shared read-only context passed into [`render_non_battle_scene`].
pub struct MenuRenderContext<'a> {
    pub vfs: &'a MemoryVfs,
    pub roster: &'a [RosterEntry],
    pub backgrounds: &'a [BackgroundDef],
    pub frame_counter: u32,
    pub loading: &'a LoadingRenderState,
    pub recording: &'a RecordingNotifyState,
    /// The music that the players chose, by its track number.
    pub music: i32,
    pub championship: &'a TournamentManager,
}

#[inline]
fn edition_logo_rect(edition: Edition) -> Rect {
    if edition.is_kate() {
        // The rows above hold the original's web address.
        Rect::new(4, 38, 489, 83)
    } else if edition.is_ntsd() {
        Rect::new(45, 42, 450, 78)
    } else {
        Rect::new(2, 41, 492, 80)
    }
}

/// The two speech balloons in `SLOGAN.bmp`. A red line in the column between them divides the cells.
const SLOGAN_CELLS: [Rect; 2] = [Rect::new(0, 0, 298, 132), Rect::new(299, 0, 298, 132)];

#[inline]
fn edition_badge_rgb(edition: Edition) -> (u8, u8, u8) {
    match edition {
        Edition::Vanilla => (205, 228, 255),
        Edition::Kate1 => (255, 232, 115),
        Edition::Kate2 => (255, 210, 85),
        Edition::Kate3 => (105, 245, 190),
        Edition::Ntsd => (255, 180, 78),
    }
}

/// Renders `SceneId::Title` (`app.cpp::render_title`).
///
/// - Kate (`Edition::Kate1..=Kate3`): deep-navy `RGB(16, 32, 96)` + `SLOGAN.bmp` comic strip
/// - Vanilla / NTSD: `RGB(18, 37, 101)` + `MENU_BACK1..13.bmp`, whose black is see-through
/// - `MENU_CLIP.bmp` edition-cropped logo + edition badge + `MENU_CLIP5.bmp` 5-row menu/cursor
pub fn render_title(
    renderer: &mut Lf2Renderer,
    vfs: &MemoryVfs,
    edition: Edition,
    title: &TitleScene,
) {
    let layout = TitleScene::layout(edition);
    let is_kate = layout.is_kate;
    let is_ntsd = layout.is_ntsd;

    renderer.draw_rect(
        0,
        0,
        WINDOW_WIDTH,
        WINDOW_HEIGHT,
        layout.bg_rgb[0],
        layout.bg_rgb[1],
        layout.bg_rgb[2],
        255,
        true,
    );

    if let Some(back_path) = title.background_asset_path(edition) {
        if let Some(back_tex) = renderer.load_texture(vfs, &back_path, true) {
            renderer.draw_sprite(back_tex, None, 0, 0, false, 255);
        }
    }

    let clip_tex = renderer.load_texture(vfs, "data/ui/MENU_CLIP.bmp", true);
    let mc5_tex = renderer.load_texture(vfs, "data/ui/MENU_CLIP5.bmp", true);
    if let Some(tex) = clip_tex {
        let src_logo = edition_logo_rect(edition);
        let logo_x = (WINDOW_WIDTH - src_logo.w) / 2;
        let logo_y = if is_kate {
            24
        } else if is_ntsd {
            38
        } else {
            48
        };
        renderer.draw_sprite(tex, Some(src_logo), logo_x, logo_y, false, 255);
    }

    // Edition badge
    let (br, bg_c, bb) = edition_badge_rgb(edition);
    let badge_w = (layout.badge_text.len() as i32) * 8;
    let badge_x = ((WINDOW_WIDTH - badge_w) / 2).max(20);
    renderer.draw_rect(
        badge_x - 10,
        layout.badge_y,
        badge_w + 20,
        18,
        if is_ntsd { 24 } else { 10 },
        if is_ntsd { 16 } else { 22 },
        if is_ntsd { 12 } else { 58 },
        205,
        true,
    );
    renderer.draw_rect(
        badge_x - 10,
        layout.badge_y,
        badge_w + 20,
        18,
        br,
        bg_c,
        bb,
        225,
        false,
    );
    renderer.draw_text(
        layout.badge_text,
        badge_x,
        layout.badge_y + 5,
        br,
        bg_c,
        bb,
        1,
        true,
    );

    // 5 title rows with MENU_CLIP / MENU_CLIP5 highlights
    for i in 0..5usize {
        let y = layout.draw_base_y + (i as i32) * layout.draw_step_y;
        let urect = MC5_TITLE_UNSEL_RECTS[i];
        let srect = TITLE_SEL_RECTS[i];
        let draw_x = (WINDOW_WIDTH - urect.w) / 2;
        let selected = title.cursor == i as i32;

        if selected {
            if is_ntsd {
                renderer.draw_rect(254, y - 5, 286, 28, 36, 22, 12, 195, true);
                renderer.draw_rect(254, y - 5, 286, 28, 255, 170, 68, 240, false);
                if let Some(tex) = mc5_tex {
                    renderer.draw_sprite(tex, Some(urect), draw_x, y, false, 255);
                }
                let stex = if i < 3 { clip_tex } else { mc5_tex };
                if let Some(tex) = stex {
                    renderer.draw_sprite(tex, Some(srect), draw_x, y, false, 255);
                } else {
                    renderer.draw_text(TITLE_ITEMS[i], draw_x, y + 5, 255, 220, 140, 1, false);
                }
            } else {
                renderer.draw_rect(262, y - 5, 270, 28, 38, 72, 170, 195, true);
                renderer.draw_rect(262, y - 5, 270, 28, 150, 200, 255, 255, false);
                let stex = if i < 3 { clip_tex } else { mc5_tex };
                if let Some(tex) = stex {
                    renderer.draw_sprite(tex, Some(srect), draw_x, y, false, 255);
                } else {
                    renderer.draw_text(TITLE_ITEMS[i], draw_x, y + 5, 255, 255, 255, 1, false);
                }
            }
        } else if let Some(tex) = mc5_tex {
            renderer.draw_sprite(tex, Some(urect), draw_x, y, false, 255);
        } else {
            renderer.draw_text(TITLE_ITEMS[i], draw_x, y + 5, 140, 165, 220, 1, true);
        }
    }

    // Edition-specific footer & Kate V0.91 SLOGAN.bmp comic strip
    if is_kate {
        if let Some(slogan_tex) = renderer.load_texture(vfs, "data/ui/SLOGAN.bmp", true) {
            let left = (WINDOW_WIDTH - 597) / 2;
            for cell in SLOGAN_CELLS {
                renderer.draw_sprite(slogan_tex, Some(cell), left + cell.x, 340, false, 255);
            }
        }
        renderer.draw_text(
            "Reinforced by: Kate Yang (Keaton, 2002-2021)",
            22,
            494,
            255,
            232,
            130,
            1,
            true,
        );
        renderer.draw_text(
            "LF2_Kate V0.91 Classic UI + V1.00 Full Engine",
            22,
            511,
            150,
            190,
            245,
            1,
            true,
        );
        renderer.draw_text(
            "by Marti Wong, Starsky Wong",
            540,
            494,
            120,
            160,
            220,
            1,
            true,
        );
        renderer.draw_text(
            "http://www.LittleFighter.com",
            540,
            511,
            120,
            160,
            220,
            1,
            true,
        );
    } else if is_ntsd {
        renderer.draw_text(
            "Naruto: The Setting Dawn 2.4 (NTSD Team)",
            22,
            494,
            255,
            190,
            110,
            1,
            true,
        );
        renderer.draw_text(
            "Powered by Little Fighter 2 ver 2.0a",
            22,
            511,
            190,
            195,
            210,
            1,
            true,
        );
        renderer.draw_text(
            "by Marti Wong, Starsky Wong",
            540,
            494,
            180,
            190,
            210,
            1,
            true,
        );
        renderer.draw_text("www.ntsd.open-board.com", 540, 511, 180, 190, 210, 1, true);
    } else {
        renderer.draw_text(
            "by Marti Wong, Starsky Wong",
            540,
            477,
            140,
            180,
            235,
            1,
            true,
        );
        renderer.draw_text(
            "1999-2008, all rights reserved",
            540,
            494,
            120,
            160,
            220,
            1,
            true,
        );
        renderer.draw_text(
            "http://www.LittleFighter.com",
            540,
            511,
            120,
            160,
            220,
            1,
            true,
        );
    }

    if let Some(notice) = title.notice {
        let width = notice.len() as i32 * 8 + 24;
        let area = Rect::new((WINDOW_WIDTH - width) / 2, 524, width, 22);
        draw_box(renderer, area, [90, 30, 20, 235], [255, 170, 110, 255]);
        let (x, y) = (area.x + 12, area.y + 7);
        renderer.draw_text(notice, x, y, 255, 235, 200, 1, true);
    }

    if title.about_open {
        let hint = "Enter or Esc to close";
        render_text_panel(renderer, about_lines(edition), hint);
    }
}

/// Why the stages are greyed out, see [`crate::Lf2App::set_borrowed`].
const STAGES_CLOSED: &str = "Online rooms only (限聯機房間)";

/// Renders `SceneId::ModeSelect` (`app.cpp::render_mode_select`): `MENU_CLIP3.bmp` 7 visible
/// rows skipping `Playback(6)` + cursor highlight.
pub fn render_mode_select(
    renderer: &mut Lf2Renderer,
    vfs: &MemoryVfs,
    edition: Edition,
    menu_bg_idx: i32,
    mode_select: &ModeSelectScene,
) {
    let is_kate = edition.is_kate();
    let is_ntsd = edition.is_ntsd();

    if is_kate {
        renderer.draw_rect(0, 0, WINDOW_WIDTH, WINDOW_HEIGHT, 16, 32, 96, 255, true);
    } else {
        renderer.draw_rect(0, 0, WINDOW_WIDTH, WINDOW_HEIGHT, 18, 37, 101, 255, true);
        let idx = menu_bg_idx.clamp(1, 13);
        let back_path = format!("data/ui/MENU_BACK{idx}.bmp");
        if let Some(back_tex) = renderer.load_texture(vfs, &back_path, true) {
            renderer.draw_sprite(back_tex, None, 0, 0, false, 255);
        }
    }

    if let Some(clip_tex) = renderer.load_texture(vfs, "data/ui/MENU_CLIP.bmp", true) {
        let src_logo = edition_logo_rect(edition);
        renderer.draw_sprite(
            clip_tex,
            Some(src_logo),
            (WINDOW_WIDTH - src_logo.w) / 2,
            if is_kate { 40 } else { 38 },
            false,
            255,
        );
    }

    let mode_sub = if is_kate {
        "LF2_Kate Reinforced Version - Select Mode"
    } else if is_ntsd {
        "Naruto: The Setting Dawn 2.4 - Select Mode"
    } else {
        "Little Fighter 2 ver 2.0a - Select Mode"
    };
    let sub_x = (WINDOW_WIDTH - (mode_sub.len() as i32) * 8) / 2;
    renderer.draw_text(
        mode_sub,
        sub_x,
        154,
        if is_ntsd { 255 } else { 200 },
        if is_ntsd { 190 } else { 225 },
        if is_ntsd { 105 } else { 255 },
        1,
        true,
    );

    let mc3_tex = renderer.load_texture(vfs, "data/ui/MENU_CLIP3.bmp", true);

    for (row, &mode) in VISIBLE_MODES.iter().enumerate() {
        let mode_idx = mode as usize;
        let y = 208 + (row as i32) * 30;
        let selected = mode_select.cursor == row as i32;
        let closed = mode_select.is_closed(mode);
        let alpha = if closed { 90 } else { 255 };
        if selected {
            let sr = MC3_MODE_RECTS[mode_idx];
            let dx = (WINDOW_WIDTH - sr.w) / 2;
            if let Some(tex) = mc3_tex {
                renderer.draw_sprite(tex, Some(sr), dx, y, false, alpha);
            } else {
                renderer.draw_rect(250, y - 2, 294, 24, 38, 72, 170, 210, true);
                renderer.draw_rect(250, y - 2, 294, 24, 255, 215, 0, 255, false);
                renderer.draw_text(MODE_LABELS[mode_idx], dx, y + 6, 255, 255, 255, 1, false);
            }
        } else {
            let ur = MC3_UNSEL_RECTS[mode_idx];
            let dx = (WINDOW_WIDTH - ur.w) / 2;
            if let Some(tex) = mc3_tex {
                renderer.draw_sprite(tex, Some(ur), dx, y + 2, false, alpha);
            } else {
                renderer.draw_text(MODE_LABELS[mode_idx], dx, y + 6, 140, 165, 220, 1, true);
            }
        }
        if closed {
            // The sheets of NTSD are in English only.
            let (text, color) = if is_ntsd {
                let (english, _) = STAGES_CLOSED.split_once(" (").unwrap_or_default();
                (english, [255, 190, 105])
            } else {
                (STAGES_CLOSED, [200, 225, 255])
            };
            draw_room_text(renderer, text, 530, y + 8, color);
        }
    }

    renderer.draw_text(
        "by Marti Wong, Starsky Wong",
        540,
        475,
        120,
        160,
        220,
        1,
        true,
    );
    renderer.draw_text(
        "1999-2008, all rights reserved",
        540,
        492,
        120,
        160,
        220,
        1,
        true,
    );
    renderer.draw_text(
        "http://www.LittleFighter.com",
        540,
        509,
        120,
        160,
        220,
        1,
        true,
    );
}

/// Cells of `MENU_CLIP3.bmp` with the match options (`0x004246B0`): the panel, its lower edge, and
/// the row that names the stage instead of the background.
const OPTIONS_CELL: Rect = Rect::new(0x15c, 0, 0x130, 0x9c);
const OPTIONS_EDGE_CELL: Rect = Rect::new(0x15c, 0x9c, 0x130, 10);
const STAGE_ROW_CELL: Rect = Rect::new(0x14a, 0x16b, 0x117, 0x16);
/// The line of the panel below which it opens up for the row of the health, and the height of the
/// strip above that line that has neither the difficulty nor the exit on it.
const OPTIONS_SPLIT: i32 = 0x84;
const OPTIONS_GAP: i32 = 2;

/// Cell of `MENU_CLIP3.bmp` with a match option while it is chosen. The sheet has none for the
/// health, which is not a row of the original.
const fn chosen_option_cell(option: MatchOption, stage: bool) -> Option<Rect> {
    Some(match option {
        MatchOption::Fight => Rect::new(0x197, 0xb7, 0x7e, 0x15),
        MatchOption::ResetAll => Rect::new(0x17b, 0xce, 0xba, 0x15),
        MatchOption::ResetRandom => Rect::new(0x163, 0xe7, 0xeb, 0x15),
        MatchOption::Arena if stage => Rect::new(0x14a, 0x14c, 0x117, 0x16),
        MatchOption::Arena => Rect::new(0x14a, 0xfe, 0x117, 0x16),
        MatchOption::Difficulty => Rect::new(0x160, 0x116, 0xe4, 0x16),
        MatchOption::Exit => Rect::new(0x1a0, 0x130, 0x6f, 0x13),
        MatchOption::Hp => return None,
    })
}

/// Renders `SceneId::CharSelect` like the original (`0x00429730`): the eight seats, and over them
/// the question for the computers or the match options. What is being chosen blinks.
pub fn render_char_select(
    renderer: &mut Lf2Renderer,
    vfs: &MemoryVfs,
    char_select: &CharSelectScene,
    control_cfg: &ControlConfig,
    roster: &[RosterEntry],
    backgrounds: &[BackgroundDef],
    frame_counter: u32,
) {
    const WHITE: [u8; 3] = [0xff; 3];
    const COMPUTER: [u8; 3] = [0xff, 0x9b, 0x9b];
    let tick = (frame_counter % 30) as u8;
    let pulse = (tick / 6)
        .wrapping_mul(0x4c)
        .wrapping_add(tick.wrapping_mul(0x1e));
    let blinking = [pulse.wrapping_add(0x19), pulse.wrapping_add(0x46), 0xff];
    let label = |renderer: &mut Lf2Renderer, text: &str, x, y, [r, g, b]: [u8; 3]| {
        // The font of the original is 16 pixels high, this one 8.
        renderer.draw_text(text, x, y + 4, r, g, b, 1, false);
    };

    renderer.fill_color_rect(0, 0, WINDOW_WIDTH, WINDOW_HEIGHT, 0);
    if let Some(page) = renderer.load_texture(vfs, "data/ui/CHARMENU.bmp", false) {
        renderer.draw_sprite(page, None, 40, 33, false, 255);
    }

    // Counts down on the empty places while others can still join.
    let (invitation, invitation_x, invitation_y) = match char_select.seconds_left() {
        Some(digit) => (format!("data/ui/CM{digit}.bmp"), 34, 31),
        None if (frame_counter / 15).is_multiple_of(2) => ("data/ui/CMA.bmp".into(), 0, 26),
        None => ("data/ui/CMA2.bmp".into(), 0, 26),
    };
    let invitation = renderer.load_texture(vfs, &invitation, true);

    for (seat, slot) in char_select.slots.iter().enumerate() {
        let (x, y) = CharSelectScene::card_pos(seat);
        let step = char_select.seat_step(seat);
        let (name, color) = match (step, slot.is_human) {
            (SeatStep::Empty, _) if char_select.phase == CharSelectPhase::Players => {
                if let Some(tex) = invitation {
                    renderer.draw_sprite(tex, None, x + invitation_x, y + invitation_y, false, 255);
                }
                label(renderer, "   Join?", x + 30, y + 125, blinking);
                continue;
            }
            // Nobody can join any more.
            (SeatStep::Empty, _) => {
                label(renderer, "     ----", x + 30, y + 125, WHITE);
                continue;
            }
            (_, true) => match control_cfg.players.get(seat) {
                Some(player) if !player.name.is_empty() => (player.name.clone(), WHITE),
                _ => ((seat + 1).to_string(), WHITE),
            },
            (_, false) => ("Computer".into(), COMPUTER),
        };
        label(renderer, &name, x + 30, y + 125, color);
        if step == SeatStep::Waiting {
            continue;
        }

        let fighter = roster.get(slot.roster_idx).filter(|_| slot.roster_idx > 0);
        // The picture has no transparent parts.
        let face = fighter.map_or("data/ui/RFACE.bmp", |fighter| fighter.head_f.as_str());
        if let Some(tex) = renderer.load_texture(vfs, face, false) {
            renderer.draw_sprite(tex, None, x, y, false, 255);
        }
        let choosing = |now| if step == now { blinking } else { color };
        let name = fighter.map_or(" Random", |fighter| fighter.name.as_str());
        label(renderer, name, x + 30, y + 147, choosing(SeatStep::Fighter));
        if step == SeatStep::Fighter {
            continue;
        }
        let (team, team_x) = match slot.team {
            0 => ("Independent".into(), 20),
            team => (format!("Team {team}"), 40),
        };
        label(
            renderer,
            &team,
            x + team_x,
            y + 169,
            choosing(SeatStep::Team),
        );
    }

    if char_select.phase == CharSelectPhase::CpuCount {
        if let Some(panel) = renderer.load_texture(vfs, "data/ui/CMC.bmp", false) {
            renderer.draw_sprite(panel, None, 0xda, 0xd7, false, 255);
        }
        let (least, most) = char_select.cpu_range();
        for count in 0..=7 {
            let area = CharSelectScene::count_area(count);
            let color = if (least..=most).contains(&count) {
                WHITE
            } else {
                [0x50, 0x68, 0xc0]
            };
            label(renderer, &count.to_string(), area.x + 6, area.y + 3, color);
            if count == char_select.cpu_count {
                let [r, g, b] = WHITE;
                renderer.draw_rect(area.x, area.y, area.w, area.h, r, g, b, 255, false);
            }
        }
    }

    if char_select.phase == CharSelectPhase::MatchOptions {
        render_match_options(renderer, vfs, char_select, backgrounds);
    }
}

/// The match options in the upper left corner, over the seats or the armies.
fn render_match_options(
    renderer: &mut Lf2Renderer,
    vfs: &MemoryVfs,
    char_select: &CharSelectScene,
    backgrounds: &[BackgroundDef],
) {
    let stage = char_select.selected_mode == GameMode::Stage;
    let hp_row = char_select.has_hp_row();
    let grown = if hp_row { HP_ROW_H } else { 0 };
    let arena = MatchOption::Arena.area();
    let chosen = char_select.option_area(char_select.option);
    if let Some(sheet) = renderer.load_texture(vfs, "data/ui/MENU_CLIP3.bmp", true) {
        let mut draw = |cell: Rect, x, y| {
            // Black is see-through in this sheet, but only the edge of the panel is meant to be.
            renderer.fill_color_rect(x, y, cell.w, cell.h, 0);
            renderer.draw_sprite(sheet, Some(cell), x, y, false, 255);
        };
        if hp_row {
            // The panel opens up between the difficulty and the exit. What fills the opening is
            // the strip of the panel between those two rows, which has nothing written on it.
            let part = |y, h| Rect::new(OPTIONS_CELL.x, OPTIONS_CELL.y + y, OPTIONS_CELL.w, h);
            draw(part(0, OPTIONS_SPLIT), 3, 3);
            for y in (0..HP_ROW_H).step_by(OPTIONS_GAP as usize) {
                let strip = part(OPTIONS_SPLIT - OPTIONS_GAP, OPTIONS_GAP);
                draw(strip, 3, 3 + OPTIONS_SPLIT + y);
            }
            let rest = part(OPTIONS_SPLIT, OPTIONS_CELL.h - OPTIONS_SPLIT);
            draw(rest, 3, 3 + OPTIONS_SPLIT + HP_ROW_H);
        } else {
            draw(OPTIONS_CELL, 3, 3);
        }
        if stage {
            draw(STAGE_ROW_CELL, arena.x, arena.y);
        }
        if let Some(cell) = chosen_option_cell(char_select.option, stage) {
            draw(cell, chosen.x, chosen.y);
        }
        let edge = 3 + OPTIONS_CELL.h + grown;
        renderer.draw_sprite(sheet, Some(OPTIONS_EDGE_CELL), 3, edge, false, 255);
    }
    let name = char_select.arena_name(backgrounds);
    // The number of a stage stands in the middle of its field.
    let name_x = if stage && name.len() == 1 { 0xc2 } else { 0xae };
    let difficulty = difficulty_name(char_select.difficulty);
    for (text, x, y) in [(&*name, name_x, 0x5b), (difficulty, 0xae, 0x73)] {
        renderer.draw_text(text, x, y + 4, 0x9b, 0x9b, 0xff, 1, false);
    }
}

/// The row for the health that a versus match starts with, in the opening of the panel. The
/// sheet of the panel has no picture of it, so its words are those of [`crate::option_label`],
/// in the colours that the sheet of `edition` gives its other rows.
fn render_hp_option(
    renderer: &mut Lf2Renderer,
    vfs: &MemoryVfs,
    char_select: &CharSelectScene,
    edition: Edition,
) {
    /// Where the colon of every label ends on the panel, and where its value begins.
    const LABEL_END: i32 = 3 + 163;
    const FIELD: (i32, i32, i32) = (3 + 167, 90, 16);
    /// The star beside the chosen row of NTSD, in the cell of its difficulty.
    const STAR_CELL: Rect = Rect::new(0x160 + 26, 0x116 + 2, 17, 19);
    let row = MatchOption::Hp.area();
    let chosen = char_select.option == MatchOption::Hp;
    let plain = edition == Edition::Ntsd;
    let label: &[&str] = if plain { &HP_LABEL_PLAIN } else { &HP_LABEL };
    let x = LABEL_END - label[0].len() as i32 + 1;
    if plain {
        // The panel of NTSD is a picture, and the strip that fills the opening smears it. A shade
        // over the opening makes that as quiet as the dark picture around it.
        let top = 3 + OPTIONS_SPLIT;
        renderer.draw_rect(6, top, OPTIONS_CELL.w - 6, HP_ROW_H, 6, 4, 16, 170, true);
    }
    let colour = match (plain, chosen) {
        // The chosen row of NTSD turns blue and gets a star in front of it.
        (true, true) => {
            if let Some(sheet) = renderer.load_texture(vfs, "data/ui/MENU_CLIP3.bmp", true) {
                renderer.draw_sprite(sheet, Some(STAR_CELL), x - 24, row.y + 2, false, 255);
            }
            (85, 170, 255)
        }
        (true, false) => (255, 255, 255),
        // The others light the whole row up and turn its words white.
        (false, true) => {
            renderer.draw_rect(row.x, row.y, row.w, row.h, 86, 112, 199, 255, true);
            (255, 255, 255)
        }
        (false, false) => (149, 189, 255),
    };
    // The value stands in a dark field, like the background and the difficulty above it.
    renderer.draw_rect(FIELD.0, row.y + 4, FIELD.1, FIELD.2, 0, 0, 0, 255, true);
    draw_label(renderer, label, x, row.y + 4, colour);
    let value = char_select.start_hp.to_string();
    renderer.draw_text(&value, 0xae, row.y + 8, 0x9b, 0x9b, 0xff, 1, false);
}

/// Names the music of the next matches in the upper right corner (`0x00402130`). On a stage it can
/// only be on or off.
fn render_music_choice(renderer: &mut Lf2Renderer, track: i32, stage: bool) {
    let name = if stage && track != BGM_TRACK_OFF {
        "ON"
    } else {
        bgm_track_name(track)
    };
    // The original has a narrower font and begins at 0x25b.
    renderer.draw_text(
        &format!("Music: {name}"),
        0x236,
        7,
        0x5a,
        0x77,
        0xd8,
        1,
        false,
    );
    renderer.draw_text(
        "(Press Left/Right to change)",
        0x236,
        0x18,
        0x22,
        0x3f,
        0xa0,
        1,
        false,
    );
}

/// Renders `SceneId::Loading` (`app.cpp::render_loading`, `0x004242E0`):
/// `MENU_WAIT.bmp`, pulsing filename indicator at `(0x260, 0x3c)`, and `LF2_CURSOR2.bmp`.
pub fn render_loading(
    renderer: &mut Lf2Renderer,
    vfs: &MemoryVfs,
    loading: &LoadingRenderState,
    mouse_x: i32,
    mouse_y: i32,
) {
    renderer.draw_rect(0, 0, WINDOW_WIDTH, WINDOW_HEIGHT, 11, 28, 92, 255, true);

    if let Some(wait_tex) = renderer.load_texture(vfs, "data/ui/MENU_WAIT.bmp", false) {
        renderer.draw_sprite(wait_tex, None, 0, 0, false, 255);
    }

    if !loading.filename.is_empty() {
        let col = if loading.text_color_rgb24 != 0 {
            loading.text_color_rgb24
        } else {
            0x00FF_FFFF
        };
        let r = ((col >> 16) & 0xFF) as u8;
        let g = ((col >> 8) & 0xFF) as u8;
        let b = (col & 0xFF) as u8;
        // Long names of the Kate editions start further to the left.
        let x = (WINDOW_WIDTH - 8 - loading.filename.len() as i32 * 8).clamp(0, 0x260);
        renderer.draw_text(&loading.filename, x, 0x3c, r, g, b, 1, true);
    }

    if let Some(cursor_tex) = renderer.load_texture(vfs, "LF2_CURSOR2.bmp", true) {
        let cx = mouse_x.min(0x307);
        let cy = (mouse_y + 2).min(0x217);
        renderer.draw_sprite(cursor_tex, None, cx, cy, false, 255);
    }
}

/// Renders `SceneId::Options` (`options.cpp::render`): control rebind table, player name boxes,
/// and profile / display tabs.
pub fn render_options(
    renderer: &mut Lf2Renderer,
    vfs: &MemoryVfs,
    options: &OptionsUi,
    edition: Edition,
) {
    match options.substate {
        OptionsSubstate::ControlSettings => {
            render_options_control_screen(renderer, vfs, options, edition)
        }
        OptionsSubstate::ProfileSettings => render_options_profile_screen(renderer, vfs, options),
        OptionsSubstate::DisplaySettings => render_options_display_screen(renderer),
    }
}

/// `0x004246B0` fills the screen before it draws the wallpaper, whose black parts are transparent
/// (`0x0043EE50`) and which may be smaller than the screen.
fn render_options_backdrop(renderer: &mut Lf2Renderer, vfs: &MemoryVfs) {
    renderer.draw_rect(0, 0, WINDOW_WIDTH, WINDOW_HEIGHT, 18, 37, 101, 255, true);
    if let Some(wallpaper) = renderer.load_texture(vfs, "data/ui/MENU_BACK1.bmp", true) {
        renderer.draw_sprite(wallpaper, None, 0, 0, false, 255);
    }
}

/// Fills `area` and draws its outline.
fn draw_box(renderer: &mut Lf2Renderer, area: Rect, fill: [u8; 4], outline: [u8; 4]) {
    for ([r, g, b, a], filled) in [(fill, true), (outline, false)] {
        renderer.draw_rect(area.x, area.y, area.w, area.h, r, g, b, a, filled);
    }
}

fn render_options_control_screen(
    renderer: &mut Lf2Renderer,
    vfs: &MemoryVfs,
    options: &OptionsUi,
    edition: Edition,
) {
    render_options_backdrop(renderer, vfs);

    // Semi-transparent main panel, longer if there is one more line in it
    let more = options.interpolation.map_or(0, |_| 32);
    renderer.draw_rect(40, 40, 714, 460 + more, 10, 20, 50, 220, true);
    renderer.draw_rect(40, 40, 714, 460 + more, 70, 110, 190, 255, false);

    // Header bar
    renderer.draw_rect(40, 40, 714, 45, 25, 55, 120, 255, true);
    renderer.draw_text(
        "CONTROL SETTINGS & DISPLAY OPTIONS",
        200,
        52,
        255,
        255,
        255,
        1,
        true,
    );

    // 4 Player Columns
    for (p, player) in options.cfg.players.iter().enumerate() {
        let column = player_column(p);
        draw_box(renderer, column, [20, 35, 80, 180], [60, 90, 160, 255]);

        // Player Name Box
        let editing_this_name = options.editing_player_name == Some(p);
        let area = name_box(p);
        if editing_this_name {
            draw_box(renderer, area, [50, 80, 160, 255], [255, 230, 80, 255]);
        } else {
            renderer.draw_rect(area.x, area.y, area.w, area.h, 30, 50, 110, 255, true);
        }

        let mut display_name = if player.name.is_empty() {
            format!("Player {}", p + 1)
        } else {
            player.name.clone()
        };
        if editing_this_name && options.cursor_visible {
            display_name.push('_');
        }
        renderer.draw_text(
            &display_name,
            area.x + 7,
            area.y + 7,
            255,
            255,
            255,
            1,
            true,
        );

        render_device_choice(renderer, options, p, edition);

        // 7 Action rows
        let shows_pad = options.shows_pad(p);
        for (row, &action) in KEY_ROWS.iter().enumerate() {
            let area = key_box(p, row);
            let text_y = area.y + 6;
            renderer.draw_text(
                ACTION_LABELS[row],
                column.x + 10,
                text_y,
                170,
                195,
                235,
                1,
                true,
            );

            let is_rebind =
                options.rebind_player == Some(p) && options.rebind_action == Some(action);
            if is_rebind {
                let pulse = if options.cursor_visible { 255 } else { 120 };
                draw_box(renderer, area, [180, 60, 60, 255], [pulse, pulse, 255, 255]);
                let wanted = if shows_pad { "BUTTON..." } else { "PRESS KEY" };
                renderer.draw_text(wanted, area.x + 5, text_y, 255, 255, 255, 1, true);
            } else {
                draw_box(renderer, area, [25, 45, 95, 255], [80, 110, 180, 255]);
                let kname = if shows_pad {
                    pad_button_name(pad_button(player, action)).into()
                } else {
                    VirtualKey::key_name(player.keys[action as usize])
                };
                renderer.draw_text(&kname, area.x + 7, text_y, 230, 240, 255, 1, true);
            }
        }
    }

    for (area, label, inset) in [
        (DEFAULTS_BUTTON, "DEFAULTS", 18),
        (FULLSCREEN_BUTTON, "FULLSCREEN", 30),
    ] {
        draw_box(renderer, area, [35, 60, 120, 255], [100, 150, 220, 255]);
        let (x, y) = (area.x + inset, area.y + 8);
        renderer.draw_text(label, x, y, 220, 240, 255, 1, true);
    }
    for (area, label, inset, fill, outline) in [
        (SAVE_BUTTON, "SAVE", 28, [30, 120, 60], [80, 220, 120]),
        (CANCEL_BUTTON, "CANCEL", 20, [120, 40, 40], [220, 90, 90]),
    ] {
        let opaque = |[r, g, b]: [u8; 3]| [r, g, b, 255];
        draw_box(renderer, area, opaque(fill), opaque(outline));
        let (x, y) = (area.x + inset, area.y + 8);
        renderer.draw_text(label, x, y, 255, 255, 255, 1, true);
    }
    if let Some(on) = options.interpolation {
        render_interpolation_choice(renderer, on, edition);
    }

    renderer.draw_text(
        "Click any key cell to rebind. Press ESC to cancel. Backspace edits names.",
        140,
        485 + more,
        160,
        190,
        230,
        1,
        true,
    );
}

/// What a player plays with. The line below it is about a gamepad that plays for them as well, or
/// one that is missing.
fn render_device_choice(
    renderer: &mut Lf2Renderer,
    options: &OptionsUi,
    player: usize,
    edition: Edition,
) {
    let name = |device| match (device, edition.is_ntsd()) {
        (Device::Keyboard, false) => "Keyboard (鍵盤)".into(),
        (Device::Pad(pad), false) => format!("Gamepad {} (手把)", pad + 1),
        (Device::Touch, false) => "Touch (觸控)".into(),
        (Device::Keyboard, true) => "Keyboard".into(),
        (Device::Pad(pad), true) => format!("Gamepad {}", pad + 1),
        (Device::Touch, true) => "Touch".into(),
    };
    let area = device_box(player);
    draw_box(renderer, area, [35, 60, 120, 255], [100, 150, 220, 255]);
    let (chosen, text_y) = (Device::of(&options.cfg.players[player]), area.y + 7);
    let text = name(chosen);
    let text_x = area.x + (area.w - room_text_width(&text)) / 2;
    for (text, x) in [
        ("<", area.x + 4),
        (text.as_str(), text_x),
        (">", area.x + area.w - 12),
    ] {
        draw_room_text(renderer, text, x, text_y, [220, 240, 255]);
    }

    let note_y = area.y + area.h + 7;
    match chosen {
        Device::Keyboard => {
            if let Some(pad) = options.devices.pad_of(&options.cfg, player) {
                let text = format!("+ {}", name(Device::Pad(pad)));
                let x = area.x + (area.w - room_text_width(&text)) / 2;
                draw_room_text(renderer, &text, x, note_y, [170, 195, 235]);
            }
        }
        Device::Pad(_) if !options.shows_pad(player) => {
            renderer.draw_text(
                "NOT PLUGGED IN",
                area.x + 16,
                note_y,
                255,
                150,
                130,
                1,
                true,
            );
        }
        Device::Pad(_) | Device::Touch => {}
    }
}

/// Whether movement is drawn between the ticks, and what that means.
fn render_interpolation_choice(renderer: &mut Lf2Renderer, on: bool, edition: Edition) {
    let choice = match (on, edition.is_ntsd()) {
        (true, false) => "Smooth motion (補幀): < On (開) >",
        (false, false) => "Smooth motion (補幀): < Off (關) >",
        // The pictures of this edition have no Chinese words either.
        (true, true) => "Smooth motion: < On >",
        (false, true) => "Smooth motion: < Off >",
    };
    let note = if on {
        "Movement follows the display's refresh rate."
    } else {
        "30 pictures a second, for a lower CPU load."
    };
    let area = INTERPOLATION_BOX;
    draw_box(renderer, area, [35, 60, 120, 255], [100, 150, 220, 255]);
    let text_y = area.y + 9;
    draw_room_text(renderer, choice, area.x + 15, text_y, [220, 240, 255]);
    let note_x = area.x + area.w + 15;
    renderer.draw_text(note, note_x, text_y, 160, 190, 230, 1, true);
}

fn render_options_profile_screen(renderer: &mut Lf2Renderer, vfs: &MemoryVfs, options: &OptionsUi) {
    render_options_backdrop(renderer, vfs);

    renderer.draw_rect(100, 50, 594, 440, 10, 20, 50, 220, true);
    renderer.draw_rect(100, 50, 594, 440, 70, 110, 190, 255, false);

    renderer.draw_text(
        "PLAYER SYSTEM PROFILE & RECORDINGS",
        220,
        80,
        255,
        255,
        255,
        1,
        true,
    );
    renderer.draw_text(
        &format!("Name:  {}", options.cfg.profile_name),
        150,
        160,
        220,
        230,
        255,
        1,
        true,
    );
    renderer.draw_text(
        &format!("Email: {}", options.cfg.profile_email),
        150,
        210,
        220,
        230,
        255,
        1,
        true,
    );
    renderer.draw_text(
        &format!("Info:  {}", options.cfg.profile_info),
        150,
        260,
        220,
        230,
        255,
        1,
        true,
    );

    let status = "Recording matches is not supported.";
    renderer.draw_text(status, 150, 320, 180, 220, 255, 1, true);

    let area = BACK_BUTTON;
    draw_box(renderer, area, [35, 60, 120, 255], [100, 150, 220, 255]);
    renderer.draw_text("BACK", area.x + 35, area.y + 8, 255, 255, 255, 1, true);
}

fn render_options_display_screen(renderer: &mut Lf2Renderer) {
    renderer.draw_rect(0, 0, WINDOW_WIDTH, WINDOW_HEIGHT, 15, 25, 60, 255, true);
    renderer.draw_rect(140, 45, 514, 420, 10, 20, 50, 220, true);
    renderer.draw_rect(140, 45, 514, 420, 70, 110, 190, 255, false);
    renderer.draw_text("DISPLAY CONFIGURATION", 280, 60, 255, 255, 255, 1, true);
    renderer.draw_text("Fullscreen: Alt+Enter", 220, 160, 210, 230, 255, 1, true);
    renderer.draw_text(
        "Press ESC / Defend to return",
        260,
        420,
        180,
        210,
        240,
        1,
        true,
    );
}

/// Renders `SceneId::Tournament` (`app.cpp::render_tournament` + `tournament.cpp`):
/// 1on1 / 2on2 championship header, bracket connector lines, contestant portraits, HP bars,
/// progress badges, and victory champion banner.
pub fn render_tournament(
    renderer: &mut Lf2Renderer,
    vfs: &MemoryVfs,
    tournament: &TournamentScene,
    mgr: &TournamentManager,
    roster: &[RosterEntry],
) {
    renderer.draw_rect(0, 0, WINDOW_WIDTH, WINDOW_HEIGHT, 18, 37, 101, 255, true);
    let title = if mgr.match_type == TournamentMatchType::TwoOnTwo {
        "2 ON 2 CHAMPIONSHIP"
    } else {
        "1 ON 1 CHAMPIONSHIP"
    };
    renderer.draw_text(title, 260, 26, 255, 225, 120, 1, true);

    let round_tag = match mgr.current_round {
        TournamentRound::Preliminary => "Round: Preliminary",
        TournamentRound::SemiFinal => "Round: Semi-Final",
        TournamentRound::Final => "Round: Final",
        TournamentRound::Champion => "Round: Champion",
    };
    renderer.draw_text(round_tag, 540, 26, 180, 220, 255, 1, true);

    let st = mgr.state;
    if tournament.shows_champions(mgr) {
        renderer.draw_rect(210, 140, 374, 240, 20, 42, 105, 240, true);
        renderer.draw_rect(210, 140, 374, 240, 255, 215, 0, 255, false);
        let champions: Vec<_> = mgr.champions().collect();
        let draw_face = |renderer: &mut Lf2Renderer, char_id: i32, x: i32, y: i32| {
            // Black belongs to the picture, as in the original.
            let entry = roster.iter().find(|r| r.id as i32 == char_id);
            let face = entry.and_then(|entry| renderer.load_texture(vfs, &entry.head_f, false));
            if let Some(face) = face {
                renderer.draw_sprite(face, None, x, y, false, 255);
            }
        };
        let mut hint_y = 340;
        if let [champion] = champions[..] {
            renderer.draw_text("CHAMPION!", 325, 165, 255, 215, 0, 2, true);
            draw_face(renderer, champion.char_id, 226, 206);
            renderer.draw_text(&champion.name, 360, 225, 255, 255, 255, 1, true);
            let hp = format!("Remaining HP: {}", champion.hp);
            renderer.draw_text(&hp, 360, 260, 180, 230, 255, 1, true);
        } else {
            renderer.draw_text("CHAMPIONS!", 317, 160, 255, 215, 0, 2, true);
            for (i, champion) in champions.iter().enumerate() {
                let x = 272 + i as i32 * 130;
                draw_face(renderer, champion.char_id, x, 194);
                let centered = |text: &str| x + 60 - text.len() as i32 * 4;
                let hp = format!("HP: {}", champion.hp);
                let name = &champion.name;
                renderer.draw_text(name, centered(name), 322, 255, 255, 255, 1, true);
                renderer.draw_text(&hp, centered(&hp), 338, 180, 230, 255, 1, true);
            }
            hint_y = 360;
        }
        renderer.draw_text(
            "Press Attack / Click to continue",
            269,
            hint_y,
            200,
            220,
            255,
            1,
            true,
        );
        return;
    }

    let count = mgr.contestants.len().min(8);
    for i in 0..count {
        // Whoever has been drawn for this place, so that the lines show who plays against whom.
        let slot = mgr.seed_order[i] as usize;
        let c = &mgr.contestants[slot];
        let ry = row_y(i as i32);
        let sel = st == TournamentState::Select && tournament.cursor == i as i32;

        renderer.draw_rect(
            ROW_X,
            ry,
            ROW_W,
            ROW_H,
            if sel { 45 } else { 24 },
            if sel { 75 } else { 40 },
            if sel { 165 } else { 90 },
            220,
            true,
        );
        renderer.draw_rect(
            ROW_X,
            ry,
            ROW_W,
            ROW_H,
            if sel { 255 } else { 100 },
            if sel { 215 } else { 140 },
            if sel { 0 } else { 210 },
            255,
            false,
        );

        let roster_entry = if c.char_id >= 0 {
            roster.iter().find(|e| e.id as i32 == c.char_id)
        } else {
            None
        };
        if let Some(entry) = roster_entry {
            if !entry.head_s.is_empty() && entry.head_s != "none" {
                if let Some(face) = renderer.load_texture(vfs, &entry.head_s, false) {
                    renderer.draw_sprite(face, None, 90, ry + 1, false, 255);
                }
            }
        }

        let cname = if c.char_id < 0 {
            "Random"
        } else {
            roster_entry.map(|e| e.name.as_str()).unwrap_or(&c.name)
        };
        let ctrl = match mgr.human_number(slot) {
            Some(number) => format!("HUMAN {number}"),
            None => "CPU".into(),
        };
        renderer.draw_text(
            &format!("Slot {}  {}  {}", slot + 1, ctrl, cname),
            140,
            ry + 18,
            255,
            255,
            255,
            1,
            true,
        );

        // Visual HP bar + numeric HP / progress
        let max_hp = c.max_hp.max(1);
        let hp_fill = ((c.hp.clamp(0, max_hp) * 76) / max_hp).clamp(0, 76);
        renderer.draw_rect(430, ry + 18, 78, 10, 45, 15, 25, 255, true);
        if hp_fill > 0 {
            let (hr, hg, hb) = if c.hp > max_hp / 3 {
                (235, 65, 65)
            } else {
                (255, 140, 40)
            };
            renderer.draw_rect(431, ry + 19, hp_fill, 8, hr, hg, hb, 255, true);
        }
        renderer.draw_text(
            &format!("HP:{:3} P:{}", c.hp, c.progress),
            516,
            ry + 18,
            180,
            220,
            255,
            1,
            true,
        );
    }

    // Lines from each pair to the winner's next match, on the right.
    let line_rgb = 0x008C_B4EB;
    let mut ends: Vec<i32> = (0..count as i32).map(|i| row_y(i) + ROW_H / 2).collect();
    let mut x = ROW_X + ROW_W + 2;
    while ends.len() >= 2 {
        let is_final = ends.len() == 2;
        ends = (ends.chunks_exact(2))
            .map(|pair| {
                let middle = (pair[0] + pair[1]) / 2;
                for &y in pair {
                    renderer.fill_color_rect(x, y, 26, 2, line_rgb);
                }
                renderer.fill_color_rect(x + 24, pair[0], 2, pair[1] - pair[0] + 2, line_rgb);
                if is_final {
                    renderer.fill_color_rect(x + 26, middle, 24, 2, 0x00FF_D700);
                }
                middle
            })
            .collect();
        x += 26;
    }

    // Nothing can be chosen while the places are drawn, or once the final is over.
    if matches!(st, TournamentState::Shuffle | TournamentState::Victory) {
        return;
    }
    let btn_sel = st != TournamentState::Select || tournament.cursor == 8;
    renderer.draw_rect(
        260,
        460,
        274,
        34,
        if btn_sel { 45 } else { 24 },
        if btn_sel { 110 } else { 60 },
        if btn_sel { 65 } else { 40 },
        240,
        true,
    );
    renderer.draw_rect(260, 460, 274, 34, 255, 215, 0, 255, false);
    let btn_label = if st == TournamentState::Select {
        "Start Tournament"
    } else {
        "Next Match"
    };
    renderer.draw_text(btn_label, 315, 472, 255, 255, 255, 1, true);
    renderer.draw_text(
        &format!("Difficulty: {}", difficulty_name(mgr.difficulty as i32)),
        300,
        508,
        200,
        220,
        255,
        1,
        true,
    );
}

/// Cells of `MENU_CLIP.bmp` with the names of the army sizes (`0x004246B0`).
const SIZE_NAME_CELLS: [Rect; 3] = [
    Rect::new(316, 124, 29, 19),
    Rect::new(316, 144, 29, 19),
    Rect::new(316, 164, 29, 19),
];

/// Cells of `MENU_CLIP.bmp` with the names of the formations, from Zero to Full.
const FORMATION_NAME_CELLS: [Rect; 7] = [
    Rect::new(316, 184, 37, 19),
    Rect::new(316, 204, 70, 19),
    Rect::new(316, 224, 70, 19),
    Rect::new(316, 244, 110, 19),
    Rect::new(316, 264, 102, 19),
    Rect::new(316, 284, 45, 19),
    Rect::new(316, 304, 37, 19),
];

/// Cells of `MENU_CLIP4.bmp` in the size of the small faces: a random fighter, milk and beer.
const RANDOM_FACE_CELL: Rect = Rect::new(0, 335, 40, 45);
const DRINK_CELLS: [(i32, Rect); 2] = [
    (122, Rect::new(0, 505, 40, 45)),
    (123, Rect::new(0, 383, 40, 45)),
];

/// Renders `SceneId::BattleSetup` like the original (`0x00438B40`): both teams side by side with
/// their heroes, defense, and for each unit how many are on the field and in reserve. The panel
/// with the formations lies over the other team while one is being chosen. The match options push
/// the page down.
pub fn render_battle_setup(
    renderer: &mut Lf2Renderer,
    ctx: &MenuRenderContext<'_>,
    battle_setup: &BattleSetupScene,
    char_select: &CharSelectScene,
) {
    const BLACK: u32 = 0;
    let vfs = ctx.vfs;
    let options = char_select.phase == CharSelectPhase::MatchOptions;
    let shift = if options { layout::OPTIONS_SHIFT } else { 0 };
    let (page_x, page_y) = (layout::PAGE.0, layout::PAGE.1 + shift);
    renderer.fill_color_rect(0, 0, WINDOW_WIDTH, WINDOW_HEIGHT, BLACK);
    if let Some(page) = renderer.load_texture(vfs, "BATTLEMODE.bmp", false) {
        if options {
            let mut y = page_y;
            for cell in layout::OPTIONS_PAGE_CELLS {
                renderer.draw_sprite(page, Some(cell), page_x, y, false, 255);
                y += cell.h;
            }
        } else {
            renderer.draw_sprite(page, None, page_x, page_y, false, 255);
        }
    }

    for (t, team) in battle_setup.teams.iter().enumerate() {
        let team_x = page_x + t as i32 * layout::TEAM_PITCH;

        let heroes: Vec<(usize, &CharSlotUi)> = (char_select.slots.iter().enumerate())
            .filter(|(_, slot)| slot.joined && slot.team == t as i32 + 1)
            .collect();
        for (n, (i, slot)) in heroes.iter().enumerate() {
            let x = team_x + 0xb3 - 20 * heroes.len() as i32 + 40 * n as i32;
            let y = page_y + 0x56;
            let entry = (slot.roster_idx > 0).then(|| ctx.roster.get(slot.roster_idx));
            draw_small_face(renderer, vfs, entry.flatten(), x, y);
            let name = if slot.is_human {
                (i + 1).to_string()
            } else {
                "C".into()
            };
            let (r, g, b) = [(0x4f, 0x9b, 0xff), (0xff, 0x4f, 0x4f)][t];
            renderer.draw_text(&name, x + 0x0f, page_y + 0x83 + 3, r, g, b, 1, true);
        }

        let defense = format_battle_multiplier(team.defense);
        let y = page_y + 0x9a + 3;
        renderer.draw_text(&defense, team_x + 0xf0, y, 255, 255, 255, 1, false);

        for (u, unit) in team.units.iter().enumerate() {
            let (x, y) = layout::unit(t, u);
            let y = y + shift;
            let drink = DRINK_CELLS.iter().find(|(id, _)| *id == unit.unit_id);
            if let Some((_, cell)) = drink {
                draw_menu_cell(renderer, vfs, *cell, x, y);
            } else {
                let entry = ctx.roster.iter().find(|r| r.id as i32 == unit.unit_id);
                draw_small_face(renderer, vfs, entry, x, y);
            }

            let (on_field, reserve) = (unit.active_cap, unit.reserve_count);
            let texts = if on_field == 0 {
                [(0x2e, "0".into(), false), (0x40, "--".into(), false)]
            } else {
                [
                    (0x2e, on_field.to_string(), true),
                    (0x40, reserve.to_string(), reserve > 0),
                ]
            };
            for (dy, text, some) in texts {
                renderer.fill_color_rect(x + 3, y + dy, 0x22, 0x10, BLACK);
                let (r, g, b) = if some {
                    (0xff, 0xff, 0xff)
                } else {
                    (0x32, 0x4d, 0x9a)
                };
                renderer.draw_text(&text, x + 10, y + dy + 3, r, g, b, 1, false);
            }
        }

        if let Ok(formation) = usize::try_from(team.formation) {
            let mut right = team_x + 0x159;
            let has_size = (1..=5).contains(&formation);
            let size = has_size.then(|| SIZE_NAME_CELLS[team.ratio_mode.clamp(0, 2) as usize]);
            let cells = [size, FORMATION_NAME_CELLS.get(formation).copied()];
            if let Some(clip) = renderer.load_texture(vfs, "data/ui/MENU_CLIP.bmp", true) {
                for cell in cells.into_iter().flatten() {
                    right -= cell.w;
                    renderer.draw_sprite(clip, Some(cell), right, page_y + 0xc0, false, 255);
                }
            }
        }
    }

    if options {
        return render_match_options(renderer, vfs, char_select, ctx.backgrounds);
    }

    let team = battle_setup.editing_team.min(1);
    let setup = &battle_setup.teams[team];
    let formation_line = (0..=6)
        .contains(&setup.formation)
        .then(|| layout::formation_line(setup.formation));
    let size_line = Some(layout::size_line(setup.ratio_mode.clamp(0, 2)));
    let chosen = match battle_setup.cursor {
        ROW_TEAM => Some(layout::team(team)),
        ROW_DEFENSE => Some(layout::defense(team)),
        ROW_FIGHT => Some(layout::fight()),
        _ => {
            let panel = layout::panel(team);
            if let Some(tex) = renderer.load_texture(vfs, "BATTLETROOPS.bmp", false) {
                let mut y = panel.y;
                for cell in layout::PANEL_CELLS {
                    renderer.draw_sprite(tex, Some(cell), panel.x, y, false, 255);
                    y += cell.h;
                }
            }
            let (chosen, other) = if battle_setup.cursor == ROW_FORMATION {
                (formation_line, size_line)
            } else {
                (size_line, formation_line)
            };
            if let Some(line) = other {
                let r = layout::panel_line(team, line);
                renderer.draw_border_rect(r.x + 2, r.y + 2, r.w - 4, r.h - 4, 0x00A7_A7FF);
            }
            chosen.map(|line| layout::panel_line(team, line))
        }
    };
    if let Some(r) = chosen {
        let mut blink = battle_setup.ticks;
        renderer.draw_select_rect(r.x, r.y, r.w, r.h, 0x00FF_FFFF, &mut blink);
    }
}

/// Draws the 40x45 picture of a fighter, or a question mark for a random one. It has no
/// transparent parts.
fn draw_small_face(
    renderer: &mut Lf2Renderer,
    vfs: &MemoryVfs,
    entry: Option<&RosterEntry>,
    x: i32,
    y: i32,
) {
    let path = entry.map_or("", |entry| entry.head_s.as_str());
    let face = (!path.is_empty() && path != "none")
        .then(|| renderer.load_texture(vfs, path, false))
        .flatten();
    if let Some(face) = face {
        renderer.draw_sprite(face, None, x, y, false, 255);
    } else {
        draw_menu_cell(renderer, vfs, RANDOM_FACE_CELL, x, y);
    }
}

/// Draws a cell of `MENU_CLIP4.bmp`.
fn draw_menu_cell(renderer: &mut Lf2Renderer, vfs: &MemoryVfs, cell: Rect, x: i32, y: i32) {
    if let Some(clip) = renderer.load_texture(vfs, "data/ui/MENU_CLIP4.bmp", false) {
        renderer.draw_sprite(clip, Some(cell), x, y, false, 255);
    }
}

/// Draws a panel in the middle of the picture: `lines`, the first of which is the heading, and
/// `hint` below them. A line has room for 94 characters, all of them ASCII.
pub fn render_text_panel(renderer: &mut Lf2Renderer, lines: &[impl AsRef<str>], hint: &str) {
    const LINE_H: i32 = 18;
    const PAD: i32 = 20;
    let chars = lines.iter().map(|line| line.as_ref().len());
    let w = chars.max().unwrap_or(0).max(hint.len()) as i32 * 8 + 2 * PAD;
    let h = (lines.len() as i32 + 2) * LINE_H + 2 * PAD;
    let (x, y) = ((WINDOW_WIDTH - w) / 2, (WINDOW_HEIGHT - h) / 2);
    renderer.draw_rect(x, y, w, h, 12, 24, 64, 245, true);
    renderer.draw_rect(x, y, w, h, 150, 190, 255, 255, false);
    let mut text_y = y + PAD;
    for (i, line) in lines.iter().enumerate() {
        let (r, g, b) = if i == 0 {
            (255, 220, 120)
        } else {
            (225, 235, 255)
        };
        renderer.draw_text(line.as_ref(), x + PAD, text_y, r, g, b, 1, true);
        text_y += LINE_H;
    }
    renderer.draw_text(hint, x + PAD, text_y + LINE_H, 160, 180, 215, 1, true);
}

/// Renders `SceneId::NetLobby` (`app.cpp::render_net_lobby`).
pub fn render_net_lobby(
    renderer: &mut Lf2Renderer,
    vfs: &MemoryVfs,
    net_lobby: &NetLobbyScene,
    roster: &[RosterEntry],
    edition: Edition,
    has_keys: bool,
) {
    if net_lobby.state == NetLobbyState::Room {
        return render_room(renderer, vfs, &net_lobby.room, roster, has_keys);
    }
    let panel = net_lobby.panel();
    // Where something is in the panel, from what it is in the one of the menu.
    let at = |y: i32| y - 90 + panel.y;
    renderer.draw_rect(0, 0, WINDOW_WIDTH, WINDOW_HEIGHT, 18, 37, 101, 255, true);
    draw_box(renderer, panel, [12, 24, 64, 235], [150, 190, 255, 255]);
    let title = at(118);
    renderer.draw_text("NETWORK GAME LOBBY", 295, title, 255, 220, 120, 1, true);
    renderer.draw_text(
        &format!("Your IP: {}", net_lobby.local_ip),
        INPUT_LEFT,
        at(160),
        180,
        230,
        255,
        1,
        true,
    );

    // A line of the panel has room for 50 characters. An address that the player has not changed
    // yet is marked like selected text: typing replaces it.
    let fresh = net_lobby.input_fresh;
    let input_box = |renderer: &mut Lf2Renderer, prompt: &str, text: &str, hints: [&str; 2]| {
        let left = INPUT_LEFT;
        renderer.draw_text(prompt, left, at(220), 255, 255, 255, 1, true);
        let input = Rect::new(left, at(248), INPUT_WIDTH, 32);
        draw_box(renderer, input, [30, 50, 110, 255], [255, 215, 0, 255]);
        if fresh {
            let marked = (text.len() as i32 - 1) * 8 + 4;
            renderer.draw_rect(229, at(254), marked, 20, 70, 110, 210, 255, true);
        }
        renderer.draw_text(text, 232, at(259), 255, 255, 255, 1, true);
        // The first one is about the keyboard.
        for (y, hint) in [296, 314]
            .into_iter()
            .zip(hints)
            .skip(usize::from(!has_keys))
        {
            renderer.draw_text(hint, left, at(y), 180, 200, 235, 1, true);
        }
    };
    match net_lobby.state {
        NetLobbyState::ClientIpInput => {
            let mut txt = net_lobby.ip_input.text.clone();
            if net_lobby.ip_input.active {
                txt.push('_');
            }
            let keys = "Enter: connect   Esc: back   Ctrl/Cmd+V: paste";
            let port = format!("Port {} unless you add :port", net_lobby.default_port);
            input_box(renderer, "Enter Host IP:", &txt, [keys, &port]);
            render_input_spots(renderer, net_lobby, has_keys);
        }
        NetLobbyState::RoomServerInput => {
            let text = format!("{}_", net_lobby.room_server);
            let keys = "Enter: next   Esc: back   Ctrl/Cmd+V: paste";
            let port = "Port 18767 unless you add :port";
            let prompt = "Address of the room service:";
            input_box(renderer, prompt, &text, [keys, port]);
            render_input_spots(renderer, net_lobby, has_keys);
        }
        NetLobbyState::RoomCodeInput => {
            let text = format!("{}_", net_lobby.room_code);
            let keys = "Enter: join   Esc: back   Ctrl/Cmd+V: paste";
            let prompt = "Room number (empty: a new room):";
            let arrows = if has_keys {
                "Left/Right: change what is below"
            } else {
                "Tap to change:"
            };
            input_box(renderer, prompt, &text, [keys, arrows]);
            render_direct_choice(renderer, net_lobby.direct, edition, at(348));
            render_input_spots(renderer, net_lobby, has_keys);
        }
        NetLobbyState::HostWaiting
        | NetLobbyState::ClientConnecting
        | NetLobbyState::RoomConnecting => {
            renderer.draw_text(&net_lobby.status_msg, 220, 240, 255, 255, 180, 1, true);
            renderer.draw_text(&net_lobby.hint, 220, 265, 255, 140, 140, 1, true);
            if has_keys {
                renderer.draw_text("Press ESC to cancel", 220, 318, 180, 200, 235, 1, true);
            }
            render_input_spots(renderer, net_lobby, has_keys);
        }
        NetLobbyState::Menu
        | NetLobbyState::Connected
        | NetLobbyState::Error
        | NetLobbyState::Room => {
            for (i, label) in LOBBY_ITEMS.iter().enumerate() {
                let ry = LOBBY_ITEM_Y + (i as i32) * LOBBY_ITEM_STEP;
                let sel = net_lobby.cursor == i as i32;
                renderer.draw_rect(
                    230,
                    ry,
                    334,
                    34,
                    if sel { 45 } else { 24 },
                    if sel { 75 } else { 42 },
                    if sel { 165 } else { 90 },
                    230,
                    true,
                );
                if sel {
                    renderer.draw_rect(230, ry, 334, 34, 255, 215, 0, 255, false);
                }
                renderer.draw_text(
                    label,
                    255,
                    ry + 12,
                    if sel { 255 } else { 200 },
                    if sel { 255 } else { 220 },
                    if sel { 180 } else { 255 },
                    1,
                    true,
                );
            }
            if !net_lobby.status_msg.is_empty() {
                renderer.draw_text(&net_lobby.status_msg, 220, 385, 255, 140, 140, 1, true);
            }
        }
    }
}

/// Whether the player wants direct ways to the others in a room, and what that means.
fn render_direct_choice(renderer: &mut Lf2Renderer, direct: bool, edition: Edition, y: i32) {
    let choice = match (direct, edition.is_ntsd()) {
        (true, false) => "Direct (直連): < On (開) >",
        (false, false) => "Direct (直連): < Off (關) >",
        // The pictures of this edition have no Chinese words either.
        (true, true) => "Direct: < On >",
        (false, true) => "Direct: < Off >",
    };
    let notes = if direct {
        [
            "Files and matches go straight to other players",
            "where possible. They can see your IP address.",
        ]
    } else {
        [
            "Everything goes through the room service, which",
            "is slower. Nobody else sees your IP address.",
        ]
    };
    draw_room_text(renderer, choice, INPUT_LEFT, y, [255, 255, 180]);
    for (y, note) in [y + 22, y + 40].into_iter().zip(notes) {
        renderer.draw_text(note, INPUT_LEFT, y, 180, 200, 235, 1, true);
    }
}

/// What can be clicked below an input box of the lobby: the addresses that worked before, the digits
/// of the number of a room, and the way back and on. And what there is while the player waits.
fn render_input_spots(renderer: &mut Lf2Renderer, net_lobby: &NetLobbyScene, has_keys: bool) {
    const YELLOW: [u8; 3] = [255, 255, 180];
    let recent = net_lobby.recent_servers();
    if !recent.is_empty() {
        let hint = if has_keys {
            "Recent, Up/Down to pick:"
        } else {
            "Recent:"
        };
        renderer.draw_text(hint, INPUT_LEFT, 338, 180, 200, 235, 1, true);
    }
    let pointed = net_lobby.input_spot_at(net_lobby.pointer);
    for (spot, area) in net_lobby.input_spots() {
        let is_pointed = pointed == Some(spot);
        let digit;
        let (text, scale, is_open) = match spot {
            InputSpot::Recent(at) => {
                let is_chosen = net_lobby.recent_at == Some(at);
                let [r, g, b] = if is_chosen || is_pointed {
                    YELLOW
                } else {
                    [200, 220, 255]
                };
                let y = area.y + 4;
                if is_chosen {
                    renderer.draw_text(">", area.x, y, r, g, b, 1, true);
                }
                renderer.draw_text(&recent[at], area.x + 16, y, r, g, b, 1, true);
                continue;
            }
            // That has its own look.
            InputSpot::Direct => continue,
            InputSpot::Digit(number) => {
                digit = number.to_string();
                (digit.as_str(), 2, net_lobby.room_code.len() < ROOM_CODE_LEN)
            }
            InputSpot::Delete => ("Delete", 1, !net_lobby.room_code.is_empty()),
            InputSpot::Back if net_lobby.is_waiting() => ("Cancel", 1, true),
            InputSpot::Back => ("Back", 1, true),
            InputSpot::Enter => {
                let text = match net_lobby.state {
                    NetLobbyState::ClientIpInput => "Connect",
                    NetLobbyState::RoomServerInput => "Next",
                    _ if net_lobby.room_code.is_empty() => "New room",
                    _ => "Join",
                };
                (text, 1, net_lobby.can_enter())
            }
        };
        let (fill, outline, [r, g, b]) = match (is_open, is_pointed) {
            (true, true) => ([45, 75, 165, 230], [255, 215, 0, 255], YELLOW),
            (true, false) => ([24, 42, 90, 230], [90, 120, 190, 255], [200, 220, 255]),
            (false, _) => ([18, 32, 76, 230], [50, 70, 120, 255], [100, 120, 160]),
        };
        draw_box(renderer, area, fill, outline);
        let x = area.x + (area.w - 8 * scale * text.len() as i32) / 2;
        let y = area.y + (area.h - 8 * scale) / 2;
        renderer.draw_text(text, x, y, r, g, b, scale, true);
    }
}

/// The frame of a seat and the name of its team.
const fn team_color(team: u8) -> [u8; 3] {
    match team {
        1 => [255, 96, 96],
        2 => [112, 168, 255],
        3 => [96, 232, 120],
        4 => [255, 224, 80],
        _ => [200, 220, 255],
    }
}

/// Marks the row that the cursor is on.
fn draw_room_cursor(renderer: &mut Lf2Renderer, area: Rect) {
    draw_box(renderer, area, [45, 75, 165, 255], [255, 215, 0, 255]);
}

/// An online room between matches: the page of the character selection with a place for everybody,
/// and below it what the players agree on.
fn render_room(
    renderer: &mut Lf2Renderer,
    vfs: &MemoryVfs,
    room: &RoomView,
    roster: &[RosterEntry],
    has_keys: bool,
) {
    renderer.fill_color_rect(0, 0, WINDOW_WIDTH, WINDOW_HEIGHT, 0);
    if let Some(page) = renderer.load_texture(vfs, "data/ui/CHARMENU.bmp", false) {
        renderer.draw_sprite(page, None, 40, 33 - ROOM_PAGE_UP, false, 255);
    }
    // On both sides of the heading of the page.
    // The button for the menu can be in that corner.
    let title_x = if has_keys { 56 } else { 112 };
    renderer.draw_text(&room.title, title_x, 36, 255, 220, 120, 1, true);
    let detail_x = 730 - 8 * room.detail.len() as i32;
    renderer.draw_text(&room.detail, detail_x, 36, 180, 200, 235, 1, true);

    let cursor = room.cursor_row();
    for place in 0..ROOM_SEATS {
        match room.seats.get(place) {
            Some(seat) => {
                let cursor = cursor.filter(|_| seat.is_mine);
                render_room_seat(renderer, vfs, roster, place, seat, cursor);
            }
            None => {
                let area = room_seat_line(place, 0);
                draw_centered(renderer, "Open", area, [90, 110, 160]);
            }
        }
    }

    for (row, area) in room_rule_areas(&room.rows) {
        let chosen = cursor.is_some_and(|cursor| cursor.item == row.item);
        if chosen {
            draw_room_cursor(renderer, area);
        }
        let color = match (chosen, row.locked) {
            (true, _) => [255, 255, 180],
            (false, true) => [140, 160, 200],
            (false, false) => [255, 255, 255],
        };
        let mut text = row.label.clone();
        if row.adjustable && !row.locked {
            text = format!("{text}: < {} >", row.value);
        } else if !row.value.is_empty() {
            text = format!("{text}: {}", row.value);
        }
        draw_room_text(renderer, &text, area.x + 8, area.y + 3, color);
    }
    if !room.sync_note.is_empty() {
        let area = room_line(2, ROOM_LINES - 1);
        let [r, g, b] = [255, 220, 120];
        renderer.draw_text(&room.sync_note, area.x + 8, area.y + 3, r, g, b, 1, false);
    }
    if let Some(progress) = room.progress {
        // Below the three lines about it.
        let area = room_line(1, ROOM_LINES - 1);
        let bar = Rect::new(area.x + 8, area.y + 3, area.w - 16, area.h - 5);
        draw_box(renderer, bar, [12, 24, 64, 255], [150, 190, 255, 255]);
        let done = (bar.w - 2) * progress.min(1000) as i32 / 1000;
        renderer.draw_rect(
            bar.x + 1,
            bar.y + 1,
            done,
            bar.h - 2,
            255,
            215,
            0,
            255,
            true,
        );
    }

    let (r, g, b) = if room.notice_is_error {
        (255, 140, 140)
    } else {
        (255, 255, 180)
    };
    renderer.draw_text(&room.notice, ROOM_LEFT, 538, r, g, b, 1, false);
    let keys = if has_keys {
        "Up/Down  Left/Right  Attack  Esc"
    } else {
        "Tap to choose, slide to change"
    };
    let keys_x = ROOM_RIGHT - 8 * keys.len() as i32;
    renderer.draw_text(keys, keys_x, 538, 140, 160, 200, 1, false);
}

fn draw_centered(renderer: &mut Lf2Renderer, text: &str, area: Rect, [r, g, b]: [u8; 3]) {
    let x = area.x + (area.w - 8 * text.len() as i32) / 2;
    renderer.draw_text(text, x, area.y + 5, r, g, b, 1, false);
}

/// Somebody in a room. `cursor` is the row that the player of this seat is on.
fn render_room_seat(
    renderer: &mut Lf2Renderer,
    vfs: &MemoryVfs,
    roster: &[RosterEntry],
    place: usize,
    seat: &RoomSeat,
    cursor: Option<&RoomRow>,
) {
    const FACE: i32 = 120;
    const TAG_H: i32 = 14;
    let (x, y) = room_seat_pos(place);
    let team = team_color(seat.team);
    let computer = seat.state == RoomSeatState::Computer;

    // The picture has no transparent parts.
    let known = roster.iter().find(|entry| entry.id == seat.fighter);
    let face = known.and_then(|entry| renderer.load_texture(vfs, &entry.head_f, false));
    let face = face.or_else(|| renderer.load_texture(vfs, "data/ui/RFACE.bmp", false));
    if let Some(face) = face {
        renderer.draw_sprite(face, None, x, y, false, 255);
    }
    let offline = seat.state == RoomSeatState::Offline;
    if offline {
        renderer.draw_rect(x, y, FACE, FACE, 0, 0, 0, 150, true);
    }

    // Who it is on the upper edge of the picture, and on the lower one whether the match can begin.
    let mut tag = if computer {
        "AI".to_string()
    } else {
        format!("P{}", place + 1)
    };
    for (holds, note) in [(seat.is_host, " HOST"), (seat.is_mine, " YOU")] {
        if holds {
            tag.push_str(note);
        }
    }
    let tag_w = 8 * tag.len() as i32 + 8;
    renderer.draw_rect(x, y, tag_w, TAG_H, 0, 0, 0, 190, true);
    let [r, g, b] = if seat.is_mine {
        [255, 255, 180]
    } else {
        [255; 3]
    };
    renderer.draw_text(&tag, x + 5, y + 4, r, g, b, 1, false);
    let state = match seat.state {
        RoomSeatState::Ready => Some(("READY", [96, 255, 120])),
        RoomSeatState::NotReady => Some(("NOT READY", [200, 200, 200])),
        RoomSeatState::Fetching => Some(("GETTING FILES", [255, 220, 120])),
        RoomSeatState::Offline => Some(("OFFLINE", [255, 140, 140])),
        RoomSeatState::Computer => None,
    };
    if let Some((text, color)) = state {
        let strip = Rect::new(x, y + FACE - TAG_H - 2, FACE, TAG_H + 2);
        renderer.draw_rect(strip.x, strip.y, strip.w, strip.h, 0, 0, 0, 190, true);
        draw_centered(renderer, text, strip, color);
    }
    // Like the tag of the seat, in the other corners. Both just fit next to each other.
    let mut low_tag = |text: &str, is_right: bool, [r, g, b]: [u8; 3]| {
        let w = 8 * text.len() as i32 + 8;
        let left = if is_right { x + FACE - w } else { x };
        let top = y + FACE - 2 * TAG_H - 2;
        renderer.draw_rect(left, top, w, TAG_H, 0, 0, 0, 190, true);
        renderer.draw_text(text, left + 5, top + 4, r, g, b, 1, false);
    };
    if let Some(ms) = seat.round_trip_ms {
        low_tag(&format!("{ms} ms"), true, [180, 200, 235]);
    }
    if let Some((text, color)) = seat.way.map(SeatWay::label) {
        low_tag(text, false, color);
    }
    let [r, g, b] = team;
    for edge in 0..2 {
        let size = FACE + 2 * edge;
        renderer.draw_rect(x - edge, y - edge, size, size, r, g, b, 255, false);
    }

    let name_color = match (computer, seat.is_mine) {
        (true, _) => [0xff, 0x9b, 0x9b],
        (_, true) => [255, 255, 180],
        _ => [255; 3],
    };
    draw_centered(renderer, &seat.name, room_seat_line(place, 0), name_color);
    let lines = [
        (RoomItem::Fighter, &seat.fighter_name, name_color),
        (RoomItem::Team, &seat.team_name, team),
    ];
    for (line, (item, text, color)) in (1..).zip(lines) {
        let area = room_seat_line(place, line);
        let chosen = cursor.filter(|row| row.item == item);
        if chosen.is_some() {
            draw_room_cursor(renderer, area);
        }
        draw_centered(renderer, text, area, color);
        if chosen.is_some_and(|row| row.adjustable) {
            let [r, g, b] = color;
            renderer.draw_text("<", area.x + 3, area.y + 5, r, g, b, 1, false);
            renderer.draw_text(">", area.x + area.w - 11, area.y + 5, r, g, b, 1, false);
        }
    }
}

/// Renders `SceneId::ReplayBrowser` (`app.cpp::render_replay_browser`).
pub fn render_replay_browser(renderer: &mut Lf2Renderer, replay_browser: &ReplayBrowserScene) {
    renderer.draw_rect(0, 0, WINDOW_WIDTH, WINDOW_HEIGHT, 18, 37, 101, 255, true);
    renderer.draw_rect(120, 60, 554, 420, 12, 24, 64, 235, true);
    renderer.draw_rect(120, 60, 554, 420, 150, 190, 255, 255, false);
    renderer.draw_text(
        "PLAYBACK RECORDING BROWSER",
        265,
        82,
        255,
        220,
        120,
        1,
        true,
    );

    if replay_browser.files.is_empty() {
        renderer.draw_text(
            &format!("No .lfr recordings found in {}", replay_browser.replay_dir),
            205,
            240,
            200,
            220,
            255,
            1,
            true,
        );
    } else {
        for (i, name) in replay_browser.files.iter().take(10).enumerate() {
            let ry = 120 + (i as i32) * 34;
            let sel = replay_browser.cursor == i as i32;
            renderer.draw_rect(
                140,
                ry,
                514,
                28,
                if sel { 45 } else { 24 },
                if sel { 75 } else { 42 },
                if sel { 165 } else { 90 },
                220,
                true,
            );
            if sel {
                renderer.draw_rect(140, ry, 514, 28, 255, 215, 0, 255, false);
            }
            renderer.draw_text(
                name,
                154,
                ry + 10,
                if sel { 255 } else { 200 },
                if sel { 255 } else { 220 },
                if sel { 180 } else { 255 },
                1,
                true,
            );
        }
    }

    renderer.draw_text(
        "Enter / Click to play   ESC to go back",
        230,
        452,
        180,
        210,
        240,
        1,
        true,
    );
}

/// Renders the bottom-left F11/F12 volume OSD bar & `.lfr` recording status notification
/// (`app.cpp::render_recording_notify`, `0x004028A0`).
///
/// Returns `Some((text, fg_bgr))` when an OSD message was drawn.
pub fn render_volume_and_notify_osd(
    renderer: &mut Lf2Renderer,
    input: &InputState,
    recording: &RecordingNotifyState,
) -> Option<(String, u32)> {
    if recording.kind == RecordingNotifyKind::Idle {
        if input.volume_display_timer >= 1 {
            let pct = (input.volume_level / 10).clamp(0, 100);
            let text = format!("Volume: {pct}");
            let bgr = 0x0000_FF00;
            renderer.draw_text_opaque(&text, 3, 0x213, 0, bgr, 1);
            // Compact visual volume bar beside the green Volume text
            let bar_x = 3 + (text.len() as i32) * 8 + 8;
            let fill_w = (pct * 78) / 100;
            renderer.draw_rect(bar_x, 0x213, 80, 8, 12, 24, 18, 220, true);
            renderer.draw_rect(bar_x, 0x213, 80, 8, 0, 210, 0, 255, false);
            if fill_w > 0 {
                renderer.draw_rect(bar_x + 1, 0x214, fill_w, 6, 0, 255, 0, 255, true);
            }
            return Some((text, bgr));
        }
        return None;
    }

    let (text, bgr) = match recording.kind {
        RecordingNotifyKind::Idle => return None,
        RecordingNotifyKind::Started => (
            format!("Start recording '{}'...", recording.filename),
            0x00FF_7800,
        ),
        RecordingNotifyKind::Saved => (
            format!("Recording file '{}' saved!", recording.filename),
            0x0000_FF00,
        ),
        RecordingNotifyKind::Canceled => ("Recording canceled!".to_string(), 0x0000_00FF),
    };
    renderer.draw_text_opaque(&text, 3, 0x213, 0, bgr, 1);
    Some((text, bgr))
}

/// Draws the software menu cursor (`LF2_CURSOR.bmp`) clamped to `(0x307, 0x217)` on non-battle
/// interactive scenes.
pub fn render_menu_cursor(
    renderer: &mut Lf2Renderer,
    vfs: &MemoryVfs,
    scene: SceneId,
    mouse_x: i32,
    mouse_y: i32,
) {
    if !scene.shows_cursor() {
        return;
    }
    if let Some(cursor_tex) = renderer.load_texture(vfs, "LF2_CURSOR.bmp", true) {
        let cx = mouse_x.min(0x307);
        let cy = (mouse_y + 2).min(0x217);
        renderer.draw_sprite(cursor_tex, None, cx, cy, false, 255);
    }
}

/// Dispatches all 9 non-battle scenes + volume/recording OSD + software cursor onto `renderer`.
///
/// Returns `true` if a non-battle scene was rendered, or `false` if `router.scene == SceneId::Battle`.
pub fn render_non_battle_scene(
    router: &MenuRouter,
    renderer: &mut Lf2Renderer,
    ctx: &MenuRenderContext<'_>,
) -> bool {
    if router.scene == SceneId::Battle {
        return false;
    }

    renderer.begin_frame();
    match router.scene {
        SceneId::Title => render_title(renderer, ctx.vfs, router.edition, &router.title),
        SceneId::ModeSelect => render_mode_select(
            renderer,
            ctx.vfs,
            router.edition,
            router.title.menu_bg_idx,
            &router.mode_select,
        ),
        SceneId::CharSelect => {
            let char_select = &router.char_select;
            render_char_select(
                renderer,
                ctx.vfs,
                char_select,
                &router.control_cfg,
                ctx.roster,
                ctx.backgrounds,
                ctx.frame_counter,
            );
            if char_select.phase == CharSelectPhase::MatchOptions {
                let stage = char_select.selected_mode == GameMode::Stage;
                render_music_choice(renderer, ctx.music, stage);
                if char_select.has_hp_row() {
                    render_hp_option(renderer, ctx.vfs, char_select, router.edition);
                }
            }
        }
        SceneId::Loading => render_loading(
            renderer,
            ctx.vfs,
            ctx.loading,
            i32::from(router.input.mouse_x),
            i32::from(router.input.mouse_y),
        ),
        SceneId::Options => render_options(renderer, ctx.vfs, &router.options, router.edition),
        SceneId::Tournament => render_tournament(
            renderer,
            ctx.vfs,
            &router.tournament,
            ctx.championship,
            ctx.roster,
        ),
        SceneId::BattleSetup => {
            render_battle_setup(renderer, ctx, &router.battle_setup, &router.char_select);
            if router.char_select.phase == CharSelectPhase::MatchOptions {
                render_music_choice(renderer, ctx.music, false);
            }
        }
        SceneId::NetLobby => {
            let edition = router.edition();
            let has_keys = !router.input.devices.is_touching;
            let lobby = &router.net_lobby;
            render_net_lobby(renderer, ctx.vfs, lobby, ctx.roster, edition, has_keys);
        }
        SceneId::ReplayBrowser => render_replay_browser(renderer, &router.replay_browser),
        SceneId::Battle => unreachable!(),
    }

    render_volume_and_notify_osd(renderer, &router.input, ctx.recording);
    // A finger hides what it points to, and there is nothing to see once it is gone.
    if !router.input.devices.is_touching {
        render_menu_cursor(
            renderer,
            ctx.vfs,
            router.scene,
            i32::from(router.input.mouse_x),
            i32::from(router.input.mouse_y),
        );
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scenes::default_fallback_roster;
    use lf2_core::VirtualKey;
    use lf2_gameplay::WorldState;
    use lf2_render::{encode_bmp_24bpp_dims, RenderCommand, Software794x550Renderer};

    fn make_bmp(w: u32, h: u32, colour: impl Fn(u32, u32) -> (u8, u8, u8)) -> Vec<u8> {
        let pixels = (0..h).flat_map(|y| (0..w).map(move |x| (x, y)));
        let rgba: Vec<u8> = pixels
            .flat_map(|(x, y)| {
                let (r, g, b) = colour(x, y);
                [r, g, b, 255]
            })
            .collect();
        encode_bmp_24bpp_dims(w, h, &rgba).unwrap()
    }

    fn make_solid_bmp(w: u32, h: u32, r: u8, g: u8, b: u8) -> Vec<u8> {
        make_bmp(w, h, |_, _| (r, g, b))
    }

    #[test]
    fn renders_kate_slogan_vs_vanilla_menuback_title_accurately() {
        let mut vfs = MemoryVfs::new();
        // Yellow balloons with the red divider of the real file between them.
        let slogan = make_bmp(597, 132, |x, _| match x {
            298 => (255, 0, 0),
            _ => (240, 200, 40),
        });
        vfs.write_file("data/ui/SLOGAN.bmp", slogan);
        // The wallpapers are black where the picture ends.
        let wallpaper = make_bmp(794, 550, |x, _| match x {
            0..400 => (30, 80, 140),
            _ => (0, 0, 0),
        });
        vfs.write_file("data/ui/MENU_BACK1.bmp", wallpaper);

        let roster = default_fallback_roster();
        let loading = LoadingRenderState::new();
        let recording = RecordingNotifyState::new();
        let championship = TournamentManager::new();
        let mut renderer = Lf2Renderer::new();
        let mut sw = Software794x550Renderer::new();

        // Kate title: deep-navy RGB(16, 32, 96) + SLOGAN.bmp centered at (98, 340)
        let router_kate = MenuRouter::new(Edition::Kate1, true);
        let ctx = MenuRenderContext {
            vfs: &vfs,
            roster: &roster,
            backgrounds: &[],
            frame_counter: 0,
            loading: &loading,
            recording: &recording,
            music: 0,
            championship: &championship,
        };
        assert!(render_non_battle_scene(&router_kate, &mut renderer, &ctx));
        renderer.render_to_software(&mut sw);
        assert_eq!(sw.sample_rgb24(5, 5), 0x10_2060); // deep navy RGB(16,32,96)
        assert_eq!(sw.sample_rgb24(200, 360), 0xF0_C828); // SLOGAN.bmp yellow strip
        assert_eq!(sw.sample_rgb24(395, 360), 0xF0_C828);
        assert_eq!(sw.sample_rgb24(396, 360), 0x10_2060); // not the divider
        assert_eq!(sw.sample_rgb24(397, 360), 0xF0_C828);

        // Vanilla has MENU_BACK1.bmp instead of SLOGAN.bmp, see-through where it is black.
        let mut router_vanilla = MenuRouter::new(Edition::Vanilla, true);
        for scene in [SceneId::Title, SceneId::ModeSelect] {
            router_vanilla.scene = scene;
            assert!(render_non_battle_scene(
                &router_vanilla,
                &mut renderer,
                &ctx
            ));
            renderer.render_to_software(&mut sw);
            assert_eq!(sw.sample_rgb24(5, 5), 0x1E_508C); // MENU_BACK1 RGB(30,80,140)
            assert_eq!(sw.sample_rgb24(780, 5), 0x12_2565); // RGB(18,37,101) below it
        }
    }

    #[test]
    fn the_version_notes_fit_their_panel_in_every_edition() {
        for edition in [
            Edition::Vanilla,
            Edition::Kate1,
            Edition::Kate2,
            Edition::Kate3,
            Edition::Ntsd,
        ] {
            let mut renderer = Lf2Renderer::new();
            let mut title = TitleScene::new();
            let commands = |renderer: &mut Lf2Renderer, title: &TitleScene| {
                renderer.begin_frame();
                render_title(renderer, &MemoryVfs::new(), edition, title);
                renderer.commands().to_vec()
            };
            let closed = commands(&mut renderer, &title);
            title.about_open = true;
            let open = commands(&mut renderer, &title);
            let panel = &open[closed.len()..];
            let mut texts = 0;
            for command in panel {
                if let RenderCommand::DrawText { text, x, y, .. } = command {
                    texts += 1;
                    assert!(text.is_ascii(), "{text}");
                    assert!(
                        *x >= 0 && x + text.len() as i32 * 8 <= WINDOW_WIDTH,
                        "{text}"
                    );
                    assert!((0..WINDOW_HEIGHT - 8).contains(y), "{text}");
                }
            }
            let lines = about_lines(edition).iter().filter(|line| !line.is_empty());
            assert_eq!(texts, lines.count() + 1);
        }
    }

    /// Everything a page draws, with the pictures all being 200x200 pixels.
    fn drawn(draw: impl FnOnce(&mut Lf2Renderer, &MemoryVfs)) -> (Lf2Renderer, MemoryVfs) {
        let mut vfs = MemoryVfs::new();
        let names = [
            "CM3",
            "CMA",
            "CMA2",
            "CHARMENU",
            "RFACE",
            "MENU_CLIP3",
            "head",
            "small",
        ];
        for name in names {
            let path = format!("data/ui/{name}.bmp");
            vfs.write_file(&path, make_solid_bmp(200, 200, 90, 90, 90));
        }
        let mut renderer = Lf2Renderer::new();
        renderer.begin_frame();
        draw(&mut renderer, &vfs);
        (renderer, vfs)
    }

    /// Where a picture is drawn.
    fn places((renderer, vfs): &(Lf2Renderer, MemoryVfs), picture: &str) -> Vec<(i32, i32)> {
        let path = format!("data/ui/{picture}.bmp");
        let wanted = renderer.get_texture(vfs, &path);
        let place = |command: &RenderCommand| match *command {
            RenderCommand::BlitSprite {
                texture,
                dst_x,
                dst_y,
                ..
            } if Some(texture) == wanted => Some((dst_x, dst_y)),
            _ => None,
        };
        renderer.commands().iter().filter_map(place).collect()
    }

    fn roster_with_faces() -> Vec<RosterEntry> {
        let mut roster = default_fallback_roster();
        for entry in &mut roster {
            entry.head_f = "data/ui/head.bmp".into();
            entry.head_s = "data/ui/small.bmp".into();
        }
        roster
    }

    /// The character selection of `mode` after the first player pressed these keys.
    fn selection(mode: GameMode, keys: &[u8]) -> CharSelectScene {
        let mut router = MenuRouter::new(Edition::Vanilla, true);
        router.apply_p1_key_preset(0, None);
        router.char_select.selected_mode = mode;
        router.change_scene(SceneId::CharSelect, None);
        let (roster, mut world) = (roster_with_faces(), WorldState::new(Edition::Vanilla));
        for &vk in keys {
            router.on_key_down(vk, false, false);
            router.on_key_up(vk);
            router.tick_menu(&roster, &[], &mut world, None);
        }
        router.char_select
    }

    fn draw_selection(scene: &CharSelectScene) -> (Lf2Renderer, MemoryVfs) {
        let (config, roster) = (ControlConfig::default(), roster_with_faces());
        drawn(|r, vfs| render_char_select(r, vfs, scene, &config, &roster, &[], 0))
    }

    /// Texts with their places and colors, from one place on the screen on.
    fn texts((renderer, _): &(Lf2Renderer, MemoryVfs)) -> Vec<(&str, i32, i32, u32)> {
        let commands = renderer.commands().iter();
        let texts = commands.filter_map(|command| match command {
            RenderCommand::DrawText {
                text, x, y, rgba, ..
            } => Some((text.as_str(), *x, *y, *rgba)),
            _ => None,
        });
        texts.collect()
    }

    #[test]
    fn the_countdown_is_on_the_empty_places_only() {
        let cards = |slots: std::ops::Range<usize>, dx, dy| {
            let place = |slot| {
                let (x, y) = CharSelectScene::card_pos(slot);
                (x + dx, y + dy)
            };
            slots.map(place).collect::<Vec<_>>()
        };
        // Joins and confirms the first fighter and a team, then hurries twice.
        let counting = draw_selection(&selection(GameMode::Vs, b"JDJJKK"));
        assert_eq!(places(&counting, "head"), cards(0..1, 0, 0));
        assert_eq!(places(&counting, "CM3"), cards(1..8, 34, 31));
        assert_eq!(places(&counting, "CMA"), []);

        let choosing = draw_selection(&selection(GameMode::Vs, b"JDJ"));
        assert_eq!(places(&choosing, "CM3"), []);
        assert_eq!(places(&choosing, "CMA"), cards(1..8, 0, 26));
    }

    #[test]
    fn seats_show_what_is_chosen_and_what_comes_next() {
        const WHITE: u32 = 0xffff_ffff;
        let rgba = |r, g, b| u32::from_le_bytes([r, g, b, 0xff]);
        // How the thing that is being chosen looks in the first tick.
        let blinking = rgba(0x19, 0x46, 0xff);
        let computer = rgba(0xff, 0x9b, 0x9b);
        let name = ControlConfig::default().players[0].name.clone();

        let first = |keys| {
            let picture = draw_selection(&selection(GameMode::Vs, keys));
            let seat = texts(&picture).into_iter().filter(|t| t.1 < 0x12a);
            let seat = seat.filter(|t| t.2 < 0x120);
            seat.map(|(text, x, y, color)| (text.to_string(), x, y, color))
                .collect::<Vec<_>>()
        };
        let player = (name, 0xb1, 0xdb + 4, WHITE);
        assert_eq!(
            first(b"".as_slice()),
            [("   Join?".into(), 0xb1, 0xdb + 4, blinking)]
        );
        assert_eq!(
            first(b"J"),
            [player.clone(), (" Random".into(), 0xb1, 0xf1 + 4, blinking)]
        );
        assert_eq!(
            first(b"JJ"),
            [
                player.clone(),
                (" Random".into(), 0xb1, 0xf1 + 4, WHITE),
                ("Independent".into(), 0xa7, 0x107 + 4, blinking)
            ]
        );
        assert_eq!(
            first(b"JJDJ"),
            [
                player,
                (" Random".into(), 0xb1, 0xf1 + 4, WHITE),
                ("Team 1".into(), 0xbb, 0x107 + 4, WHITE)
            ]
        );

        // Two computers, and the players choose for the first.
        let asked = selection(GameMode::Vs, b"JJDJKKKKKDJ");
        assert_eq!(asked.phase, CharSelectPhase::Computers);
        let picture = draw_selection(&asked);
        let others = texts(&picture).into_iter().skip(3).take(4);
        assert_eq!(
            others.collect::<Vec<_>>(),
            [
                ("Computer", 0xb1 + 0x99, 0xdb + 4, computer),
                (" Random", 0xb1 + 0x99, 0xf1 + 4, blinking),
                ("Computer", 0xb1 + 2 * 0x99, 0xdb + 4, computer),
                ("     ----", 0xb1 + 3 * 0x99, 0xdb + 4, WHITE),
            ]
        );
    }

    /// A full room, as the host or as a guest sees it. The last two seats are computers.
    fn full_room(host: bool, cursor: RoomItem) -> RoomView {
        let seat = |place: usize| RoomSeat {
            name: "ABCDEFGHIJKLMNOP".into(),
            fighter: 1,
            fighter_name: "Twelve chars".into(),
            team: 1 + place as u8 % 4,
            team_name: "Yellow team".into(),
            state: match place {
                0 => RoomSeatState::Ready,
                1 => RoomSeatState::NotReady,
                2 => RoomSeatState::Offline,
                6.. => RoomSeatState::Computer,
                _ => RoomSeatState::Ready,
            },
            round_trip_ms: (place < 6).then_some(9999),
            way: match place {
                1 | 3 => Some(SeatWay::Direct),
                2 => Some(SeatWay::Relay),
                _ => None,
            },
            is_host: place == 0,
            is_mine: place == usize::from(!host),
        };
        let row = |item, label: &str, value: &str, adjustable, open: bool| RoomRow {
            item,
            label: label.into(),
            value: value.into(),
            adjustable,
            locked: !open,
        };
        let rows = vec![
            row(RoomItem::Fighter, "Fighter", "Twelve chars", true, true),
            row(RoomItem::Team, "Team", "Yellow team", true, true),
            row(RoomItem::Ready, "Ready", "Yes", false, true),
            row(RoomItem::Start, "Start the match", "", false, host),
            row(RoomItem::Leave, "Leave the room", "", false, true),
            row(RoomItem::Computers, "Computers", "6", true, host),
            row(RoomItem::Mode, "Mode", "Survival", true, host),
            row(RoomItem::Map, "Map", &"m".repeat(24), true, host),
            row(
                RoomItem::Delay,
                "Input delay",
                "Auto (8 frames)",
                true,
                host,
            ),
            row(
                RoomItem::Sync,
                "Sync (同步方式)",
                "Rollback (回滾)",
                true,
                host,
            ),
            row(RoomItem::Difficulty, "Difficulty", "Difficult", true, host),
            row(RoomItem::Hp, "Starting HP", "5000", true, host),
            row(RoomItem::Guests, "Guests (客方)", "none (無)", true, host),
        ];
        RoomView {
            title: "ROOM 123456".into(),
            detail: "vanilla  1234-1234 ms".into(),
            seats: (0..ROOM_SEATS).map(seat).collect(),
            rows,
            cursor: Some(cursor),
            progress: None,
            // The longest ones there are.
            sync_note: "Lockstep: P2 lacks Rollback".into(),
            notice: "The room service sent a match that cannot be set up.".into(),
            notice_is_error: false,
        }
    }

    fn draw_room(room: RoomView) -> (Lf2Renderer, MemoryVfs) {
        let mut lobby = NetLobbyScene::new();
        lobby.show_room();
        lobby.room = room;
        let roster = roster_with_faces();
        drawn(|r, vfs| render_net_lobby(r, vfs, &lobby, &roster, Edition::Vanilla, true))
    }

    /// The outlines of a color, for example the one of the cursor.
    fn outlines((renderer, _): &(Lf2Renderer, MemoryVfs), [r, g, b]: [u8; 3]) -> Vec<Rect> {
        let wanted = u32::from_le_bytes([r, g, b, 255]);
        let outline = |command: &RenderCommand| match *command {
            RenderCommand::StrokeRect {
                x, y, w, h, rgba, ..
            } if rgba == wanted => Some(Rect::new(x, y, w, h)),
            _ => None,
        };
        renderer.commands().iter().filter_map(outline).collect()
    }

    const CURSOR: [u8; 3] = [255, 215, 0];

    #[test]
    fn a_room_shows_everybody_like_the_character_selection() {
        let mut room = full_room(true, RoomItem::Fighter);
        room.seats.truncate(3);
        // Data of another edition: there is a question mark rather than nothing.
        room.seats[2].fighter = 9999;
        let picture = draw_room(room);
        let place = |seat| {
            let (x, y) = CharSelectScene::card_pos(seat);
            (x, y - ROOM_PAGE_UP)
        };
        assert_eq!(places(&picture, "CHARMENU"), [(40, 33 - ROOM_PAGE_UP)]);
        assert_eq!(places(&picture, "head"), [place(0), place(1)]);
        assert_eq!(places(&picture, "RFACE"), [place(2)]);

        let count = |wanted: &str| {
            let found = texts(&picture);
            found.iter().filter(|text| text.0 == wanted).count()
        };
        for text in ["P1 HOST YOU", "P2", "P3", "READY", "NOT READY", "OFFLINE"] {
            assert_eq!(count(text), 1, "{text}");
        }
        assert_eq!(count("9999 ms"), 3, "how good the line of each player is");
        assert_eq!([count("DIRECT"), count("RELAY")], [1, 1]);
        assert_eq!(count("Open"), 5);

        // The frame of a picture has the color of the team.
        for seat in 0..3 {
            let (x, y) = place(seat);
            let frame = Rect::new(x, y, 120, 120);
            assert!(outlines(&picture, team_color(1 + seat as u8)).contains(&frame));
        }
    }

    #[test]
    fn the_cursor_of_a_room_is_on_the_own_seat_or_on_a_rule() {
        let area = |host, item| {
            let rows = full_room(host, item).rows;
            let found = room_rule_areas(&rows).find(|(row, _)| row.item == item);
            found.expect("a place for the row").1
        };
        for (host, seat) in [(true, 0), (false, 1)] {
            for (item, line) in [(RoomItem::Fighter, 1), (RoomItem::Team, 2)] {
                let picture = draw_room(full_room(host, item));
                assert_eq!(outlines(&picture, CURSOR), [room_seat_line(seat, line)]);
                let arrows = texts(&picture).into_iter().filter(|text| text.0 == "<");
                assert_eq!(arrows.count(), 1);
            }
            let picture = draw_room(full_room(host, RoomItem::Leave));
            assert_eq!(outlines(&picture, CURSOR), [area(host, RoomItem::Leave)]);

            // Only the host sees arrows on the rules, and can go there.
            let picture = draw_room(full_room(host, RoomItem::Mode));
            let cursor = if host {
                area(host, RoomItem::Mode)
            } else {
                room_seat_line(1, 1)
            };
            assert_eq!(outlines(&picture, CURSOR), [cursor]);
            let mode = if host {
                "Mode: < Survival >"
            } else {
                "Mode: Survival"
            };
            assert!(texts(&picture).iter().any(|text| text.0 == mode));
        }
    }

    #[test]
    fn nothing_in_a_full_room_covers_anything_else() {
        let picture = draw_room(full_room(true, RoomItem::Fighter));
        let boxes: Vec<_> = texts(&picture)
            .into_iter()
            .map(|(text, x, y, _)| (text, Rect::new(x, y, text.len() as i32 * 8, 10)))
            .collect();
        for (i, (text, a)) in boxes.iter().enumerate() {
            assert!(a.x >= 0 && a.x + a.w <= WINDOW_WIDTH, "{text}");
            assert!(a.y >= 0 && a.y + a.h <= WINDOW_HEIGHT, "{text}");
            for (other, b) in &boxes[i + 1..] {
                let apart =
                    a.x + a.w <= b.x || b.x + b.w <= a.x || a.y + a.h <= b.y || b.y + b.h <= a.y;
                assert!(apart, "{text} and {other}");
            }
        }
        // Below the page, each rule stays in the field that the cursor marks.
        let rows = full_room(true, RoomItem::Fighter).rows;
        let placed = room_rule_areas(&rows).count();
        assert_eq!(placed, rows.len() - 2, "all but the two of the own seat");
        for (row, area) in room_rule_areas(&rows) {
            // Some labels end in Chinese.
            let label = row.label.split(|c: char| !c.is_ascii()).next().unwrap();
            let text = boxes.iter().find(|(text, _)| text.starts_with(label));
            let (text, at) = text.unwrap();
            assert!(at.x >= area.x && at.x + at.w <= area.x + area.w, "{text}");
            assert!(at.y >= area.y && at.y + 8 <= area.y + area.h, "{text}");
            let whole = format!("{}: < {} >", row.label, row.value);
            assert!(!row.adjustable || 8 + room_text_width(&whole) <= area.w);
        }

        // What there is to say about that choice is on the same line. There is no room for more.
        let area = |item| {
            let mut areas = room_rule_areas(&rows);
            areas.find(|(row, _)| row.item == item).unwrap().1
        };
        let note = boxes.iter().find(|(text, _)| text.starts_with("Lockstep"));
        let note = &note.unwrap().1;
        assert_eq!(note.y, area(RoomItem::Sync).y + 3);
        assert_eq!(note.x, area(RoomItem::Difficulty).x + 8);
        assert!(8 + note.w <= area(RoomItem::Difficulty).w);
        let areas: Vec<_> = room_rule_areas(&rows).map(|(_, area)| area).collect();
        for (i, area) in areas.iter().enumerate() {
            assert!(!areas[..i].contains(area), "{area:?} is taken");
        }
    }

    /// Files for the room are on their way.
    #[test]
    fn a_room_shows_how_far_its_files_are() {
        let row = |item, label: &str, value: &str| RoomRow {
            item,
            label: label.into(),
            value: value.into(),
            adjustable: false,
            locked: !matches!(item, RoomItem::Fetch | RoomItem::Leave),
        };
        let mut room = full_room(false, RoomItem::Fighter);
        room.sync_note.clear();
        room.rows = vec![
            row(RoomItem::Fetch, "Get files (取得檔案)", ""),
            row(RoomItem::Leave, "Leave the room", ""),
            row(RoomItem::Missing, "Missing (缺少)", "ver3, ntsd fighters"),
            row(RoomItem::Progress, "Progress (進度)", "12.3 of 47.1 MB"),
            row(RoomItem::TimeLeft, "Time left (剩餘時間)", "about 3 min"),
        ];
        let places: Vec<Rect> = room_rule_areas(&room.rows).map(|(_, area)| area).collect();
        assert_eq!(places.len(), room.rows.len());
        for (row, area) in room.rows.iter().zip(&places) {
            let text = format!("{}: {}", row.label, row.value);
            assert!(8 + room_text_width(&text) <= area.w, "{text}");
        }
        // The cursor was on a row that is gone.
        assert_eq!(room.cursor_row().unwrap().item, RoomItem::Fetch);

        let golden = u32::from_le_bytes([255, 215, 0, 255]);
        let bar = |progress| {
            let mut room = room.clone();
            room.progress = progress;
            let (renderer, _) = draw_room(room);
            let filled = |command: &RenderCommand| match *command {
                RenderCommand::FillRect {
                    x, y, w, h, rgba, ..
                } if rgba == golden => Some(Rect::new(x, y, w, h)),
                _ => None,
            };
            let filled: Vec<Rect> = renderer.commands().iter().filter_map(filled).collect();
            filled.first().cloned()
        };
        assert_eq!(bar(None), None);
        let (half, whole) = (bar(Some(500)).unwrap(), bar(Some(1000)).unwrap());
        assert_eq!((half.x, half.y, half.w), (whole.x, whole.y, whole.w / 2));
        for place in places {
            let below = whole.y >= place.y + place.h - 1;
            assert!(below || whole.x >= place.x + place.w, "{place:?}");
        }
        assert!(whole.y + whole.h < 538, "the line with the notice");
    }

    #[test]
    fn a_room_names_rollback_in_both_languages() {
        // Dots are drawn as short bars in the color of the row.
        let bars = |(renderer, _): &(Lf2Renderer, MemoryVfs)| {
            let bar = |command: &RenderCommand| match *command {
                RenderCommand::FillRect { x, y, h: 1, .. } if y > 480 => Some((x, y)),
                _ => None,
            };
            let found = renderer.commands().iter().filter_map(bar);
            found.collect::<Vec<_>>()
        };
        let mut room = full_room(true, RoomItem::Fighter);
        let picture = draw_room(room.clone());
        let (_, area) = room_rule_areas(&room.rows)
            .find(|(row, _)| row.item == RoomItem::Sync)
            .unwrap();
        // The line next to it is about the guests, in both languages as well.
        let mut dots = bars(&picture);
        dots.retain(|&(_, y)| y > area.y && y < area.y + area.h);
        // `Sync (`, four characters, `): < Rollback (`, two characters.
        let words = [(6 * 8, 4 * 12), (21 * 8 + 4 * 12, 2 * 12)];
        for (from, w) in words.map(|(from, w)| (area.x + 8 + from, w)) {
            let within = |x: i32| (from..from + w).contains(&x);
            assert!(dots.iter().any(|&(x, _)| within(x)), "nothing at {from}");
            for (text, x, y, _) in texts(&picture) {
                let apart = x + 8 * text.len() as i32 <= from || x >= from + w;
                assert!(apart || y != area.y + 3, "{text} covers the characters");
            }
        }
        // Without the Chinese words, as in NTSD, it is a line like the others.
        for row in &mut room.rows {
            for text in [&mut row.label, &mut row.value] {
                if !text.is_ascii() {
                    text.truncate(text.find(" (").unwrap());
                }
            }
        }
        let picture = draw_room(room);
        assert_eq!(bars(&picture), []);
        assert!(texts(&picture)
            .iter()
            .any(|text| text.0 == "Sync: < Rollback >"));
    }

    #[test]
    fn whoever_types_the_number_of_a_room_can_do_without_direct_ways() {
        let mut lobby = NetLobbyScene::new();
        lobby.state = NetLobbyState::RoomCodeInput;
        let roster = roster_with_faces();
        for (direct, edition, words) in [
            (
                true,
                Edition::Kate1,
                ["Direct (", "): < On (", ") >"].as_slice(),
            ),
            (false, Edition::Vanilla, &["Direct (", "): < Off (", ") >"]),
            (true, Edition::Ntsd, &["Direct: < On >"]),
            (false, Edition::Ntsd, &["Direct: < Off >"]),
        ] {
            lobby.direct = direct;
            let picture = drawn(|r, vfs| render_net_lobby(r, vfs, &lobby, &roster, edition, true));
            let found = texts(&picture);
            let is_choice = |y: i32| (280..300).contains(&y);
            let choice = found.iter().filter(|text| is_choice(text.2));
            assert_eq!(choice.map(|text| text.0).collect::<Vec<_>>(), words);
            // Everything is in the panel, and each line has its own place. The keys are below.
            let keys = lobby.input_spots();
            let top = keys
                .iter()
                .map(|(_, area)| area.y)
                .filter(|y| *y > 300)
                .min();
            let (keys, found): (Vec<_>, Vec<_>) =
                found.into_iter().partition(|text| text.2 >= top.unwrap());
            assert_eq!(keys.len(), 10 + 3);
            for (i, (text, x, y, _)) in found.iter().enumerate() {
                let right = x + 8 * text.len() as i32;
                assert!(*x >= 220 && right <= 624 && *y > 30, "{text}");
                let mut others = found[..i].iter();
                assert!(others.all(|other| other.2 == *y || (other.2 - y).abs() > 10));
            }
        }
    }

    #[test]
    fn smooth_motion_has_its_own_line_below_the_controls() {
        let page = |interpolation: Option<bool>, edition: Edition| {
            let mut options = OptionsUi::new();
            options.interpolation = interpolation;
            drawn(|r, vfs| render_options(r, vfs, &options, edition))
        };
        let above = |text: &&(&str, i32, i32, u32)| text.2 < INTERPOLATION_BOX.y;
        for (on, edition, words) in [
            (
                true,
                Edition::Kate1,
                ["Smooth motion (", "): < On (", ") >"].as_slice(),
            ),
            (
                false,
                Edition::Vanilla,
                &["Smooth motion (", "): < Off (", ") >"],
            ),
            (true, Edition::Ntsd, &["Smooth motion: < On >"]),
            (false, Edition::Ntsd, &["Smooth motion: < Off >"]),
        ] {
            let (picture, plain) = (page(Some(on), edition), page(None, edition));
            let found = texts(&picture);
            let choice = found
                .iter()
                .filter(|text| INTERPOLATION_BOX.contains(text.1, text.2));
            assert_eq!(choice.map(|text| text.0).collect::<Vec<_>>(), words);
            // The rest of the page is as it is without the line, except for the hint that makes room.
            assert!(found
                .iter()
                .filter(above)
                .eq(texts(&plain).iter().filter(above)));
            let panel = picture
                .0
                .commands()
                .iter()
                .find_map(|command| match command {
                    RenderCommand::FillRect { x: 40, y, h, .. } => Some(y + h),
                    _ => None,
                });
            let bottom = panel.expect("the panel");
            for (text, x, y, _) in found.iter().filter(|text| !above(text)) {
                let right = x + 8 * text.len() as i32;
                assert!(right <= 754 && y + 8 < bottom, "{text}");
            }
            let hint = found.last().expect("the hint");
            assert!(hint.0.starts_with("Click") && hint.2 > INTERPOLATION_BOX.y + 26);
            assert!(texts(&plain).iter().all(|text| !text.0.contains("Smooth")));
        }
    }

    #[test]
    fn a_player_sees_what_they_play_with() {
        let mut app = crate::Lf2App::new(Edition::Kate1, false);
        app.connect_pad(5);
        let page = |choose: &[(usize, Device)], edition| {
            let mut options = OptionsUi::new();
            options.devices = app.router.input.devices.clone();
            for &(player, device) in choose {
                device.give_to(&mut options.cfg.players[player]);
            }
            let picture = drawn(|r, vfs| render_options(r, vfs, &options, edition));
            // What the boxes of the devices say, the line below each, and its first key.
            [0, 1, 2, 3].map(|player| {
                let (device, key) = (device_box(player), key_box(player, 0));
                let column = player_column(player);
                let mut found = ["".to_string(), "".to_string(), "".to_string()];
                for (text, x, y, _) in texts(&picture) {
                    let right = x + 8 * text.len() as i32;
                    let line = match y {
                        _ if x < column.x || x >= column.x + column.w => continue,
                        _ if device.contains(x, y) => {
                            assert!(right <= device.x + device.w, "{text}");
                            0
                        }
                        y if y > device.y && y < key.y => 1,
                        y if y < key.y + key.h && x >= key.x => 2,
                        _ => continue,
                    };
                    if y > device.y {
                        found[line] += text;
                    }
                }
                found
            })
        };
        let keyboard = |key: &str| ["<Keyboard ()>".into(), String::new(), key.to_string()];
        let found = page(&[], Edition::Kate1);
        assert_eq!(found[0], ["<Keyboard ()>", "+ Gamepad 1 ()", "Keypad: 8"]);
        assert_eq!(found[1], keyboard("W"));

        let chosen = [(0, Device::Pad(1)), (1, Device::Pad(0)), (3, Device::Touch)];
        let found = page(&chosen, Edition::Kate1);
        assert_eq!(found[0], ["<Gamepad 2 ()>", "NOT PLUGGED IN", "Keypad: 8"]);
        assert_eq!(found[1], ["<Gamepad 1 ()>", "", "D-UP"]);
        assert_eq!(found[3][0], "<Touch ()>");
        let found = page(&chosen, Edition::Ntsd);
        assert_eq!(found[1][0], "<Gamepad 1>");
        assert_eq!(found[2][0], "<Keyboard>");
    }

    #[test]
    fn the_options_light_up_inside_their_panel() {
        for mode in [GameMode::Vs, GameMode::Stage] {
            let mut scene = selection(mode, b"JJJKKKKKJJJ");
            scene.phase = CharSelectPhase::MatchOptions;
            // A versus match has a row more, for which the panel is drawn in pieces: the part
            // above the opening, the strips that fill it, and the part below.
            let grown = if mode == GameMode::Vs { HP_ROW_H } else { 0 };
            let pieces = if mode == GameMode::Vs {
                2 + (HP_ROW_H / OPTIONS_GAP) as usize
            } else {
                1
            };
            for &option in scene.option_rows() {
                scene.option = option;
                let picture = draw_selection(&scene);
                let cells = places(&picture, "MENU_CLIP3");
                let panel = Rect::new(3, 3, OPTIONS_CELL.w, OPTIONS_CELL.h + grown);
                assert_eq!(cells[0], (panel.x, panel.y));
                assert_eq!(cells.last(), Some(&(panel.x, panel.y + panel.h)));
                let row = scene.option_area(option);
                assert!(row.x > panel.x && row.x + row.w < panel.x + panel.w);
                assert!(row.y > panel.y && row.y + row.h <= panel.y + panel.h);
                // The rows that are painted on the sheet light up with a cell of it.
                let lit = chosen_option_cell(option, mode == GameMode::Stage);
                let stage_row = usize::from(mode == GameMode::Stage);
                assert_eq!(
                    cells.len(),
                    pieces + stage_row + usize::from(lit.is_some()) + 1
                );
                let Some(cell) = lit else {
                    assert_eq!(option, MatchOption::Hp);
                    continue;
                };
                assert_eq!(cells[cells.len() - 2], (row.x, row.y));
                assert_eq!((cell.w, cell.h), (row.w, row.h));
            }
            // The rows do not lie on each other, the exit below the one for the health.
            let rows = scene.option_rows().iter();
            let rows: Vec<Rect> = rows.map(|option| scene.option_area(*option)).collect();
            assert!(rows
                .windows(2)
                .all(|pair| pair[0].y + pair[0].h <= pair[1].y));
        }
    }

    #[test]
    fn a_championship_shows_every_champion_and_whole_faces() {
        let roster = roster_with_faces();
        let mut scene = TournamentScene::default();
        let mut world = WorldState::new(Edition::Kate1);
        for (mode, winners) in [(GameMode::OneOnOne, 1), (GameMode::TwoOnTwo, 2)] {
            scene.enter(mode, &roster, "P1", &mut world);
            let mgr = &mut world.tournament_mgr;
            for contestant in &mut mgr.contestants {
                contestant.char_id = roster[1].id as i32;
            }
            let list = drawn(|r, vfs| render_tournament(r, vfs, &scene, mgr, &roster));
            let faces = places(&list, "small");
            assert_eq!(faces.len(), 8);
            for (row, &(_, y)) in faces.iter().enumerate() {
                let top = row_y(row as i32);
                assert!(y > top && y + 45 < top + ROW_H && top + ROW_H <= row_y(row as i32 + 1));
            }

            for contestant in &mut mgr.contestants[..winners] {
                contestant.progress = 7;
            }
            mgr.state = TournamentState::Victory;
            let table = drawn(|r, vfs| render_tournament(r, vfs, &scene, mgr, &roster));
            assert_eq!(places(&table, "small").len(), 8);
            scene.ticks = 21;
            let victory = drawn(|r, vfs| render_tournament(r, vfs, &scene, mgr, &roster));
            assert_eq!(places(&victory, "head").len(), winners);
        }
    }

    #[test]
    fn long_names_stay_on_the_loading_screen() {
        for name in ["  5% a.bmp", " 45% davisxp_powergeyser.bmp"] {
            let mut loading = LoadingRenderState::new();
            loading.set_filename(name);
            let (renderer, _) = drawn(|r, vfs| render_loading(r, vfs, &loading, 0, 0));
            let x = renderer
                .commands()
                .iter()
                .find_map(|command| match command {
                    RenderCommand::DrawText { text, x, .. } if text == name => Some(*x),
                    _ => None,
                });
            let x = x.expect("the name is drawn");
            assert!(
                x <= 0x260 && x + name.len() as i32 * 8 <= WINDOW_WIDTH,
                "{x}"
            );
        }
    }

    #[test]
    fn renders_all_nine_non_battle_scenes_and_osd_without_panics() {
        let mut vfs = MemoryVfs::new();
        vfs.write_file(
            "data/ui/MENU_WAIT.bmp",
            make_solid_bmp(794, 550, 12, 34, 96),
        );
        vfs.write_file(
            "data/ui/LF2_CURSOR.bmp",
            make_solid_bmp(16, 16, 255, 255, 255),
        );
        vfs.write_file(
            "data/ui/LF2_CURSOR2.bmp",
            make_solid_bmp(16, 16, 255, 200, 0),
        );

        let roster = default_fallback_roster();
        let mut loading = LoadingRenderState::new();
        loading.set_filename("data/davis.dat");
        loading.step_pulse();
        let mut recording = RecordingNotifyState::new();
        let mut router = MenuRouter::new(Edition::Kate1, false);
        router.char_select.slots[0].joined = true;
        router.char_select.slots[0].is_ready = true;
        router.battle_setup.enter(Edition::Kate1);
        let mut world = WorldState::new(Edition::Kate1);
        router
            .tournament
            .enter(GameMode::OneOnOne, &roster, "P1", &mut world);
        router
            .replay_browser
            .refresh_from_names(vec!["20261224_010000_vs.lfr".into()]);

        let mut renderer = Lf2Renderer::new();
        let mut sw = Software794x550Renderer::new();

        let non_battle_scenes = [
            SceneId::Title,
            SceneId::ModeSelect,
            SceneId::CharSelect,
            SceneId::Loading,
            SceneId::Options,
            SceneId::Tournament,
            SceneId::BattleSetup,
            SceneId::NetLobby,
            SceneId::ReplayBrowser,
        ];

        for scene in non_battle_scenes {
            router.scene = scene;
            let ctx = MenuRenderContext {
                vfs: &vfs,
                roster: &roster,
                backgrounds: &[],
                frame_counter: 10,
                loading: &loading,
                recording: &recording,
                music: 0,
                championship: &world.tournament_mgr,
            };
            assert!(render_non_battle_scene(&router, &mut renderer, &ctx));
            assert!(
                !renderer.commands().is_empty(),
                "empty commands for {scene:?}"
            );
            renderer.render_to_software(&mut sw);
        }

        // Verify Battle returns false
        router.scene = SceneId::Battle;
        let ctx_battle = MenuRenderContext {
            vfs: &vfs,
            roster: &roster,
            backgrounds: &[],
            frame_counter: 0,
            loading: &loading,
            recording: &recording,
            music: 0,
            championship: &world.tournament_mgr,
        };
        assert!(!render_non_battle_scene(
            &router,
            &mut renderer,
            &ctx_battle
        ));

        // Verify F11 volume OSD & recording notification precedence
        router.scene = SceneId::Title;
        router.input.on_key_down(VirtualKey::F11.as_u8(), false);
        renderer.begin_frame();
        let vol_osd = render_volume_and_notify_osd(&mut renderer, &router.input, &recording);
        assert_eq!(vol_osd, Some(("Volume: 95".into(), 0x0000_FF00)));

        recording.notify_saved("match.lfr");
        renderer.begin_frame();
        let rec_osd = render_volume_and_notify_osd(&mut renderer, &router.input, &recording);
        assert_eq!(
            rec_osd,
            Some(("Recording file 'match.lfr' saved!".into(), 0x0000_FF00))
        );

        // Verify ModeSelect skips Playback(6)
        renderer.begin_frame();
        render_mode_select(
            &mut renderer,
            &vfs,
            Edition::Vanilla,
            1,
            &router.mode_select,
        );
        let has_playback_label = renderer.commands().iter().any(
            |c| matches!(c, RenderCommand::DrawText { text, .. } if text.contains("Playback")),
        );
        assert!(!has_playback_label);

        // The stages of a borrowed edition are still there, with the reason next to them.
        let mut picture = |edition, borrowed| {
            router.mode_select.borrowed = borrowed;
            renderer.begin_frame();
            render_mode_select(&mut renderer, &vfs, edition, 1, &router.mode_select);
            let commands = renderer.commands().iter();
            let texts = commands.filter_map(|command| match command {
                RenderCommand::DrawText { text, .. } => Some(text.to_string()),
                _ => None,
            });
            texts.collect::<Vec<_>>()
        };
        for (edition, reason) in [
            (Edition::Kate1, "Online rooms only ("),
            (Edition::Ntsd, "Online rooms only"),
        ] {
            let open = picture(edition, false);
            assert!(open.iter().all(|text| !text.starts_with("Online")));
            let closed = picture(edition, true);
            assert!(closed.contains(&"Stage Mode".to_string()));
            assert!(closed.contains(&reason.to_string()), "{closed:?}");
        }
        router.mode_select.borrowed = false;

        // Verify CharSelect MatchOptions & CpuCount render cleanly
        router.char_select.phase = CharSelectPhase::CpuCount;
        renderer.begin_frame();
        render_char_select(
            &mut renderer,
            &vfs,
            &router.char_select,
            &router.control_cfg,
            &roster,
            &[],
            0,
        );
        assert!(!renderer.commands().is_empty());

        router.char_select.phase = CharSelectPhase::MatchOptions;
        router.char_select.selected_mode = GameMode::Stage;
        router.char_select.selected_stage_choice = 123;
        renderer.begin_frame();
        render_char_select(
            &mut renderer,
            &vfs,
            &router.char_select,
            &router.control_cfg,
            &roster,
            &[],
            0,
        );
        let has_direct_stage = renderer
            .commands()
            .iter()
            .any(|c| matches!(c, RenderCommand::DrawText { text, .. } if text == "3-4"));
        assert!(has_direct_stage);

        // Verify Options Profile & Display tabs + Tournament Victory banner
        router
            .options
            .set_substate(OptionsSubstate::ProfileSettings);
        renderer.begin_frame();
        render_options(&mut renderer, &vfs, &router.options, router.edition);
        router
            .options
            .set_substate(OptionsSubstate::DisplaySettings);
        renderer.begin_frame();
        render_options(&mut renderer, &vfs, &router.options, router.edition);
        let mgr = &mut world.tournament_mgr;
        mgr.state = TournamentState::Victory;
        mgr.contestants[0].progress = 7;
        router.tournament.ticks = 21;
        renderer.begin_frame();
        render_tournament(&mut renderer, &vfs, &router.tournament, mgr, &roster);
        assert!(!renderer.commands().is_empty());
    }
}
