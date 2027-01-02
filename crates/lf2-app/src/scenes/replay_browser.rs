//! Replay Recording Browser scene (`SceneId::ReplayBrowser`) and playback config backup/restore.
//!
//! Parity: `lf2.exe` `0x0043DFA0` / `0x0043DF00`.

use crate::input::InputState;
use crate::scenes::{CharSlotUi, HostAction, SceneId};
use lf2_core::{ControlConfig, CtrlAction, MemoryVfs, ReplayBackupState, UiSoundId, VirtualKey};

#[derive(Clone, Debug)]
pub struct ReplayBrowserScene {
    pub replay_dir: String,
    /// `.lfr` filenames sorted descending (newest timestamp first).
    pub files: Vec<String>,
    pub cursor: i32,
    pub backup: Option<ReplayBackupState>,
}

impl Default for ReplayBrowserScene {
    fn default() -> Self {
        Self::new()
    }
}

impl ReplayBrowserScene {
    pub fn new() -> Self {
        Self {
            replay_dir: String::from("recording"),
            files: Vec::new(),
            cursor: 0,
            backup: None,
        }
    }

    /// Populates `files` from an arbitrary filename iterator, keeping only `.lfr` entries
    /// (case-insensitive) sorted in descending lexicographical order.
    pub fn refresh_from_names<I>(&mut self, names: I)
    where
        I: IntoIterator<Item = String>,
    {
        self.files.clear();
        for name in names {
            if name.to_ascii_lowercase().ends_with(".lfr") {
                self.files.push(name);
            }
        }
        self.files.sort_by(|a, b| b.cmp(a));
        if self.cursor >= self.files.len() as i32 {
            self.cursor = 0;
        }
    }

    /// Populates `files` by scanning `vfs` entries under `self.replay_dir` ending in `.lfr`.
    pub fn refresh_from_vfs(&mut self, vfs: &MemoryVfs) {
        let prefix = format!(
            "{}/",
            self.replay_dir.trim_matches('/').to_ascii_lowercase()
        );
        let names: Vec<String> = vfs
            .iter()
            .filter_map(|(p, _)| {
                let lower = p.to_ascii_lowercase();
                if lower.ends_with(".lfr") && (prefix == "/" || lower.starts_with(&prefix)) {
                    p.rsplit('/').next().map(str::to_string)
                } else {
                    None
                }
            })
            .collect();
        self.refresh_from_names(names);
    }

    /// Saves the user's difficulty, cheat unlocks, player names, and profile metadata prior to
    /// starting `.lfr` playback (`0x0043DFA0`).
    pub fn backup_user_state(
        &mut self,
        difficulty: i32,
        lf2net: bool,
        herofighter: bool,
        ctrl: &ControlConfig,
    ) {
        let player_names = std::array::from_fn(|i| {
            if i < 4 {
                ctrl.players[i].name.clone()
            } else {
                String::new()
            }
        });
        self.backup = Some(ReplayBackupState {
            difficulty,
            unlock_chars: if lf2net { 1 } else { 0 },
            unlock_fkeys: if herofighter { 1 } else { 0 },
            player_names,
            profile_name: ctrl.profile_name.clone(),
            profile_info: ctrl.profile_info.clone(),
            profile_email: ctrl.profile_email.clone(),
        });
    }

    /// Restores backed-up user settings after playback ends (`0x0043DF00`).
    pub fn restore_user_state(
        &mut self,
        difficulty: &mut i32,
        lf2net: &mut bool,
        herofighter: &mut bool,
        ctrl: &mut ControlConfig,
    ) -> bool {
        let Some(saved) = self.backup.take() else {
            return false;
        };
        *difficulty = saved.difficulty;
        *lf2net = saved.unlock_chars != 0;
        *herofighter = saved.unlock_fkeys != 0;
        for p in 0..4 {
            ctrl.players[p].name = saved.player_names[p].clone();
        }
        ctrl.profile_name = saved.profile_name;
        ctrl.profile_info = saved.profile_info;
        ctrl.profile_email = saved.profile_email;
        true
    }

    /// Full relative path of the currently selected `.lfr` recording, if any.
    pub fn selected_path(&self) -> Option<String> {
        let name = self.files.get(self.cursor.max(0) as usize)?;
        if self.replay_dir.is_empty() {
            Some(name.clone())
        } else {
            Some(format!(
                "{}/{}",
                self.replay_dir.trim_end_matches('/'),
                name
            ))
        }
    }

    /// Steps the Replay Browser scene by one tick (`app.cpp:5460-5495`).
    pub fn update(
        &mut self,
        input: &mut InputState,
        ctrl: &ControlConfig,
        slots: &[CharSlotUi; 8],
    ) -> Vec<HostAction> {
        let mut actions = Vec::new();
        let trig = input.poll_menu_input_for_slots(ctrl, slots);
        let count = self.files.len() as i32;

        if count > 0 {
            if trig.up || input.is_any_player_key_just_pressed(ctrl, CtrlAction::Up) {
                self.cursor = (self.cursor + count - 1) % count;
            } else if trig.down || input.is_any_player_key_just_pressed(ctrl, CtrlAction::Down) {
                self.cursor = (self.cursor + 1) % count;
            }

            let mx = input.mouse_x as i32;
            let my = input.mouse_y as i32;
            let mut hovered = false;
            if (140..=654).contains(&mx) {
                let shown = count.min(10);
                for i in 0..shown {
                    let ry = 120 + i * 34;
                    if my >= ry && my <= ry + 28 {
                        self.cursor = i;
                        hovered = true;
                        break;
                    }
                }
            }

            // A click next to the list does nothing, see `crate::scenes`.
            if trig.attack || (hovered && input.is_mouse_lbutton_just_pressed()) {
                if let Some(path) = self.selected_path() {
                    actions.push(HostAction::PlayUiSound(UiSoundId::Ok));
                    actions.push(HostAction::StartReplay(path));
                    return actions;
                }
            }
        }

        if trig.defend || input.is_vk_just_pressed(VirtualKey::Escape) {
            actions.push(HostAction::PlayUiSound(UiSoundId::Cancel));
            actions.push(HostAction::ChangeScene(SceneId::ModeSelect));
        }

        actions
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replay_browser_sorts_descending_and_restores_backup_state() {
        let mut vfs = MemoryVfs::new();
        vfs.write_file("recording/20260101_000001_VS.lfr", vec![1, 2, 3]);
        vfs.write_file("recording/20261224_120000_Stage.LFR", vec![4, 5, 6]);
        vfs.write_file("recording/readme.txt", b"ignore".to_vec());

        let mut browser = ReplayBrowserScene::new();
        browser.refresh_from_vfs(&vfs);
        assert_eq!(browser.files.len(), 2);
        assert_eq!(browser.files[0], "20261224_120000_Stage.LFR");
        assert_eq!(
            browser.selected_path().as_deref(),
            Some("recording/20261224_120000_Stage.LFR")
        );

        // Backup & restore user settings
        let mut ctrl = ControlConfig::authentic_defaults();
        ctrl.players[0].name = "Alice".into();
        ctrl.profile_name = "AliceP".into();
        let mut diff = 0;
        let mut lf2net = true;
        let mut hf = true;
        browser.backup_user_state(diff, lf2net, hf, &ctrl);

        // Clobber during playback
        diff = 2;
        lf2net = false;
        hf = false;
        ctrl.players[0].name = "ReplayBot".into();
        ctrl.profile_name = "Other".into();

        assert!(browser.restore_user_state(&mut diff, &mut lf2net, &mut hf, &mut ctrl));
        assert_eq!(diff, 0);
        assert!(lf2net && hf);
        assert_eq!(ctrl.players[0].name, "Alice");
        assert_eq!(ctrl.profile_name, "AliceP");
        assert!(browser.backup.is_none());
    }

    #[test]
    fn only_a_click_on_a_recording_plays_it() {
        let mut vfs = MemoryVfs::new();
        vfs.write_file("recording/20260101_000001_VS.lfr", vec![1, 2, 3]);
        vfs.write_file("recording/20261224_120000_Stage.lfr", vec![4, 5, 6]);
        let mut browser = ReplayBrowserScene::new();
        browser.refresh_from_vfs(&vfs);
        let ctrl = ControlConfig::authentic_defaults();
        let slots = [CharSlotUi::default(); 8];
        let mut input = InputState::new();
        let mut click = |browser: &mut ReplayBrowserScene, x: i16, y: i16| {
            input.on_mouse_move(x, y);
            input.on_mouse_left(true);
            input.on_mouse_left(false);
            let actions = browser.update(&mut input, &ctrl, &slots);
            input.end_tick();
            actions
        };

        // Next to the list, below its last line, and in the corners. See `crate::scenes`.
        for (x, y) in [
            (20, 130),
            (700, 130),
            (400, 120 + 2 * 34 + 5),
            (20, 20),
            (780, 580),
        ] {
            assert_eq!(click(&mut browser, x, y), vec![], "a click at ({x}, {y})");
        }
        let played = click(&mut browser, 400, 120 + 34 + 5);
        let second = HostAction::StartReplay("recording/20260101_000001_VS.lfr".into());
        assert!(played.contains(&second), "{played:?}");
    }
}
