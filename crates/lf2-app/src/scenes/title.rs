//! Title scene (`SceneId::Title`): 5 menu rows, Kate `SLOGAN.bmp` deep-navy vs Vanilla/NTSD
//! `MENU_BACK1..13.bmp` layout, row 1 `OpenOnline` / `NetLobby`, and row 4 `ShowKateModal` /
//! [`about_lines`].

use crate::input::InputState;
use crate::scenes::options::OptionsSubstate;
use crate::scenes::{CharSlotUi, HostAction, SceneId};
use lf2_core::{ControlConfig, CtrlAction, Edition, UiSoundId, VirtualKey, VisualRng};

pub const TITLE_ITEM_COUNT: i32 = 5;

pub const TITLE_ITEMS: [&str; 5] = [
    "Game Start",
    "Network Game",
    "Control Settings",
    "Recording Info",
    "Official Website",
];

/// Visual & hit-testing layout metrics derived from the active [`Edition`].
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub struct TitleLayout {
    pub is_kate: bool,
    pub is_ntsd: bool,
    /// Deep-navy `RGB(16, 32, 96)` for Kate V0.91; `RGB(18, 37, 101)` for Vanilla/NTSD.
    pub bg_rgb: [u8; 3],
    /// `true` for Kate (`data/ui/SLOGAN.bmp`), `false` for Vanilla/NTSD (`MENU_BACK1..13.bmp`).
    pub use_slogan_bmp: bool,
    pub hit_base_y: i32,
    pub hit_step_y: i32,
    pub draw_base_y: i32,
    pub draw_step_y: i32,
    pub badge_y: i32,
    pub badge_text: &'static str,
}

/// What row 4 ("Official Website") says about the game outside the browser, heading first. The web
/// page has the same information in its own dialog. The original opens the website instead.
pub const fn about_lines(edition: Edition) -> &'static [&'static str] {
    match edition {
        Edition::Vanilla => &[
            "LITTLE FIGHTER 2  ver 2.0a",
            "",
            "The original game, by Marti Wong and Starsky Wong.",
            "",
            "Official websites:  littlefighter.com  and  lf2.net",
        ],
        Edition::Kate1 | Edition::Kate2 | Edition::Kate3 => &[
            "LF2_KATE REINFORCED VERSION",
            "",
            "Reinforced by Kate Yang (Keaton). Title and comic screens are from",
            "V0.91, the characters and the three modes from V1.00:",
            "",
            "ver1  Classic         Stage mode from the Lion Forest on",
            "ver2  Stage Plus      Hidden characters and the beasts of stage 5-7",
            "ver3  2xPlus Games    Own comic title, stage games and a music box",
            "",
            "Start the game with  --edition ver1, ver2 or ver3  to change the mode.",
        ],
        Edition::Ntsd => &[
            "NARUTO: THE SETTING DAWN 2.4",
            "",
            "A Naruto mod by the NTSD Team, running on Little Fighter 2 ver 2.0a.",
            "",
            "Little Fighter 2 is by Marti Wong and Starsky Wong.",
        ],
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TitleScene {
    pub cursor: i32,
    /// Random wallpaper index `1..=13` for `data/ui/MENU_BACK{idx}.bmp`.
    pub menu_bg_idx: i32,
    /// Whether [`about_lines`] is on screen.
    pub about_open: bool,
    /// One line at the bottom, until the player leaves this screen.
    pub notice: Option<&'static str>,
}

impl Default for TitleScene {
    fn default() -> Self {
        Self {
            cursor: 0,
            menu_bg_idx: 1,
            about_open: false,
            notice: None,
        }
    }
}

impl TitleScene {
    pub fn new() -> Self {
        Self::default()
    }

    /// Computes exact edition-dependent layout metrics for rendering and hit-testing.
    pub const fn layout(edition: Edition) -> TitleLayout {
        let is_kate = edition.is_kate();
        let is_ntsd = edition.is_ntsd();
        let badge_text = match edition {
            Edition::Vanilla => "Little Fighter 2  ver 2.0a  [Official Original]",
            Edition::Kate1 => "LF2_Kate Reinforced Version  [Mode 1: Classic]",
            Edition::Kate2 => "LF2_Kate Reinforced Version  [Hidden .mp3 Mode I: Stage Plus]",
            Edition::Kate3 => "LF2_Kate Reinforced Version  [Hidden .mp3 Mode II: 2xPlus Games]",
            Edition::Ntsd => "Naruto: The Setting Dawn 2.4  [2.0a Full Roster]",
        };
        TitleLayout {
            is_kate,
            is_ntsd,
            bg_rgb: if is_kate { [16, 32, 96] } else { [18, 37, 101] },
            use_slogan_bmp: is_kate,
            hit_base_y: if is_kate { 164 } else { 216 },
            hit_step_y: if is_kate { 32 } else { 34 },
            draw_base_y: if is_kate { 166 } else { 220 },
            draw_step_y: if is_kate { 32 } else { 34 },
            badge_y: if is_kate { 132 } else { 158 },
            badge_text,
        }
    }

    /// Returns the background image asset path for the current edition and wallpaper index.
    pub fn background_asset_path(&self, edition: Edition) -> Option<String> {
        if edition.is_kate() {
            None
        } else {
            let idx = self.menu_bg_idx.clamp(1, 13);
            Some(format!("data/ui/MENU_BACK{idx}.bmp"))
        }
    }

    pub fn on_enter(&mut self, visual_rng: &mut VisualRng) {
        self.about_open = false;
        self.notice = None;
        self.roll_background(visual_rng);
    }

    /// Re-rolls `menu_bg_idx` (`1..=13`).
    pub fn roll_background(&mut self, visual_rng: &mut VisualRng) {
        self.menu_bg_idx = 1 + visual_rng.next_range(13) as i32;
    }

    /// Steps the title screen by one tick, returning host side-effects.
    pub fn update(
        &mut self,
        edition: Edition,
        is_web: bool,
        input: &mut InputState,
        ctrl: &ControlConfig,
        slots: &[CharSlotUi; 8],
    ) -> Vec<HostAction> {
        let mut actions = Vec::new();
        let trig = input.poll_menu_input_for_slots(ctrl, slots);
        let layout = Self::layout(edition);

        if self.about_open {
            if trig.attack
                || trig.defend
                || input.is_any_player_key_just_pressed(ctrl, CtrlAction::Attack)
                || input.is_any_player_key_just_pressed(ctrl, CtrlAction::Defend)
                || input.is_vk_just_pressed(VirtualKey::Escape)
            {
                self.about_open = false;
                actions.push(HostAction::PlayUiSound(UiSoundId::Cancel));
            }
            return actions;
        }

        let mut hovered: Option<i32> = None;
        let mx = input.mouse_x as i32;
        let my = input.mouse_y as i32;
        if (250..=545).contains(&mx) {
            for i in 0..TITLE_ITEM_COUNT {
                let y_top = layout.hit_base_y + i * layout.hit_step_y;
                if my >= y_top && my <= y_top + 28 {
                    hovered = Some(i);
                    self.cursor = i;
                    break;
                }
            }
        }

        if trig.up || input.is_any_player_key_just_pressed(ctrl, CtrlAction::Up) {
            self.cursor = (self.cursor + TITLE_ITEM_COUNT - 1) % TITLE_ITEM_COUNT;
        } else if trig.down || input.is_any_player_key_just_pressed(ctrl, CtrlAction::Down) {
            self.cursor = (self.cursor + 1) % TITLE_ITEM_COUNT;
        }

        let clicked = hovered.is_some() && input.is_mouse_lbutton_just_pressed();
        if clicked || trig.attack || input.is_any_player_key_just_pressed(ctrl, CtrlAction::Attack)
        {
            actions.push(HostAction::PlayUiSound(UiSoundId::Ok));
            match self.cursor {
                0 => {
                    actions.push(HostAction::RefillRandomTable);
                    actions.push(HostAction::ChangeScene(SceneId::ModeSelect));
                }
                1 => {
                    if is_web {
                        actions.push(HostAction::OpenOnline);
                    } else {
                        actions.push(HostAction::EnterNetLobby);
                    }
                }
                2 => actions.push(HostAction::EnterOptions(OptionsSubstate::ControlSettings)),
                3 => actions.push(HostAction::EnterOptions(OptionsSubstate::ProfileSettings)),
                4 if is_web => actions.push(HostAction::ShowKateModal),
                4 => self.about_open = true,
                _ => {}
            }
        }

        if trig.defend
            || input.is_any_player_key_just_pressed(ctrl, CtrlAction::Defend)
            || input.is_vk_just_pressed(VirtualKey::Escape)
        {
            actions.push(HostAction::PlayUiSound(UiSoundId::Cancel));
            if !is_web {
                actions.push(HostAction::RequestQuit);
            }
        }

        actions
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn title_layouts_distinguish_kate_vanilla_and_ntsd() {
        let kate = TitleScene::layout(Edition::Kate1);
        assert!(kate.is_kate);
        assert!(kate.use_slogan_bmp);
        assert_eq!(kate.bg_rgb, [16, 32, 96]);
        assert_eq!(kate.hit_base_y, 164);

        let vanilla = TitleScene::layout(Edition::Vanilla);
        assert!(!vanilla.is_kate);
        assert!(!vanilla.use_slogan_bmp);
        assert_eq!(vanilla.bg_rgb, [18, 37, 101]);
        assert_eq!(vanilla.hit_base_y, 216);

        let ntsd = TitleScene::layout(Edition::Ntsd);
        assert!(ntsd.is_ntsd);
        assert!(!ntsd.use_slogan_bmp);
        assert_eq!(
            TitleScene {
                menu_bg_idx: 7,
                ..TitleScene::default()
            }
            .background_asset_path(Edition::Ntsd)
            .as_deref(),
            Some("data/ui/MENU_BACK7.bmp")
        );
        assert_eq!(
            TitleScene::default().background_asset_path(Edition::Kate2),
            None
        );
    }

    #[test]
    fn title_row1_web_vs_desktop_and_row4_kate_modal() {
        let ctrl = ControlConfig::authentic_defaults();
        let slots = [CharSlotUi::default(); 8];
        let mut title = TitleScene::new();
        title.cursor = 1;

        let mut inp = InputState::new();
        inp.on_key_down(VirtualKey::Return.as_u8(), false);
        let web_actions = title.update(Edition::Kate1, true, &mut inp, &ctrl, &slots);
        assert!(web_actions.contains(&HostAction::OpenOnline));

        inp.end_tick();
        inp.reset();
        inp.on_key_down(VirtualKey::Return.as_u8(), false);
        let desktop_actions = title.update(Edition::Vanilla, false, &mut inp, &ctrl, &slots);
        assert!(desktop_actions.contains(&HostAction::EnterNetLobby));

        title.cursor = 4;
        inp.reset();
        inp.on_key_down(VirtualKey::Return.as_u8(), false);
        let modal_actions = title.update(Edition::Kate1, true, &mut inp, &ctrl, &slots);
        assert!(modal_actions.contains(&HostAction::ShowKateModal));
        assert!(!title.about_open);

        // Outside the browser the game shows the text itself, and Escape only closes that.
        let mut tap = |title: &mut TitleScene, vk: VirtualKey| {
            inp.reset();
            inp.on_key_down(vk.as_u8(), false);
            title.update(Edition::Kate1, false, &mut inp, &ctrl, &slots)
        };
        let actions = tap(&mut title, VirtualKey::Return);
        assert!(title.about_open);
        assert!(!actions.contains(&HostAction::ShowKateModal));
        let actions = tap(&mut title, VirtualKey::Escape);
        assert!(!title.about_open);
        assert!(!actions.contains(&HostAction::RequestQuit));
        assert!(tap(&mut title, VirtualKey::Escape).contains(&HostAction::RequestQuit));
    }

    #[test]
    fn a_click_does_not_close_the_text_about_the_game() {
        let ctrl = ControlConfig::authentic_defaults();
        let slots = [CharSlotUi::default(); 8];
        let mut title = TitleScene::new();
        let mut input = InputState::new();
        title.about_open = true;
        // Wherever it is, see `crate::scenes`.
        for (x, y) in [(20, 20), (400, 300), (780, 560)] {
            input.on_mouse_move(x, y);
            input.on_mouse_left(true);
            input.on_mouse_left(false);
            let actions = title.update(Edition::Kate1, false, &mut input, &ctrl, &slots);
            input.end_tick();
            assert!(title.about_open, "a click at ({x}, {y}) closed it");
            assert_eq!(actions, vec![]);
        }
        input.on_key_down(VirtualKey::Escape.as_u8(), false);
        title.update(Edition::Kate1, false, &mut input, &ctrl, &slots);
        assert!(!title.about_open);
    }
}
