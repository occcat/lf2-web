//! End-to-end Milestone M8 integration tests:
//! 1. Two full `Lf2App` instances running deterministic GGPO rollback via the Wasm datagram
//!    bridge (`rollback_begin` / `rollback_push_datagram` / `rollback_pop_datagram`) under
//!    3-frame latency + packet drops -> bit-identical `state_hash64` & `desync == false`.
//! 2. Two full `Lf2App` instances over real OS loopback UDP routed through `UdpRoomRelay`.
//! 3. Eight `Lf2App` instances, one per seat: every fighter obeys its player, none the AI.
//! 4. Name tags, the score board and the state JSON show every human by the number of the seat, the
//!    camera follows them all, and every fighter uses the panel of the seat.
//! 5. A match starts identically whatever either player did before.
//! 6. `120/240Hz` sub-tick visual interpolation & 2-frame smoothing on `>8px` rollback
//!    correction without altering integer simulation coordinates or `state_hash64`.

use std::collections::VecDeque;
use std::sync::Arc;

use lf2_app::rollback::RollbackTransport;
use lf2_app::{HostCallbackEvent, Lf2App, RollbackMatchSession};
use lf2_audio::PcmSample;
use lf2_core::{Edition, VirtualKey};
use lf2_data::encrypt_dat;
use lf2_gameplay::{AudioEvent, RollbackAudioTrigger, WorldState, ENGINE_FINGERPRINT};
use lf2_net::{
    encode_relay_control, NetTransport, PeerId, UdpRoomRelay, UdpTransport, DATAGRAM_BYTES,
    MAX_ROLLBACK_FRAMES, RELAY_CMD_ACK, RELAY_CMD_JOIN,
};
use lf2_render::RenderCommand;
use lf2_testkit::wait::poll_until;

fn build_app_with_fighters() -> Lf2App {
    let mut app = Lf2App::new(Edition::Vanilla, true);
    let data_txt = r#"
<object>
id: 11 type: 0 file: data\davis.dat
id: 10 type: 0 file: data\woody.dat
<object_end>
<background>
id: 0 file: bg\arena.dat
id: 7 file: bg\arena.dat
<background_end>
"#;
    let fighter_dat = br#"
<bmp_begin>
name: Fighter
walking_frame_rate 3
walking_speed 4.0
walking_speedz 2.0
running_frame_rate 3
running_speed 8.0
running_speedz 2.0
jump_height -16.0
jump_distance 8.0
jump_distancez 3.0
<bmp_end>
<frame> 0 standing
  pic: 0 state: 0 wait: 5 next: 0 centerx: 40 centery: 79
  bdy: kind: 0 x: 20 y: 10 w: 40 h: 65 bdy_end:
<frame_end>
<frame> 5 walking
  pic: 1 state: 1 wait: 4 next: 5 centerx: 40 centery: 79
  bdy: kind: 0 x: 20 y: 10 w: 40 h: 65 bdy_end:
<frame_end>
<frame> 60 punch
  pic: 2 state: 3 wait: 4 next: 0 centerx: 40 centery: 79
  itr: kind: 0 x: 30 y: 10 w: 50 h: 55 dvx: 6 fall: 25 bdefend: 16 injury: 30 itr_end:
  bdy: kind: 0 x: 20 y: 10 w: 40 h: 65 bdy_end:
<frame_end>
"#;
    app.vfs
        .write_file("data/data.txt", data_txt.as_bytes().to_vec());
    app.vfs
        .write_file("data/davis.dat", encrypt_dat(fighter_dat));
    app.vfs
        .write_file("data/woody.dat", encrypt_dat(fighter_dat));
    app.vfs.write_file(
        "bg/arena.dat",
        encrypt_dat(b"name: Arena\nwidth: 2400\nzboundary: 350 500\n"),
    );
    assert!(app.load_edition_internal(Edition::Vanilla, false) >= 2);
    app
}

#[test]
fn two_lf2_apps_converge_bit_identically_under_latency_and_packet_loss() {
    let mut p0 = build_app_with_fighters();
    let mut p1 = build_app_with_fighters();

    assert!(p0.rollback_begin(0, 99, 1, 0xCAFE_BABE, 0, 0b11));
    assert!(p1.rollback_begin(0, 99, 1, 0xCAFE_BABE, 1, 0b11));
    assert!(p0.is_rollback_active());
    assert!(p1.is_rollback_active());

    // Delayed + lossy wire pipes: (deliver_at_tick, 48B datagram)
    let mut pipe_0_to_1: VecDeque<(usize, Vec<u8>)> = VecDeque::new();
    let mut pipe_1_to_0: VecDeque<(usize, Vec<u8>)> = VecDeque::new();
    let mut buf = [0u8; 64];

    for tick in 0..80usize {
        // Deliver arrived packets (with 2-tick simulated latency)
        while pipe_0_to_1.front().is_some_and(|(at, _)| *at <= tick) {
            let (_, pkt) = pipe_0_to_1.pop_front().unwrap();
            assert_eq!(p1.rollback_push_datagram(&pkt), 1);
        }
        while pipe_1_to_0.front().is_some_and(|(at, _)| *at <= tick) {
            let (_, pkt) = pipe_1_to_0.pop_front().unwrap();
            assert_eq!(p0.rollback_push_datagram(&pkt), 1);
        }

        // Drive opposing P1/P2 inputs (P1 preset 0: D=Right, A=Left, J=Attack)
        p0.send_vk_down(b'D');
        if tick % 7 == 0 {
            p0.send_vk_down(b'J');
        } else {
            p0.send_vk_up(b'J');
        }
        if tick % 11 < 6 {
            p1.send_vk_down(b'A');
        } else {
            p1.send_vk_up(b'A');
            p1.send_vk_down(b'J');
        }

        p0.step_one_tick();
        p1.step_one_tick();

        // Drain outbound 48B datagrams; drop every 3rd packet (~33% loss) to test 8-frame redundancy!
        loop {
            let n = p0.rollback_pop_datagram(&mut buf);
            if n <= 0 {
                break;
            }
            assert_eq!(n, 48);
            if tick % 3 != 1 || tick >= 72 {
                pipe_0_to_1.push_back((tick + 2, buf[..48].to_vec()));
            }
        }
        loop {
            let n = p1.rollback_pop_datagram(&mut buf);
            if n <= 0 {
                break;
            }
            assert_eq!(n, 48);
            if tick % 3 != 2 || tick >= 72 {
                pipe_1_to_0.push_back((tick + 2, buf[..48].to_vec()));
            }
        }
    }

    // Flush final in-flight datagrams and reconcile both peers to tick 80
    while let Some((_, pkt)) = pipe_0_to_1.pop_front() {
        p1.rollback_push_datagram(&pkt);
    }
    while let Some((_, pkt)) = pipe_1_to_0.pop_front() {
        p0.rollback_push_datagram(&pkt);
    }
    let _ = p0
        .rollback
        .as_mut()
        .unwrap()
        .session
        .flush_remote_and_reconcile();
    let _ = p1
        .rollback
        .as_mut()
        .unwrap()
        .session
        .flush_remote_and_reconcile();
    p0.world = p0.rollback.as_ref().unwrap().session.sim.world.clone();
    p1.world = p1.rollback.as_ref().unwrap().session.sim.world.clone();

    assert_eq!(
        p0.world.state_hash64(),
        p1.world.state_hash64(),
        "Peer 0 and Peer 1 MUST converge to bit-identical WorldState despite latency & 33% loss"
    );
    let stats0: serde_json::Value = serde_json::from_str(&p0.rollback_stats_json()).unwrap();
    let stats1: serde_json::Value = serde_json::from_str(&p1.rollback_stats_json()).unwrap();
    assert_eq!(stats0["active"], true);
    assert_eq!(stats0["desync"], false);
    assert_eq!(stats1["desync"], false);
    assert!(
        stats0["totalRollbacks"].as_u64().unwrap() > 0
            || stats1["totalRollbacks"].as_u64().unwrap() > 0,
        "latency + changing inputs should exercise real GGPO rollbacks"
    );

    p0.rollback_end();
    assert!(!p0.is_rollback_active());
    let _ = VirtualKey::Return;
}

/// Two apps in one match, connected by a wire that delivers `latency` rounds after the next one
/// or not at all.
struct Duel {
    apps: [Lf2App; 2],
    connected: bool,
    latency: u32,
    round: u32,
    /// When it arrives, where, and what.
    wire: Vec<(u32, usize, Vec<u8>)>,
}

impl Duel {
    fn new() -> Self {
        let apps = [0, 1].map(|slot| {
            let mut app = build_app_with_fighters();
            assert!(app.rollback_begin(0, 99, 1, 0xCAFE_BABE, slot, 0b11));
            app
        });
        Self {
            apps,
            connected: true,
            latency: 0,
            round: 0,
            wire: Vec::new(),
        }
    }

    fn round(&mut self) {
        self.round += 1;
        self.deliver(self.round);
        for app in &mut self.apps {
            app.step_one_tick();
        }
        let mut buf = [0u8; 64];
        for from in 0..2 {
            while self.apps[from].rollback_pop_datagram(&mut buf) > 0 {
                if self.connected {
                    let due = self.round + 1 + self.latency;
                    let bytes = buf[..DATAGRAM_BYTES].to_vec();
                    self.wire.push((due, 1 - from, bytes));
                }
            }
        }
    }

    fn deliver(&mut self, due: u32) {
        let (arrived, waiting) = self.wire.drain(..).partition(|(at, ..)| *at <= due);
        self.wire = waiting;
        for (_, to, bytes) in arrived {
            let app = &mut self.apps[to];
            let active = app.is_rollback_active();
            assert_eq!(app.rollback_push_datagram(&bytes) == 1, active);
        }
    }

    fn rounds(&mut self, n: u32) {
        for _ in 0..n {
            self.round();
        }
    }

    fn session(&self, slot: usize) -> &RollbackMatchSession {
        self.apps[slot].rollback.as_ref().unwrap()
    }

    fn stats(&self, slot: usize) -> serde_json::Value {
        serde_json::from_str(&self.apps[slot].rollback_stats_json()).unwrap()
    }

    /// Takes in what is still on the wire and compares the fights at the same tick.
    fn assert_same_fight(&mut self) {
        self.deliver(u32::MAX);
        let worlds = [0, 1].map(|slot| {
            let session = &mut self.apps[slot].rollback.as_mut().unwrap().session;
            session.flush_remote_and_reconcile();
            assert_eq!(session.last_desync, None);
            let world = &session.sim.world;
            (world.tick_count, world.state_hash64())
        });
        assert_eq!(worlds[0], worlds[1]);
    }
}

#[test]
fn an_outage_pauses_the_match_and_keeps_taps_for_when_it_goes_on() {
    let mut duel = Duel::new();
    duel.apps[1].send_vk_down(b'A');
    duel.rounds(30);
    duel.connected = false;
    duel.rounds(MAX_ROLLBACK_FRAMES as u32 + 1);
    let frozen = duel.apps.each_ref().map(|app| app.world.state_hash64());
    assert_eq!(
        duel.session(0).notice(),
        None,
        "a short wait needs no words"
    );

    // Both players act while nothing moves: one taps attack, the other lets go of the key.
    duel.apps[0].send_vk_down(b'J');
    duel.apps[0].send_vk_up(b'J');
    duel.apps[1].send_vk_up(b'A');
    duel.rounds(20);
    for (slot, &before) in frozen.iter().enumerate() {
        assert_eq!(duel.apps[slot].world.state_hash64(), before);
        assert_eq!(duel.stats(slot)["stalledTicks"], 21);
        assert_eq!(duel.stats(slot)["desync"], false);
        let (text, _) = duel.session(slot).notice().unwrap();
        assert_eq!(text, format!("Waiting for player {}...", 2 - slot));
    }

    duel.connected = true;
    let mut punched = [false; 2];
    for _ in 0..40 {
        duel.round();
        for (seen, app) in punched.iter_mut().zip(&duel.apps) {
            // Either of the two punches, picked at random.
            *seen |= matches!(app.world.pool.slots[0].frame_id1, 60 | 65);
        }
    }
    assert_eq!(punched, [true; 2], "the tap must reach both screens");
    for slot in 0..2 {
        assert_eq!(duel.stats(slot)["stalledTicks"], 0);
        assert_eq!(duel.session(slot).notice(), None);
        let (tick, confirmed) = (
            duel.stats(slot)["tick"].as_u64().unwrap(),
            duel.stats(slot)["confirmedTick"].as_u64().unwrap(),
        );
        assert!(tick > 60 && confirmed + 1 >= tick, "{confirmed} / {tick}");
    }
    assert_eq!(duel.session(0).pressed, 0, "the tap was used");
    duel.assert_same_fight();
}

#[test]
fn volume_keys_change_this_computer_only() {
    let mut duel = Duel::new();
    duel.rounds(30);
    let cheat = duel.apps[0].world.cheat_lf2net;
    let keys = [VirtualKey::F11, VirtualKey::F11, VirtualKey::F12].map(VirtualKey::as_u8);
    let forbidden = VirtualKey::F1.as_u8()..=VirtualKey::F9.as_u8();
    let typed = [
        b'L',
        b'F',
        b'2',
        VirtualKey::OemPeriod.as_u8(),
        b'N',
        b'E',
        b'T',
    ];
    for key in keys.into_iter().chain(forbidden).chain(typed) {
        duel.apps[0].send_vk_down(key);
        duel.round();
        duel.apps[0].send_vk_up(key);
    }
    assert_eq!(duel.apps[0].master_volume_pct(), 95);
    assert_eq!(duel.apps[0].audio.bgm.volume(), 95);
    assert_eq!(duel.apps[1].master_volume_pct(), 100);
    assert!(duel.apps[0].router.input.volume_display_timer > 0);
    assert!(!duel.apps[0].world.battle_paused);
    assert_eq!(duel.apps[0].world.cheat_lf2net, cheat);
    duel.rounds(100);
    assert_eq!(duel.apps[0].router.input.volume_display_timer, 0);
    duel.assert_same_fight();
}

#[test]
fn a_desync_is_shown_and_stays_on_screen() {
    let mut duel = Duel::new();
    duel.rounds(10);
    let sim = &mut duel.apps[1].rollback.as_mut().unwrap().session.sim;
    sim.world.pool.slots[0].hp -= 1;
    duel.rounds(20);
    for slot in 0..2 {
        assert_eq!(duel.stats(slot)["desync"], true);
        let (text, _) = duel.session(slot).notice().unwrap();
        assert!(text.starts_with(&format!("Out of sync with player {}", 2 - slot)));
    }
    // The text is really drawn: the same picture without it differs.
    let app = &mut duel.apps[0];
    app.render();
    let with_notice = app.sw.as_rgba_bytes().to_vec();
    app.rollback.as_mut().unwrap().session.last_desync = None;
    app.render();
    assert_ne!(app.sw.as_rgba_bytes(), with_notice);
}

#[test]
fn a_peer_with_another_version_is_named() {
    let mut duel = Duel::new();
    let mut datagram = [0; 48];
    datagram[..2].copy_from_slice(&[0x51, 1]);
    let session = duel.apps[0].rollback.as_mut().unwrap();
    assert!(session.push_datagram(&datagram));
    duel.connected = false;
    duel.rounds(1);
    let (text, _) = duel.session(0).notice().unwrap();
    assert_eq!(text, "Player 2 runs another version of the game!");
    assert_eq!(duel.stats(0)["desync"], true);
}

/// Nobody finds each other in a lobby when a match goes through a relay, or in the browser.
#[test]
fn a_peer_with_other_game_data_is_named() {
    let mut duel = Duel::new();
    let [ours, theirs] = [0, 1].map(|slot| duel.stats(slot));
    assert_eq!(ours["engine"], format!("{ENGINE_FINGERPRINT:08x}"));
    assert_eq!(
        (&ours["engine"], &ours["data"]),
        (&theirs["engine"], &theirs["data"])
    );

    let app = &mut duel.apps[1];
    app.rollback_end();
    Arc::make_mut(app.db.as_mut().unwrap()).gameplay_digest += 1;
    assert!(app.rollback_begin(0, 99, 1, 0xCAFE_BABE, 1, 0b11));
    duel.rounds(30);
    for slot in 0..2 {
        let (text, _) = duel.session(slot).notice().unwrap();
        assert!(text.starts_with(&format!("Player {} has other game data files!", 2 - slot)));
        assert_eq!(duel.stats(slot)["desync"], true);
        assert_eq!(duel.stats(slot)["confirmedTick"], 0);
    }
    assert_ne!(duel.stats(0)["data"], duel.stats(1)["data"]);
}

/// Changes both simulations alike.
fn edit_worlds(duel: &mut Duel, edit: impl Fn(&mut WorldState)) {
    for app in &mut duel.apps {
        edit(&mut app.rollback.as_mut().unwrap().session.sim.world);
    }
}

#[test]
fn leaving_the_results_ends_the_match_for_both_players() {
    for (leaver, last_words_lost) in [(0, false), (1, false), (0, true), (1, true)] {
        let mut duel = Duel::new();
        duel.latency = 4;
        // The second player has lost. Nobody touches a key until the results are up.
        edit_worlds(&mut duel, |world| {
            world.pool.slots[1].hp = 0;
            world.round_counter = 130;
        });
        duel.rounds(40);
        for app in &mut duel.apps {
            assert!(app.is_rollback_active());
            app.host_events.clear();
        }

        // The other side learns about this only after it has run past that tick.
        duel.apps[leaver].send_vk_down(b'J');
        duel.apps[leaver].send_vk_up(b'J');
        let mut closed_after = [None; 2];
        for round in 0..60 {
            duel.round();
            for (app, closed) in duel.apps.iter().zip(&mut closed_after) {
                if closed.is_none() && !app.is_rollback_active() {
                    *closed = Some(round);
                    // The first to go cannot say goodbye.
                    duel.connected &= !last_words_lost;
                    if last_words_lost {
                        duel.wire.clear();
                    }
                }
            }
        }
        for (slot, app) in duel.apps.iter().enumerate() {
            let closed = closed_after[slot].expect("both sides return to the menu");
            assert!(closed < 50, "player {slot} waited {closed} rounds");
            assert!(!app.in_battle());
            let menu_music = app.host_events.iter().filter(|event| {
                matches!(event, HostCallbackEvent::BgmPlay { wma_path, .. } if wma_path.contains("main"))
            });
            assert_eq!(menu_music.count(), 1);
        }
    }
}

#[test]
fn the_arena_on_screen_is_the_one_the_fight_is_in() {
    let mut duel = Duel::new();
    duel.rounds(5);
    let before = duel.apps[0].active_bg_id;
    for (index, id) in [(1, 7), (0, 0), (1, 7)] {
        edit_worlds(&mut duel, |world| world.bg_index = index);
        duel.round();
        for app in &duel.apps {
            assert_ne!(app.active_bg_id, before);
            assert_eq!(app.active_bg_id, id);
        }
    }
}

const TRACK: u32 = 40;
const PUNCH: u32 = 41;

/// Lets the next tick of the first peer ask for these sounds, each under its own voice.
fn emit_sounds(duel: &mut Duel, sounds: &[(u32, u32)]) {
    let app = &mut duel.apps[0];
    for (id, path) in [(TRACK, "data/m_theme.wav"), (PUNCH, "data/001.wav")] {
        if !app.audio.has_sample(id) {
            app.audio.register_sound_path(id, path);
            app.audio
                .insert_sample(id, PcmSample::new(44_100, 2, vec![1; 88_200 * 4]));
        }
    }
    assert!(app.audio.is_kate_music_track_id(TRACK) && !app.audio.is_kate_music_track_id(PUNCH));
    let tick = app.world.tick_count as u32 + 1;
    let sounds = sounds
        .iter()
        .map(|&(sound, voice_id)| RollbackAudioTrigger {
            tick,
            voice_id,
            catchup_ticks: 0,
            event: AudioEvent::ItemSound {
                world_x: 300,
                sound_id: sound as i32,
            },
        });
    let sim = &mut app.rollback.as_mut().unwrap().session.sim;
    sim.emitted_audio.extend(sounds);
}

#[test]
fn sounds_that_serve_as_music_wait_until_their_tick_is_confirmed() {
    let mut duel = Duel::new();
    duel.rounds(10);
    duel.connected = false;
    duel.rounds(2);
    duel.apps[0].host_events.clear();
    emit_sounds(&mut duel, &[(TRACK, 900), (PUNCH, 901)]);

    let music_stops = |duel: &Duel| {
        let events = duel.apps[0].host_events.iter();
        events
            .filter(|event| matches!(event, HostCallbackEvent::BgmStop))
            .count()
    };
    duel.rounds(3);
    assert_eq!(duel.apps[0].audio.active_channel_count(), 1, "the punch");
    assert_eq!(music_stops(&duel), 0);
    duel.connected = true;
    duel.rounds(4);
    assert_eq!(duel.apps[0].audio.active_channel_count(), 2);
    assert_eq!(music_stops(&duel), 1);
}

/// The original has a single buffer for each sound (`0x00401a30`), and so does a rollback match.
#[test]
fn a_sound_never_plays_over_itself() {
    let mut duel = Duel::new();
    duel.rounds(10);
    // Two of them in the same tick, then another one while the first still lasts. A stage brings
    // several objects that play its music.
    emit_sounds(
        &mut duel,
        &[(PUNCH, 900), (PUNCH, 901), (TRACK, 902), (TRACK, 903)],
    );
    duel.rounds(3);
    emit_sounds(&mut duel, &[(PUNCH, 904)]);
    duel.rounds(4);
    assert_eq!(duel.apps[0].audio.active_channel_count(), 2);
}

/// Processes incoming datagrams until the remote inputs up to `tick` have arrived.
fn wait_until_confirmed(app: &mut Lf2App, tick: u32) {
    let session = &mut app.rollback.as_mut().unwrap().session;
    poll_until("remote inputs from the UDP relay", || {
        if session.confirmed_tick() < tick {
            session.flush_remote_and_reconcile();
        }
        assert_eq!(session.last_desync, None);
        (session.confirmed_tick() >= tick).then_some(())
    });
}

#[test]
fn two_lf2_apps_converge_over_live_udp_room_relay() {
    let relay = UdpRoomRelay::bind("127.0.0.1:0").expect("bind relay");
    let relay_handle = relay.spawn().expect("spawn relay");
    let relay_addr = relay_handle.addr;

    let mut t0 = UdpTransport::bind("127.0.0.1:0").unwrap();
    let mut t1 = UdpTransport::bind("127.0.0.1:0").unwrap();
    t0.set_relay(relay_addr);
    t1.set_relay(relay_addr);
    // Both peers must be in the room before the match starts, or the relay drops their inputs.
    for (transport, id) in [(&mut t0, PeerId(0)), (&mut t1, PeerId(1))] {
        let join = encode_relay_control(RELAY_CMD_JOIN, 77, id);
        transport.send_raw_to(relay_addr, &join).unwrap();
        let mut buf = [0u8; 64];
        let (_, len) = poll_until("the relay's JOIN acknowledgement", || {
            transport.recv_datagram(&mut buf)
        });
        assert_eq!(buf[..len], encode_relay_control(RELAY_CMD_ACK, 77, id));
        // Joining again changes nothing, but its ACK lands between the match datagrams, where the
        // session has to skip it.
        transport.send_raw_to(relay_addr, &join).unwrap();
    }

    let mut p0 = build_app_with_fighters();
    let mut p1 = build_app_with_fighters();
    assert!(p0.rollback_begin_udp(0, 99, 1, 0x1234_5678, 0, 0b11, t0));
    assert!(p1.rollback_begin_udp(0, 99, 1, 0x1234_5678, 1, 0b11, t1));

    // Real peers are paced by their frame clocks. Here the only limit is that nobody may outrun the
    // other's confirmed inputs by more than half the rollback window, however slow the relay is.
    const MAX_LEAD: u32 = MAX_ROLLBACK_FRAMES as u32 / 2;
    for tick in 1..=30u32 {
        if tick % 4 == 1 {
            p0.send_vk_down(b'D');
        }
        if tick % 5 == 1 {
            p1.send_vk_down(b'A');
        }
        p0.step_one_tick();
        p1.step_one_tick();
        wait_until_confirmed(&mut p0, tick.saturating_sub(MAX_LEAD));
        wait_until_confirmed(&mut p1, tick.saturating_sub(MAX_LEAD));
    }
    wait_until_confirmed(&mut p0, 30);
    wait_until_confirmed(&mut p1, 30);

    assert_eq!(
        p0.rollback
            .as_ref()
            .unwrap()
            .session
            .sim
            .world
            .state_hash64(),
        p1.rollback
            .as_ref()
            .unwrap()
            .session
            .sim
            .world
            .state_hash64(),
        "Live UDP room relay rollback peers must converge bit-for-bit"
    );
    drop(relay_handle);
}

/// The original game has four human seats at most, a rollback match has eight.
#[test]
fn every_seat_of_an_eight_player_rollback_match_obeys_its_player() {
    const SEATS: usize = 8;
    const TICKS: u32 = 60;
    /// Ticks a datagram travels, so that every change of input arrives late and causes a rollback.
    const LATENCY: u32 = 3;
    /// Seat 0 starts walking at this tick, every other seat one tick after the seat before it.
    const FIRST_STEP: u32 = 20;
    let walks_right = |seat: usize| !seat.is_multiple_of(3);
    let positions = |app: &Lf2App| -> [i32; SEATS] {
        let world = &app.rollback.as_ref().unwrap().session.sim.world;
        std::array::from_fn(|seat| {
            assert!(world.pool.exists[seat]);
            assert_eq!(world.pool.slots[seat].owner, seat as i32);
            world.pool.slots[seat].x
        })
    };

    let mut peers: Vec<Lf2App> = (0..SEATS)
        .map(|seat| {
            let mut app = build_app_with_fighters();
            assert!(app.rollback_begin(0, 99, 1, 0x5EED, seat as i32, 0xFF));
            app
        })
        .collect();
    let start = positions(&peers[0]);

    let mut wire: VecDeque<(u32, PeerId, Vec<u8>)> = VecDeque::new();
    for tick in 1..=TICKS {
        while wire.front().is_some_and(|&(arrival, ..)| arrival <= tick) {
            let (_, to, packet) = wire.pop_front().unwrap();
            assert_eq!(peers[to.0 as usize].rollback_push_datagram(&packet), 1);
        }
        for (seat, app) in peers.iter_mut().enumerate() {
            if tick == FIRST_STEP + seat as u32 {
                app.send_vk_down(if walks_right(seat) { b'D' } else { b'A' });
            }
            app.step_one_tick();
            let transport = &mut app.rollback.as_mut().unwrap().session.transport;
            let RollbackTransport::Wasm(queue) = transport else {
                unreachable!("rollback_begin uses the datagram queue");
            };
            while let Some((to, packet)) = queue.pop_outgoing() {
                wire.push_back((tick + LATENCY, to, packet));
            }
        }
        if tick == FIRST_STEP - 1 {
            for app in &peers {
                assert_eq!(
                    positions(app),
                    start,
                    "a fighter moved before its player did"
                );
            }
        }
    }
    for (_, to, packet) in wire {
        assert_eq!(peers[to.0 as usize].rollback_push_datagram(&packet), 1);
    }

    for app in &mut peers {
        let session = &mut app.rollback.as_mut().unwrap().session;
        session.flush_remote_and_reconcile();
        assert_eq!(session.confirmed_tick(), TICKS);
        assert_eq!(session.last_desync, None);
        assert!(session.total_rollbacks > 0);
    }
    let end = positions(&peers[0]);
    for seat in 0..SEATS {
        let walked = end[seat] - start[seat];
        let forward = if walks_right(seat) { walked } else { -walked };
        assert!(
            forward > 50,
            "seat {seat} should have walked the other way or further than {walked} px"
        );
    }
    let hash = |app: &Lf2App| {
        let session = &app.rollback.as_ref().unwrap().session;
        session.sim.world.state_hash64()
    };
    for app in &peers {
        assert_eq!(positions(app), end);
        assert_eq!(hash(app), hash(&peers[0]));
    }
}

/// The first and the third player against a computer in the fifth seat. They are in the object slots
/// 0, 2 and 14.
fn local_match_with_an_empty_seat() -> Lf2App {
    let mut app = build_app_with_fighters();
    app.quick_vs(11, 10, 99);
    let seats = &mut app.router.char_select.slots;
    seats[2] = seats[0];
    seats[4] = seats[1];
    seats[1].joined = false;
    app.enter_battle_from_loading(false);
    // The players face each other, and the computer is as far back as the first one.
    let depth = app.world.bg_zmin;
    for (slot, x, z) in [(0, 250, depth), (2, 450, depth + 40), (14, 580, depth)] {
        let fighter = &mut app.world.pool.slots[slot];
        fighter.facing = u8::from(slot > 0);
        (fighter.x, fighter.x_position) = (x, f64::from(x));
        (fighter.z, fighter.z_position) = (z, f64::from(z));
    }
    app
}

/// The labels that tell players apart: name tags in the arena, then rows of the score board.
fn player_labels(app: &mut Lf2App) -> Vec<String> {
    app.world.round_counter = 150;
    app.render();
    let texts = app.renderer.commands().iter().filter_map(|c| match c {
        RenderCommand::DrawText { text, .. } => Some(text),
        _ => None,
    });
    let is_label = |text: &&String| {
        let number = text.strip_suffix('P').or_else(|| text.strip_prefix('P'));
        *text == "Com" || number.is_some_and(|n| n.parse::<u32>().is_ok())
    };
    texts.filter(is_label).cloned().collect()
}

/// The panels at the top of the screen that show a fighter, counted from the left in two rows.
fn used_panels(app: &mut Lf2App) -> Vec<i32> {
    app.render();
    let bars = app.renderer.commands().iter().filter_map(|c| match *c {
        RenderCommand::FillRect { x, y, w, h, .. } if (w, h) == (0x7c, 10) => Some((x, y)),
        _ => None,
    });
    let mut panels: Vec<i32> = bars.map(|(x, y)| x / 198 + y / 54 * 4).collect();
    // Every fighter has several bars, all in the same panel.
    panels.dedup();
    panels
}

/// The labels in `humanPlayers`, the only list in the state JSON whose entries have a label.
fn players_in_state(app: &Lf2App) -> Vec<String> {
    let json = app.build_state_json();
    let after_key = json.split("\"label\":\"").skip(1);
    after_key
        .map(|rest| rest.split('"').next().unwrap().to_owned())
        .collect()
}

#[test]
fn every_human_is_labelled_with_the_number_of_the_seat() {
    for (mask, tags, rows) in [
        (
            0xFF,
            ["1P", "2P", "3P", "4P", "5P", "6P", "7P", "8P"].as_slice(),
            ["P1", "P2", "P3", "P4", "P5", "P6", "P7", "P8"].as_slice(),
        ),
        (
            0b1010_0101,
            &["1P", "3P", "6P", "8P"],
            &["P1", "P3", "P6", "P8"],
        ),
    ] {
        let mut app = build_app_with_fighters();
        assert!(app.rollback_begin(0, 99, 1, 7, 5, mask));
        let mut labels = player_labels(&mut app);
        let table = labels.split_off(tags.len());
        // Tags are drawn from the back of the arena to the front.
        labels.sort();
        assert_eq!(labels, tags);
        assert_eq!(table, rows);
        assert_eq!(players_in_state(&app), rows);
    }

    let mut local = build_app_with_fighters();
    local.quick_vs(11, 10, 99);
    let mut labels = player_labels(&mut local);
    labels[..2].sort();
    assert_eq!(labels, ["1P", "Com", "P1", "Com"]);
    assert_eq!(players_in_state(&local), ["P1"]);

    local = local_match_with_an_empty_seat();
    // Tags in drawing order: the computer starts as far back as the first player. Sorting them
    // would hide a computer that has traded labels with a human.
    let labels = player_labels(&mut local);
    assert_eq!(labels, ["1P", "Com", "3P", "P1", "P3", "Com"]);
    assert_eq!(players_in_state(&local), ["P1", "P3"]);
}

#[test]
fn every_fighter_uses_the_panel_of_the_seat() {
    let mut app = local_match_with_an_empty_seat();
    assert_eq!(used_panels(&mut app), [0, 2, 4]);
    app.quick_vs(11, 10, 99);
    assert_eq!(used_panels(&mut app), [0, 1]);

    let mut app = build_app_with_fighters();
    assert!(app.rollback_begin(0, 99, 1, 7, 5, 0b1010_0101));
    assert_eq!(used_panels(&mut app), [0, 2, 5, 7]);
}

#[test]
fn the_camera_follows_every_human_and_no_computer() {
    // First step towards the point between the first and the third player, if one of them is far
    // to the right. The computer does not count, so then the camera has nowhere to go.
    for (slot, step) in [(2, 7), (14, 0)] {
        let mut app = local_match_with_an_empty_seat();
        assert_eq!(app.world.camera_x, 0);
        app.world.pool.slots[slot].x_position = 2000.0;
        app.step_one_tick();
        assert_eq!(app.world.camera_x, step, "fighter in slot {slot}");
    }
}

/// Whatever a player did before joining must not show up in the shared match.
#[test]
fn a_rollback_match_starts_the_same_after_a_local_game() {
    let mut fresh = build_app_with_fighters();
    let mut used = build_app_with_fighters();
    used.set_random_seed(7);
    used.unlock_lf2net();
    used.quick_vs(11, 10, 99);
    used.send_vk_down(b'D');
    for _ in 0..200 {
        used.step_one_tick();
    }
    used.world.pool.slots[6].click_attack = true;
    let unlocked = used.world.cheat_herofighter;
    assert!(unlocked);

    for (seat, app) in [&mut fresh, &mut used].into_iter().enumerate() {
        assert!(app.rollback_begin(0, 99, 1, 0xF00D, seat as i32, 0b11));
    }
    let start = |app: &Lf2App| app.rollback.as_ref().unwrap().session.sim.world.clone();
    assert_eq!(start(&used).pool, start(&fresh).pool);
    assert_eq!(start(&used).state_hash64(), start(&fresh).state_hash64());

    used.rollback_end();
    assert_eq!(used.world.cheat_herofighter, unlocked);
}

#[test]
fn subtick_interpolation_and_rollback_smoothing_preserve_integer_simulation() {
    let mut app = build_app_with_fighters();
    app.quick_vs(11, 10, 99);
    app.set_subtick_interpolation(true);

    // Move fighter slot 0 by +10 px in one tick
    app.visual_interp
        .capture_prev(app.db.as_ref().unwrap(), &app.world);
    let sim_x_before = app.world.pool.slots[0].x;
    app.world.pool.slots[0].x += 10;
    app.world.pool.slots[0].x_position += 10.0;
    let sim_hash_before = app.world.state_hash64();

    // At 120 Hz sub-tick alpha = 0.5, visual x is halfway (+5 px) while simulation x stays exact (+10)!
    let ov_half = app
        .visual_interp
        .build_overrides(app.db.as_ref().unwrap(), &app.world, 0.5);
    let vis0 = ov_half.iter().find(|&&(s, _, _, _)| s == 0).unwrap();
    assert_eq!(vis0.1, sim_x_before + 5);
    assert_eq!(app.world.pool.slots[0].x, sim_x_before + 10);
    assert_eq!(app.world.state_hash64(), sim_hash_before);

    // Simulate a >8px rollback correction (+20 px snap) -> activates 2-frame visual smoothing!
    let mut before_active = [false; 400];
    let mut before_pos = [(0i32, 0i32); 400];
    before_active[0] = true;
    before_pos[0] = (sim_x_before + 30, 0);
    app.visual_interp
        .on_rollback_correction(&before_active, &before_pos, &app.world);
    assert_eq!(app.visual_interp.smoothing_frames_remaining(0), 2);
    app.visual_interp.step_render_smoothing();
    assert_eq!(app.visual_interp.smoothing_frames_remaining(0), 1);
    app.visual_interp.step_render_smoothing();
    assert_eq!(app.visual_interp.smoothing_frames_remaining(0), 0);
}

/// Each side alone says whether its display shows the movement between the ticks of a match.
#[test]
fn a_rollback_match_is_drawn_between_ticks_only_for_players_who_want_it() {
    /// Pictures of half a second of a 120 Hz display, in which nothing comes from the other side.
    fn pictures(app: &mut Lf2App) -> (u32, u32) {
        app.tick_with_dt_ms(0.0);
        let (serial, tick) = (app.frame_serial(), app.frame_counter);
        for _ in 0..60 {
            app.tick_with_dt_ms(1000.0 / 120.0);
        }
        (app.frame_serial() - serial, app.frame_counter - tick)
    }
    fn says(app: &Lf2App) -> bool {
        let stats: serde_json::Value = serde_json::from_str(&app.rollback_stats_json()).unwrap();
        stats["subtickInterp"].as_bool().unwrap()
    }

    for wanted in [false, true] {
        let mut app = build_app_with_fighters();
        app.set_subtick_interpolation(wanted);
        assert!(app.rollback_begin(0, 99, 1, 0xCAFE_BABE, 0, 0b11));
        let (drawn, ticks) = pictures(&mut app);
        assert!((14..=16).contains(&ticks), "{ticks}");
        assert_eq!(drawn, if wanted { 60 } else { ticks });
        assert_eq!(says(&app), wanted);
        // The places are remembered either way, because corrections are softened with them.
        assert!(app.visual_interp.enabled);

        // The player can change it during the match, and it stays like that afterwards.
        app.set_subtick_interpolation(!wanted);
        let (drawn, ticks) = pictures(&mut app);
        assert_eq!(drawn, if wanted { ticks } else { 60 });
        assert!(app.visual_interp.enabled);
        app.rollback_end();
        assert_eq!(says(&app), !wanted);
        assert_eq!(app.visual_interp.enabled, !wanted);
    }
}
