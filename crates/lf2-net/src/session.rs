//! GGPO zero-local-delay rollback session controller (`GgpoSession`) supporting
//! 2–8 players, remote last-input prediction, up-to-8-frame rollback & re-sim,
//! `ack_tick` clock-drift pacing, desync hash detection, and a zero-rollback
//! confirmed-frame spectator feed.

use std::collections::VecDeque;

use crate::audio::{AudioCancelEvent, AudioRollbackTracker};
use crate::protocol::{pack_4p_inputs, unpack_player_input, InputDatagram, DATAGRAM_BYTES};
use crate::sim::{RollbackSim, SnapshotRing, MAX_PLAYERS, MAX_ROLLBACK_FRAMES};
use crate::transport::{NetTransport, PeerId};

const INPUT_HISTORY_LEN: usize = 64;
const HASH_HISTORY_LEN: usize = 64;

/// Configuration for one remote peer participating in a 2–8 player match.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemotePeerConfig {
    pub peer_id: PeerId,
    /// Player slot indices (`0..8`) authored by this remote peer.
    pub player_slots: Vec<usize>,
}

/// Configuration for [`GgpoSession`].
#[derive(Clone, Debug)]
pub struct SessionConfig {
    /// Local peer identifier (`0..=15`).
    pub local_peer_id: PeerId,
    /// Total players in the match (`2..=8`).
    pub player_count: usize,
    /// Player slot indices (`0..8`) controlled locally with 0-frame input delay.
    pub local_players: Vec<usize>,
    /// Remote peers and the player slots each owns.
    pub remote_peers: Vec<RemotePeerConfig>,
    /// Delay in ticks applied before releasing confirmed frames to spectators (default: `2`).
    pub spectator_delay_frames: u32,
}

/// Desync detection alert raised when local and remote folded 32-bit state hashes
/// diverge at a confirmed tick.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DesyncReport {
    pub tick: u32,
    pub peer_id: PeerId,
    pub local_hash32: u32,
    pub remote_hash32: u32,
}

/// Confirmed, rollback-free frame emitted to spectators.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SpectatorFrame {
    pub tick: u32,
    pub inputs: [u8; MAX_PLAYERS],
    pub state_hash32: u32,
}

/// Delayed confirmed-frame spectator feed (guaranteed strictly monotonic, zero rollbacks).
#[derive(Clone, Debug)]
pub struct SpectatorFeed {
    delay_frames: u32,
    next_emit_tick: u32,
    queue: VecDeque<SpectatorFrame>,
}

impl SpectatorFeed {
    pub fn new(delay_frames: u32) -> Self {
        Self {
            delay_frames,
            next_emit_tick: 1,
            queue: VecDeque::new(),
        }
    }

    fn push_confirmed(&mut self, frame: SpectatorFrame) {
        if frame.tick == self.next_emit_tick {
            self.queue.push_back(frame);
            self.next_emit_tick += 1;
        }
    }

    /// Pops the next confirmed spectator frame once `confirmed_tick >= frame.tick + delay_frames`.
    pub fn pop_ready(&mut self, confirmed_tick: u32) -> Option<SpectatorFrame> {
        let front = self.queue.front()?;
        if confirmed_tick >= front.tick.saturating_add(self.delay_frames) {
            self.queue.pop_front()
        } else {
            None
        }
    }

    /// Number of buffered confirmed frames currently waiting in the spectator feed.
    pub fn buffered_len(&self) -> usize {
        self.queue.len()
    }
}

/// Summary of one [`GgpoSession::advance_tick`] call.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TickReport {
    pub tick: u32,
    pub confirmed_tick: u32,
    pub rollback_depth: u32,
    pub packets_received: usize,
    pub packets_sent: usize,
    /// Positive means local peer is ahead of remotes; negative means behind.
    pub clock_advantage_frames: i32,
    /// Recommended frame-interval adjustment in microseconds (`-500`, `0`, or `+500 µs`).
    pub recommended_pacing_us: i32,
    pub audio_cancellations: Vec<AudioCancelEvent>,
    pub desync: Option<DesyncReport>,
}

struct RemotePeerState {
    peer_id: PeerId,
    player_slots: Vec<usize>,
    /// Highest contiguous tick received for all player slots owned by this peer.
    contiguous_tick: u32,
    /// Latest `current_tick` advertised by this peer.
    latest_remote_tick: u32,
    /// Latest `ack_tick` this peer has acknowledged from us.
    remote_ack_of_us: u32,
    /// Per-tick bitmask of received ticks modulo `INPUT_HISTORY_LEN`.
    received_tick_slot: [u32; INPUT_HISTORY_LEN],
    received_valid: [bool; INPUT_HISTORY_LEN],
    /// Last confirmed input byte per player slot for last-input prediction.
    last_confirmed_input: [u8; MAX_PLAYERS],
}

impl RemotePeerState {
    fn new(cfg: RemotePeerConfig) -> Self {
        Self {
            peer_id: cfg.peer_id,
            player_slots: cfg.player_slots,
            contiguous_tick: 0,
            latest_remote_tick: 0,
            remote_ack_of_us: 0,
            received_tick_slot: [0; INPUT_HISTORY_LEN],
            received_valid: [false; INPUT_HISTORY_LEN],
            last_confirmed_input: [0; MAX_PLAYERS],
        }
    }

    fn has_tick(&self, tick: u32) -> bool {
        let idx = (tick as usize) & (INPUT_HISTORY_LEN - 1);
        self.received_valid[idx] && self.received_tick_slot[idx] == tick
    }

    fn mark_tick_received(&mut self, tick: u32) {
        let idx = (tick as usize) & (INPUT_HISTORY_LEN - 1);
        self.received_tick_slot[idx] = tick;
        self.received_valid[idx] = true;
        while self.has_tick(self.contiguous_tick + 1) {
            self.contiguous_tick += 1;
        }
    }
}

#[derive(Clone, Copy, Default)]
struct TickInputSlot {
    tick: u32,
    valid: bool,
    inputs: [u8; MAX_PLAYERS],
    /// Bitmask of player slots whose inputs at `tick` are confirmed (local or received).
    confirmed_mask: u8,
}

#[derive(Clone, Copy, Default)]
struct HashCheckpoint {
    tick: u32,
    valid: bool,
    hash32: u32,
}

/// Deterministic GGPO rollback netcode session controller (`0`-frame local input
/// delay, up to `8`-frame rollback & re-sim, `48 B` 8-frame redundant datagrams).
pub struct GgpoSession<S: RollbackSim, T: NetTransport> {
    pub sim: S,
    pub transport: T,
    pub audio: AudioRollbackTracker,
    pub spectator: SpectatorFeed,
    snapshots: SnapshotRing<S::Snapshot>,
    config: SessionConfig,
    peers: Vec<RemotePeerState>,
    input_history: [TickInputSlot; INPUT_HISTORY_LEN],
    confirmed_hashes: [HashCheckpoint; HASH_HISTORY_LEN],
    confirmed_tick: u32,
    tx_seq: u16,
    rx_buf: [u8; 128],
    tx_buf: [u8; DATAGRAM_BYTES],
    pub total_rollbacks: u64,
    pub total_resim_frames: u64,
    pub last_desync: Option<DesyncReport>,
}

impl<S: RollbackSim, T: NetTransport> GgpoSession<S, T> {
    /// Creates a new rollback session capturing the initial tick-0 snapshot.
    pub fn new(sim: S, transport: T, config: SessionConfig) -> Self {
        let mut snapshots = SnapshotRing::new_for(&sim);
        let init_h64 = snapshots.save(&sim);
        let init_tick = sim.tick();
        let init_h32 = (init_h64 as u32) ^ ((init_h64 >> 32) as u32);

        let mut confirmed_hashes = [HashCheckpoint::default(); HASH_HISTORY_LEN];
        confirmed_hashes[(init_tick as usize) & (HASH_HISTORY_LEN - 1)] = HashCheckpoint {
            tick: init_tick,
            valid: true,
            hash32: init_h32,
        };

        let peers = config
            .remote_peers
            .iter()
            .cloned()
            .map(RemotePeerState::new)
            .collect();
        let spectator = SpectatorFeed::new(config.spectator_delay_frames);

        Self {
            sim,
            transport,
            audio: AudioRollbackTracker::new(),
            spectator,
            snapshots,
            config,
            peers,
            input_history: [TickInputSlot::default(); INPUT_HISTORY_LEN],
            confirmed_hashes,
            confirmed_tick: init_tick,
            tx_seq: 0,
            rx_buf: [0u8; 128],
            tx_buf: [0u8; DATAGRAM_BYTES],
            total_rollbacks: 0,
            total_resim_frames: 0,
            last_desync: None,
        }
    }

    /// Highest tick confirmed across all peers.
    #[inline]
    pub fn confirmed_tick(&self) -> u32 {
        self.confirmed_tick
    }

    /// Polls all incoming datagrams from [`NetTransport`], integrates 8-frame
    /// redundant inputs, detects desyncs, and returns `(packets_received, earliest_mispredicted_tick, desync)`.
    pub fn poll_network(&mut self) -> (usize, Option<u32>, Option<DesyncReport>) {
        let mut packets_received = 0usize;
        let mut earliest_mispredict: Option<u32> = None;
        let mut desync_alert: Option<DesyncReport> = None;
        let current_tick = self.sim.tick();

        while let Some((from_peer, len)) = self.transport.recv_datagram(&mut self.rx_buf) {
            let Some(pkt) = InputDatagram::decode(&self.rx_buf[..len]) else {
                continue;
            };
            packets_received += 1;

            let Some(peer_idx) = self
                .peers
                .iter()
                .position(|p| p.peer_id == from_peer || p.peer_id.0 == pkt.sender_id())
            else {
                continue;
            };

            let bank_offset = if pkt.is_bank_hi() { 4 } else { 0 };
            let peer_id = self.peers[peer_idx].peer_id;
            if pkt.current_tick > self.peers[peer_idx].latest_remote_tick {
                self.peers[peer_idx].latest_remote_tick = pkt.current_tick;
            }
            if pkt.ack_tick > self.peers[peer_idx].remote_ack_of_us {
                self.peers[peer_idx].remote_ack_of_us = pkt.ack_tick;
            }

            // Unpack up to 8 redundant historical frames (oldest-to-newest so prediction stays fresh).
            let count = (pkt.current_tick as usize).min(MAX_ROLLBACK_FRAMES);
            for rev in (0..count).rev() {
                let tick = pkt.current_tick - (rev as u32);
                if tick == 0 {
                    continue;
                }
                // Ignore inputs older than our rollback horizon.
                if tick + (MAX_ROLLBACK_FRAMES as u32) <= current_tick {
                    continue;
                }
                let packed = pkt.inputs[rev];
                let slot_idx = (tick as usize) & (INPUT_HISTORY_LEN - 1);
                if !self.input_history[slot_idx].valid || self.input_history[slot_idx].tick != tick
                {
                    self.input_history[slot_idx] = TickInputSlot {
                        tick,
                        valid: true,
                        inputs: [0; MAX_PLAYERS],
                        confirmed_mask: 0,
                    };
                }

                let mut mispredicted_here = false;
                let slots_snapshot: Vec<usize> = self.peers[peer_idx].player_slots.clone();
                for pslot in slots_snapshot {
                    if pslot < bank_offset || pslot >= bank_offset + 4 {
                        continue;
                    }
                    let actual = unpack_player_input(packed, pslot - bank_offset);
                    let entry = &mut self.input_history[slot_idx];
                    let was_confirmed = (entry.confirmed_mask & (1u8 << pslot)) != 0;
                    if !was_confirmed && tick <= current_tick && entry.inputs[pslot] != actual {
                        mispredicted_here = true;
                    }
                    entry.inputs[pslot] = actual;
                    entry.confirmed_mask |= 1u8 << pslot;
                    if tick >= self.peers[peer_idx].contiguous_tick {
                        self.peers[peer_idx].last_confirmed_input[pslot] = actual;
                    }
                }
                self.peers[peer_idx].mark_tick_received(tick);

                if mispredicted_here {
                    earliest_mispredict = Some(match earliest_mispredict {
                        Some(prev) => prev.min(tick),
                        None => tick,
                    });
                }
            }

            // Desync hash verification at remote's reported `ack_tick` when confirmed locally.
            if pkt.has_checksum() && pkt.ack_tick > 0 && pkt.ack_tick <= self.confirmed_tick {
                if let Some(local_h32) = self.confirmed_hash32_at(pkt.ack_tick) {
                    if local_h32 != pkt.state_hash32 {
                        let report = DesyncReport {
                            tick: pkt.ack_tick,
                            peer_id,
                            local_hash32: local_h32,
                            remote_hash32: pkt.state_hash32,
                        };
                        self.last_desync = Some(report);
                        desync_alert = Some(report);
                    }
                }
            }
        }

        (packets_received, earliest_mispredict, desync_alert)
    }

    /// Executes one full local simulation tick with **0-frame local input delay**:
    /// 1. Polls remote datagrams and performs rollback + re-sim on misprediction.
    /// 2. Advances simulation by 1 tick using exact local inputs + predicted remote inputs.
    /// 3. Broadcasts 48-byte 8-frame redundant [`InputDatagram`]s to all peers.
    /// 4. Updates confirmed tick, desync hash ring, clock advantage, and spectator feed.
    pub fn advance_tick(&mut self, local_inputs: &[(usize, u8)]) -> TickReport {
        let (packets_received, earliest_mispredict, desync) = self.poll_network();
        let mut rollback_depth = 0u32;
        let mut audio_cancellations = Vec::new();

        // 1. Rollback and re-simulate if any remote input disagreed with our prediction!
        let live_before = self.sim.tick();
        if let Some(mis_tick) = earliest_mispredict {
            if mis_tick <= live_before {
                let base_tick = mis_tick - 1;
                if self.snapshots.restore(base_tick, &mut self.sim) {
                    rollback_depth = live_before - base_tick;
                    self.total_rollbacks += 1;
                    self.total_resim_frames += rollback_depth as u64;
                    self.audio.begin_rollback(mis_tick);

                    for t in mis_tick..=live_before {
                        let inputs = self.resolve_inputs_for_tick(t);
                        self.sim.step(&inputs, live_before, &mut self.audio);
                        let h64 = self.snapshots.save(&self.sim);
                        self.record_hash32(t, (h64 as u32) ^ ((h64 >> 32) as u32));
                    }
                    audio_cancellations.extend_from_slice(self.audio.finish_rollback(live_before));
                }
            }
        }

        // 2. Advance 1 tick forward with 0-frame local input delay!
        let next_tick = self.sim.tick() + 1;
        let slot_idx = (next_tick as usize) & (INPUT_HISTORY_LEN - 1);
        if !self.input_history[slot_idx].valid || self.input_history[slot_idx].tick != next_tick {
            self.input_history[slot_idx] = TickInputSlot {
                tick: next_tick,
                valid: true,
                inputs: [0; MAX_PLAYERS],
                confirmed_mask: 0,
            };
        }
        // Record exact local inputs
        for &(pslot, bits) in local_inputs {
            if pslot < MAX_PLAYERS {
                self.input_history[slot_idx].inputs[pslot] = bits;
                self.input_history[slot_idx].confirmed_mask |= 1u8 << pslot;
            }
        }
        // Predict any unconfirmed remote inputs using last confirmed input
        let resolved_next = self.resolve_inputs_for_tick(next_tick);
        self.sim.step(&resolved_next, next_tick, &mut self.audio);
        let h64 = self.snapshots.save(&self.sim);
        let h32 = (h64 as u32) ^ ((h64 >> 32) as u32);
        self.record_hash32(next_tick, h32);

        // 3. Advance confirmed tick & emit rollback-free spectator frames
        self.update_confirmed_and_spectator(next_tick);

        // 4. Broadcast 48B 8-frame redundant InputDatagrams to every remote peer
        let packets_sent = self.send_redundant_datagrams(next_tick);

        // 5. Compute GGPO clock-drift advantage & ±0.5 ms pacing recommendation
        let (clock_advantage_frames, recommended_pacing_us) = self.compute_clock_pacing(next_tick);

        TickReport {
            tick: next_tick,
            confirmed_tick: self.confirmed_tick,
            rollback_depth,
            packets_received,
            packets_sent,
            clock_advantage_frames,
            recommended_pacing_us,
            audio_cancellations,
            desync,
        }
    }

    /// Flushes any late remote packets at the end of a sequence without advancing
    /// the local tick (useful when finishing a match or verifying convergence).
    pub fn flush_remote_and_reconcile(&mut self) -> TickReport {
        let (packets_received, earliest_mispredict, desync) = self.poll_network();
        let live_tick = self.sim.tick();
        let mut rollback_depth = 0u32;
        let mut audio_cancellations = Vec::new();

        if let Some(mis_tick) = earliest_mispredict {
            if mis_tick <= live_tick {
                let base_tick = mis_tick - 1;
                if self.snapshots.restore(base_tick, &mut self.sim) {
                    rollback_depth = live_tick - base_tick;
                    self.total_rollbacks += 1;
                    self.total_resim_frames += rollback_depth as u64;
                    self.audio.begin_rollback(mis_tick);

                    for t in mis_tick..=live_tick {
                        let inputs = self.resolve_inputs_for_tick(t);
                        self.sim.step(&inputs, live_tick, &mut self.audio);
                        let h64 = self.snapshots.save(&self.sim);
                        self.record_hash32(t, (h64 as u32) ^ ((h64 >> 32) as u32));
                    }
                    audio_cancellations.extend_from_slice(self.audio.finish_rollback(live_tick));
                }
            }
        }
        self.update_confirmed_and_spectator(live_tick);
        let (clock_advantage_frames, recommended_pacing_us) = self.compute_clock_pacing(live_tick);

        TickReport {
            tick: live_tick,
            confirmed_tick: self.confirmed_tick,
            rollback_depth,
            packets_received,
            packets_sent: 0,
            clock_advantage_frames,
            recommended_pacing_us,
            audio_cancellations,
            desync,
        }
    }

    fn resolve_inputs_for_tick(&mut self, tick: u32) -> [u8; MAX_PLAYERS] {
        let slot_idx = (tick as usize) & (INPUT_HISTORY_LEN - 1);
        let entry = &mut self.input_history[slot_idx];
        if !entry.valid || entry.tick != tick {
            *entry = TickInputSlot {
                tick,
                valid: true,
                inputs: [0; MAX_PLAYERS],
                confirmed_mask: 0,
            };
        }
        for peer in &self.peers {
            for &pslot in &peer.player_slots {
                if pslot < MAX_PLAYERS && (entry.confirmed_mask & (1u8 << pslot)) == 0 {
                    entry.inputs[pslot] = peer.last_confirmed_input[pslot];
                }
            }
        }
        entry.inputs
    }

    fn update_confirmed_and_spectator(&mut self, current_tick: u32) {
        let min_remote = self
            .peers
            .iter()
            .map(|p| p.contiguous_tick)
            .min()
            .unwrap_or(current_tick);
        let new_confirmed = min_remote.min(current_tick);
        if new_confirmed > self.confirmed_tick {
            for t in (self.confirmed_tick + 1)..=new_confirmed {
                let idx = (t as usize) & (INPUT_HISTORY_LEN - 1);
                let inputs = if self.input_history[idx].valid && self.input_history[idx].tick == t {
                    self.input_history[idx].inputs
                } else {
                    [0; MAX_PLAYERS]
                };
                let hash32 = self.confirmed_hash32_at(t).unwrap_or(0);
                self.spectator.push_confirmed(SpectatorFrame {
                    tick: t,
                    inputs,
                    state_hash32: hash32,
                });
            }
            self.confirmed_tick = new_confirmed;
        }
    }

    fn send_redundant_datagrams(&mut self, current_tick: u32) -> usize {
        let has_lo = self.config.local_players.iter().any(|&p| p < 4);
        let has_hi = self
            .config
            .local_players
            .iter()
            .any(|&p| (4..8).contains(&p));
        let mut sent = 0usize;

        let peer_acks: Vec<(PeerId, u32)> = self
            .peers
            .iter()
            .map(|p| (p.peer_id, p.contiguous_tick))
            .collect();

        for (peer_id, peer_ack) in peer_acks {
            let checksum_hash = self.confirmed_hash32_at(peer_ack);
            let has_checksum =
                peer_ack > 0 && peer_ack <= self.confirmed_tick && checksum_hash.is_some();

            for &(bank_hi, enabled) in &[(false, has_lo), (true, has_hi)] {
                if !enabled {
                    continue;
                }
                let bank_off = if bank_hi { 4 } else { 0 };
                let mut inputs = [0u32; MAX_ROLLBACK_FRAMES];
                for (i, dst) in inputs.iter_mut().enumerate() {
                    if current_tick > i as u32 {
                        let t = current_tick - (i as u32);
                        let idx = (t as usize) & (INPUT_HISTORY_LEN - 1);
                        if self.input_history[idx].valid && self.input_history[idx].tick == t {
                            let arr = self.input_history[idx].inputs;
                            *dst = pack_4p_inputs([
                                arr[bank_off],
                                arr[bank_off + 1],
                                arr[bank_off + 2],
                                arr[bank_off + 3],
                            ]);
                        }
                    }
                }
                self.tx_seq = self.tx_seq.wrapping_add(1);
                let pkt = InputDatagram {
                    magic_ver: InputDatagram::MAGIC_VER,
                    flags: InputDatagram::make_flags(
                        self.config.local_peer_id.0,
                        has_checksum,
                        bank_hi,
                        false,
                    ),
                    seq: self.tx_seq,
                    current_tick,
                    ack_tick: peer_ack,
                    inputs,
                    state_hash32: checksum_hash.unwrap_or(0),
                };
                pkt.encode(&mut self.tx_buf);
                if self.transport.send_datagram(peer_id, &self.tx_buf).is_ok() {
                    sent += 1;
                }
            }
        }
        sent
    }

    fn compute_clock_pacing(&self, current_tick: u32) -> (i32, i32) {
        if self.peers.is_empty() {
            return (0, 0);
        }
        let mut max_adv = i32::MIN;
        for p in &self.peers {
            let local_adv = (current_tick as i32) - (p.latest_remote_tick as i32);
            let remote_adv = (p.latest_remote_tick as i32) - (p.remote_ack_of_us as i32);
            let diff = local_adv - remote_adv;
            if diff > max_adv {
                max_adv = diff;
            }
        }
        let pacing_us = if max_adv >= 2 {
            500 // Slow down slightly (+0.5 ms/tick)
        } else if max_adv <= -2 {
            -500 // Speed up slightly (-0.5 ms/tick)
        } else {
            0
        };
        (max_adv, pacing_us)
    }

    fn record_hash32(&mut self, tick: u32, hash32: u32) {
        let idx = (tick as usize) & (HASH_HISTORY_LEN - 1);
        self.confirmed_hashes[idx] = HashCheckpoint {
            tick,
            valid: true,
            hash32,
        };
    }

    fn confirmed_hash32_at(&self, tick: u32) -> Option<u32> {
        let idx = (tick as usize) & (HASH_HISTORY_LEN - 1);
        let cp = self.confirmed_hashes[idx];
        if cp.valid && cp.tick == tick {
            Some(cp.hash32)
        } else {
            self.snapshots.hash32_at(tick)
        }
    }
}
