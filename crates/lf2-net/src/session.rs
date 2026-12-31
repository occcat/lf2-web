//! GGPO zero-local-delay rollback session controller (`GgpoSession`) supporting
//! 2–8 players, remote last-input prediction, up-to-8-frame rollback & re-sim,
//! `ack_tick` clock-drift pacing, desync hash detection, and a zero-rollback
//! confirmed-frame spectator feed.
//!
//! # Outages
//!
//! No session ever runs more than [`MAX_ROLLBACK_FRAMES`] ticks past the inputs it has received
//! from every peer. When the next tick would, [`GgpoSession::advance_tick`] waits instead: it
//! keeps receiving and sending, but leaves the simulation alone and says so in
//! [`TickReport::stall`]. A late input therefore always hits a tick that can still be re-simulated,
//! however long the network was down.
//!
//! A peer may be that far behind our inputs while we are that far behind theirs, so up to twice
//! the window can be on its way unacknowledged. That is more than one datagram carries, hence
//! every send starts at the first tick the peer has not acknowledged and uses as many datagrams as
//! it takes. The wire format has no part in this: a datagram holds the 8 ticks up to its
//! `current_tick`, whichever ticks those are.

use std::collections::VecDeque;

use crate::audio::{AudioCancelEvent, AudioRollbackTracker};
use crate::identity::GameIdentity;
use crate::protocol::{pack_4p_inputs, unpack_player_input, InputDatagram, DATAGRAM_BYTES};
use crate::sim::{RollbackSim, SnapshotRing, MAX_PLAYERS, MAX_ROLLBACK_FRAMES};
use crate::transport::{NetTransport, PeerId};

/// [`MAX_ROLLBACK_FRAMES`] as a tick count.
const WINDOW: u32 = MAX_ROLLBACK_FRAMES as u32;
/// Has to hold every tick from the oldest one some peer has not acknowledged (two windows back) to
/// the newest one a peer may already have sent (one window ahead).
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
    /// What we play by. Nothing is taken over from a peer that plays by something else.
    pub game: GameIdentity,
}

/// The peers no longer play the same match, and nothing in this protocol can bring them back
/// together.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DesyncReport {
    pub tick: u32,
    pub peer_id: PeerId,
    pub cause: DesyncCause,
}

/// How a [`DesyncReport`] was noticed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DesyncCause {
    /// Folded 32-bit state hashes differ at a tick for which both sides have all inputs.
    StateHash { local: u32, remote: u32 },
    /// The peer's input for this tick differs from the prediction, but the state before it is no
    /// longer available to re-simulate from. Cannot happen while only the session steps `sim`.
    RollbackOutOfReach,
    /// The peer runs a version of the game with another [`InputDatagram::MAGIC_VER`].
    OtherVersion { remote: u8 },
    /// The peer's version speaks the same protocol, but its simulation was built from other sources.
    OtherEngine,
    /// The peer has other gameplay data.
    OtherData,
}

/// [`GgpoSession::advance_tick`] did not run a tick because a peer's inputs are missing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StallReport {
    /// The peer that is furthest behind.
    pub peer_id: PeerId,
    /// First tick for which its inputs have not arrived.
    pub missing_tick: u32,
    /// Number of consecutive calls that have waited, including this one.
    pub waited_ticks: u32,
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
        Self::starting_after(0, delay_frames)
    }

    fn starting_after(tick: u32, delay_frames: u32) -> Self {
        Self {
            delay_frames,
            next_emit_tick: tick + 1,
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
    /// Tick the simulation is at now. The same as before the call if `stall` is set or the match
    /// is over.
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
    /// Set if no tick was run because of a peer. The local inputs passed in were not used either, so the caller has
    /// to pass them again (a key tapped during the wait would otherwise be lost).
    pub stall: Option<StallReport>,
}

struct RemotePeerState {
    peer_id: PeerId,
    /// Whether a datagram of this match has arrived from this peer.
    heard: bool,
    player_slots: Vec<usize>,
    /// Bit per entry of `player_slots`.
    slot_mask: u8,
    /// Highest tick up to which the inputs of all player slots owned by this peer have arrived.
    contiguous_tick: u32,
    /// Latest `current_tick` advertised by this peer.
    latest_remote_tick: u32,
    /// Latest `ack_tick` this peer has acknowledged from us.
    remote_ack_of_us: u32,
    /// Tick and folded hash from this peer that still have to be compared with ours. Stays until
    /// all inputs up to that tick are here; hashes arriving meanwhile are skipped.
    unchecked_hash: Option<(u32, u32)>,
}

impl RemotePeerState {
    fn new(cfg: RemotePeerConfig, first_tick: u32) -> Self {
        let mut player_slots = cfg.player_slots;
        player_slots.retain(|&slot| slot < MAX_PLAYERS);
        Self {
            peer_id: cfg.peer_id,
            heard: false,
            slot_mask: player_slots.iter().fold(0, |mask, slot| mask | 1 << slot),
            player_slots,
            contiguous_tick: first_tick,
            latest_remote_tick: first_tick,
            remote_ack_of_us: first_tick,
            unchecked_hash: None,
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

/// Inputs of the last [`INPUT_HISTORY_LEN`] ticks, received, local or predicted.
struct InputHistory([TickInputSlot; INPUT_HISTORY_LEN]);

impl InputHistory {
    fn new() -> Self {
        Self([TickInputSlot::default(); INPUT_HISTORY_LEN])
    }

    fn get(&self, tick: u32) -> Option<&TickInputSlot> {
        let entry = &self.0[(tick as usize) & (INPUT_HISTORY_LEN - 1)];
        (entry.valid && entry.tick == tick).then_some(entry)
    }

    /// Entry for `tick`, replacing the one from [`INPUT_HISTORY_LEN`] ticks earlier.
    fn entry(&mut self, tick: u32) -> &mut TickInputSlot {
        let entry = &mut self.0[(tick as usize) & (INPUT_HISTORY_LEN - 1)];
        if !entry.valid || entry.tick != tick {
            *entry = TickInputSlot {
                tick,
                valid: true,
                ..TickInputSlot::default()
            };
        }
        entry
    }
}

#[derive(Clone, Copy, Default)]
struct HashCheckpoint {
    tick: u32,
    valid: bool,
    hash32: u32,
}

/// What arrived since the last call.
struct Received {
    /// Datagrams of our own version.
    packets: usize,
    /// Earliest tick that already ran with a wrong prediction, and the peer whose input it was.
    earliest_mispredict: Option<(u32, PeerId)>,
    /// A peer that cannot take part in this match.
    misfit: Option<DesyncReport>,
}

/// What arrived since the last call and what it changed about ticks that already ran.
struct Reconciled {
    packets_received: usize,
    rollback_depth: u32,
    audio_cancellations: Vec<AudioCancelEvent>,
    desync: Option<DesyncReport>,
}

/// Deterministic GGPO rollback netcode session controller (`0`-frame local input
/// delay, up to `8`-frame rollback & re-sim, `48 B` 8-frame redundant datagrams).
///
/// Nothing else may step `sim` while the session is running.
pub struct GgpoSession<S: RollbackSim, T: NetTransport> {
    pub sim: S,
    pub transport: T,
    pub audio: AudioRollbackTracker,
    pub spectator: SpectatorFeed,
    snapshots: SnapshotRing<S::Snapshot>,
    config: SessionConfig,
    peers: Vec<RemotePeerState>,
    input_history: InputHistory,
    confirmed_hashes: [HashCheckpoint; HASH_HISTORY_LEN],
    confirmed_tick: u32,
    waited_ticks: u32,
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
            .map(|peer| RemotePeerState::new(peer, init_tick))
            .collect();
        let spectator = SpectatorFeed::starting_after(init_tick, config.spectator_delay_frames);

        Self {
            sim,
            transport,
            audio: AudioRollbackTracker::new(),
            spectator,
            snapshots,
            config,
            peers,
            input_history: InputHistory::new(),
            confirmed_hashes,
            confirmed_tick: init_tick,
            waited_ticks: 0,
            tx_seq: 0,
            rx_buf: [0u8; 128],
            tx_buf: [0u8; DATAGRAM_BYTES],
            total_rollbacks: 0,
            total_resim_frames: 0,
            last_desync: None,
        }
    }

    /// What we play by.
    pub fn game(&self) -> GameIdentity {
        self.config.game
    }

    /// Whether `peer` takes part in this match on another computer.
    pub fn is_peer(&self, peer: PeerId) -> bool {
        self.peers.iter().any(|other| other.peer_id == peer)
    }

    /// Highest tick confirmed across all peers.
    #[inline]
    pub fn confirmed_tick(&self) -> u32 {
        self.confirmed_tick
    }

    /// Highest tick for which every peer is known to have our inputs. A peer that has them can
    /// finish that tick without us.
    pub fn acknowledged_tick(&self) -> u32 {
        self.peers
            .iter()
            .map(|peer| peer.remote_ack_of_us)
            .min()
            .unwrap_or_else(|| self.sim.tick())
    }

    /// Takes in everything that has arrived.
    fn poll_network(&mut self) -> Received {
        let mut packets_received = 0usize;
        let mut earliest_mispredict: Option<(u32, PeerId)> = None;
        let mut misfit = None;
        let current_tick = self.sim.tick();

        while let Some((from_peer, len)) = self.transport.recv_datagram(&mut self.rx_buf) {
            let data = &self.rx_buf[..len];
            let decoded = InputDatagram::decode(data);
            let conflict = match &decoded {
                // A peer only has a hash for us after it has found that we fit.
                Some(pkt) if pkt.has_checksum() => None,
                Some(pkt) => self.config.game.conflict_with(pkt.state_hash32),
                None => {
                    InputDatagram::version(data).map(|remote| DesyncCause::OtherVersion { remote })
                }
            };
            let Some(pkt) = decoded.filter(|_| conflict.is_none()) else {
                // Once the match is under way this can only be a stray.
                let silent = |peer: &&RemotePeerState| peer.peer_id == from_peer && !peer.heard;
                if let (Some(cause), Some(peer)) = (conflict, self.peers.iter().find(silent)) {
                    misfit = Some(DesyncReport {
                        tick: peer.contiguous_tick + 1,
                        peer_id: from_peer,
                        cause,
                    });
                }
                continue;
            };
            packets_received += 1;

            let Some(peer) = self
                .peers
                .iter_mut()
                .find(|p| p.peer_id == from_peer || p.peer_id.0 == pkt.sender_id())
            else {
                continue;
            };
            // A peer cannot have received ticks we have not run, nor can it be more than the
            // window ahead of us. Whatever this is, it does not belong to the match.
            if pkt.ack_tick > current_tick || pkt.current_tick > current_tick.saturating_add(WINDOW)
            {
                continue;
            }
            peer.heard = true;
            peer.latest_remote_tick = peer.latest_remote_tick.max(pkt.current_tick);
            peer.remote_ack_of_us = peer.remote_ack_of_us.max(pkt.ack_tick);

            // Unpack the redundant frames, oldest first.
            let bank = if pkt.is_bank_hi() { 4..8 } else { 0..4usize };
            for (rev, &packed) in pkt.inputs.iter().enumerate().rev() {
                let Some(tick) = pkt.current_tick.checked_sub(rev as u32) else {
                    continue;
                };
                // Older ticks have arrived before, and their history entries may be reused by now.
                if tick <= peer.contiguous_tick {
                    continue;
                }
                let entry = self.input_history.entry(tick);
                for &pslot in peer.player_slots.iter().filter(|&slot| bank.contains(slot)) {
                    if entry.confirmed_mask & (1u8 << pslot) != 0 {
                        continue;
                    }
                    let actual = unpack_player_input(packed, pslot - bank.start);
                    if tick <= current_tick
                        && entry.inputs[pslot] != actual
                        && earliest_mispredict.is_none_or(|(earliest, _)| tick < earliest)
                    {
                        earliest_mispredict = Some((tick, peer.peer_id));
                    }
                    entry.inputs[pslot] = actual;
                    entry.confirmed_mask |= 1u8 << pslot;
                }
            }
            // A peer with players in both banks needs two datagrams per tick, so a tick only
            // counts once the inputs of all its players are here.
            while self
                .input_history
                .get(peer.contiguous_tick + 1)
                .is_some_and(|entry| entry.confirmed_mask & peer.slot_mask == peer.slot_mask)
            {
                peer.contiguous_tick += 1;
            }

            if pkt.has_checksum() && pkt.ack_tick > 0 && peer.unchecked_hash.is_none() {
                peer.unchecked_hash = Some((pkt.ack_tick, pkt.state_hash32));
            }
        }

        Received {
            packets: packets_received,
            earliest_mispredict,
            misfit,
        }
    }

    /// Compares the hashes the peers sent for ticks that are confirmed by now.
    fn check_remote_hashes(&mut self) -> Option<DesyncReport> {
        let mut desync = None;
        for i in 0..self.peers.len() {
            let peer = &mut self.peers[i];
            let peer_id = peer.peer_id;
            let confirmed_tick = self.confirmed_tick;
            let Some((tick, remote)) = peer
                .unchecked_hash
                .take_if(|(tick, _)| *tick <= confirmed_tick)
            else {
                continue;
            };
            if let Some(local) = self.confirmed_hash32_at(tick).filter(|&h| h != remote) {
                desync = Some(DesyncReport {
                    tick,
                    peer_id,
                    cause: DesyncCause::StateHash { local, remote },
                });
            }
        }
        desync
    }

    /// Takes in everything that has arrived and re-simulates the ticks that ran with a wrong
    /// prediction, up to the tick the simulation was at.
    fn reconcile(&mut self) -> Reconciled {
        let received = self.poll_network();
        let mut out_of_reach = None;
        let mut rollback_depth = 0u32;
        let mut audio_cancellations = Vec::new();
        let live_tick = self.sim.tick();

        if let Some((mis_tick, peer_id)) = received.earliest_mispredict {
            let base_tick = mis_tick - 1;
            if self.snapshots.restore(base_tick, &mut self.sim) {
                rollback_depth = live_tick - base_tick;
                self.total_rollbacks += 1;
                self.total_resim_frames += u64::from(rollback_depth);
                self.audio.begin_rollback(mis_tick);

                for t in mis_tick..=live_tick {
                    let inputs = self.resolve_inputs_for_tick(t);
                    self.sim.step(&inputs, live_tick, &mut self.audio);
                    let h64 = self.snapshots.save(&self.sim);
                    self.record_hash32(t, (h64 as u32) ^ ((h64 >> 32) as u32));
                }
                audio_cancellations.extend_from_slice(self.audio.finish_rollback(live_tick));
            } else {
                out_of_reach = Some(DesyncReport {
                    tick: mis_tick,
                    peer_id,
                    cause: DesyncCause::RollbackOutOfReach,
                });
            }
        }
        self.update_confirmed_and_spectator(live_tick);
        let desync = out_of_reach
            .or(self.check_remote_hashes())
            .or(received.misfit);
        if desync.is_some() {
            self.last_desync = desync;
        }

        Reconciled {
            packets_received: received.packets,
            rollback_depth,
            audio_cancellations,
            desync,
        }
    }

    /// Executes one full local simulation tick with **0-frame local input delay**:
    /// 1. Polls remote datagrams and performs rollback + re-sim on misprediction.
    /// 2. Advances simulation by 1 tick using exact local inputs + predicted remote inputs,
    ///    unless a peer's inputs are a full rollback window behind ([`TickReport::stall`]) or the
    ///    match is over ([`RollbackSim::is_over`]).
    /// 3. Sends every peer all inputs it has not acknowledged, at least the latest 8 ticks, as
    ///    48-byte [`InputDatagram`]s. This goes on during a stall, or two peers waiting for each
    ///    other's lost datagrams would never get going again.
    /// 4. Updates confirmed tick, desync hash ring, clock advantage, and spectator feed.
    pub fn advance_tick(&mut self, local_inputs: &[(usize, u8)]) -> TickReport {
        // 1. Rollback and re-simulate if any remote input disagreed with our prediction!
        let reconciled = self.reconcile();

        // 2. Advance 1 tick forward with 0-frame local input delay!
        let next_tick = self.sim.tick() + 1;
        let over = self.sim.is_over();
        let stall = self
            .peers
            .iter()
            .min_by_key(|peer| peer.contiguous_tick)
            .filter(|peer| {
                if over {
                    // Only the end itself still has to be confirmed.
                    next_tick > peer.contiguous_tick + 1
                } else {
                    next_tick > peer.contiguous_tick.saturating_add(WINDOW)
                }
            })
            .map(|peer| StallReport {
                peer_id: peer.peer_id,
                missing_tick: peer.contiguous_tick + 1,
                waited_ticks: self.waited_ticks.saturating_add(1),
            });
        self.waited_ticks = stall.map_or(0, |stall| stall.waited_ticks);
        let runs = stall.is_none() && !over;
        if runs {
            let entry = self.input_history.entry(next_tick);
            for &(pslot, bits) in local_inputs {
                if pslot < MAX_PLAYERS {
                    entry.inputs[pslot] = bits;
                    entry.confirmed_mask |= 1u8 << pslot;
                }
            }
            let resolved_next = self.resolve_inputs_for_tick(next_tick);
            self.sim.step(&resolved_next, next_tick, &mut self.audio);
            let h64 = self.snapshots.save(&self.sim);
            self.record_hash32(next_tick, (h64 as u32) ^ ((h64 >> 32) as u32));
        }

        // 3. Advance confirmed tick & emit rollback-free spectator frames
        let live_tick = if runs { next_tick } else { next_tick - 1 };
        self.update_confirmed_and_spectator(live_tick);

        // 4. Send every remote peer the inputs it still needs
        let packets_sent = self.send_unacknowledged_inputs(live_tick);

        TickReport {
            packets_sent,
            stall,
            ..self.report(live_tick, reconciled)
        }
    }

    /// Flushes any late remote packets at the end of a sequence without advancing
    /// the local tick (useful when finishing a match or verifying convergence).
    pub fn flush_remote_and_reconcile(&mut self) -> TickReport {
        let reconciled = self.reconcile();
        self.report(self.sim.tick(), reconciled)
    }

    fn report(&self, tick: u32, reconciled: Reconciled) -> TickReport {
        let (clock_advantage_frames, recommended_pacing_us) = self.compute_clock_pacing(tick);
        TickReport {
            tick,
            confirmed_tick: self.confirmed_tick,
            rollback_depth: reconciled.rollback_depth,
            packets_received: reconciled.packets_received,
            packets_sent: 0,
            clock_advantage_frames,
            recommended_pacing_us,
            audio_cancellations: reconciled.audio_cancellations,
            desync: reconciled.desync,
            stall: None,
        }
    }

    /// Inputs to run `tick` with. Players whose input has not arrived are assumed to keep holding
    /// what they held (or were assumed to hold) in the tick before.
    fn resolve_inputs_for_tick(&mut self, tick: u32) -> [u8; MAX_PLAYERS] {
        let before = tick
            .checked_sub(1)
            .and_then(|before| self.input_history.get(before))
            .map_or([0; MAX_PLAYERS], |entry| entry.inputs);
        let entry = self.input_history.entry(tick);
        for peer in &self.peers {
            for &pslot in &peer.player_slots {
                if entry.confirmed_mask & (1u8 << pslot) == 0 {
                    entry.inputs[pslot] = before[pslot];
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
                let inputs = self
                    .input_history
                    .get(t)
                    .map_or([0; MAX_PLAYERS], |entry| entry.inputs);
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

    fn send_unacknowledged_inputs(&mut self, current_tick: u32) -> usize {
        let has_lo = self.config.local_players.iter().any(|&p| p < 4);
        let has_hi = self
            .config
            .local_players
            .iter()
            .any(|&p| (4..8).contains(&p));
        let mut sent = 0usize;

        for i in 0..self.peers.len() {
            let peer = &self.peers[i];
            let (peer_id, ack_tick) = (peer.peer_id, peer.contiguous_tick);
            // No peer that is part of the match can be further behind than this (module docs).
            let acknowledged = peer
                .remote_ack_of_us
                .max(current_tick.saturating_sub(2 * WINDOW));
            let checksum_hash = (ack_tick > 0 && ack_tick <= self.confirmed_tick)
                .then(|| self.confirmed_hash32_at(ack_tick))
                .flatten();

            // Oldest ticks first: the peer may be waiting for exactly those.
            let mut newest = acknowledged.saturating_add(WINDOW).min(current_tick);
            loop {
                for &(bank_hi, enabled) in &[(false, has_lo), (true, has_hi)] {
                    if enabled {
                        let state = (ack_tick, checksum_hash);
                        sent += usize::from(self.send_inputs(peer_id, newest, bank_hi, state));
                    }
                }
                if newest == current_tick {
                    break;
                }
                newest = newest.saturating_add(WINDOW).min(current_tick);
            }
        }
        sent
    }

    /// Sends the inputs of the 8 ticks up to `newest`.
    fn send_inputs(
        &mut self,
        to: PeerId,
        newest: u32,
        bank_hi: bool,
        (ack_tick, checksum_hash): (u32, Option<u32>),
    ) -> bool {
        let bank_off = if bank_hi { 4 } else { 0 };
        let mut inputs = [0u32; MAX_ROLLBACK_FRAMES];
        for (rev, dst) in inputs.iter_mut().enumerate() {
            let entry = newest
                .checked_sub(rev as u32)
                .and_then(|tick| self.input_history.get(tick));
            if let Some(entry) = entry {
                *dst = pack_4p_inputs([
                    entry.inputs[bank_off],
                    entry.inputs[bank_off + 1],
                    entry.inputs[bank_off + 2],
                    entry.inputs[bank_off + 3],
                ]);
            }
        }
        self.tx_seq = self.tx_seq.wrapping_add(1);
        InputDatagram {
            magic_ver: InputDatagram::MAGIC_VER,
            flags: InputDatagram::make_flags(
                self.config.local_peer_id.0,
                checksum_hash.is_some(),
                bank_hi,
                false,
            ),
            seq: self.tx_seq,
            current_tick: newest,
            ack_tick,
            inputs,
            state_hash32: checksum_hash.unwrap_or(self.config.game.short()),
        }
        .encode(&mut self.tx_buf);
        self.transport.send_datagram(to, &self.tx_buf).is_ok()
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
