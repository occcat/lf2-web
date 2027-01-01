//! Online rooms in the desktop shell: from the menu, or with `--room-join` and `--room-create`.

use lf2_app::{NetLobbyState, RoomCommand};
use lf2_core::constants::VirtualKey;

use crate::app_host::AppDesktopHost;
use crate::cli::CliConfig;
use crate::netplay::clock_seed;
use crate::room::{RoomClient, RoomEnd, Setup};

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
        match (command, self.room.as_mut()) {
            (RoomCommand::Enter { server, code }, _) => {
                if self.room_name.is_empty() {
                    self.room_name = default_name();
                }
                if code.is_empty() {
                    self.leave_usual_guests();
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

    /// Loads what a room plays, before it gives this computer a seat. A room decides that for
    /// everybody, whatever the player started the game with.
    fn load_setup_of_room(&mut self) {
        let wanted = self.room.as_ref().and_then(RoomClient::wanted_setup);
        let Some(Setup { edition, guests }) = wanted.cloned() else {
            return;
        };
        let missing = self.load_setup(edition, &guests).err();
        let Some(room) = self.room.as_mut() else {
            return;
        };
        let Some(err) = missing else {
            return room.setup_is_loaded(&mut self.app);
        };
        eprintln!("[lf2-desktop] {err}");
        let absent = if self.mounted.edition == edition {
            let mut guests = guests.iter().copied();
            guests.find(|guest| !self.mounted.guests.contains(guest))
        } else {
            Some(edition)
        };
        let text = match absent {
            Some(absent) => format!("No files of {} here, for this room.", absent.as_str()),
            None => "What this room plays cannot be loaded.".into(),
        };
        room.fail(&mut self.app, text);
    }

    /// Goes back to the choices of the lobby once the seat is gone. A run without a window ends
    /// with the first match, and says how it went.
    fn settle_room(&mut self) {
        self.load_setup_of_room();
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
        if !self.room_run {
            self.load_own();
        }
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
    use std::fs;
    use std::io::{BufRead, BufReader, Write};
    use std::net::{TcpListener, TcpStream};
    use std::path::PathBuf;
    use std::time::Duration;

    use lf2_app::{Lf2App, SceneId};
    use lf2_core::constants::Edition;
    use lf2_core::CtrlAction;
    use lf2_golden::assets::synthetic_vfs;
    use lf2_testkit::wait::poll_until;
    use serde_json::{json, Value};

    use super::*;
    use crate::host::{BgmCommand, DesktopEngineHost};
    use crate::library::tests::write_packed;
    use crate::library::Library;
    use crate::saved_controls;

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
    fn a_room_brings_its_guests_along_for_as_long_as_it_lasts() {
        let root = std::env::temp_dir().join(format!("lf2_room_guests_{}", std::process::id()));
        for (path, bytes) in synthetic_vfs().iter() {
            for folder in ["", "guest/ntsd"] {
                let file = root.join(folder).join(path);
                fs::create_dir_all(file.parent().unwrap()).unwrap();
                fs::write(file, bytes).unwrap();
            }
        }
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap().to_string();
        let mut host = AppDesktopHost::load(root.clone(), Edition::Vanilla).unwrap();
        host.app.set_gpu_drawing(true);
        let alone = host.app.online_build();
        let found = |guest: &str| json!({"type": "found", "edition": "vanilla", "code": "135790", "guests": [guest]});
        let guests = |host: &AppDesktopHost| host.app.guests().collect::<Vec<_>>();

        let args = ["--room-join", "135790", "--room-relay", &address];
        let cfg = CliConfig::parse_args(args.into_iter().chain(["--room-fighter", "ntsd:8"]));
        host.start_room(&cfg.unwrap()).unwrap();
        let mut relay = Relay::accept(&listener);
        assert_eq!(relay.hears(&mut host)["type"], "lookup");
        relay.says(found("ntsd"));
        let join = relay.hears(&mut host);
        assert_eq!(join["type"], "join");
        assert_eq!(join["build"], host.app.online_build());
        assert_ne!(join["build"], alone);
        assert_eq!(guests(&host), [Edition::Ntsd]);
        assert!(host.window_title().contains("vanilla + ntsd"));
        assert_eq!(host.app.router.scene, SceneId::NetLobby);

        relay.says(json!({"type": "seat", "ticket": "t", "code": "135790", "rev": 4}));
        let mut state = room("135790");
        state["guests"] = json!(["ntsd"]);
        relay.says(state);
        let select = json!({"type": "select", "fighter": 8, "team": 1, "home": "ntsd"});
        assert_eq!(relay.hears(&mut host), select);
        let notice = &host.app.router.net_lobby.room.notice;
        assert_eq!(notice, "Loaded for this room: ntsd.");

        // The next room, or a match on this computer, is without them again.
        tap(&mut host, VirtualKey::Escape);
        assert_eq!(relay.hears(&mut host), json!({"type": "leave"}));
        relay.says(json!({"type": "left"}));
        poll_until("the choices of the lobby", || {
            host.tick(1.0);
            host.room.is_none().then_some(())
        });
        assert_eq!(host.app.router.scene, SceneId::NetLobby);
        assert_eq!(host.app.router.net_lobby.state, NetLobbyState::Menu);
        assert_eq!(guests(&host), []);
        assert_eq!(host.app.online_build(), alone);
        assert!(!host.window_title().contains("ntsd"));

        // Nothing is broken by a room whose guests are not on this computer.
        host.start_room(&CliConfig::parse_args(args).unwrap())
            .unwrap();
        let mut relay = Relay::accept(&listener);
        assert_eq!(relay.hears(&mut host)["type"], "lookup");
        relay.says(found("ver3"));
        poll_until("the end", || {
            host.tick(1.0);
            host.room.is_none().then_some(())
        });
        let lobby = &host.app.router.net_lobby;
        assert_eq!(lobby.state, NetLobbyState::Error);
        assert_eq!(lobby.status_msg, "No files of ver3 here, for this room.");
        assert_eq!(host.app.online_build(), alone);
        fs::remove_dir_all(&root).unwrap();
    }

    /// Takes a seat in a room that plays `edition` with `guests`, and leaves it again.
    fn visits(
        host: &mut AppDesktopHost,
        edition: &str,
        guests: Value,
        during: impl Fn(&AppDesktopHost),
    ) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap().to_string();
        let args = ["--room-join", "135790", "--room-relay", &address];
        host.start_room(&CliConfig::parse_args(args).unwrap())
            .unwrap();
        let mut relay = Relay::accept(&listener);
        assert_eq!(relay.hears(host)["type"], "lookup");
        let found =
            json!({"type": "found", "edition": edition, "code": "135790", "guests": guests});
        relay.says(found);
        let join = relay.hears(host);
        assert_eq!(
            (&join["type"], &join["edition"]),
            (&json!("join"), &json!(edition))
        );
        assert_eq!(join["build"], host.app.online_build());
        relay.says(json!({"type": "seat", "ticket": "t", "code": "135790", "rev": 4}));
        let mut state = room("135790");
        state["edition"] = edition.into();
        state["guests"] = guests;
        relay.says(state);
        poll_until("the room", || {
            host.tick(1.0);
            (host.app.router.net_lobby.state == NetLobbyState::Room).then_some(())
        });
        during(host);
        tap(host, VirtualKey::Escape);
        assert_eq!(relay.hears(host), json!({"type": "leave"}));
        relay.says(json!({"type": "left"}));
        poll_until("the choices of the lobby", || {
            host.tick(1.0);
            host.room.is_none().then_some(())
        });
        assert_eq!(host.app.router.scene, SceneId::NetLobby);
    }

    #[test]
    fn a_room_brings_another_edition_along_for_as_long_as_it_lasts() {
        let root = std::env::temp_dir().join(format!("lf2_room_edition_{}", std::process::id()));
        let (own, controls) = (root.join("own"), root.join("controls"));
        write_packed(&own, &["vanilla", "ver3", "ntsd"], 1);
        let library = Library::new(own.clone(), Edition::Vanilla, None);
        let mut host = AppDesktopHost::load_from(library, None).unwrap();
        host.keep_controls_in(controls.clone());
        let up = |host: &AppDesktopHost| host.app.router.control_cfg.action_key(0, CtrlAction::Up);
        let default = up(&host);
        // The player has changed the keys of ver3 in an earlier run.
        let mut saved = host.app.router.control_cfg.clone();
        saved.players[0].keys[CtrlAction::Up as usize] = i32::from(b'T');
        saved_controls::write(&controls, Edition::Kate3, &saved.to_control_txt()).unwrap();

        host.app
            .vfs
            .write_file("data/pack.txt", b"from a pack".to_vec());
        let alone = (host.app.online_build(), host.window_title().to_string());
        while host.take_bgm_command().is_some() {}
        visits(&mut host, "ver3", json!(["ntsd"]), |host| {
            assert!(host.window_title().contains("ver3 + ntsd"));
            assert_eq!(host.app.edition(), Edition::Kate3);
            assert_eq!(up(host), i32::from(b'T'), "the keys of that edition");
            assert!(!host.app.vfs.exists("data/pack.txt"));
        });
        let first = host.take_bgm_command();
        assert_eq!(first, Some(BgmCommand::Edition(Edition::Kate3)));
        let back = (host.app.online_build(), host.window_title().to_string());
        assert_eq!(back, alone);
        assert_eq!(up(&host), default);
        assert!(host.app.vfs.exists("data/pack.txt"), "nothing was lost");

        // The same again, with what was read before still in place.
        visits(&mut host, "ntsd", json!([]), |host| {
            assert_eq!(up(host), default);
        });
        assert_eq!(host.app.online_build(), alone.0);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn the_usual_guests_stay_out_of_new_rooms_and_direct_matches() {
        let root = std::env::temp_dir().join(format!("lf2_usual_guests_{}", std::process::id()));
        write_packed(&root, &["ver3", "ntsd"], 1);
        let library = Library::new(root.clone(), Edition::Kate3, None);
        let guests = |host: &AppDesktopHost| host.app.guests().collect::<Vec<_>>();
        let start = |named| AppDesktopHost::load_from(library.clone(), named).unwrap();
        assert_eq!(guests(&start(Some(&[]))), []);
        let mut host = start(None);
        assert_eq!(guests(&host), [Edition::Ntsd]);

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap().to_string();
        let args = ["--room-create", "--room-relay", &address];
        let cfg = CliConfig::parse_args(args).unwrap();
        host.start_room(&cfg).unwrap();
        let create = Relay::accept(&listener).hears(&mut host);
        assert_eq!(create.get("guests"), None);
        assert_eq!(create["build"], host.app.online_build());
        poll_until("the end", || {
            host.tick(1.0);
            host.room.is_none().then_some(())
        });
        assert_eq!(guests(&host), [Edition::Ntsd]);

        // Those that the player named are another matter.
        let mut named = start(Some(&[Edition::Ntsd]));
        named.start_room(&cfg).unwrap();
        let create = Relay::accept(&listener).hears(&mut named);
        assert_eq!(create["guests"], json!(["ntsd"]));

        host.host_ip = std::net::Ipv4Addr::LOCALHOST.into();
        host.host_from_menu(0);
        assert!(host.lobby.is_some());
        assert_eq!(guests(&host), []);
        host.tick(33.0);
        assert_eq!(guests(&host), [], "not while somebody is awaited");
        host.lobby = None;
        host.app.router.change_scene(SceneId::Title, None);
        host.tick(33.0);
        assert_eq!(guests(&host), [Edition::Ntsd]);
        assert_eq!(host.app.router.scene, SceneId::Title);
        fs::remove_dir_all(&root).unwrap();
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
