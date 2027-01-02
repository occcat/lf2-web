#![forbid(unsafe_code)]

//! LF2 application layer: non-battle 10-scene menu state machines, sub-tick input latching,
//! secret cheat FSMs, F11/F12 volume OSD, and deterministic state JSON serializer.

pub mod asset_query;
pub mod audio_stream;
pub mod battle_render;
pub mod devices;
pub mod engine;
pub mod gpu;
mod ice;
pub mod input;
mod late_files;
pub mod match_sim;
pub mod menu_render;
pub mod on_demand;
pub mod online;
mod option_label;
pub mod playout;
pub mod present;
pub mod prewarm;
pub mod rollback;
mod room_label;
mod round_end_label;
pub mod scenes;
mod stage_hud;
pub mod state_json;
pub mod stream_mount;
pub mod touch;

pub use battle_render::{
    compute_world_visible_opponents, object_to_render_view, render_battle_world, BattleRenderConfig,
};
pub use engine::{HostCallbackEvent, Lf2App};
pub use match_sim::{MatchSim, RoomOutcome};
pub use online::{
    build_online_options_json, compute_online_hash, room_build, OnlineRoomState, RoomSetup,
    ROLLBACK_RULES, ROOM_RULES,
};
pub use rollback::{RollbackMatchSession, RollbackTransport, RoomPhase, VisualInterpState};

pub use input::{
    CheatUnlockEvent, InputState, KeyDownOutcome, MenuTriggers, SlotKeyClick, KEY_DOWN, KEY_UP,
    VOLUME_DISPLAY_TICKS, VOLUME_MAX, VOLUME_MIN, VOLUME_STEP,
};
pub use menu_render::{
    render_battle_setup, render_char_select, render_loading, render_menu_cursor,
    render_mode_select, render_net_lobby, render_non_battle_scene, render_options,
    render_replay_browser, render_text_panel, render_title, render_tournament,
    render_volume_and_notify_osd, LoadingRenderState, MenuRenderContext, RecordingNotifyKind,
    RecordingNotifyState,
};
pub use room_label::chinese_glyph;
pub use scenes::battle_setup::{
    cycle_battle_multiplier_next, cycle_battle_multiplier_prev, format_battle_formation,
    format_battle_multiplier, is_ntsd_forbidden_unit_id, BattleSetupScene, BattleTeamSetup,
    BattleUnitSlot, BATTLE_MULTIPLIER_MAX, BATTLE_MULTIPLIER_MIN, BATTLE_MULTIPLIER_STEP,
    BATTLE_UNIT_IDS,
};
pub use scenes::char_select::{
    CharSelectPhase, CharSelectScene, MatchOption, SeatStep, START_HP_CHOICES,
};
pub use scenes::mode_select::{ModeSelectScene, MODE_LABELS, VISIBLE_MODES};
pub use scenes::net_lobby::{
    clean_address, split_port, NetIpInput, NetLobbyScene, NetLobbyState, RecentServers,
    RoomCommand, RoomItem, RoomRow, RoomSeat, RoomSeatState, RoomView, SeatWay, DEFAULT_NET_PORT,
    MAX_ADDRESS_LEN, MAX_RECENT_SERVERS, ROOM_CODE_LEN, ROOM_SEATS,
};
pub use scenes::options::{OptionsSubstate, OptionsUi};
pub use scenes::replay_browser::ReplayBrowserScene;
pub use scenes::title::{TitleLayout, TitleScene, TITLE_ITEMS, TITLE_ITEM_COUNT};
pub use scenes::tournament::TournamentScene;
pub use scenes::{
    cycle_difficulty_value, default_fallback_roster, difficulty_name, is_roster_entry_selectable,
    step_roster_index, CharSlotUi, HostAction, SceneId,
};
pub use state_json::{
    build_human_players_json, json_escape, serialize_state_json, FighterJson, HumanPlayerJson,
    OpponentJson, SpawnedSampleJson, StateJsonSnapshot,
};
pub use stream_mount::PackStagingSession;
pub use touch::{TouchLayout, TouchPhase, TouchSettings, TouchView};

use devices::{adopt_controls, part_key, Device, TOUCH};
use lf2_core::{ControlConfig, Edition, GameMode, MemoryVfs, UiSoundId, VisualRng};
use lf2_data::{BackgroundDef, RosterEntry};
use lf2_gameplay::{TournamentMatchType, WorldState};

/// Cohesive non-battle scene router tying together all menu scenes, [`InputState`],
/// [`ControlConfig`], and [`StateJsonSnapshot`] generation.
#[derive(Clone, Debug)]
pub struct MenuRouter {
    pub scene: SceneId,
    pub(crate) edition: Edition,
    pub is_web: bool,
    pub p1_preset: i32,
    pub control_cfg: ControlConfig,
    /// What the player saved on the controls screen, by [`Edition::as_index`]. In an edition
    /// without any, preset 2 stands for the `data/control.txt` of the edition.
    saved_controls: [Option<ControlConfig>; 5],
    pub input: InputState,
    pub visual_rng: VisualRng,
    pub title: TitleScene,
    pub mode_select: ModeSelectScene,
    pub char_select: CharSelectScene,
    pub options: OptionsUi,
    pub tournament: TournamentScene,
    pub battle_setup: BattleSetupScene,
    pub net_lobby: NetLobbyScene,
    pub replay_browser: ReplayBrowserScene,
}

impl Default for MenuRouter {
    fn default() -> Self {
        Self::new(Edition::Vanilla, false)
    }
}

impl MenuRouter {
    pub fn new(edition: Edition, is_web: bool) -> Self {
        Self {
            scene: SceneId::Title,
            edition,
            is_web,
            p1_preset: 0,
            control_cfg: ControlConfig::authentic_defaults(),
            saved_controls: Default::default(),
            input: InputState::new(),
            visual_rng: VisualRng::new(0x1F20_2026),
            title: TitleScene::new(),
            mode_select: ModeSelectScene::new(),
            char_select: CharSelectScene::new(),
            options: OptionsUi::new(),
            tournament: TournamentScene::new(),
            battle_setup: BattleSetupScene::new(),
            net_lobby: NetLobbyScene::new(),
            replay_browser: ReplayBrowserScene::new(),
        }
    }

    #[inline]
    pub fn edition(&self) -> Edition {
        self.edition
    }

    /// Applies one of the 3 non-overlapping 4P web presets and syncs Options UI.
    pub fn apply_p1_key_preset(&mut self, preset_id: i32, vfs: Option<&MemoryVfs>) {
        self.p1_preset = preset_id;
        match self.saved_controls() {
            Some(saved) if !matches!(preset_id, 0 | 1) => self.control_cfg = saved.clone(),
            _ => {
                self.control_cfg.apply_web_preset(preset_id, vfs);
                // The file of an edition asks for the gamepads of whoever made it.
                for player in &mut self.control_cfg.players {
                    Device::Keyboard.give_to(player);
                }
            }
        }
        adopt_controls(&mut self.control_cfg);
        self.options.cfg = self.control_cfg.clone();
        self.input.reset();
    }

    /// What the player saved on the controls screen in the current edition.
    pub fn saved_controls(&self) -> Option<&ControlConfig> {
        self.saved_controls[self.edition.as_index() as usize].as_ref()
    }

    /// Plays with `cfg` from now on. Preset 2 stands for it in the current edition.
    pub fn save_controls(&mut self, cfg: ControlConfig) {
        self.saved_controls[self.edition.as_index() as usize] = Some(cfg.clone());
        self.control_cfg = cfg;
        self.p1_preset = 2;
    }

    /// Transitions directly to `next_scene`, running standard enter hooks and clearing battle F-key latches.
    pub fn change_scene(&mut self, next_scene: SceneId, vfs: Option<&MemoryVfs>) {
        self.scene = next_scene;
        self.input.clear_fkey_latches();
        match next_scene {
            SceneId::Title => self.title.on_enter(&mut self.visual_rng),
            SceneId::Options => self.options.init(&self.control_cfg, vfs),
            SceneId::CharSelect => self.char_select.enter(self.char_select.selected_mode),
            SceneId::BattleSetup => {
                self.battle_setup.enter(self.edition);
                self.char_select.phase = CharSelectPhase::Armies;
            }
            SceneId::ReplayBrowser => {
                if let Some(fs) = vfs {
                    self.replay_browser.refresh_from_vfs(fs);
                }
                self.replay_browser.cursor = 0;
            }
            _ => {}
        }
    }

    /// Whether an input box is open that [`Self::paste_text`] can fill.
    pub fn takes_text(&self) -> bool {
        self.scene == SceneId::NetLobby && self.net_lobby.takes_text()
    }

    /// Text from the clipboard goes to the input box of the lobby that is open. Says whether it
    /// was put there.
    pub fn paste_text(&mut self, text: &str) -> bool {
        self.scene == SceneId::NetLobby && self.net_lobby.paste(text)
    }

    /// Dispatches a raw Win32 key-down across Options / NetLobby IP widget / global `InputState`.
    pub fn on_key_down(&mut self, vk: u8, shift_down: bool, caps_lock: bool) -> Vec<HostAction> {
        if self.scene == SceneId::Options {
            self.options.devices = self.input.devices.clone();
            let (consumed, acts) =
                self.options
                    .handle_key_down(vk, shift_down, caps_lock, &self.control_cfg);
            if consumed {
                self.apply_internal_actions(&acts, &[], None, None);
                return acts;
            }
        }
        let in_battle = self.scene == SceneId::Battle;
        let outcome = self.input.on_key_down(vk, in_battle);
        if self.scene == SceneId::NetLobby {
            self.net_lobby.on_key_down(vk);
        }
        // `0x00416C70`, `0x00416CA0`
        let sound = match outcome.cheat_unlocked {
            Some(CheatUnlockEvent::Lf2Net) => UiSoundId::Pass,
            Some(CheatUnlockEvent::Herofighter) => UiSoundId::End,
            _ => return Vec::new(),
        };
        vec![HostAction::PlayUiSound(sound)]
    }

    #[inline]
    pub fn on_key_up(&mut self, vk: u8) {
        self.options.handle_key_up(vk);
        self.input.on_key_up(vk);
    }

    /// A button of a gamepad or of the screen went down or up. While the controls screen waits for
    /// one, it takes it and nothing else does.
    pub(crate) fn on_part(&mut self, unit: usize, button: u8, is_down: bool) {
        let asks = self.scene == SceneId::Options && is_down;
        if asks && unit != TOUCH {
            self.options.devices = self.input.devices.clone();
            if self.options.handle_pad_button(button) {
                return;
            }
        }
        let key = part_key(unit, usize::from(button));
        if is_down {
            self.input.press(key);
        } else {
            self.input.release(key);
        }
    }

    /// Steps the currently active non-battle scene by one tick and flushes sub-tick input latches.
    pub fn tick_menu(
        &mut self,
        roster: &[RosterEntry],
        backgrounds: &[BackgroundDef],
        world: &mut WorldState,
        vfs: Option<&MemoryVfs>,
    ) -> Vec<HostAction> {
        self.input.stop_runs();
        let actions = match self.scene {
            SceneId::Title => self.title.update(
                self.edition,
                self.is_web,
                &mut self.input,
                &self.control_cfg,
                &self.char_select.slots,
            ),
            SceneId::ModeSelect => {
                let (chosen_mode, acts) = self.mode_select.update(
                    &mut self.input,
                    &self.control_cfg,
                    &self.char_select.slots,
                );
                if let Some(mode) = chosen_mode {
                    self.char_select.selected_mode = mode;
                }
                acts
            }
            SceneId::CharSelect => self.char_select.update(
                &mut self.input,
                &self.control_cfg,
                roster,
                backgrounds,
                &mut world.rng,
            ),
            SceneId::Options => {
                self.options.devices = self.input.devices.clone();
                self.options
                    .update(&mut self.input, &self.control_cfg, &self.char_select.slots)
            }
            SceneId::Tournament => {
                let actions = self.tournament.update(
                    &mut self.input,
                    &self.control_cfg,
                    roster,
                    &mut self.char_select.slots,
                    world,
                );
                if actions.contains(&HostAction::ChangeScene(SceneId::Loading)) {
                    let mgr = &world.tournament_mgr;
                    self.char_select.selected_mode = match mgr.match_type {
                        TournamentMatchType::OneOnOne => GameMode::OneOnOne,
                        TournamentMatchType::TwoOnTwo => GameMode::TwoOnTwo,
                    };
                    self.char_select.difficulty = mgr.difficulty as i32;
                }
                actions
            }
            SceneId::BattleSetup => {
                let mouse = (self.input.mouse_x, self.input.mouse_y);
                if self.char_select.phase == CharSelectPhase::MatchOptions {
                    let actions = self.char_select.update(
                        &mut self.input,
                        &self.control_cfg,
                        roster,
                        backgrounds,
                        &mut world.rng,
                    );
                    match self.char_select.phase {
                        CharSelectPhase::MatchOptions => {}
                        CharSelectPhase::Armies => self.battle_setup.resume(mouse),
                        // Everybody left.
                        _ => self.scene = SceneId::CharSelect,
                    }
                    actions
                } else {
                    let (fight, actions) = self.battle_setup.update(
                        self.edition,
                        &mut self.input,
                        &self.control_cfg,
                        &self.char_select.slots,
                    );
                    if fight {
                        (self.char_select).show_options(MatchOption::ResetRandom, mouse);
                    }
                    actions
                }
            }
            SceneId::NetLobby => self.net_lobby.update(
                self.is_web,
                &mut self.input,
                &self.control_cfg,
                &self.char_select.slots,
            ),
            SceneId::ReplayBrowser => self.replay_browser.update(
                &mut self.input,
                &self.control_cfg,
                &self.char_select.slots,
            ),
            SceneId::Loading | SceneId::Battle => Vec::new(),
        };

        self.apply_internal_actions(&actions, roster, Some(world), vfs);
        self.input.end_tick();
        actions
    }

    fn apply_internal_actions(
        &mut self,
        actions: &[HostAction],
        roster: &[RosterEntry],
        mut world: Option<&mut WorldState>,
        vfs: Option<&MemoryVfs>,
    ) {
        for act in actions {
            match act {
                HostAction::ChangeScene(next) => self.change_scene(*next, vfs),
                HostAction::EnterOptions(sub) => {
                    self.change_scene(SceneId::Options, vfs);
                    self.options.set_substate(*sub);
                }
                HostAction::EnterTournament(mode) => {
                    let p1 = self.control_cfg.players[0].name.clone();
                    if let Some(world) = world.as_deref_mut() {
                        self.tournament.enter(*mode, roster, &p1, world);
                    }
                    self.scene = SceneId::Tournament;
                    self.input.clear_fkey_latches();
                }
                HostAction::EnterBattleSetup => {
                    self.char_select.selected_mode = GameMode::Battle;
                    self.change_scene(SceneId::BattleSetup, vfs);
                }
                HostAction::EnterNetLobby => {
                    self.net_lobby.enter("127.0.0.1");
                    self.scene = SceneId::NetLobby;
                    self.input.clear_fkey_latches();
                }
                HostAction::StartDemoBattle => {
                    self.char_select.enter_demo();
                    self.change_scene(SceneId::Loading, vfs);
                }
                HostAction::SaveControlConfig(cfg) => self.save_controls((**cfg).clone()),
                _ => {}
            }
        }
    }

    /// Populates the menu/cursor/input fields of a [`StateJsonSnapshot`] ready for battle/audio
    /// enrichment and [`serialize_state_json`].
    pub fn build_base_state_snapshot(&self, roster: &[RosterEntry]) -> StateJsonSnapshot {
        let mut snap = StateJsonSnapshot::default();
        snap.scene = self.scene.as_i32();
        snap.title_cursor = self.title.cursor;
        snap.mode_cursor = self.mode_select.cursor;
        snap.char_phase = self.char_select.phase.as_i32();
        snap.net_lobby_state = self.net_lobby.state.as_i32();
        snap.edition_idx = self.edition.as_index();
        snap.borrowed = self.mode_select.borrowed;
        snap.p1_preset = self.p1_preset;
        snap.p1_up_vk = self.control_cfg.players[0].keys[1];
        snap.player_keys =
            std::array::from_fn(|player| (self.input.devices).key_codes(&self.control_cfg, player));
        snap.player_devices =
            std::array::from_fn(|player| (self.input.devices).in_use(&self.control_cfg, player));
        snap.in_battle = self.scene == SceneId::Battle;
        snap.stage_mode = self.char_select.selected_mode == GameMode::Stage;
        snap.lf2net = self.input.cheat_lf2net;
        snap.hitbox_debug = self.input.frame_debugger_active;
        snap.master_vol = self.input.master_volume_pct();
        snap.roster_count = roster.len();
        snap.human_players = build_human_players_json(
            self.scene,
            snap.in_battle,
            &self.char_select.slots,
            roster,
            &[],
        );
        snap
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lf2_core::{CtrlAction, VirtualKey};

    #[test]
    fn state_reports_the_keys_that_are_really_in_use() {
        let state = |router: &MenuRouter| router.build_base_state_snapshot(&[]);
        let mut router = MenuRouter::new(Edition::Vanilla, true);
        router.apply_p1_key_preset(0, None);
        assert_eq!(state(&router).player_keys[0], b"WSADJKL".map(i32::from));

        let mut vfs = MemoryVfs::new();
        let mut file = ControlConfig::authentic_defaults();
        file.players[0].keys[1..8].copy_from_slice(&[104, 98, 100, 102, 101, 96, 107]);
        vfs.write_file("data/control.txt", file.to_control_txt().into_bytes());
        router.apply_p1_key_preset(2, Some(&vfs));
        assert_eq!(
            state(&router).player_keys[0],
            [104, 98, 100, 102, 101, 96, 107]
        );

        // Keys saved on the controls screen are used at once and belong to preset 2 of this edition.
        router.apply_p1_key_preset(1, Some(&vfs));
        let own_guard = file.players[3].keys[CtrlAction::Defend as usize];
        file.players[3].keys[CtrlAction::Defend as usize] = b'Q' as i32;
        let save = HostAction::SaveControlConfig(Box::new(file));
        router.apply_internal_actions(&[save], &[], None, None);
        assert_eq!(state(&router).player_keys[3][6], b'Q' as i32);
        assert_eq!(state(&router).p1_preset, 2);
        for (edition, preset, guard) in [
            (Edition::Vanilla, 0, b'U' as i32),
            (Edition::Vanilla, 2, b'Q' as i32),
            (Edition::Ntsd, 2, own_guard),
            (Edition::Vanilla, 2, b'Q' as i32),
        ] {
            router.edition = edition;
            router.apply_p1_key_preset(preset, Some(&vfs));
            assert_eq!(state(&router).player_keys[3][6], guard);
        }
    }

    #[test]
    fn menu_router_walks_title_mode_select_char_select_to_battle_setup_and_serializes_json() {
        let roster = default_fallback_roster();
        let bgs = vec![];
        let mut world = WorldState::new(Edition::Kate1);
        let mut router = MenuRouter::new(Edition::Kate1, true);
        router.apply_p1_key_preset(0, None);

        // Title -> ModeSelect (Enter on row 0)
        router.on_key_down(VirtualKey::Return.as_u8(), false, false);
        router.on_key_up(VirtualKey::Return.as_u8());
        router.tick_menu(&roster, &bgs, &mut world, None);
        assert_eq!(router.scene, SceneId::ModeSelect);

        // Move to Battle Mode (index 4 in VISIBLE_MODES) and confirm -> CharSelect
        router.mode_select.cursor = 4;
        router.on_key_down(VirtualKey::Return.as_u8(), false, false);
        router.on_key_up(VirtualKey::Return.as_u8());
        router.tick_menu(&roster, &bgs, &mut world, None);
        assert_eq!(router.scene, SceneId::CharSelect);
        assert_eq!(router.char_select.selected_mode, GameMode::Battle);

        // P1 joins, confirms fighter and team, and shortens the countdown. One computer does the same.
        for &vk in b"JJJKKKKKJJJ" {
            router.on_key_down(vk, false, false);
            router.on_key_up(vk);
            router.tick_menu(&roster, &bgs, &mut world, None);
        }
        assert_eq!(router.scene, SceneId::BattleSetup);

        let snap = router.build_base_state_snapshot(&roster);
        let json = serialize_state_json(&snap);
        let parsed = crate::state_json::tests::parse_strict_json(&json).expect("valid JSON");
        let crate::state_json::tests::TestJson::Obj(obj) = parsed else {
            panic!("expected top-level JSON object");
        };
        assert_eq!(obj.len(), 57);
        assert_eq!(
            obj["scene"],
            crate::state_json::tests::TestJson::Int(SceneId::BattleSetup.as_i32() as i64)
        );
        assert_eq!(
            obj["editionIdx"],
            crate::state_json::tests::TestJson::Int(Edition::Kate1.as_index() as i64)
        );
        let crate::state_json::tests::TestJson::Arr(hps) = &obj["humanPlayers"] else {
            panic!("expected humanPlayers array");
        };
        assert_eq!(hps.len(), 1);
    }
}
