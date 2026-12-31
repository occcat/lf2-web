//! Online rooms in the desktop shell: from the menu, or with `--room-join` and `--room-create`.

use lf2_app::{NetLobbyState, RoomCommand};
use lf2_core::constants::VirtualKey;

use crate::app_host::AppDesktopHost;
use crate::cli::CliConfig;
use crate::netplay::clock_seed;
use crate::room::{RoomClient, RoomEnd};

/// How often the relay is asked for news while there is a seat. A frame of a match takes 33 ms.
pub(crate) const ROOM_POLL_MS: f64 = 4.0;

/// The player in the list of the room, unless `--room-name` gives another one.
fn default_name() -> String {
    format!("Player{}", 100 + clock_seed() % 900)
}

impl AppDesktopHost {
    /// Does what `--room-join` and `--room-create` ask for.
    pub fn start_room(&mut self, cfg: &CliConfig) -> Result<(), String> {
        let code = match (&cfg.room_join, cfg.room_create) {
            (Some(code), _) => code.clone(),
            (None, true) => String::new(),
            (None, false) => return Ok(()),
        };
        if let Some(name) = &cfg.room_name {
            self.room_name = name.clone();
        }
        self.room_unattended = cfg.room_ready;
        if cfg.room_fighter.is_some() || cfg.room_team.is_some() {
            self.room_choice = Some((cfg.room_fighter, cfg.room_team));
        }
        self.room_run = cfg.headless;
        self.show_lobby();
        let lobby = &mut self.app.router.net_lobby;
        lobby.room_server = cfg.room_relay.clone();
        lobby.room_code = code;
        let _ = lobby.enter_room();
        eprintln!("[lf2-desktop] {}", lobby.status_msg);
        let (server, code) = (lobby.room_server.clone(), lobby.room_code.clone());
        self.room_command(RoomCommand::Enter { server, code });
        match (&self.room, self.app.router.net_lobby.state) {
            (None, NetLobbyState::Error) => Err(self.app.router.net_lobby.status_msg.clone()),
            _ => Ok(()),
        }
    }

    /// What the player asked of the room in the lobby.
    pub(crate) fn room_command(&mut self, command: RoomCommand) {
        if matches!(command, RoomCommand::Enter { .. }) && self.refuse_online() {
            return;
        }
        match (command, self.room.as_mut()) {
            (RoomCommand::Enter { server, code }, _) => {
                if self.room_name.is_empty() {
                    self.room_name = default_name();
                }
                match RoomClient::enter(&self.app, &server, &code, &self.room_name) {
                    Ok(mut room) => {
                        room.set_unattended(self.room_unattended);
                        if let Some((fighter, team)) = self.room_choice.take() {
                            room.set_choice(fighter, team);
                        }
                        self.room = Some(room);
                    }
                    Err(text) => self.fail_lobby(text, &"no room"),
                }
            }
            (RoomCommand::Adjust { item, step }, Some(room)) => {
                room.command(&mut self.app, item, step)
            }
            (RoomCommand::Choose(item), Some(room)) => room.command(&mut self.app, item, 1),
            (RoomCommand::Leave, Some(room)) => room.leave(&mut self.app),
            (_, None) => {}
        }
        self.settle_room();
    }

    /// Escape leaves a running room match when it is pressed twice.
    pub(crate) fn room_key(&mut self, vk: u8, down: bool) {
        if let Some(room) = self.room.as_mut().filter(|_| down) {
            if vk == VirtualKey::Escape.as_u8() {
                room.escape(&mut self.app);
                self.settle_room();
            }
        }
    }

    /// Lets the room work, `dt_ms` after the last call.
    pub(crate) fn poll_room(&mut self, dt_ms: f64) {
        if let Some(room) = self.room.as_mut() {
            room.tick(&mut self.app, dt_ms);
            self.settle_room();
        }
    }

    /// Goes back to the choices of the lobby once the seat is gone. A run without a window ends
    /// with the first match, and says how it went.
    fn settle_room(&mut self) {
        let Some(room) = self.room.as_ref() else {
            return;
        };
        if let Some(code) = room.code().filter(|_| self.room_run && !self.room_seated) {
            // Whoever started the run can tell the others where to go.
            println!("{{\"room\":\"{code}\",\"seated\":true}}");
            self.room_seated = true;
        }
        if let Some(over) = room.last_match().filter(|_| self.room_run) {
            let result = over
                .result
                .map_or_else(|| "null".into(), |result| result.to_string());
            println!(
                "{{\"room\":\"{}\",\"frame\":{},\"hash\":{},\"result\":{result},\"reason\":\"{}\"}}",
                room.code().unwrap_or_default(),
                over.frame,
                over.hash,
                over.reason
            );
            self.room_over = true;
        }
        let Some(end) = room.end().cloned() else {
            return;
        };
        self.room = None;
        self.room_over |= self.room_run;
        match end {
            RoomEnd::Left => {
                let lobby = &mut self.app.router.net_lobby;
                lobby.state = NetLobbyState::Menu;
                lobby.status_msg.clear();
                self.app.request_redraw();
            }
            RoomEnd::Failed(text) => {
                if self.room_run {
                    self.room_failure = Some(text.clone());
                }
                self.fail_lobby(text, &"the seat in the room is gone");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader, Write};
    use std::net::{TcpListener, TcpStream};
    use std::path::PathBuf;
    use std::time::Duration;

    use lf2_app::{Lf2App, SceneId};
    use lf2_core::constants::Edition;
    use lf2_golden::assets::synthetic_vfs;
    use lf2_testkit::wait::poll_until;
    use serde_json::{json, Value};

    use super::*;
    use crate::host::DesktopEngineHost;

    fn computer() -> AppDesktopHost {
        let mut app = Lf2App::new(Edition::Vanilla, false);
        app.vfs = synthetic_vfs();
        assert!(app.load_edition_internal(Edition::Vanilla, false) > 0);
        app.set_gpu_drawing(true);
        AppDesktopHost::new(app, PathBuf::new(), 0)
    }

    fn tap(host: &mut AppDesktopHost, key: VirtualKey) {
        host.on_key(key.as_u8(), true);
        host.on_key(key.as_u8(), false);
        assert!(host.tick(33.0));
    }

    /// The relay's end of the line of a computer.
    struct Relay(BufReader<TcpStream>);

    impl Relay {
        fn accept(listener: &TcpListener) -> Self {
            let (socket, _) = listener.accept().unwrap();
            socket
                .set_read_timeout(Some(Duration::from_millis(1)))
                .unwrap();
            Self(BufReader::new(socket))
        }

        /// The next message of `host` that is not a ping.
        fn hears(&mut self, host: &mut AppDesktopHost) -> Value {
            let mut line = String::new();
            poll_until("a message to the relay", || {
                host.tick(1.0);
                let _ = self.0.read_line(&mut line);
                let message: Option<Value> = serde_json::from_str(&line).ok();
                line.retain(|_| message.is_none());
                message.filter(|message| message["type"] != "ping")
            })
        }

        fn says(&mut self, message: Value) {
            let line = format!("{message}\n");
            self.0.get_mut().write_all(line.as_bytes()).unwrap();
        }
    }

    fn room(code: &str) -> Value {
        json!({
            "type": "room", "code": code, "edition": "vanilla", "phase": "lobby", "slot": 0,
            "config": {"mode": 0, "map": 2, "difficulty": 1, "delay": 3, "bots": []},
            "players": [{"name": "P", "team": 1, "fighter": 1, "ready": false, "connected": true}],
        })
    }

    #[test]
    fn a_room_is_opened_from_the_menu_and_left_with_escape() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut host = computer();
        assert_eq!(host.app.router.scene, SceneId::Title);
        host.app.router.title.cursor = 0;
        tap(&mut host, VirtualKey::Down);
        tap(&mut host, VirtualKey::Return);
        assert_eq!(host.app.router.scene, SceneId::NetLobby);

        // "Online Room", the address of the relay, and no number: a new room.
        host.app.router.net_lobby.cursor = 2;
        tap(&mut host, VirtualKey::Return);
        host.app.router.net_lobby.room_server = listener.local_addr().unwrap().to_string();
        tap(&mut host, VirtualKey::Return);
        assert!(host.room.is_none());
        tap(&mut host, VirtualKey::Return);
        assert_eq!(
            host.app.router.net_lobby.state,
            NetLobbyState::RoomConnecting
        );
        assert!(
            host.ms_until_next_step() <= ROOM_POLL_MS,
            "the relay is not kept waiting"
        );

        let mut relay = Relay::accept(&listener);
        let create = relay.hears(&mut host);
        assert_eq!(create["type"], "create");
        assert_eq!(create["build"], host.app.online_build());
        let name = create["name"].as_str().unwrap();
        assert!(name.starts_with("Player") && name.len() == 9, "{name}");
        relay.says(json!({"type": "seat", "ticket": "t", "code": "246810"}));
        relay.says(room("246810"));
        poll_until("the room on the screen", || {
            host.tick(1.0);
            (host.app.router.net_lobby.state == NetLobbyState::Room).then_some(())
        });
        assert!(host
            .app
            .router
            .net_lobby
            .room
            .title
            .starts_with("ROOM 246810"));

        // The keys of the first player work the lines of the room.
        let attack = host.app.router.control_cfg.players[0].keys[5] as u8;
        host.on_key(attack, true);
        host.on_key(attack, false);
        let select = relay.hears(&mut host);
        assert_eq!(select, json!({"type": "select", "fighter": 2, "team": 1}));

        tap(&mut host, VirtualKey::Escape);
        assert_eq!(relay.hears(&mut host), json!({"type": "leave"}));
        relay.says(json!({"type": "left"}));
        poll_until("the choices of the lobby", || {
            host.tick(1.0);
            host.room.is_none().then_some(())
        });
        assert_eq!(host.app.router.net_lobby.state, NetLobbyState::Menu);
        assert!(host.ms_until_next_step() > ROOM_POLL_MS);
    }

    #[test]
    fn a_room_is_joined_from_the_command_line_and_a_refusal_is_shown_in_the_lobby() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap().to_string();
        let mut host = computer();
        let cfg = [
            "--room-join",
            "135790",
            "--room-relay",
            &address,
            "--room-name",
            "Ann",
        ];
        host.start_room(&CliConfig::parse_args(cfg).unwrap())
            .unwrap();
        assert_eq!(host.app.router.scene, SceneId::NetLobby);
        assert_eq!(
            host.app.router.net_lobby.state,
            NetLobbyState::RoomConnecting
        );

        let mut relay = Relay::accept(&listener);
        let lookup = relay.hears(&mut host);
        assert_eq!(lookup, json!({"v": 1, "type": "lookup", "code": "135790"}));
        relay.says(json!({"type": "found", "edition": "vanilla", "code": "135790"}));
        let join = relay.hears(&mut host);
        assert_eq!(
            (&join["type"], &join["name"]),
            (&json!("join"), &json!("Ann"))
        );
        relay.says(json!({"type": "error", "error": "游戏版本、引擎或玩法资源不一致"}));
        poll_until("the refusal", || {
            host.tick(1.0);
            host.room.is_none().then_some(())
        });
        let lobby = &host.app.router.net_lobby;
        assert_eq!(lobby.state, NetLobbyState::Error);
        assert_eq!(
            lobby.status_msg,
            "Other edition, program version or game data."
        );
        assert_eq!(
            host.failure(),
            None,
            "only a run without a window ends with it"
        );
    }

    #[test]
    fn the_host_passes_on_a_match_with_rollback_and_lets_go_of_the_keys() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap().to_string();
        let mut host = computer();
        assert!(!host.others_wait());
        let cfg = ["--room-create", "--room-relay", &address];
        host.start_room(&CliConfig::parse_args(cfg).unwrap())
            .unwrap();
        let mut relay = Relay::accept(&listener);
        assert_eq!(relay.hears(&mut host)["config"]["rollback"], true);
        relay.says(json!({"type": "seat", "ticket": "t", "code": "246810", "rev": 3}));
        relay.says(json!({
            "type": "prepare", "game": "match", "epoch": 1, "seed": 77, "frame": 0,
            "config": room("246810")["config"], "slots": [1 | 1 << 16, 7 | 2 << 16], "slot": 0,
            "rollback": lf2_app::ROLLBACK_RULES,
        }));
        assert_eq!(relay.hears(&mut host)["type"], "check");
        relay.says(json!({"type": "go", "game": "match", "epoch": 1, "frame": 0}));

        // Nobody draws a picture here, and the match runs all the same.
        let ticks = |host: &AppDesktopHost| host.app.world.tick_count;
        for _ in 0..3 {
            let before = ticks(&host);
            let sent = relay.hears(&mut host);
            assert_eq!(
                (&sent["type"], &sent["out"][0][0]),
                (&json!("dgram"), &json!(1))
            );
            assert_eq!(ticks(&host), before + 1);
        }

        let right = host.app.router.control_cfg.players[0].keys[4] as u8;
        host.on_key(right, true);
        let keys = |host: &AppDesktopHost| {
            let rollback = host.app.rollback.as_ref().unwrap();
            (rollback.held, rollback.pressed)
        };
        assert_eq!(keys(&host), (0x10, 0x10));
        host.on_focus_lost();
        assert_eq!(keys(&host), (0, 0), "the window has lost the keyboard");
        assert!(host.others_wait(), "or nobody could rely on its timers");
    }
}
