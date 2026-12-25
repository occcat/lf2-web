//! Brings the two players of a direct UDP match together before [`crate::GgpoSession`] starts.
//!
//! The session needs to know who plays, with which seed, and where to send its datagrams. Of
//! these, a host only knows the seed, and a guest only knows the host's address. They tell each
//! other here:
//!
//! 1. The guest sends `JOIN` until it hears back.
//! 2. The host answers with `OFFER`, which carries the seed, or with `REFUSE` if the two do not play
//!    by the same rules and data ([`GameIdentity`]), or if it plays with somebody else.
//! 3. The guest sends `READY` and starts. The host starts once it knows that its offer arrived:
//!    from `READY`, or from the first inputs of the match if that got lost.
//!
//! Every datagram has [`LOBBY_BYTES`] bytes: magic, kind, protocol version, edition, and three
//! `u32` little-endian: the seed, the engine and the gameplay data. The magic keeps them apart from
//! [`InputDatagram`]s and relay control datagrams, so ones that arrive late do no harm to a running
//! match. Up to protocol version `0x54` they ended after the seed. Both sides only read what they
//! know, so they still find out that their versions differ.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, UdpSocket};

use crate::identity::GameIdentity;
use crate::protocol::InputDatagram;
use crate::transport::{NetError, PeerId, UdpTransport};

/// Magic byte of the datagrams exchanged before a match.
pub const LOBBY_MAGIC: u8 = 0x53;

/// Size of these datagrams.
pub const LOBBY_BYTES: usize = 16;

/// What every version has sent so far.
const OLDEST_LOBBY_BYTES: usize = 8;

/// Builds that cannot play with each other already find out here.
const PROTOCOL_VERSION: u8 = InputDatagram::MAGIC_VER;

const _: () = assert!(InputDatagram::MAGIC_VER != LOBBY_MAGIC);

const KIND_JOIN: u8 = 1;
const KIND_OFFER: u8 = 2;
const KIND_READY: u8 = 3;
const KIND_REFUSE: u8 = 4;

/// Pause between two `JOIN`s.
const JOIN_INTERVAL_MS: f64 = 250.0;

/// How long a guest waits for an answer.
pub const JOIN_TIMEOUT_MS: f64 = 10_000.0;

/// How long a host keeps the seat for a guest that has stopped sending. Loading the match before
/// the first inputs takes a while on slow computers.
const GUEST_TIMEOUT_MS: f64 = 15_000.0;

/// Seats of the two players.
const HOST_SLOT: u8 = 0;
const GUEST_SLOT: u8 = 1;

/// Why a guest and a host cannot play together.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LobbyFailure {
    /// Nobody answered at this address.
    NoAnswer(SocketAddr),
    /// The host has found somebody else to play with.
    Occupied,
    /// The other side runs this edition instead of ours.
    OtherEdition(u8),
    /// The other side runs another version of the program: its protocol or its simulation differ.
    OtherVersion,
    /// The other side has other gameplay data for this edition.
    OtherData,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LobbyState {
    /// The other player is not there yet.
    Waiting,
    /// Both sides know everything, call [`MatchLobby::start`].
    Ready,
    Failed(LobbyFailure),
}

/// What the match has to be started with. The peers are registered in `transport`.
pub struct MatchStart {
    pub transport: UdpTransport,
    pub local_slot: u8,
    pub seed: u32,
}

enum Role {
    Host {
        /// The guest that has our offer, and how long it has been silent.
        guest: Option<(SocketAddr, f64)>,
        /// Why the last one that did not fit was sent away.
        refused: Option<LobbyFailure>,
    },
    Guest {
        host: SocketAddr,
        waited_ms: f64,
        until_join_ms: f64,
        /// The host has said that it plays with somebody else.
        occupied: bool,
    },
}

/// One side of a match that has not started yet. Dropping it closes the socket.
pub struct MatchLobby {
    transport: UdpTransport,
    game: GameIdentity,
    seed: u32,
    role: Role,
}

impl MatchLobby {
    /// Waits on `bind_addr` for a guest. The match will use `seed`.
    pub fn host(bind_addr: &str, game: GameIdentity, seed: u32) -> Result<Self, NetError> {
        Ok(Self {
            transport: UdpTransport::bind(bind_addr)?,
            game,
            seed,
            role: Role::Host {
                guest: None,
                refused: None,
            },
        })
    }

    /// Asks the host at `host` to play.
    pub fn join(host: SocketAddr, game: GameIdentity) -> Result<Self, NetError> {
        let own_ip = own_ip_for(host.ip(), local_ip());
        Ok(Self {
            transport: UdpTransport::bind(&SocketAddr::new(own_ip, 0).to_string())?,
            game,
            seed: 0,
            role: Role::Guest {
                host,
                waited_ms: 0.0,
                until_join_ms: 0.0,
                occupied: false,
            },
        })
    }

    /// The address this side receives on.
    pub fn local_addr(&self) -> Result<SocketAddr, NetError> {
        self.transport.local_addr()
    }

    /// Why the last guest that a host had to send away did not fit. The host goes on waiting.
    pub fn refused(&self) -> Option<&LobbyFailure> {
        match &self.role {
            Role::Host { refused, .. } => refused.as_ref(),
            Role::Guest { .. } => None,
        }
    }

    /// Handles what has arrived, `dt_ms` after the last call. After [`LobbyState::Ready`] or
    /// [`LobbyState::Failed`] there is nothing left to poll for.
    pub fn poll(&mut self, dt_ms: f64) -> LobbyState {
        let mut buf = [0u8; 128];
        while let Some((from, len)) = self.transport.recv_raw_from(&mut buf) {
            let state = self.receive(from, &buf[..len]);
            if state != LobbyState::Waiting {
                return state;
            }
        }
        self.pass_time(dt_ms)
    }

    /// Hands over the socket, with the other player registered as peer.
    pub fn start(mut self) -> MatchStart {
        let (local_slot, remote_slot, remote) = match self.role {
            Role::Host { guest, .. } => (HOST_SLOT, GUEST_SLOT, guest.map(|(addr, _)| addr)),
            Role::Guest { host, .. } => (GUEST_SLOT, HOST_SLOT, Some(host)),
        };
        if let Some(addr) = remote {
            self.transport.register_peer(PeerId(remote_slot), addr);
        }
        MatchStart {
            transport: self.transport,
            local_slot,
            seed: self.seed,
        }
    }

    fn receive(&mut self, from: SocketAddr, data: &[u8]) -> LobbyState {
        let lobby = decode(data);
        let conflict = lobby.as_ref().and_then(|msg| msg.conflict_with(self.game));
        match &mut self.role {
            Role::Host { guest, refused } => {
                let has_offer = guest.is_some_and(|(addr, _)| addr == from);
                match lobby {
                    Some(msg) if msg.kind == KIND_JOIN => {
                        if conflict.is_some() {
                            *refused = conflict;
                            self.send(from, KIND_REFUSE);
                        } else if has_offer || guest.is_none() {
                            *guest = Some((from, 0.0));
                            *refused = None;
                            self.send(from, KIND_OFFER);
                        } else {
                            // If the seat gets free, the next JOIN is answered with an offer.
                            self.send(from, KIND_REFUSE);
                        }
                    }
                    Some(msg) if msg.kind == KIND_READY && has_offer => {
                        return LobbyState::Ready;
                    }
                    None if data.first() == Some(&InputDatagram::MAGIC_VER) && has_offer => {
                        return LobbyState::Ready;
                    }
                    _ => {}
                }
            }
            Role::Guest { host, occupied, .. } => {
                // A host in several networks, such as a VPN, may answer from another address than
                // the one it was asked at. So any answer counts, but `host` stays the address to
                // send to: that way is known to work.
                let host = *host;
                let Some(msg) = lobby else {
                    return LobbyState::Waiting;
                };
                match msg.kind {
                    KIND_OFFER => {
                        self.seed = msg.seed;
                        self.send(host, KIND_READY);
                        return LobbyState::Ready;
                    }
                    KIND_REFUSE => match conflict {
                        Some(conflict) => return LobbyState::Failed(conflict),
                        None => *occupied = true,
                    },
                    _ => {}
                }
            }
        }
        LobbyState::Waiting
    }

    fn pass_time(&mut self, dt_ms: f64) -> LobbyState {
        match &mut self.role {
            Role::Host { guest, .. } => {
                if let Some((_, silent_ms)) = guest {
                    *silent_ms += dt_ms;
                    if *silent_ms > GUEST_TIMEOUT_MS {
                        *guest = None;
                    }
                }
            }
            Role::Guest {
                host,
                waited_ms,
                until_join_ms,
                occupied,
            } => {
                let host = *host;
                *waited_ms += dt_ms;
                if *waited_ms > JOIN_TIMEOUT_MS {
                    return LobbyState::Failed(if *occupied {
                        LobbyFailure::Occupied
                    } else {
                        LobbyFailure::NoAnswer(host)
                    });
                }
                *until_join_ms -= dt_ms;
                if *until_join_ms <= 0.0 {
                    *until_join_ms = JOIN_INTERVAL_MS;
                    self.send(host, KIND_JOIN);
                }
            }
        }
        LobbyState::Waiting
    }

    /// A datagram that does not get out is like one that got lost: it is sent again if needed.
    fn send(&self, to: SocketAddr, kind: u8) {
        let data = encode(kind, self.game, self.seed);
        let _ = self.transport.send_raw_to(to, &data);
    }
}

fn encode(kind: u8, game: GameIdentity, seed: u32) -> [u8; LOBBY_BYTES] {
    let mut data = [0u8; LOBBY_BYTES];
    data[..4].copy_from_slice(&[LOBBY_MAGIC, kind, PROTOCOL_VERSION, game.edition]);
    data[4..8].copy_from_slice(&seed.to_le_bytes());
    data[8..12].copy_from_slice(&game.engine.to_le_bytes());
    data[12..].copy_from_slice(&game.data.to_le_bytes());
    data
}

/// The answer to somebody who asks to join while a match is running, if that is what `data` says.
/// A guest of our version gets back what it said about its game, so it finds nothing wrong with it.
pub(crate) fn answer_while_playing(data: &[u8]) -> Option<[u8; LOBBY_BYTES]> {
    let mut answer = padded(data)?;
    (answer[..2] == [LOBBY_MAGIC, KIND_JOIN]).then(|| {
        answer[1..3].copy_from_slice(&[KIND_REFUSE, PROTOCOL_VERSION]);
        answer
    })
}

/// `data` with zeros for what an older version does not send.
fn padded(data: &[u8]) -> Option<[u8; LOBBY_BYTES]> {
    let len = data.len().min(LOBBY_BYTES);
    let mut padded = [0u8; LOBBY_BYTES];
    padded[..len].copy_from_slice(&data[..len]);
    (len >= OLDEST_LOBBY_BYTES).then_some(padded)
}

struct LobbyMessage {
    kind: u8,
    version: u8,
    seed: u32,
    game: GameIdentity,
}

impl LobbyMessage {
    /// Why its sender cannot play with somebody who plays by `game`, if so. Another edition has
    /// other data as well, and is the better explanation.
    fn conflict_with(&self, game: GameIdentity) -> Option<LobbyFailure> {
        if self.version != PROTOCOL_VERSION {
            Some(LobbyFailure::OtherVersion)
        } else if self.game.edition != game.edition {
            Some(LobbyFailure::OtherEdition(self.game.edition))
        } else if self.game.engine != game.engine {
            Some(LobbyFailure::OtherVersion)
        } else if self.game.data != game.data {
            Some(LobbyFailure::OtherData)
        } else {
            None
        }
    }
}

fn decode(data: &[u8]) -> Option<LobbyMessage> {
    let [LOBBY_MAGIC, kind, version, edition, numbers @ ..] = padded(data)? else {
        return None;
    };
    let number = |at: usize| u32::from_le_bytes([0, 1, 2, 3].map(|i| numbers[at + i]));
    Some(LobbyMessage {
        kind,
        version,
        seed: number(0),
        game: GameIdentity {
            edition,
            engine: number(4),
            data: number(8),
        },
    })
}

/// The address a guest sends from to reach `host`, if `local` is its address at home.
fn own_ip_for(host: IpAddr, local: Option<IpAddr>) -> IpAddr {
    match (host, local) {
        // Needs no permission of a firewall.
        _ if host.is_loopback() => host,
        // The direct way to a neighbour. Left to itself, the system may prefer a VPN that leads
        // there as well. The answer then comes from another address, and a firewall drops it.
        (IpAddr::V4(to), Some(IpAddr::V4(own))) if to.octets()[..3] == own.octets()[..3] => {
            own.into()
        }
        (IpAddr::V4(_), _) => Ipv4Addr::UNSPECIFIED.into(),
        (IpAddr::V6(_), _) => Ipv6Addr::UNSPECIFIED.into(),
    }
}

/// The address of this computer in its network, which is what a guest there has to enter.
pub fn local_ip() -> Option<IpAddr> {
    pick_local_ip(address_towards).map(IpAddr::V4)
}

/// `towards(target)` is the address of this computer from which it would reach `target`.
fn pick_local_ip(towards: impl Fn(Ipv4Addr) -> Option<Ipv4Addr>) -> Option<Ipv4Addr> {
    // Reserved for documentation, so it is not a neighbour.
    let elsewhere = Ipv4Addr::new(192, 0, 2, 1);
    // A proxy or VPN may take what leaves the home network, or even what goes to some home
    // networks, with an address of its own that is of no use to a neighbour. So ask for several
    // targets, and only take the address of a home network of the same kind.
    let homes = (0..=255).map(|net| Ipv4Addr::new(192, 168, net, 1));
    let offices = [Ipv4Addr::new(10, 0, 0, 1), Ipv4Addr::new(172, 16, 0, 1)];
    let mut targets = [elsewhere].into_iter().chain(homes).chain(offices);
    let at_home = targets.find_map(|target| {
        let ip = towards(target)?;
        // This computer itself is the target in the networks of its virtual machines.
        let home = ip.is_private() && ip.octets()[0] == target.octets()[0] && ip != target;
        home.then_some(ip)
    });
    at_home.or_else(|| towards(elsewhere))
}

/// Asks the system from which address it would reach `target`. This sends nothing.
fn address_towards(target: Ipv4Addr) -> Option<Ipv4Addr> {
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    socket.connect((target, 9)).ok()?;
    match socket.local_addr().ok()?.ip() {
        IpAddr::V4(ip) if !ip.is_unspecified() => Some(ip),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::NetTransport;
    use lf2_testkit::wait::poll_until;

    const GAME: GameIdentity = GameIdentity {
        edition: 3,
        engine: 0xE1,
        data: 0xDA,
    };
    const SEED: u32 = 0xDEAD_BEEF;

    fn host() -> (MatchLobby, SocketAddr) {
        let host = MatchLobby::host("127.0.0.1:0", GAME, SEED).unwrap();
        let addr = host.local_addr().unwrap();
        (host, addr)
    }

    /// Polls once, without letting time pass. `None` while the lobby waits.
    fn settled(lobby: &mut MatchLobby) -> Option<LobbyState> {
        Some(lobby.poll(0.0)).filter(|state| *state != LobbyState::Waiting)
    }

    fn has_guest(lobby: &MatchLobby) -> bool {
        matches!(lobby.role, Role::Host { guest: Some(_), .. })
    }

    fn wait_for_guest(host: &mut MatchLobby) {
        poll_until("the host to make an offer", || {
            assert_eq!(settled(host), None);
            has_guest(host).then_some(())
        });
    }

    #[test]
    fn both_sides_start_with_the_seed_of_the_host_and_reach_each_other() {
        let (mut host, addr) = host();
        let mut guest = MatchLobby::join(addr, GAME).unwrap();
        guest.poll(0.0);
        wait_for_guest(&mut host);
        let state = poll_until("the offer", || settled(&mut guest));
        assert_eq!(state, LobbyState::Ready);
        let state = poll_until("the answer", || settled(&mut host));
        assert_eq!(state, LobbyState::Ready);

        let (mut host, mut guest) = (host.start(), guest.start());
        assert_eq!((host.local_slot, guest.local_slot), (0, 1));
        assert_eq!((host.seed, guest.seed), (SEED, SEED));

        host.transport
            .send_datagram(PeerId(1), b"to guest")
            .unwrap();
        guest
            .transport
            .send_datagram(PeerId(0), b"to host")
            .unwrap();
        let mut buf = [0u8; 128];
        let received = poll_until("the host's datagram", || {
            guest.transport.recv_datagram(&mut buf)
        });
        assert_eq!(received, (PeerId(0), 8));
        let received = poll_until("the guest's datagram", || {
            host.transport.recv_datagram(&mut buf)
        });
        assert_eq!(received, (PeerId(1), 7));
    }

    #[test]
    fn the_first_inputs_of_the_match_replace_a_lost_ready() {
        let (mut host, addr) = host();
        let guest = UdpTransport::bind("127.0.0.1:0").unwrap();
        let mut inputs = [0u8; crate::DATAGRAM_BYTES];
        inputs[0] = InputDatagram::MAGIC_VER;

        // Inputs of somebody who has no offer, such as the opponent of an earlier match.
        guest.send_raw_to(addr, &inputs).unwrap();
        let join = encode(KIND_JOIN, GAME, 0);
        guest.send_raw_to(addr, &join).unwrap();
        wait_for_guest(&mut host);

        guest.send_raw_to(addr, &inputs).unwrap();
        let state = poll_until("the inputs", || settled(&mut host));
        assert_eq!(state, LobbyState::Ready);
    }

    #[test]
    fn the_host_may_answer_from_another_address() {
        let asked = UdpTransport::bind("127.0.0.1:0").unwrap();
        let answering = UdpTransport::bind("127.0.0.1:0").unwrap();
        let mut guest = MatchLobby::join(asked.local_addr().unwrap(), GAME).unwrap();
        guest.poll(0.0);
        let mut buf = [0u8; 128];
        let (from, _) = poll_until("the request", || asked.recv_raw_from(&mut buf));
        let offer = encode(KIND_OFFER, GAME, 7);
        answering.send_raw_to(from, &offer).unwrap();
        let state = poll_until("the offer", || settled(&mut guest));
        assert_eq!(state, LobbyState::Ready);

        let mut guest = guest.start();
        assert_eq!(guest.seed, 7);
        guest.transport.send_datagram(PeerId(0), b"input").unwrap();
        let mut next = || poll_until("a datagram", || asked.recv_raw_from(&mut buf)).1;
        assert_eq!([next(), next()], [LOBBY_BYTES, 5], "READY and the input");

        let mut inputs = [0u8; crate::DATAGRAM_BYTES];
        inputs[..2].copy_from_slice(&[InputDatagram::MAGIC_VER, 0]);
        answering.send_raw_to(from, &inputs).unwrap();
        let mut buf = [0u8; 128];
        let received = poll_until("the host's inputs", || {
            guest.transport.recv_datagram(&mut buf)
        });
        assert_eq!(received, (PeerId(0), inputs.len()));
    }

    #[test]
    fn a_guest_goes_straight_to_a_neighbour() {
        let from = |host: &str| {
            let own = Some(IpAddr::V4(Ipv4Addr::new(192, 168, 51, 166)));
            own_ip_for(host.parse().unwrap(), own).to_string()
        };
        assert_eq!(from("192.168.51.145"), "192.168.51.166");
        assert_eq!(from("192.168.50.145"), "0.0.0.0");
        assert_eq!(from("100.64.199.76"), "0.0.0.0");
        assert_eq!(from("127.0.0.1"), "127.0.0.1");
        assert_eq!(from("::1"), "::1");
        assert_eq!(from("fe80::1"), "::");
    }

    #[test]
    fn both_sides_learn_why_they_cannot_play_together() {
        let (mut host, addr) = host();
        let other = GameIdentity {
            edition: GAME.edition + 1,
            engine: GAME.engine + 1,
            data: GAME.data + 1,
        };
        let cases = [
            // The first one has everything else different as well.
            (
                other,
                LobbyFailure::OtherEdition(3),
                LobbyFailure::OtherEdition(4),
            ),
            (
                GameIdentity {
                    engine: other.engine,
                    ..GAME
                },
                LobbyFailure::OtherVersion,
                LobbyFailure::OtherVersion,
            ),
            (
                GameIdentity {
                    data: other.data,
                    ..GAME
                },
                LobbyFailure::OtherData,
                LobbyFailure::OtherData,
            ),
        ];
        for (game, told_to_guest, told_to_host) in cases {
            let mut guest = MatchLobby::join(addr, game).unwrap();
            let state = poll_until("the refusal", || {
                assert_eq!(settled(&mut host), None);
                settled(&mut guest)
            });
            assert_eq!(state, LobbyState::Failed(told_to_guest));
            assert_eq!(host.refused(), Some(&told_to_host));
            assert!(!has_guest(&host), "the seat stays free");
        }

        // One that fits ends the matter.
        let mut guest = MatchLobby::join(addr, GAME).unwrap();
        guest.poll(0.0);
        wait_for_guest(&mut host);
        assert_eq!((host.refused(), guest.refused()), (None, None));
    }

    #[test]
    fn nobody_answers_at_a_closed_port() {
        let (host, addr) = host();
        drop(host);
        let mut guest = MatchLobby::join(addr, GAME).unwrap();
        assert_eq!(guest.poll(JOIN_TIMEOUT_MS), LobbyState::Waiting);
        let failure = LobbyFailure::NoAnswer(addr);
        assert_eq!(guest.poll(1.0), LobbyState::Failed(failure));
    }

    /// Up to `0x54` a datagram had 8 bytes, and they said nothing about the engine and the data.
    #[test]
    fn versions_with_shorter_datagrams_are_told_apart() {
        let old = |kind| [LOBBY_MAGIC, kind, 0x54, GAME.edition, 0, 0, 0, 0];
        let mut buf = [0u8; 128];

        let (mut host, addr) = host();
        let guest = UdpTransport::bind("127.0.0.1:0").unwrap();
        guest.send_raw_to(addr, &old(KIND_JOIN)).unwrap();
        let (_, len) = poll_until("the refusal", || {
            assert_eq!(settled(&mut host), None);
            guest.recv_raw_from(&mut buf)
        });
        // This is all the old version looks at.
        let expected = [LOBBY_MAGIC, KIND_REFUSE, PROTOCOL_VERSION, GAME.edition];
        assert_eq!((len >= 8, &buf[..4]), (true, &expected[..]));
        assert_eq!(host.refused(), Some(&LobbyFailure::OtherVersion));

        let old_host = UdpTransport::bind("127.0.0.1:0").unwrap();
        let mut guest = MatchLobby::join(old_host.local_addr().unwrap(), GAME).unwrap();
        guest.poll(0.0);
        let (from, len) = poll_until("the request", || old_host.recv_raw_from(&mut buf));
        assert_eq!((len >= 8, buf[2]), (true, PROTOCOL_VERSION));
        old_host.send_raw_to(from, &old(KIND_REFUSE)).unwrap();
        let state = poll_until("the refusal", || settled(&mut guest));
        assert_eq!(state, LobbyState::Failed(LobbyFailure::OtherVersion));
    }

    #[test]
    fn a_guest_learns_that_somebody_else_was_faster() {
        let (mut host, addr) = host();
        let mut first = MatchLobby::join(addr, GAME).unwrap();
        first.poll(0.0);
        wait_for_guest(&mut host);

        let is_occupied =
            |lobby: &MatchLobby| matches!(lobby.role, Role::Guest { occupied: true, .. });
        let mut second = MatchLobby::join(addr, GAME).unwrap();
        poll_until("the answer of the lobby", || {
            assert_eq!((settled(&mut host), settled(&mut second)), (None, None));
            is_occupied(&second).then_some(())
        });
        // The seat may still get free.
        assert_eq!(second.poll(JOIN_TIMEOUT_MS), LobbyState::Waiting);
        let state = second.poll(1.0);
        assert_eq!(state, LobbyState::Failed(LobbyFailure::Occupied));

        let state = poll_until("the offer", || settled(&mut first));
        assert_eq!(state, LobbyState::Ready);
        poll_until("the answer", || settled(&mut host));
        let mut playing = host.start().transport;
        let mut third = MatchLobby::join(addr, GAME).unwrap();
        let mut buf = [0u8; 128];
        poll_until("the answer of the match", || {
            assert_eq!(playing.recv_datagram(&mut buf), None);
            assert_eq!(settled(&mut third), None);
            is_occupied(&third).then_some(())
        });
    }

    #[test]
    fn a_guest_that_vanishes_frees_its_seat() {
        let (mut host, addr) = host();
        let mut first = MatchLobby::join(addr, GAME).unwrap();
        first.poll(0.0);
        wait_for_guest(&mut host);
        drop(first);
        host.poll(GUEST_TIMEOUT_MS + 1.0);
        assert!(!has_guest(&host));
    }

    #[test]
    fn a_taken_port_is_an_error() {
        let (_host, addr) = host();
        assert!(MatchLobby::host(&addr.to_string(), GAME, SEED).is_err());
    }

    #[test]
    fn the_shown_address_is_the_one_neighbours_can_reach() {
        let ip = |a, b, c, d| Ipv4Addr::new(a, b, c, d);
        // The first of `routes` whose target begins like this decides, as in a routing table.
        let pick = |routes: &[(&[u8], Ipv4Addr)]| {
            pick_local_ip(|target| {
                let mut routes = routes.iter();
                let route = routes.find(|(prefix, _)| target.octets().starts_with(prefix));
                route.map(|(_, own)| *own)
            })
        };
        let (home, office) = (ip(192, 168, 51, 166), ip(10, 1, 2, 3));
        assert_eq!(pick(&[(&[], home)]), Some(home));
        assert_eq!(pick(&[(&[], office)]), Some(office));

        let proxy = ip(198, 18, 0, 1);
        let machines: (&[u8], _) = (&[192, 168, 40], ip(192, 168, 40, 1));
        let neighbours: (&[u8], _) = (&[192, 168, 51], home);
        assert_eq!(pick(&[machines, neighbours, (&[], proxy)]), Some(home));
        assert_eq!(pick(&[machines, (&[], office)]), Some(office));
        assert_eq!(pick(&[machines, (&[], proxy)]), Some(proxy));

        // Seen on a computer with a proxy, and a VPN that leads to the network it is in as well.
        let vpn: (&[u8], _) = (&[192, 168, 51], ip(100, 91, 200, 74));
        let private: (&[u8], _) = (&[192, 168], home);
        assert_eq!(pick(&[vpn, private, (&[], proxy)]), Some(home));
        assert_eq!(pick_local_ip(|_| None), None);
    }
}
