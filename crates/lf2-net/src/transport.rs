//! Platform-agnostic [`NetTransport`] trait, non-blocking native [`UdpTransport`],
//! and cross-platform [`WasmDatagramQueue`] for WebRTC `RTCDataChannel` / WebTransport.

use core::fmt;
use std::collections::VecDeque;

#[cfg(not(target_arch = "wasm32"))]
use crate::lobby::answer_while_playing;
#[cfg(not(target_arch = "wasm32"))]
use std::collections::HashMap;
#[cfg(not(target_arch = "wasm32"))]
use std::net::{SocketAddr, UdpSocket};

/// Compact peer identifier (`0..=15`) used in datagram headers and transport routing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PeerId(pub u8);

/// Transport-layer errors.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NetError {
    WouldBlock,
    UnknownPeer(PeerId),
    Io(String),
}

impl fmt::Display for NetError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::WouldBlock => write!(f, "non-blocking transport would block"),
            Self::UnknownPeer(id) => write!(f, "unknown peer id {}", id.0),
            Self::Io(msg) => write!(f, "transport I/O error: {msg}"),
        }
    }
}

impl std::error::Error for NetError {}

/// Unreliable non-blocking datagram transport abstraction.
///
/// Implemented by [`UdpTransport`] on 64-bit native platforms and by
/// [`WasmDatagramQueue`] on `wasm32-unknown-unknown` (bridging browser
/// `RTCDataChannel { ordered: false, maxRetransmits: 0 }` / WebTransport).
pub trait NetTransport {
    /// Sends a single unreliable datagram to `to` without blocking.
    fn send_datagram(&mut self, to: PeerId, data: &[u8]) -> Result<(), NetError>;

    /// Polls one available datagram into `out` without blocking, returning `(from_peer, len)`.
    fn recv_datagram(&mut self, out: &mut [u8]) -> Option<(PeerId, usize)>;
}

/// Cross-platform in-memory / WebRTC / WebTransport datagram queue.
///
/// On `wasm32`, JavaScript pushes arriving `RTCDataChannel` messages via
/// [`Self::push_incoming`] and drains outbound datagrams via [`Self::pop_outgoing`].
#[derive(Clone, Debug, Default)]
pub struct WasmDatagramQueue {
    inbound: VecDeque<(PeerId, Vec<u8>)>,
    outbound: VecDeque<(PeerId, Vec<u8>)>,
}

impl WasmDatagramQueue {
    /// Creates an empty datagram queue.
    pub fn new() -> Self {
        Self::default()
    }

    /// Enqueues an incoming datagram received from a remote WebRTC/WebTransport peer.
    pub fn push_incoming(&mut self, from: PeerId, bytes: Vec<u8>) {
        self.inbound.push_back((from, bytes));
    }

    /// Pops the next outbound datagram to transmit over WebRTC/WebTransport.
    pub fn pop_outgoing(&mut self) -> Option<(PeerId, Vec<u8>)> {
        self.outbound.pop_front()
    }

    /// Forgets the outbound datagrams that nobody has drained.
    pub fn clear_outgoing(&mut self) {
        self.outbound.clear();
    }

    /// Number of queued outbound datagrams waiting to be drained.
    pub fn outbound_len(&self) -> usize {
        self.outbound.len()
    }

    /// Number of queued inbound datagrams waiting to be consumed.
    pub fn inbound_len(&self) -> usize {
        self.inbound.len()
    }
}

impl NetTransport for WasmDatagramQueue {
    fn send_datagram(&mut self, to: PeerId, data: &[u8]) -> Result<(), NetError> {
        self.outbound.push_back((to, data.to_vec()));
        Ok(())
    }

    fn recv_datagram(&mut self, out: &mut [u8]) -> Option<(PeerId, usize)> {
        let (peer, pkt) = self.inbound.pop_front()?;
        let n = pkt.len().min(out.len());
        out[..n].copy_from_slice(&pkt[..n]);
        Some((peer, n))
    }
}

/// Non-blocking OS UDP datagram transport (`#[cfg(not(target_arch = "wasm32"))]`).
#[cfg(not(target_arch = "wasm32"))]
pub struct UdpTransport {
    socket: UdpSocket,
    peer_to_addr: HashMap<PeerId, SocketAddr>,
    addr_to_peer: HashMap<SocketAddr, PeerId>,
    relay_addr: Option<SocketAddr>,
}

#[cfg(not(target_arch = "wasm32"))]
impl UdpTransport {
    /// Binds a non-blocking UDP socket on `bind_addr` (e.g. `"127.0.0.1:0"` or `"0.0.0.0:0"`).
    pub fn bind(bind_addr: &str) -> Result<Self, NetError> {
        let socket =
            UdpSocket::bind(bind_addr).map_err(|e| NetError::Io(format!("UDP bind: {e}")))?;
        socket
            .set_nonblocking(true)
            .map_err(|e| NetError::Io(format!("set_nonblocking: {e}")))?;
        Ok(Self {
            socket,
            peer_to_addr: HashMap::new(),
            addr_to_peer: HashMap::new(),
            relay_addr: None,
        })
    }

    /// Returns the bound local socket address.
    pub fn local_addr(&self) -> Result<SocketAddr, NetError> {
        self.socket
            .local_addr()
            .map_err(|e| NetError::Io(format!("local_addr: {e}")))
    }

    /// Registers a direct P2P mapping between `peer` and its UDP `SocketAddr`.
    pub fn register_peer(&mut self, peer: PeerId, addr: SocketAddr) {
        self.peer_to_addr.insert(peer, addr);
        self.addr_to_peer.insert(addr, peer);
    }

    /// Configures a [`crate::UdpRoomRelay`] address for NAT-traversed forwarding.
    pub fn set_relay(&mut self, relay_addr: SocketAddr) {
        self.relay_addr = Some(relay_addr);
    }

    /// Sends raw control bytes directly to `addr` (e.g. room relay join packet).
    pub fn send_raw_to(&self, addr: SocketAddr, data: &[u8]) -> Result<usize, NetError> {
        self.socket.send_to(data, addr).map_err(|e| {
            if e.kind() == std::io::ErrorKind::WouldBlock {
                NetError::WouldBlock
            } else {
                NetError::Io(e.to_string())
            }
        })
    }

    /// Takes one datagram from any address, whether or not it belongs to a registered peer.
    pub fn recv_raw_from(&self, out: &mut [u8]) -> Option<(SocketAddr, usize)> {
        // Windows reports here that an earlier datagram found nobody listening. That is no reason
        // to leave behind what has arrived since.
        for _ in 0..16 {
            match self.socket.recv_from(out) {
                Ok((len, from)) => return Some((from, len)),
                Err(e) if e.kind() == std::io::ErrorKind::ConnectionReset => {}
                Err(_) => return None,
            }
        }
        None
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl NetTransport for UdpTransport {
    fn send_datagram(&mut self, to: PeerId, data: &[u8]) -> Result<(), NetError> {
        let dst = self
            .peer_to_addr
            .get(&to)
            .copied()
            .or(self.relay_addr)
            .ok_or(NetError::UnknownPeer(to))?;
        match self.socket.send_to(data, dst) {
            Ok(_) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => Err(NetError::WouldBlock),
            Err(e) => Err(NetError::Io(e.to_string())),
        }
    }

    fn recv_datagram(&mut self, out: &mut [u8]) -> Option<(PeerId, usize)> {
        loop {
            let (len, src) = self.socket.recv_from(out).ok()?;
            if let Some(&peer) = self.addr_to_peer.get(&src) {
                return Some((peer, len));
            }
            // Somebody else who would like to play has to know that there is a match already.
            if let Some(answer) = answer_while_playing(&out[..len]) {
                let _ = self.send_raw_to(src, &answer);
                continue;
            }
            // Whoever comes via the relay is named in the header.
            let named = out[..len].get(1).map_or(0, |flags| flags & 0x0F);
            return Some((PeerId(named), len));
        }
    }
}
