//! One WebRTC connection with one data channel, and the sockets it uses.

use std::hash::{BuildHasher, RandomState};
use std::io::ErrorKind;
use std::net::{SocketAddr, UdpSocket as StdSocket};
use std::sync::Arc;
use std::time::{Duration, Instant};

use mio::net::UdpSocket;
use mio::{Interest, Registry, Token};
use str0m::change::{SdpAnswer, SdpOffer, SdpPendingOffer};
use str0m::channel::{ChannelConfig, ChannelId, Reliability};
use str0m::config::DtlsVersion;
use str0m::net::{Protocol, Receive};
use str0m::{Candidate, CandidateKind, Event, IceConnectionState, Input, Output, Rtc, RtcError};

use crate::addresses::{self, Own};
use crate::stun::Question;
use crate::{crypto, Kind, Relay, Via};

/// A browser takes at least so much in one message, the number of the request included. What waits
/// to be sent holds up everything that is more urgent.
const PIECE: usize = 16 << 10;
const FULL: usize = 512 << 10;
/// Much more than what is on its way in a match at any time. The rest is not worth the wait: newer
/// datagrams contain it.
const BACKLOG: usize = 2000;
/// Nobody asks for more in one message. The names of 256 files are 17 KiB.
const MOST_MESSAGE: u32 = 64 << 10;
/// The other side can name so many addresses.
const MOST_CANDIDATES: usize = 64;
/// No packet is longer on the way through the internet.
const PACKET: usize = 2048;

/// What can happen to a link.
pub enum Happening {
    Open,
    Text(String),
    Bytes(Vec<u8>),
    /// Where the other side is reached, and how long a packet takes there and back.
    Trip(Via, Duration),
    /// The answer that was to be sent is on its way, or not wanted any more.
    Answered,
    /// Nothing gets through at the moment.
    Broken,
    Closed,
}

/// A file or whatever else somebody has asked for, behind the number of the request.
struct Answer {
    n: u32,
    content: Vec<u8>,
    at: usize,
}

struct Socket {
    socket: UdpSocket,
    address: SocketAddr,
    own: Own,
    token: Token,
    question: Option<Question>,
}

pub struct Link {
    rtc: Rtc,
    sockets: Vec<Socket>,
    channel: Option<ChannelId>,
    offer: Option<SdpPendingOffer>,
    answer: Option<Answer>,
    /// Where the other side says that it can be reached.
    named: Vec<(SocketAddr, Via)>,
    /// The other side has described itself.
    pub is_described: bool,
    pub is_open: bool,
    /// Nothing gets through at the moment.
    pub is_broken: bool,
    is_closed: bool,
    next: Instant,
    pub happened: Vec<Happening>,
}

fn random_id() -> [u8; 12] {
    // Every one of them has keys of its own, which nobody can guess.
    let random = || RandomState::new().hash_one(0).to_ne_bytes();
    let (a, b) = (random(), random());
    std::array::from_fn(|i| if i < 8 { a[i] } else { b[i - 8] })
}

impl Link {
    /// Opens a socket at each address of this computer. `token` names them for `registry`.
    pub fn new(
        relay: Relay,
        registry: &Registry,
        mut token: impl FnMut() -> Token,
        now: Instant,
    ) -> Self {
        let mut rtc = Rtc::builder()
            .set_crypto_provider(Arc::new(crypto::provider()))
            .set_dtls_version(DtlsVersion::Auto)
            .clear_codecs()
            .set_sctp_max_buffered_amount(2 * FULL)
            .set_sctp_max_message_size(MOST_MESSAGE)
            .set_stats_interval(Some(Duration::from_millis(200)))
            .build(now);
        let mut sockets = Vec::new();
        for own in addresses::own(relay.ip) {
            let bound = StdSocket::bind((own.ip, 0)).and_then(|socket| {
                socket.set_nonblocking(true)?;
                let address = socket.local_addr()?;
                let (mut socket, token) = (UdpSocket::from_std(socket), token());
                registry.register(&mut socket, token, Interest::READABLE)?;
                Ok((socket, address, token))
            });
            let Ok((socket, address, token)) = bound else {
                continue; // The address has just gone, or it is only for some kinds of traffic.
            };
            let Ok(candidate) = Candidate::host(address, "udp") else {
                continue;
            };
            rtc.add_local_candidate(candidate);
            let server = relay.stun.map(|port| SocketAddr::new(relay.ip, port));
            let server = server
                .filter(|server| server.is_ipv4() == address.is_ipv4() && own.reaches(server.ip()));
            sockets.push(Socket {
                socket,
                address,
                own,
                token,
                question: server.map(|server| Question::new(server, random_id(), now)),
            });
        }
        let mut link = Self {
            rtc,
            sockets,
            channel: None,
            offer: None,
            answer: None,
            named: Vec::new(),
            is_described: false,
            is_open: false,
            is_broken: false,
            is_closed: false,
            next: now,
            happened: Vec::new(),
        };
        link.settle();
        link
    }

    pub fn tokens(&self) -> impl Iterator<Item = Token> + '_ {
        self.sockets.iter().map(|socket| socket.token)
    }

    /// When [`Self::pass_time`] has something to do again.
    pub fn next(&self) -> Instant {
        let questions = self
            .sockets
            .iter()
            .filter_map(|socket| socket.question.as_ref());
        questions
            .filter_map(Question::next)
            .fold(self.next, Instant::min)
    }

    /// Each side opens the same channel by itself, so nobody has to tell the other about it.
    fn channel(kind: Kind) -> ChannelConfig {
        let (label, ordered, reliability) = match kind {
            Kind::Files => ("files", true, Reliability::Reliable),
            Kind::Datagrams => (
                "dgram",
                false,
                Reliability::MaxRetransmits { retransmits: 0 },
            ),
        };
        ChannelConfig {
            label: label.into(),
            ordered,
            reliability,
            negotiated: Some(0),
            protocol: String::new(),
        }
    }

    /// Calls the other side. Returns what it has to know.
    pub fn offer(&mut self, kind: Kind) -> Option<String> {
        let mut changes = self.rtc.sdp_api();
        self.channel = Some(changes.add_channel_with_config(Self::channel(kind)));
        let (offer, pending) = changes.apply()?;
        self.offer = Some(pending);
        self.settle();
        Some(offer.to_sdp_string())
    }

    /// Takes the call of the other side, and returns what that has to know.
    pub fn accept(&mut self, kind: Kind, offer: &str) -> Option<String> {
        self.name_all(offer);
        let offer = SdpOffer::from_sdp_string(offer).ok()?;
        let answer = self.rtc.sdp_api().accept_offer(offer).ok()?;
        self.settle();
        let channel = self
            .rtc
            .direct_api()
            .create_data_channel(Self::channel(kind));
        self.channel = Some(channel);
        self.is_described = true;
        self.settle();
        Some(answer.to_sdp_string())
    }

    /// The other side has taken the call.
    pub fn accepted(&mut self, answer: &str) -> Option<()> {
        self.name_all(answer);
        let answer = SdpAnswer::from_sdp_string(answer).ok()?;
        let pending = self.offer.take()?;
        let taken = self.rtc.sdp_api().accept_answer(pending, answer);
        self.is_described = taken.is_ok();
        self.settle();
        taken.ok()
    }

    /// Remembers what kind of address this is, if that is of any use.
    fn name(&mut self, candidate: &Candidate) -> bool {
        let is_useful = self.named.len() < MOST_CANDIDATES && candidate.proto() == Protocol::Udp;
        if is_useful {
            let is_own = candidate.kind() == CandidateKind::Host;
            let via = if is_own { Via::Host } else { Via::Srflx };
            self.named.push((candidate.addr(), via));
        }
        is_useful
    }

    /// The same for the addresses in a description, which are used without that.
    fn name_all(&mut self, description: &str) {
        let lines = description.lines();
        for line in lines.filter_map(|line| line.strip_prefix("a=")) {
            if let Ok(candidate) = Candidate::from_sdp_string(line) {
                self.name(&candidate);
            }
        }
    }

    /// The other side may be reached at this address.
    pub fn add_candidate(&mut self, line: &str) {
        let Ok(candidate) = Candidate::from_sdp_string(line) else {
            return;
        };
        if self.name(&candidate) {
            self.rtc.add_remote_candidate(candidate);
            self.settle();
        }
    }

    /// Does what is due.
    pub fn pass_time(&mut self, now: Instant) {
        for Socket {
            socket, question, ..
        } in &mut self.sockets
        {
            if let Some((packet, server)) = question.as_mut().and_then(|q| q.ask(now)) {
                let _ = socket.send_to(&packet, server);
            }
        }
        if self.next <= now {
            let passed = self.rtc.handle_input(Input::Timeout(now));
            self.check(passed);
            self.settle();
        }
    }

    /// Reads up to `most` packets. Returns whether there may be more. `found` gets the own addresses
    /// that have become known, for the other side.
    pub fn read(&mut self, token: Token, most: usize, mut found: impl FnMut(String)) -> bool {
        let Some(i) = self.sockets.iter().position(|socket| socket.token == token) else {
            return false;
        };
        let mut packet = [0; PACKET];
        for _ in 0..most {
            let Socket {
                socket,
                address,
                own,
                question,
                ..
            } = &mut self.sockets[i];
            let (source, packet) = match socket.recv_from(&mut packet) {
                Ok((length, source)) => (source, &packet[..length]),
                // Windows says this when nobody was at the address of an earlier packet.
                Err(err) if err.kind() == ErrorKind::ConnectionReset => continue,
                Err(err) if err.kind() == ErrorKind::Interrupted => continue,
                Err(_) => return false,
            };
            if !own.reaches(source.ip()) {
                continue;
            }
            let base = *address;
            let question = question.as_mut();
            if let Some(seen) = question.and_then(|question| question.answer(source, packet)) {
                if let Ok(candidate) = Candidate::server_reflexive(seen, base, "udp") {
                    if let Some(candidate) = self.rtc.add_local_candidate(candidate) {
                        found(candidate.to_sdp_string());
                    }
                    self.settle();
                }
                continue;
            }
            let Ok(received) = Receive::new(Protocol::Udp, source, base, packet) else {
                continue;
            };
            let input = Input::Receive(Instant::now(), received);
            if self.rtc.accepts(&input) {
                let taken = self.rtc.handle_input(input);
                self.check(taken);
                self.settle();
            }
        }
        true
    }

    fn check(&mut self, outcome: Result<(), RtcError>) {
        if outcome.is_err() {
            self.end();
        }
    }

    fn end(&mut self) {
        self.is_open = false;
        if !std::mem::replace(&mut self.is_closed, true) {
            self.happened.push(Happening::Closed);
        }
    }

    /// Passes on everything that the connection has to say, which it needs after each change.
    fn settle(&mut self) {
        loop {
            self.drain();
            if !self.send_piece() {
                break;
            }
        }
    }

    fn drain(&mut self) {
        loop {
            match self.rtc.poll_output() {
                Ok(Output::Timeout(next)) => {
                    self.next = next;
                    break;
                }
                Ok(Output::Transmit(packet)) => {
                    let mut sockets = self.sockets.iter();
                    let from = sockets.find(|socket| socket.address == packet.source);
                    let to = packet.destination.ip();
                    if let Some(from) = from.filter(|from| from.own.reaches(to)) {
                        // What does not go out now is lost like any other packet.
                        let _ = from.socket.send_to(&packet.contents, packet.destination);
                    }
                }
                Ok(Output::Event(event)) => self.take(event),
                Err(_) => {
                    self.end();
                    break;
                }
            }
        }
        if !self.rtc.is_alive() {
            self.end();
        }
    }

    fn take(&mut self, event: Event) {
        let is_ours = |id| Some(id) == self.channel;
        match event {
            Event::ChannelOpen(id, _) if is_ours(id) => {
                self.is_open = true;
                self.happened.push(Happening::Open);
            }
            Event::ChannelData(message) if is_ours(message.id) => {
                if message.binary {
                    self.happened.push(Happening::Bytes(message.data));
                } else if let Ok(text) = String::from_utf8(message.data) {
                    self.happened.push(Happening::Text(text));
                }
            }
            Event::ChannelClose(id) if is_ours(id) => self.end(),
            Event::IceConnectionStateChange(state) => {
                self.is_broken = state == IceConnectionState::Disconnected;
                if self.is_broken {
                    self.happened.push(Happening::Broken);
                }
            }
            Event::PeerStats(stats) => {
                let pair = stats.selected_candidate_pair;
                let pair = pair.and_then(|pair| Some((pair.current_round_trip_time?, pair.remote)));
                if let Some((trip, remote)) = pair {
                    let named = self.named.iter().find(|(named, _)| *named == remote.addr);
                    let via = named.map_or(Via::Prflx, |(_, via)| *via);
                    self.happened.push(Happening::Trip(via, trip));
                }
            }
            _ => {}
        }
    }

    fn write(&mut self, is_binary: bool, bytes: &[u8], most_waiting: usize) -> bool {
        let Some(mut channel) = self.channel.and_then(|id| self.rtc.channel(id)) else {
            return false;
        };
        // An empty message would be counted but never sent, and everything behind it would be held up.
        !bytes.is_empty()
            && channel.buffered_amount() <= most_waiting
            && channel
                .write(is_binary, bytes)
                .is_ok_and(|is_taken| is_taken)
    }

    pub fn send_text(&mut self, text: &str) {
        if self.is_open && self.write(false, text.as_bytes(), FULL) {
            self.settle();
        }
    }

    /// It is not sent if too much is waiting already. Returns whether it was.
    pub fn send_datagram(&mut self, bytes: &[u8]) -> bool {
        let is_sent = self.is_open && self.write(true, bytes, BACKLOG);
        if is_sent {
            self.settle();
        }
        is_sent
    }

    /// Sends `content` behind the number of the request that asked for it.
    pub fn send_answer(&mut self, n: u32, content: Vec<u8>) {
        self.answer = None;
        let head = format!("{{\"n\":{n},\"length\":{}}}", content.len());
        self.send_text(&head);
        self.answer = Some(Answer { n, content, at: 0 });
        self.settle();
    }

    /// Nobody wants the rest of the answer.
    pub fn stop_answer(&mut self) {
        if self.answer.take().is_some() {
            self.happened.push(Happening::Answered);
        }
    }

    /// Sends some more of the answer, unless enough is waiting already.
    fn send_piece(&mut self) -> bool {
        let Some(Answer { n, content, at }) = self.answer.take() else {
            return false;
        };
        if at == content.len() || !self.is_open {
            self.happened.push(Happening::Answered);
            return false;
        }
        let end = content.len().min(at + PIECE - 4);
        let piece = [&n.to_be_bytes()[..], &content[at..end]].concat();
        let is_sent = self.write(true, &piece, FULL - PIECE);
        let at = if is_sent { end } else { at };
        self.answer = Some(Answer { n, content, at });
        is_sent
    }

    /// Tells the other side that this is over.
    pub fn close(mut self) {
        self.answer = None;
        if self.rtc.close().is_ok() {
            self.drain();
        }
    }
}
