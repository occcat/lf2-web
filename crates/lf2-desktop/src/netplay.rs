//! Direct matches between two computers, started from the menu or with `--net-host` and
//! `--net-connect`. Both show the network lobby until the other player is there.

use std::net::{IpAddr, SocketAddr};
use std::time::{SystemTime, UNIX_EPOCH};

use lf2_app::{NetLobbyState, SceneId};
use lf2_core::constants::Edition;
use lf2_net::{
    encode_relay_control, LobbyFailure, LobbyState, MatchLobby, PeerId, UdpTransport,
    RELAY_CMD_JOIN,
};

use crate::app_host::AppDesktopHost;
use crate::cli::CliConfig;

/// Settings of every direct match: versus mode, a random arena, normal difficulty, two players.
const MODE: i32 = 0;
const RANDOM_ARENA: i32 = 99;
const DIFFICULTY: i32 = 1;
const PLAYER_MASK: u32 = 0b11;

impl AppDesktopHost {
    /// Does what `--net-host`, `--net-connect` and `--net-relay` ask for.
    pub fn start_netplay(&mut self, cfg: &CliConfig) -> Result<(), String> {
        if let Some(relay) = &cfg.net_relay {
            return self.start_relayed_match(cfg, relay);
        }
        if let Some(bind_addr) = &cfg.net_host {
            if cfg.net_connect.is_some() {
                eprintln!(
                    "[lf2-desktop] --net-connect is ignored: a host learns the guest's address"
                );
            }
            let failed = |err| format!("cannot host on '{bind_addr}': {err}");
            let lobby = MatchLobby::host(bind_addr, self.app.game_identity(), cfg.net_seed)
                .map_err(failed)?;
            let bound = lobby.local_addr().map_err(failed)?;
            self.show_lobby();
            let screen = &mut self.app.router.net_lobby;
            if !bound.ip().is_unspecified() {
                screen.local_ip = bound.ip().to_string();
            }
            let _ = screen.start_host(false, bound.port());
            self.wait_in(lobby);
        } else if let Some(host) = &cfg.net_connect {
            let addr: SocketAddr = host
                .parse()
                .map_err(|err| format!("invalid --net-connect '{host}': {err}"))?;
            let lobby = MatchLobby::join(addr, self.app.game_identity())
                .map_err(|err| format!("cannot connect to {addr}: {err}"))?;
            self.show_lobby();
            let (ip, port) = (addr.ip().to_string(), addr.port());
            let _ = self.app.router.net_lobby.connect_client(false, &ip, port);
            self.wait_in(lobby);
        }
        Ok(())
    }

    /// "Host Game" in the lobby.
    pub(crate) fn host_from_menu(&mut self, port: u16) {
        if self.refuse_online() {
            return;
        }
        let bind_addr = SocketAddr::new(self.host_ip, port).to_string();
        match MatchLobby::host(&bind_addr, self.app.game_identity(), clock_seed()) {
            Ok(lobby) => self.wait_in(lobby),
            Err(err) => {
                let text = format!("Cannot open UDP port {port}. Is it in use?");
                self.fail_lobby(text, &err);
            }
        }
    }

    /// "Connect to Opponent" in the lobby, with the address as it was typed.
    pub(crate) fn join_from_menu(&mut self, ip: &str, port: u16) {
        if self.refuse_online() {
            return;
        }
        let Ok(ip) = ip.parse::<IpAddr>() else {
            let text = "Not an IP address. Example: 192.168.1.20:12345";
            self.fail_lobby(text.into(), &ip);
            return;
        };
        match MatchLobby::join(SocketAddr::new(ip, port), self.app.game_identity()) {
            Ok(lobby) => self.wait_in(lobby),
            Err(err) => self.fail_lobby("Cannot open a UDP port to connect from.".into(), &err),
        }
    }

    /// Lets the lobby work, `dt_ms` after the last call, and starts the match once it is ready.
    pub(crate) fn poll_lobby(&mut self, dt_ms: f64) {
        let Some(lobby) = self.lobby.as_mut() else {
            return;
        };
        match lobby.poll(dt_ms) {
            LobbyState::Waiting => {
                let hint = lobby.refused().map(refusal_text).unwrap_or_default();
                if hint != self.app.router.net_lobby.hint {
                    if !hint.is_empty() {
                        eprintln!("[lf2-desktop] {hint}");
                    }
                    self.app.router.net_lobby.hint = hint;
                    self.app.request_redraw();
                }
            }
            LobbyState::Ready => self.start_match(),
            LobbyState::Failed(failure) => {
                let text = failure_text(&failure, self.app.edition());
                self.fail_lobby(text, &"the match did not start");
            }
        }
    }

    fn start_match(&mut self) {
        let Some(start) = self.lobby.take().map(MatchLobby::start) else {
            return;
        };
        if self.begin_rollback(start.transport, start.local_slot, start.seed) {
            // The address that the player typed has an opponent behind it.
            if self.app.router.net_lobby.state == NetLobbyState::ClientConnecting {
                self.app.router.net_lobby.remember_host();
            }
            eprintln!(
                "[lf2-desktop] match started as player {} (seed {:#x})",
                start.local_slot + 1,
                start.seed
            );
        } else {
            self.fail_lobby("The match could not be started.".into(), &"no game data");
        }
    }

    fn begin_rollback(&mut self, transport: UdpTransport, local_slot: u8, seed: u32) -> bool {
        self.app.rollback_begin_udp(
            MODE,
            RANDOM_ARENA,
            DIFFICULTY,
            seed,
            i32::from(local_slot),
            PLAYER_MASK,
            transport,
        )
    }

    /// Starts at once: the relay only forwards the datagrams of a match, so the two sides cannot
    /// find each other in a lobby. They have to be given the same `--net-seed`.
    fn start_relayed_match(&mut self, cfg: &CliConfig, relay: &str) -> Result<(), String> {
        let (bind_addr, local_slot, remote_slot) = match &cfg.net_host {
            Some(bind_addr) => (bind_addr.as_str(), 0, 1),
            None => ("0.0.0.0:0", 1, 0),
        };
        let mut transport = UdpTransport::bind(bind_addr)
            .map_err(|err| format!("UDP rollback transport bind failed: {err}"))?;
        if let Some(peer) = &cfg.net_connect {
            let addr = peer
                .parse()
                .map_err(|err| format!("invalid --net-connect '{peer}': {err}"))?;
            transport.register_peer(PeerId(remote_slot), addr);
        }
        let relay_addr: SocketAddr = relay
            .parse()
            .map_err(|err| format!("invalid --net-relay '{relay}': {err}"))?;
        transport.set_relay(relay_addr);
        let join = encode_relay_control(RELAY_CMD_JOIN, cfg.net_room, PeerId(local_slot));
        let _ = transport.send_raw_to(relay_addr, &join);
        let started = self.begin_rollback(transport, local_slot, cfg.net_seed);
        eprintln!(
            "[lf2-desktop] match through relay {relay_addr} as player {} (started={started})",
            local_slot + 1
        );
        Ok(())
    }

    pub(crate) fn show_lobby(&mut self) {
        let router = &mut self.app.router;
        router.change_scene(SceneId::NetLobby, None);
        let ip = lf2_net::local_ip().map_or_else(|| "127.0.0.1".into(), |ip| ip.to_string());
        router.net_lobby.enter(ip);
        self.app.request_redraw();
    }

    fn wait_in(&mut self, lobby: MatchLobby) {
        let addr = lobby.local_addr();
        eprintln!(
            "[lf2-desktop] {} (UDP {})",
            self.app.router.net_lobby.status_msg,
            addr.map_or_else(|err| err.to_string(), |addr| addr.to_string())
        );
        self.lobby = Some(lobby);
    }

    /// Says so in the lobby if this game can only be played offline.
    pub(crate) fn refuse_online(&mut self) -> bool {
        let reason = self.offline_only();
        if let Some(text) = reason {
            self.fail_lobby(text.into(), &"the others would need the same guests");
        }
        reason.is_some()
    }

    /// Goes back to the choices of the lobby, with `text` below them.
    pub(crate) fn fail_lobby(&mut self, text: String, detail: &dyn std::fmt::Display) {
        eprintln!("[lf2-desktop] {text} ({detail})");
        self.lobby = None;
        self.app.router.net_lobby.mark_error(text);
        self.app.request_redraw();
    }
}

/// At most 50 characters fit into the lobby.
fn failure_text(failure: &LobbyFailure, edition: Edition) -> String {
    match failure {
        LobbyFailure::NoAnswer(addr) => format!("No answer from {addr}"),
        LobbyFailure::OtherEdition(theirs) => format!(
            "The host plays edition {}, this is {}.",
            Edition::from_index(i32::from(*theirs)).as_str(),
            edition.as_str()
        ),
        LobbyFailure::OtherVersion => "The host runs another version of this program.".into(),
        LobbyFailure::OtherData => "The host has other game data files.".into(),
        LobbyFailure::Occupied => "The host is playing with somebody else.".into(),
    }
}

/// What a host sees when it had to send a guest away. The same limit applies.
fn refusal_text(why: &LobbyFailure) -> String {
    match why {
        LobbyFailure::OtherEdition(theirs) => format!(
            "Refused a player with edition {}.",
            Edition::from_index(i32::from(*theirs)).as_str()
        ),
        LobbyFailure::OtherData => "Refused a player with other game data files.".into(),
        LobbyFailure::OtherVersion | LobbyFailure::NoAnswer(_) | LobbyFailure::Occupied => {
            "Refused a player with another version.".into()
        }
    }
}

/// A different match every time.
pub fn clock_seed() -> u32 {
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    now.map_or(1, |now| now.as_secs() as u32 ^ now.subsec_nanos())
}

#[cfg(test)]
mod tests {
    use std::net::{Ipv4Addr, UdpSocket};
    use std::path::PathBuf;
    use std::sync::Arc;

    use lf2_app::{Lf2App, NetLobbyState, RoomCommand};
    use lf2_core::constants::VirtualKey;
    use lf2_data::guest_path;
    use lf2_golden::assets::synthetic_vfs;
    use lf2_net::JOIN_TIMEOUT_MS;
    use lf2_testkit::wait::poll_until;

    use super::*;
    use crate::host::DesktopEngineHost;

    fn computer(edition: Edition) -> AppDesktopHost {
        let mut app = Lf2App::new(edition, false);
        app.vfs = synthetic_vfs();
        assert!(app.load_edition_internal(edition, false) > 0);
        // Nobody looks at the pictures, so do not draw them.
        app.set_gpu_drawing(true);
        let mut host = AppDesktopHost::new(app, PathBuf::new(), 0);
        host.host_ip = Ipv4Addr::LOCALHOST.into();
        host
    }

    /// Both players would need the same guests, and nothing makes sure of that yet.
    #[test]
    fn with_guests_the_lobby_says_that_this_is_for_one_computer() {
        let mut app = Lf2App::new(Edition::Vanilla, false);
        app.vfs = synthetic_vfs();
        for (path, bytes) in synthetic_vfs().iter() {
            app.vfs.write_file(&guest_path(Edition::Ntsd, path), bytes);
        }
        app.set_guests("ntsd");
        assert!(app.load_edition_internal(Edition::Vanilla, false) > 0);
        app.set_gpu_drawing(true);
        let mut host = AppDesktopHost::new(app, PathBuf::new(), 0);
        host.host_ip = Ipv4Addr::LOCALHOST.into();
        assert!(host.window_title().contains("vanilla + ntsd"));

        let refused = |host: &mut AppDesktopHost| {
            assert!(host.lobby.is_none() && host.room.is_none());
            let lobby = &mut host.app.router.net_lobby;
            assert_eq!(lobby.state, NetLobbyState::Error);
            assert!(lobby.status_msg.contains("--guests"));
            assert!(lobby.status_msg.len() <= 50, "{}", lobby.status_msg);
            lobby.status_msg.clear();
        };
        open_lobby(&mut host, 0);
        tap_key(&mut host, VirtualKey::Return);
        refused(&mut host);
        connect(&mut host, "127.0.0.1");
        refused(&mut host);
        let (server, code) = ("127.0.0.1".to_string(), String::new());
        host.room_command(RoomCommand::Enter { server, code });
        refused(&mut host);
    }

    fn tap(host: &mut AppDesktopHost, vk: u8) {
        host.on_key(vk, true);
        host.on_key(vk, false);
        assert!(host.tick(33.0));
    }

    fn tap_key(host: &mut AppDesktopHost, key: VirtualKey) {
        tap(host, key.as_u8());
    }

    /// Chooses "Network Game" on the title screen. The lobby will use `port`.
    fn open_lobby(host: &mut AppDesktopHost, port: u16) {
        assert_eq!(host.app.router.scene, SceneId::Title);
        host.app.router.title.cursor = 0;
        tap_key(host, VirtualKey::Down);
        tap_key(host, VirtualKey::Return);
        assert_eq!(host.app.router.scene, SceneId::NetLobby);
        host.app.router.net_lobby.default_port = port;
    }

    /// Chooses "Connect to Opponent" and types `address`.
    fn connect(host: &mut AppDesktopHost, address: &str) {
        host.app.router.net_lobby.cursor = 0;
        tap_key(host, VirtualKey::Down);
        tap_key(host, VirtualKey::Return);
        for c in address.bytes() {
            let dot = VirtualKey::OemPeriod.as_u8();
            tap(host, if c == b'.' { dot } else { c });
        }
        tap_key(host, VirtualKey::Return);
    }

    /// Chooses "Host Game". Returns the port that is open now.
    fn host_game(host: &mut AppDesktopHost) -> u16 {
        tap_key(host, VirtualKey::Return);
        lobby_port(host)
    }

    fn lobby_port(host: &AppDesktopHost) -> u16 {
        let lobby = host.lobby.as_ref().expect("a lobby that waits");
        lobby.local_addr().unwrap().port()
    }

    /// Ticks both computers until the match has run for a while, with both players on the move.
    fn play(computers: &mut [AppDesktopHost; 2]) {
        poll_until("the match to run", || {
            let mut ticks = [0; 2];
            for (host, ticks) in computers.iter_mut().zip(&mut ticks) {
                if host.app.is_rollback_active() {
                    host.on_key(b'D', true);
                }
                assert!(host.tick(33.0));
                if let Some(rb) = &host.app.rollback {
                    assert!(rb.session.last_desync.is_none());
                    *ticks = rb.session.confirmed_tick();
                }
            }
            (ticks[0] > 30 && ticks[1] > 30).then_some(())
        });
        let [host, guest] = computers.each_ref().map(|c| c.app.rollback.as_ref());
        let (host, guest) = (host.unwrap(), guest.unwrap());
        assert_eq!((host.local_slot, guest.local_slot), (0, 1));
        assert_eq!(host.seed, guest.seed);
    }

    fn error_in(host: &AppDesktopHost) -> &str {
        let lobby = &host.app.router.net_lobby;
        assert_eq!(lobby.state, NetLobbyState::Error);
        assert!(host.lobby.is_none());
        assert!(lobby.status_msg.is_ascii() && lobby.status_msg.len() <= 50);
        &lobby.status_msg
    }

    #[test]
    fn a_match_can_be_hosted_and_joined_from_the_menu() {
        let mut computers = [Edition::Vanilla; 2].map(computer);
        let [host, guest] = &mut computers;
        open_lobby(host, 0);
        let port = host_game(host);
        let taken = UdpSocket::bind((Ipv4Addr::LOCALHOST, port));
        assert!(taken.is_err(), "the game listens on port {port}");

        open_lobby(guest, port);
        connect(guest, "127.0.0.1");
        play(&mut computers);

        // The other player is gone. Escape ends the wait, and the menu works again.
        let [host, guest] = computers;
        drop(guest);
        let mut host = host;
        host.on_key(b'D', false);
        poll_until("the match to stop", || {
            tap_key(&mut host, VirtualKey::Escape);
            (!host.app.is_rollback_active()).then_some(())
        });
        assert_eq!(host.app.router.scene, SceneId::Title);
        open_lobby(&mut host, 0);
    }

    #[test]
    fn a_match_can_be_hosted_and_joined_from_the_command_line() {
        let mut computers = [Edition::Ntsd; 2].map(computer);
        let [host, guest] = &mut computers;
        let cfg = CliConfig::parse_args(["--net-host", "127.0.0.1:0", "--net-seed", "77"]);
        host.start_netplay(&cfg.unwrap()).unwrap();
        let address = format!("127.0.0.1:{}", lobby_port(host));
        assert_eq!(host.app.router.scene, SceneId::NetLobby);
        assert!(host.app.router.net_lobby.status_msg.ends_with(&address));
        let cfg = CliConfig::parse_args(["--net-connect", &address]);
        guest.start_netplay(&cfg.unwrap()).unwrap();
        play(&mut computers);
        assert_eq!(computers[1].app.rollback.as_ref().unwrap().seed, 77);
    }

    #[test]
    fn leaving_the_lobby_closes_the_port() {
        let mut host = computer(Edition::Vanilla);
        open_lobby(&mut host, 0);
        let port = host_game(&mut host);
        tap_key(&mut host, VirtualKey::Escape);
        assert_eq!(host.app.router.scene, SceneId::Title);
        assert!(host.lobby.is_none());
        UdpSocket::bind((Ipv4Addr::LOCALHOST, port)).expect("the port is free again");
    }

    #[test]
    fn every_text_about_a_failure_is_its_own_and_fits_the_lobby() {
        let failures = [
            LobbyFailure::NoAnswer("255.255.255.255:65535".parse().unwrap()),
            LobbyFailure::Occupied,
            LobbyFailure::OtherEdition(0),
            LobbyFailure::OtherVersion,
            LobbyFailure::OtherData,
        ];
        let mut texts: Vec<_> = (failures.iter())
            .map(|failure| failure_text(failure, Edition::Vanilla))
            .chain(failures[2..].iter().map(refusal_text))
            .collect();
        assert!(texts.iter().all(|text| text.is_ascii() && text.len() <= 50));
        texts.sort();
        texts.dedup();
        assert_eq!(texts.len(), 8);
    }

    #[test]
    fn the_lobby_says_why_there_is_no_match() {
        let mut host = computer(Edition::Vanilla);
        open_lobby(&mut host, 0);
        let port = host_game(&mut host);

        let mut other = computer(Edition::Vanilla);
        open_lobby(&mut other, port);
        tap_key(&mut other, VirtualKey::Return);
        let expected = format!("Cannot open UDP port {port}. Is it in use?");
        assert_eq!(error_in(&other), expected);

        connect(&mut other, "127.0.1");
        assert!(error_in(&other).starts_with("Not an IP address."));

        let mut naruto = computer(Edition::Ntsd);
        let mut modded = computer(Edition::Vanilla);
        let db = modded.app.db.as_mut().unwrap();
        Arc::make_mut(db).gameplay_digest += 1;
        assert!(host.app.router.net_lobby.hint.is_empty());
        for (guest, told_to_guest, told_to_host) in [
            (
                &mut naruto,
                "The host plays edition vanilla, this is ntsd.",
                "Refused a player with edition ntsd.",
            ),
            (
                &mut modded,
                "The host has other game data files.",
                "Refused a player with other game data files.",
            ),
        ] {
            open_lobby(guest, port);
            connect(guest, "127.0.0.1");
            poll_until("the refusal", || {
                host.tick(0.0);
                guest.tick(0.0);
                guest.lobby.is_none().then_some(())
            });
            assert_eq!(error_in(guest), told_to_guest);
            let lobby = &host.app.router.net_lobby;
            assert_eq!(lobby.state, NetLobbyState::HostWaiting, "still waiting");
            assert_eq!(lobby.hint, told_to_host);
        }

        drop(host);
        connect(&mut naruto, "127.0.0.1");
        naruto.tick(JOIN_TIMEOUT_MS + 1.0);
        assert_eq!(
            error_in(&naruto),
            format!("No answer from 127.0.0.1:{port}")
        );
    }
}
