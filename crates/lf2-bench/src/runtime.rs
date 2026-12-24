//! Per-tick cases outside the renderer: audio mixing, simulation, Lua and rollback packets.

use crate::Case;
use lf2_app::Lf2App;
use lf2_audio::{AudioMixer, ResampledStereo};
use lf2_lua::{LuaSandbox, SandboxConfig};
use lf2_net::{InputDatagram, MAX_ROLLBACK_FRAMES};
use std::hint::black_box;

/// Frames per block of the WebAudio path.
const MIX_FRAMES: usize = 512;

pub fn cases() -> Vec<Case> {
    vec![mix_case(), lua_case(), datagram_case()]
}

fn mix_case() -> Case {
    let mut mixer = AudioMixer::new();
    for id in 0..8u32 {
        let stereo_i16 = (0..8_192i32)
            .map(|i| ((i * (31 + id as i32)) % 9_000 - 4_500) as i16)
            .collect();
        let sample = ResampledStereo {
            src_sample_rate: 44_100,
            src_channels: 2,
            src_bits: 16,
            stereo_i16,
        };
        mixer.insert_sample(id, sample);
        mixer.play_sound(id, true, 100, 80, 60);
    }
    let mut out = vec![0.0f32; MIX_FRAMES * 2];
    Case::new("audio/mix-8-voices", move || {
        mixer.mix_f32(black_box(&mut out));
    })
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
    Case::new(format!("sim/{}/tick", app.edition.as_str()), move || {
        if ticks == 256 {
            app.world.clone_from(&start);
            ticks = 0;
        }
        app.step_one_tick();
        ticks += 1;
    })
}
