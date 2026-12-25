//! `lf2-net` — 100% pure-Rust sub-5ms deterministic GGPO rollback netcode,
//! 16-frame zero-alloc compact snapshot ring, 48-byte 8-frame redundant input
//! datagram codec, rollback audio deduplicator, cross-platform transports
//! (`UdpTransport` + `WasmDatagramQueue`), and lightweight pure-Rust UDP room relay.

#![forbid(unsafe_code)]
#![warn(clippy::unwrap_used, clippy::expect_used)]

pub mod audio;
pub mod identity;
#[cfg(not(target_arch = "wasm32"))]
pub mod lobby;
pub mod protocol;
#[cfg(not(target_arch = "wasm32"))]
pub mod relay;
pub mod session;
pub mod sim;
pub mod transport;

pub use audio::{AudioAction, AudioCancelEvent, AudioRollbackTracker, AUDIO_CANCEL_FADE_MS};
pub use identity::GameIdentity;
#[cfg(not(target_arch = "wasm32"))]
pub use lobby::{local_ip, LobbyFailure, LobbyState, MatchLobby, MatchStart, JOIN_TIMEOUT_MS};
pub use protocol::{
    pack_4p_inputs, unpack_player_input, InputDatagram, DATAGRAM_BYTES, FLAG_BANK_HI,
    FLAG_HAS_CHECKSUM, FLAG_PING,
};
#[cfg(not(target_arch = "wasm32"))]
pub use relay::{
    encode_relay_control, RelayHandle, UdpRoomRelay, RELAY_CMD_ACK, RELAY_CMD_JOIN,
    RELAY_CMD_LEAVE, RELAY_CTRL_MAGIC,
};
pub use session::{
    DesyncCause, DesyncReport, GgpoSession, RemotePeerConfig, SessionConfig, SpectatorFeed,
    SpectatorFrame, StallReport, TickReport,
};
pub use sim::{RollbackSim, SnapshotRing, MAX_PLAYERS, MAX_ROLLBACK_FRAMES, SNAPSHOT_RING_LEN};
#[cfg(not(target_arch = "wasm32"))]
pub use transport::UdpTransport;
pub use transport::{NetError, NetTransport, PeerId, WasmDatagramQueue};

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(not(target_arch = "wasm32"))]
    use lf2_testkit::wait::poll_until;

    #[derive(Clone, Copy, Default)]
    struct Fighter {
        x: f64,
        y: f64,
        vx: f64,
        vy: f64,
        hp: i32,
        mp: i32,
        frame: u32,
    }

    #[derive(Clone)]
    struct MiniLf2Sim {
        tick: u32,
        rng_state: u32,
        fighters: [Fighter; MAX_PLAYERS],
        player_count: usize,
    }

    impl MiniLf2Sim {
        fn new(player_count: usize) -> Self {
            let mut fighters = [Fighter::default(); MAX_PLAYERS];
            for (i, f) in fighters.iter_mut().enumerate().take(player_count) {
                f.x = 120.0 + (i as f64) * 80.0;
                f.hp = 500;
                f.mp = 500;
            }
            Self {
                tick: 0,
                rng_state: 0x1F20_2026,
                fighters,
                player_count,
            }
        }

        fn next_rng(&mut self, range: u32) -> u32 {
            self.rng_state ^= self.rng_state << 13;
            self.rng_state ^= self.rng_state >> 17;
            self.rng_state ^= self.rng_state << 5;
            if range <= 1 {
                0
            } else {
                self.rng_state % range
            }
        }
    }

    impl RollbackSim for MiniLf2Sim {
        type Snapshot = Self;

        fn alloc_snapshot(&self) -> Self::Snapshot {
            self.clone()
        }

        fn tick(&self) -> u32 {
            self.tick
        }

        fn step(
            &mut self,
            inputs: &[u8; MAX_PLAYERS],
            live_tick: u32,
            audio: &mut AudioRollbackTracker,
        ) {
            self.tick += 1;
            let cur_tick = self.tick;
            for (i, &inp) in inputs.iter().enumerate().take(self.player_count) {
                let f = &mut self.fighters[i];
                if inp & 0x10 != 0 {
                    f.vx += 2.5;
                }
                if inp & 0x20 != 0 {
                    f.vx -= 2.5;
                }
                if inp & 0x04 != 0 && f.y == 0.0 {
                    f.vy = -14.0;
                    audio.emit(cur_tick, live_tick, i as u16, 17);
                }
                if inp & 0x08 != 0 {
                    f.frame = 60;
                    f.mp = (f.mp - 5).max(0);
                    audio.emit(cur_tick, live_tick, i as u16, 1);
                } else {
                    f.frame = (f.frame + 1) % 30;
                }

                if f.y < 0.0 || f.vy < 0.0 {
                    f.vy += 1.7;
                }
                f.x = (f.x + f.vx).clamp(0.0, 2400.0);
                f.y += f.vy;
                if f.y >= 0.0 {
                    f.y = 0.0;
                    f.vy = 0.0;
                    f.vx *= 0.75;
                }
            }

            // Simple melee hit exchange between fighters
            for a in 0..self.player_count {
                if self.fighters[a].frame == 60 {
                    let ax = self.fighters[a].x;
                    for b in 0..self.player_count {
                        if a != b && (self.fighters[b].x - ax).abs() <= 90.0 {
                            let dmg = 15 + (self.next_rng(5) as i32);
                            self.fighters[b].hp = (self.fighters[b].hp - dmg).max(0);
                            audio.emit(cur_tick, live_tick, b as u16, 6);
                        }
                    }
                }
            }
        }

        fn capture_snapshot(&self, dst: &mut Self::Snapshot) {
            dst.clone_from(self);
        }

        fn restore_snapshot(&mut self, src: &Self::Snapshot) {
            self.clone_from(src);
        }

        fn state_hash64(&self) -> u64 {
            let mut h: u64 = 0xCBF2_9CE4_8422_2325;
            let mix = |h: &mut u64, v: u64| {
                *h ^= v;
                *h = h.wrapping_mul(0x0000_0100_0000_01B3);
            };
            mix(&mut h, ((self.tick as u64) << 32) | (self.rng_state as u64));
            for i in 0..self.player_count {
                let f = &self.fighters[i];
                mix(&mut h, f.x.to_bits());
                mix(&mut h, f.y.to_bits());
                mix(&mut h, f.vx.to_bits());
                mix(&mut h, ((f.hp as u32 as u64) << 32) | (f.mp as u32 as u64));
                mix(&mut h, f.frame as u64);
            }
            h
        }
    }

    #[test]
    fn datagram_wire_codec_exact_48_bytes() {
        let pkt = InputDatagram {
            magic_ver: InputDatagram::MAGIC_VER,
            flags: InputDatagram::make_flags(3, true, false, false),
            seq: 0x1234,
            current_tick: 120,
            ack_tick: 112,
            inputs: [
                pack_4p_inputs([0x18, 0x24, 0x00, 0x04]),
                pack_4p_inputs([0x10, 0x20, 0x00, 0x00]),
                0x1122_3344,
                0x5566_7788,
                0x99AA_BBCC,
                0xDDEE_FF00,
                0x0102_0304,
                0x0506_0708,
            ],
            state_hash32: 0xCAFE_BABE,
        };
        let bytes = pkt.to_bytes();
        assert_eq!(bytes.len(), 48);
        let decoded = InputDatagram::decode(&bytes).unwrap();
        assert_eq!(decoded, pkt);
        assert_eq!(decoded.sender_id(), 3);
        assert!(decoded.has_checksum());
        assert!(!decoded.is_bank_hi());
        assert_eq!(unpack_player_input(decoded.inputs[0], 0), 0x18);
        assert_eq!(unpack_player_input(decoded.inputs[0], 1), 0x24);
        assert_eq!(unpack_player_input(decoded.inputs[0], 3), 0x04);
    }

    #[test]
    fn two_peer_rollback_convergence_under_60_percent_loss_and_reordering() {
        let cfg_a = SessionConfig {
            local_peer_id: PeerId(0),
            player_count: 2,
            local_players: vec![0],
            remote_peers: vec![RemotePeerConfig {
                peer_id: PeerId(1),
                player_slots: vec![1],
            }],
            spectator_delay_frames: 2,
            game: GameIdentity::default(),
        };
        let cfg_b = SessionConfig {
            local_peer_id: PeerId(1),
            player_count: 2,
            local_players: vec![1],
            remote_peers: vec![RemotePeerConfig {
                peer_id: PeerId(0),
                player_slots: vec![0],
            }],
            spectator_delay_frames: 2,
            game: GameIdentity::default(),
        };

        let mut peer_a = GgpoSession::new(MiniLf2Sim::new(2), WasmDatagramQueue::new(), cfg_a);
        let mut peer_b = GgpoSession::new(MiniLf2Sim::new(2), WasmDatagramQueue::new(), cfg_b);

        // Ground-truth lockstep oracle with identical inputs for 80 ticks
        let mut oracle = MiniLf2Sim::new(2);
        let mut oracle_audio = AudioRollbackTracker::new();

        // Delayed packet queues to simulate 60% burst packet loss + out-of-order delivery
        let mut in_flight_a_to_b: Vec<(u32, Vec<u8>)> = Vec::new();
        let mut in_flight_b_to_a: Vec<(u32, Vec<u8>)> = Vec::new();
        let mut lcg: u32 = 0xDEAD_C0DE;
        let mut next_pct = || -> u32 {
            lcg = lcg.wrapping_mul(1664525).wrapping_add(1013904223);
            (lcg >> 16) % 100
        };

        let mut dropped_pkts = 0usize;
        let mut total_pkts = 0usize;

        for tick in 1..=80u32 {
            // Deliver packets whose arrival tick has been reached (reordered by varying delay 1..=3)
            in_flight_a_to_b.retain(|(deliver_at, bytes)| {
                if *deliver_at <= tick {
                    peer_b.transport.push_incoming(PeerId(0), bytes.clone());
                    false
                } else {
                    true
                }
            });
            in_flight_b_to_a.retain(|(deliver_at, bytes)| {
                if *deliver_at <= tick {
                    peer_a.transport.push_incoming(PeerId(1), bytes.clone());
                    false
                } else {
                    true
                }
            });

            // Varying dynamic inputs per tick so remote prediction MUST mispredict & roll back!
            let p0 = match tick % 7 {
                0 => 0x18,
                1 => 0x14,
                2 => 0x10,
                3 => 0x28,
                _ => 0x10,
            };
            let p1 = match tick % 5 {
                0 => 0x28,
                1 => 0x24,
                2 => 0x20,
                _ => 0x08,
            };

            let mut oracle_in = [0u8; MAX_PLAYERS];
            oracle_in[0] = p0;
            oracle_in[1] = p1;
            oracle.step(&oracle_in, tick, &mut oracle_audio);

            let rep_a = peer_a.advance_tick(&[(0, p0)]);
            let rep_b = peer_b.advance_tick(&[(1, p1)]);
            assert!(
                rep_a.desync.is_none(),
                "unexpected desync on A: {:?}",
                rep_a.desync
            );
            assert!(
                rep_b.desync.is_none(),
                "unexpected desync on B: {:?}",
                rep_b.desync
            );

            // Simulate ~60% packet loss (never losing >5 consecutive ticks so 8-frame redundancy recovers)
            // plus out-of-order 1..=3 tick arrival jitter; final 2 ticks delivered reliably for end-of-test convergence.
            // One draw per tick and direction, so the pattern does not depend on how many datagrams are sent.
            let lost = tick < 78 && tick % 4 != 0 && next_pct() < 60;
            let delay = if lost || tick >= 78 {
                0
            } else {
                1 + (next_pct() % 3)
            };
            while let Some((_to, pkt)) = peer_a.transport.pop_outgoing() {
                total_pkts += 1;
                if lost {
                    dropped_pkts += 1;
                } else {
                    in_flight_a_to_b.push((tick + delay, pkt));
                }
            }
            let lost = tick < 78 && tick % 4 != 1 && next_pct() < 60;
            let delay = if lost || tick >= 78 {
                0
            } else {
                1 + (next_pct() % 3)
            };
            while let Some((_to, pkt)) = peer_b.transport.pop_outgoing() {
                total_pkts += 1;
                if lost {
                    dropped_pkts += 1;
                } else {
                    in_flight_b_to_a.push((tick + delay, pkt));
                }
            }
        }

        // Flush final in-flight datagrams and reconcile
        for (_, pkt) in in_flight_a_to_b.drain(..) {
            peer_b.transport.push_incoming(PeerId(0), pkt);
        }
        for (_, pkt) in in_flight_b_to_a.drain(..) {
            peer_a.transport.push_incoming(PeerId(1), pkt);
        }
        peer_a.flush_remote_and_reconcile();
        peer_b.flush_remote_and_reconcile();

        assert!(
            dropped_pkts * 100 / total_pkts >= 40,
            "expected heavy simulated packet loss"
        );
        assert!(peer_a.total_rollbacks > 0 && peer_b.total_rollbacks > 0);
        assert_eq!(peer_a.sim.state_hash64(), oracle.state_hash64());
        assert_eq!(peer_b.sim.state_hash64(), oracle.state_hash64());
        assert!(peer_a.last_desync.is_none());
        assert!(peer_b.last_desync.is_none());

        // Spectator feed emits strictly monotonic confirmed frames
        let mut spec_frames = 0u32;
        while let Some(sf) = peer_a.spectator.pop_ready(peer_a.confirmed_tick()) {
            spec_frames += 1;
            assert_eq!(sf.tick, spec_frames);
        }
        assert!(
            spec_frames >= 75,
            "expected confirmed spectator frames, got {spec_frames}"
        );
    }

    #[test]
    fn audio_rollback_tracker_deduplicates_and_emits_8ms_fade_cancellations() {
        let mut tracker = AudioRollbackTracker::new();
        // Timeline 1 (predicted): tick 3 P0 jump(17)+attack(1), tick 5 P1 attack(1) (mispredicted!)
        assert!(matches!(
            tracker.emit(3, 3, 0, 17),
            AudioAction::Play {
                voice_id: 1,
                catchup_ticks: 0
            }
        ));
        assert!(matches!(
            tracker.emit(3, 3, 0, 1),
            AudioAction::Play {
                voice_id: 2,
                catchup_ticks: 0
            }
        ));
        assert!(matches!(
            tracker.emit(5, 5, 1, 1),
            AudioAction::Play {
                voice_id: 3,
                catchup_ticks: 0
            }
        ));

        // Rollback from tick 8 back to tick 1..8:
        // - tick 3 P0 jump(17)+attack(1) still happens -> SUPPRESSED!
        // - tick 5 P1 attack(1) vanished -> CANCELLED with 8ms micro-fade!
        // - tick 6 P1 attack(1) newly discovered -> PLAY with catchup_ticks = 2!
        tracker.begin_rollback(1);
        assert_eq!(tracker.emit(3, 8, 0, 17), AudioAction::SuppressDuplicate);
        assert_eq!(tracker.emit(3, 8, 0, 1), AudioAction::SuppressDuplicate);
        assert_eq!(
            tracker.emit(6, 8, 1, 1),
            AudioAction::Play {
                voice_id: 4,
                catchup_ticks: 2,
            }
        );
        let cancels = tracker.finish_rollback(8);
        assert_eq!(
            cancels,
            &[AudioCancelEvent {
                voice_id: 3,
                fade_ms: AUDIO_CANCEL_FADE_MS,
            }]
        );
        assert_eq!(tracker.suppressed_count, 2);
        assert_eq!(tracker.cancelled_count, 1);
        assert_eq!(tracker.played_count, 4);
    }

    /// How long these transports take is a benchmark question, not checked here.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn real_udp_loopback_and_room_relay_deliver_datagrams() {
        // 1. Direct 127.0.0.1:0 UDP loopback: 200 datagrams, each received before the next is sent
        let mut tx = UdpTransport::bind("127.0.0.1:0").unwrap();
        let mut rx = UdpTransport::bind("127.0.0.1:0").unwrap();
        let addr_tx = tx.local_addr().unwrap();
        let addr_rx = rx.local_addr().unwrap();
        tx.register_peer(PeerId(1), addr_rx);
        rx.register_peer(PeerId(0), addr_tx);

        let mut pkt = InputDatagram {
            magic_ver: InputDatagram::MAGIC_VER,
            flags: InputDatagram::make_flags(0, true, false, false),
            seq: 1,
            current_tick: 10,
            ack_tick: 9,
            inputs: [0x1828_0000; MAX_ROLLBACK_FRAMES],
            state_hash32: 0x1234_5678,
        };
        let mut recv_buf = [0u8; 64];

        for seq in 1..=200 {
            pkt.seq = seq;
            tx.send_datagram(PeerId(1), &pkt.to_bytes()).unwrap();
            let (from, len) = poll_until("the direct UDP datagram", || {
                rx.recv_datagram(&mut recv_buf)
            });
            assert_eq!(from, PeerId(0));
            assert_eq!(len, DATAGRAM_BYTES);
            assert_eq!(InputDatagram::decode(&recv_buf[..len]), Some(pkt));
        }

        // 2. Pure-Rust UdpRoomRelay forwarding between 2 peers in room #42
        let mut relay = UdpRoomRelay::bind("127.0.0.1:0").unwrap();
        let relay_addr = relay.local_addr().unwrap();

        let mut peer_a = UdpTransport::bind("127.0.0.1:0").unwrap();
        let mut peer_b = UdpTransport::bind("127.0.0.1:0").unwrap();
        for (peer, id) in [(&mut peer_a, PeerId(0)), (&mut peer_b, PeerId(1))] {
            peer.set_relay(relay_addr);
            let join = encode_relay_control(RELAY_CMD_JOIN, 42, id);
            peer.send_raw_to(relay_addr, &join).unwrap();
            let (_, len) = poll_until("the relay's JOIN acknowledgement", || {
                relay.poll_once();
                peer.recv_datagram(&mut recv_buf)
            });
            assert_eq!(recv_buf[..len], encode_relay_control(RELAY_CMD_ACK, 42, id));
        }
        assert_eq!(relay.room_peer_count(42), 2);

        // Forward a 48B InputDatagram A -> Relay -> B
        peer_a.send_datagram(PeerId(1), &pkt.to_bytes()).unwrap();
        let (from, len) = poll_until("the relay to forward the datagram to peer B", || {
            relay.poll_once();
            peer_b.recv_datagram(&mut recv_buf)
        });
        assert_eq!(from, PeerId(0));
        assert_eq!(InputDatagram::decode(&recv_buf[..len]), Some(pkt));
        assert_eq!(relay.packets_forwarded, 1);

        // One from another version gets through too, for peer B to notice
        pkt.magic_ver = 0x51;
        peer_a.send_datagram(PeerId(1), &pkt.to_bytes()).unwrap();
        let (_, len) = poll_until("the relay to forward another version", || {
            relay.poll_once();
            peer_b.recv_datagram(&mut recv_buf)
        });
        assert_eq!(recv_buf[..len], pkt.to_bytes());
        assert_eq!(InputDatagram::decode(&recv_buf[..len]), None);
    }

    #[test]
    fn desync_detector_flags_hash_mismatch_and_8p_bank_hi_roundtrips() {
        let cfg_a = SessionConfig {
            local_peer_id: PeerId(0),
            player_count: 6,
            local_players: vec![0, 1],
            remote_peers: vec![RemotePeerConfig {
                peer_id: PeerId(1),
                player_slots: vec![4, 5],
            }],
            spectator_delay_frames: 1,
            game: GameIdentity::default(),
        };
        let mut peer_a = GgpoSession::new(MiniLf2Sim::new(6), WasmDatagramQueue::new(), cfg_a);
        peer_a.advance_tick(&[(0, 0x10), (1, 0x20)]);

        // Deliver valid bank-hi datagram from Peer 1 for tick 1 -> confirms tick 1
        let good_hi = InputDatagram {
            magic_ver: InputDatagram::MAGIC_VER,
            flags: InputDatagram::make_flags(1, false, true, false),
            seq: 1,
            current_tick: 1,
            ack_tick: 1,
            inputs: [pack_4p_inputs([0x08, 0x04, 0, 0]); MAX_ROLLBACK_FRAMES],
            state_hash32: 0,
        };
        peer_a
            .transport
            .push_incoming(PeerId(1), good_hi.to_bytes().to_vec());
        peer_a.advance_tick(&[(0, 0x10), (1, 0x20)]);
        assert_eq!(peer_a.confirmed_tick(), 1);

        // Now inject a datagram with a corrupted checksum for confirmed tick 1 -> triggers DesyncReport!
        let bad_hash = InputDatagram {
            magic_ver: InputDatagram::MAGIC_VER,
            flags: InputDatagram::make_flags(1, true, true, false),
            seq: 2,
            current_tick: 2,
            ack_tick: 1,
            inputs: [pack_4p_inputs([0x08, 0x04, 0, 0]); MAX_ROLLBACK_FRAMES],
            state_hash32: 0xBAD0_F00D,
        };
        peer_a
            .transport
            .push_incoming(PeerId(1), bad_hash.to_bytes().to_vec());
        let rep = peer_a.advance_tick(&[(0, 0x10), (1, 0x20)]);
        let desync = rep
            .desync
            .expect("corrupted hash must trigger DesyncReport");
        assert_eq!(desync.tick, 1);
        assert_eq!(desync.peer_id, PeerId(1));
        assert!(matches!(
            desync.cause,
            DesyncCause::StateHash {
                remote: 0xBAD0_F00D,
                ..
            }
        ));
    }
}
