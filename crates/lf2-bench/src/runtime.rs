//! Per-tick cases outside the renderer: audio mixing, simulation, Lua and rollback packets.

use crate::Case;
use lf2_app::Lf2App;
use lf2_audio::{build_pcm_wav, AudioMixer};
use lf2_gameplay::WorldRollbackSim;
use lf2_lua::{LuaSandbox, SandboxConfig};
use lf2_net::{
    AudioRollbackTracker, InputDatagram, RollbackSim, SnapshotRing, MAX_PLAYERS,
    MAX_ROLLBACK_FRAMES, SNAPSHOT_RING_LEN,
};
use std::hint::black_box;
use std::sync::Arc;

/// Frames an AudioWorklet asks for at a time. At 44.1 kHz it has 2,902 us to produce them.
const QUANTUM_FRAMES: usize = 128;

pub fn cases() -> Vec<Case> {
    let mut cases: Vec<Case> = [(8_000, 1, 8), (22_050, 1, 16), (44_100, 2, 16)]
        .into_iter()
        .map(|(rate, channels, bits)| full_mixer_case(rate, channels, bits))
        .collect();
    cases.extend([lua_case(), datagram_case()]);
    cases
}

/// One quantum with a sound on every channel. The formats are the commonest of the real files:
/// Kate music and speech, most effects, and the sounds that need no conversion.
fn full_mixer_case(rate: u32, channels: u16, bits: u16) -> Case {
    let mut mixer = AudioMixer::new();
    let count = rate * u32::from(channels) / 2;
    for id in 0..lf2_audio::MAX_CHANNELS as u32 {
        let pcm: Vec<u8> = (0..count)
            .map(|i| i * (31 + id) % 9_000)
            .flat_map(|v| {
                let value = v as i32 - 4_500;
                match bits {
                    8 => vec![(value / 256 + 128) as u8],
                    _ => (value as i16).to_le_bytes().to_vec(),
                }
            })
            .collect();
        let wav = build_pcm_wav(channels, rate, bits, 16, &pcm, &[]);
        mixer.load_sound_from_memory(id, &wav).expect("wav");
        mixer.play_sound(id, true, 100, 80, 60);
    }
    assert_eq!(mixer.active_channel_count(), lf2_audio::MAX_CHANNELS as u32);
    let mut out = [0.0f32; QUANTUM_FRAMES * 2];
    Case::new(
        format!("audio/mix-64-voices/{rate}x{channels}/{bits}bit"),
        move || mixer.mix_f32(black_box(&mut out)),
    )
}

fn lua_case() -> Case {
    let mut sandbox = LuaSandbox::new(SandboxConfig::default());
    let source = "local s = 0; for i = 1, 200 do s = s + (i * 7) % 13 end; return s";
    Case::new("lua/200-iterations", move || {
        black_box(sandbox.eval_sandboxed("bench", black_box(source))).expect("script runs");
    })
}

fn datagram_case() -> Case {
    let mut packet = InputDatagram {
        magic_ver: InputDatagram::MAGIC_VER,
        flags: 0,
        seq: 0,
        current_tick: 0,
        ack_tick: 0,
        inputs: [0x0102_0304; MAX_ROLLBACK_FRAMES],
        state_hash32: 0,
    };
    Case::new("net/1000-datagrams", move || {
        for _ in 0..1000 {
            packet.current_tick += 1;
            packet = InputDatagram::decode(black_box(&packet.to_bytes())).expect("valid packet");
        }
    })
}

/// Simulation only: advances the match `app` is in, restarting it from a snapshot every 256 ticks.
pub fn edition_tick_case(mut app: Lf2App) -> Case {
    assert!(app.in_battle());
    let start = app.world.clone();
    let mut ticks = 0;
    Case::new(format!("sim/{}/tick", app.edition().as_str()), move || {
        if ticks == 256 {
            app.world.clone_from(&start);
            ticks = 0;
        }
        app.step_one_tick();
        ticks += 1;
    })
}

/// Ticks fought before the rollback cases start, so that slots have been used and freed again.
const ROLLBACK_WARMUP: u32 = 600;

/// Buttons held by every human at `tick`. Any fixed pattern will do.
fn rollback_inputs(tick: u32) -> [u8; MAX_PLAYERS] {
    [(tick * 37) as u8 & 0xFE; MAX_PLAYERS]
}

/// The parts of a rollback, and the whole of the deepest one, in the match `app` is in.
pub fn edition_rollback_cases(app: &Lf2App) -> Vec<Case> {
    assert!(app.in_battle());
    let db = Arc::new(app.db.clone().expect("a match has data"));
    let mut fought = WorldRollbackSim::new(app.world.clone(), Arc::clone(&db));
    let mut audio = AudioRollbackTracker::new();
    for _ in 0..ROLLBACK_WARMUP {
        let tick = fought.tick() + 1;
        fought.step(&rollback_inputs(tick), tick, &mut audio);
    }
    let world = fought.world;
    let sim = move || WorldRollbackSim::new(world.clone(), Arc::clone(&db));
    let name = |case: &str| format!("rollback/{}/{case}", app.edition().as_str());

    // A session cycles through a ring of snapshots, so the next buffer is rarely still cached.
    let snapshots = |sim: &WorldRollbackSim| -> Vec<_> {
        (0..SNAPSHOT_RING_LEN)
            .map(|_| {
                let mut snapshot = sim.alloc_snapshot();
                sim.capture_snapshot(&mut snapshot);
                snapshot
            })
            .collect()
    };
    let saved = sim();
    let mut buffers = snapshots(&saved);
    let mut restored = sim();
    let sources = snapshots(&restored);
    let hashed = sim();
    vec![
        Case::new(name("save"), move || {
            buffers.rotate_left(1);
            saved.capture_snapshot(black_box(&mut buffers[0]));
        }),
        Case::new(name("restore"), {
            let mut next = 0;
            move || {
                next = (next + 1) % sources.len();
                restored.restore_snapshot(black_box(&sources[next]));
            }
        }),
        Case::new(name("hash"), move || {
            black_box(black_box(&hashed).state_hash64());
        }),
        deepest_rollback_case(name("8-frames"), sim()),
    ]
}

/// What a session does when the oldest input it still accepts turns out to be mispredicted.
fn deepest_rollback_case(name: String, mut sim: WorldRollbackSim) -> Case {
    let mut audio = AudioRollbackTracker::new();
    let mut ring = SnapshotRing::new_for(&sim);
    ring.save(&sim);
    let base = sim.tick();
    let live = base + MAX_ROLLBACK_FRAMES as u32;
    Case::new(name, move || {
        assert!(ring.restore(base, &mut sim));
        audio.begin_rollback(base + 1);
        for tick in base + 1..=live {
            sim.step(&rollback_inputs(tick), live, &mut audio);
            black_box(ring.save(&sim));
        }
        audio.finish_rollback(live);
        sim.emitted_audio.clear();
        black_box(sim.take_confirmed_events(live));
    })
}
