//! Lightweight pure-Rust non-blocking UDP datagram room relay (`UdpRoomRelay`)
//! for cross-NAT and Desktop <-> Web bridging with sub-millisecond forwarding.

use std::collections::HashMap;
use std::net::{SocketAddr, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use crate::protocol::InputDatagram;
use crate::transport::{NetError, PeerId};

/// Magic byte identifying a 12-byte relay control datagram.
pub const RELAY_CTRL_MAGIC: u8 = 0x52;

const _: () = assert!(InputDatagram::MAGIC_VER != RELAY_CTRL_MAGIC);

/// Control command: register sender's UDP address into `room_id`.
pub const RELAY_CMD_JOIN: u8 = 1;

/// Control command: unregister sender from `room_id`.
pub const RELAY_CMD_LEAVE: u8 = 2;

/// Control command: relay acknowledgment sent back on JOIN.
pub const RELAY_CMD_ACK: u8 = 3;

/// Encodes a 12-byte room relay control datagram (`JOIN` / `LEAVE`).
#[inline]
pub fn encode_relay_control(cmd: u8, room_id: u32, peer_id: PeerId) -> [u8; 12] {
    let mut pkt = [0u8; 12];
    pkt[0] = RELAY_CTRL_MAGIC;
    pkt[1] = cmd;
    pkt[2] = peer_id.0;
    pkt[3] = 0;
    pkt[4..8].copy_from_slice(&room_id.to_le_bytes());
    pkt
}

/// Pure-Rust non-blocking UDP datagram room relay (`0` external dependencies).
///
/// Peers join a `room_id` using [`encode_relay_control`]; thereafter any `48 B`
/// [`InputDatagram`] received from a member is forwarded immediately to every
/// other member in the same room with zero per-packet heap allocations.
pub struct UdpRoomRelay {
    socket: UdpSocket,
    addr_to_room: HashMap<SocketAddr, u32>,
    rooms: HashMap<u32, Vec<(PeerId, SocketAddr)>>,
    rx_buf: [u8; 128],
    pub packets_forwarded: u64,
}

impl UdpRoomRelay {
    /// Binds the UDP relay on `bind_addr` (e.g. `"127.0.0.1:0"` or `"0.0.0.0:19999"`).
    pub fn bind(bind_addr: &str) -> Result<Self, NetError> {
        let socket =
            UdpSocket::bind(bind_addr).map_err(|e| NetError::Io(format!("relay bind: {e}")))?;
        socket
            .set_nonblocking(true)
            .map_err(|e| NetError::Io(format!("relay nonblocking: {e}")))?;
        Ok(Self {
            socket,
            addr_to_room: HashMap::new(),
            rooms: HashMap::new(),
            rx_buf: [0u8; 128],
            packets_forwarded: 0,
        })
    }

    /// Returns the relay's bound UDP address.
    pub fn local_addr(&self) -> Result<SocketAddr, NetError> {
        self.socket
            .local_addr()
            .map_err(|e| NetError::Io(e.to_string()))
    }

    /// Number of active peers registered in `room_id`.
    pub fn room_peer_count(&self, room_id: u32) -> usize {
        self.rooms.get(&room_id).map_or(0, Vec::len)
    }

    /// Drains all immediately available UDP packets without blocking, returning
    /// the number of packets handled.
    pub fn poll_once(&mut self) -> usize {
        let mut handled = 0usize;
        while let Ok((len, src)) = self.socket.recv_from(&mut self.rx_buf) {
            if len == 0 {
                continue;
            }
            handled += 1;
            match self.rx_buf[0] {
                RELAY_CTRL_MAGIC if len >= 8 => {
                    let cmd = self.rx_buf[1];
                    let peer_id = PeerId(self.rx_buf[2]);
                    let room_id = u32::from_le_bytes([
                        self.rx_buf[4],
                        self.rx_buf[5],
                        self.rx_buf[6],
                        self.rx_buf[7],
                    ]);
                    match cmd {
                        RELAY_CMD_JOIN => {
                            self.addr_to_room.insert(src, room_id);
                            let members = self.rooms.entry(room_id).or_default();
                            if !members.iter().any(|(_, a)| *a == src) {
                                members.push((peer_id, src));
                            }
                            let ack = encode_relay_control(RELAY_CMD_ACK, room_id, peer_id);
                            let _ = self.socket.send_to(&ack, src);
                        }
                        RELAY_CMD_LEAVE => {
                            self.addr_to_room.remove(&src);
                            if let Some(members) = self.rooms.get_mut(&room_id) {
                                members.retain(|(_, a)| *a != src);
                                if members.is_empty() {
                                    self.rooms.remove(&room_id);
                                }
                            }
                        }
                        _ => {}
                    }
                }
                // Peers with different versions have to hear of each other to say so.
                _ if InputDatagram::version(&self.rx_buf[..len]).is_some() => {
                    if let Some(&room_id) = self.addr_to_room.get(&src) {
                        if let Some(members) = self.rooms.get(&room_id) {
                            let payload = &self.rx_buf[..len];
                            for &(_, dst) in members {
                                if dst != src {
                                    let _ = self.socket.send_to(payload, dst);
                                    self.packets_forwarded += 1;
                                }
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        handled
    }

    /// Spawns this relay on a background OS thread until the returned
    /// [`RelayHandle`] is dropped.
    pub fn spawn(mut self) -> Result<RelayHandle, NetError> {
        let addr = self.local_addr()?;
        let stop = Arc::new(AtomicBool::new(false));
        let stop_bg = Arc::clone(&stop);
        let thread = thread::spawn(move || {
            while !stop_bg.load(Ordering::Relaxed) {
                if self.poll_once() == 0 {
                    thread::sleep(Duration::from_micros(100));
                }
            }
        });
        Ok(RelayHandle {
            addr,
            stop,
            thread: Some(thread),
        })
    }
}

/// Running background [`UdpRoomRelay`] handle that stops cleanly on drop.
pub struct RelayHandle {
    pub addr: SocketAddr,
    stop: Arc<AtomicBool>,
    thread: Option<thread::JoinHandle<()>>,
}

impl Drop for RelayHandle {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(h) = self.thread.take() {
            let _ = h.join();
        }
    }
}
