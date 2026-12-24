//! Host interface connecting the pure-Rust LF2 engine (`lf2-app`) to the 64-bit desktop shell.

use std::path::PathBuf;

use bytemuck::{Pod, Zeroable};
use lf2_core::constants::{Edition, TICK_STEP_BATTLE_MS, WINDOW_HEIGHT, WINDOW_WIDTH};

use crate::sfx::SfxSender;

/// Logical framebuffer width (`794 px`).
pub const FB_WIDTH: u32 = WINDOW_WIDTH as u32;
/// Logical framebuffer height (`550 px`).
pub const FB_HEIGHT: u32 = WINDOW_HEIGHT as u32;
/// Total RGBA8888 framebuffer byte count (`794 * 550 * 4 = 1,746,800`).
pub const FB_BYTE_LEN: usize = (FB_WIDTH as usize) * (FB_HEIGHT as usize) * 4;
/// Standard GPU `Texture2DArray` atlas layer dimension (`2048 x 2048`).
pub const ATLAS_LAYER_SIZE: u32 = 2048;

/// 32-byte instanced sprite quad record shared between `lf2-render`, WebGL2, and `wgpu`.
#[repr(C)]
#[derive(Copy, Clone, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct GpuQuadInstance {
    /// Destination rectangle in `794x550` logical screen space: `[x, y, w, h]`.
    pub dst: [f32; 4],
    /// Source texel rectangle in `2048x2048` atlas layer: `[u, v, w, h]`.
    pub uv: [u16; 4],
    /// Layer index inside the `texture_2d_array<f32>` atlas.
    pub layer: u16,
    /// Bit 0 (`1`): horizontal flip (`FACING_LEFT`).
    pub flags: u16,
    /// Multiplicative RGBA8 tint (default opaque white `[255, 255, 255, 255]`).
    pub tint: [u8; 4],
}

const _: () = assert!(std::mem::size_of::<GpuQuadInstance>() == 32);

/// Optional GPU `Texture2DArray` upload payload when running in instanced GPU atlas mode.
#[derive(Copy, Clone, Debug)]
pub struct GpuAtlasFrame<'a> {
    /// Width and height of each square atlas layer (typically `2048`).
    pub layer_size: u32,
    /// Monotonically increasing revision; when changed, layers are re-uploaded to GPU.
    pub atlas_revision: u64,
    /// RGBA8 pixel slices, one per `2048x2048` layer.
    pub layers: &'a [&'a [u8]],
    /// Ordered back-to-front instanced quad stream for single-draw-call rendering.
    pub quads: &'a [GpuQuadInstance],
}

/// Host-side BGM playback command emitted by the engine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BgmCommand {
    /// Play a track path (e.g. `bgm/main.wma` or `bgm/vanilla/main.mp3`), volume `0..=100`, loop flag.
    Play {
        path: String,
        volume: u8,
        looping: bool,
    },
    /// Stop current BGM playback and reset cursor.
    Stop,
    /// Pause or resume current BGM track.
    Pause(bool),
    /// Adjust BGM volume (`0..=100`).
    SetVolume(u8),
}

/// Core trait implemented by `lf2-app` (and [`DemoHost`]) to drive the 64-bit desktop host.
pub trait DesktopEngineHost: 'static {
    /// Receive a Win32-compatible virtual key transition (`0..=255`).
    fn on_key(&mut self, vk: u8, down: bool);

    /// Receive logical mouse coordinates in `0..794 x 0..550` and DOM-style button bitmask
    /// (`1 = left`, `2 = right`, `4 = middle`).
    fn on_mouse(&mut self, x: i32, y: i32, buttons: u32);

    /// Advance the clock by `dt_ms` milliseconds: run the logic ticks that became due (possibly
    /// none) and redraw if the picture changed. Return `false` to request a clean exit.
    fn tick(&mut self, dt_ms: f64) -> bool;

    /// Milliseconds the event loop may sleep before the next logic tick is due.
    fn ms_until_next_step(&self) -> f64;

    /// Identifies the current picture. Changes whenever [`Self::tick`] draws a new one, so equal
    /// values mean there is nothing to upload. Compare for equality only.
    fn frame_serial(&self) -> u32;

    /// Whether [`Self::tick`] would draw a new picture before the next logic tick, because of
    /// input or because movement is interpolated between ticks.
    fn wants_frame(&self) -> bool {
        false
    }

    /// Return the current `794 x 550` RGBA8888 software framebuffer (`1,746,800` bytes).
    fn rgba_framebuffer(&self) -> &[u8];

    /// Optional GPU `Texture2DArray` instanced quad frame. Returning `Some` activates the
    /// 1-draw-call WGSL atlas pipeline instead of the software framebuffer upload path.
    fn gpu_atlas_frame(&self) -> Option<GpuAtlasFrame<'_>> {
        None
    }

    /// Mix `out_stereo_f32.len() / 2` stereo frames into `out_stereo_f32` (interleaved L, R).
    fn mix_audio(&mut self, out_stereo_f32: &mut [f32]);

    /// Sends pending sound-effect commands to the mixer in the audio callback. Hosts that return
    /// false are mixed on the event loop through [`Self::mix_audio`] instead.
    fn stream_sfx(&mut self, _sfx: &mut SfxSender) -> bool {
        false
    }

    /// Drain the next pending BGM command, if any.
    fn take_bgm_command(&mut self) -> Option<BgmCommand>;

    /// Handle hot-reloaded asset or Lua script paths reported by `notify` at a tick boundary.
    fn on_files_changed(&mut self, paths: &[PathBuf]);

    /// Optional window title override.
    fn window_title(&self) -> &str {
        "LF2 · Pure Rust 64-Bit"
    }
}

const DEMO_STEP_MS: f64 = TICK_STEP_BATTLE_MS as f64;

/// Built-in standalone test/demo host allowing `lf2-desktop --headless --frames 30` and windowed
/// smoke runs immediately before Wave-3 `lf2-app` integration.
pub struct DemoHost {
    edition: Edition,
    title: String,
    frame_count: u64,
    accumulator_ms: f64,
    framebuffer: Vec<u8>,
    last_vk: u8,
    keys_down: [bool; 256],
    mouse_x: i32,
    mouse_y: i32,
    mouse_buttons: u32,
    audio_phase: f32,
    pending_bgm: Option<BgmCommand>,
    reloaded_paths: Vec<PathBuf>,
}

impl DemoHost {
    pub fn new(edition: Edition) -> Self {
        let mut host = Self {
            edition,
            title: format!("LF2 · Pure Rust 64-Bit ({})", edition.as_str()),
            frame_count: 0,
            accumulator_ms: 0.0,
            framebuffer: vec![0u8; FB_BYTE_LEN],
            last_vk: 0,
            keys_down: [false; 256],
            mouse_x: (FB_WIDTH / 2) as i32,
            mouse_y: (FB_HEIGHT / 2) as i32,
            mouse_buttons: 0,
            audio_phase: 0.0,
            pending_bgm: None,
            reloaded_paths: Vec::new(),
        };
        host.render_pattern();
        host
    }

    pub fn edition(&self) -> Edition {
        self.edition
    }

    pub fn frame_count(&self) -> u64 {
        self.frame_count
    }

    pub fn reloaded_paths(&self) -> &[PathBuf] {
        &self.reloaded_paths
    }

    pub fn queue_bgm(&mut self, cmd: BgmCommand) {
        self.pending_bgm = Some(cmd);
    }

    fn render_pattern(&mut self) {
        let t = (self.frame_count & 0xFF) as u8;
        let w = FB_WIDTH as usize;
        let h = FB_HEIGHT as usize;
        let mx = self.mouse_x.clamp(0, (FB_WIDTH - 1) as i32) as usize;
        let my = self.mouse_y.clamp(0, (FB_HEIGHT - 1) as i32) as usize;
        let accent = if self.keys_down.iter().any(|&k| k) || self.mouse_buttons != 0 {
            240u8
        } else {
            96u8
        };

        for y in 0..h {
            let row = y * w * 4;
            let gy = ((y * 180) / h) as u8;
            for x in 0..w {
                let off = row + x * 4;
                let gx = ((x * 200) / w) as u8;
                let near_cursor = x.abs_diff(mx) <= 8 && y.abs_diff(my) <= 8;
                if near_cursor {
                    self.framebuffer[off] = 255;
                    self.framebuffer[off + 1] = 206;
                    self.framebuffer[off + 2] = 109;
                    self.framebuffer[off + 3] = 255;
                } else {
                    self.framebuffer[off] = gx.wrapping_add(t) >> 1;
                    self.framebuffer[off + 1] = gy.wrapping_add(accent >> 2);
                    self.framebuffer[off + 2] = 48u8.saturating_add((gx ^ gy) >> 1);
                    self.framebuffer[off + 3] = 255;
                }
            }
        }
    }
}

impl DesktopEngineHost for DemoHost {
    fn on_key(&mut self, vk: u8, down: bool) {
        self.keys_down[vk as usize] = down;
        if down {
            self.last_vk = vk;
        }
    }

    fn on_mouse(&mut self, x: i32, y: i32, buttons: u32) {
        self.mouse_x = x.clamp(0, (FB_WIDTH - 1) as i32);
        self.mouse_y = y.clamp(0, (FB_HEIGHT - 1) as i32);
        self.mouse_buttons = buttons;
    }

    fn tick(&mut self, dt_ms: f64) -> bool {
        self.accumulator_ms += dt_ms.max(0.0);
        let steps = (self.accumulator_ms / DEMO_STEP_MS).floor();
        if steps >= 1.0 {
            self.accumulator_ms -= steps * DEMO_STEP_MS;
            self.frame_count += steps as u64;
            self.render_pattern();
        }
        true
    }

    fn ms_until_next_step(&self) -> f64 {
        (DEMO_STEP_MS - self.accumulator_ms).max(0.0)
    }

    fn frame_serial(&self) -> u32 {
        self.frame_count as u32
    }

    fn rgba_framebuffer(&self) -> &[u8] {
        &self.framebuffer
    }

    fn mix_audio(&mut self, out_stereo_f32: &mut [f32]) {
        // Silent idle unless a key or mouse button is held (gentle 440 Hz diagnostic tone).
        let active = self.keys_down.iter().any(|&k| k) || self.mouse_buttons != 0;
        if !active {
            out_stereo_f32.fill(0.0);
            return;
        }
        let step = 440.0 * std::f32::consts::TAU / 44_100.0;
        for frame in out_stereo_f32.chunks_exact_mut(2) {
            let s = self.audio_phase.sin() * 0.08;
            self.audio_phase = (self.audio_phase + step) % std::f32::consts::TAU;
            frame[0] = s;
            frame[1] = s;
        }
    }

    fn take_bgm_command(&mut self) -> Option<BgmCommand> {
        self.pending_bgm.take()
    }

    fn on_files_changed(&mut self, paths: &[PathBuf]) {
        self.reloaded_paths.extend(paths.iter().cloned());
    }

    fn window_title(&self) -> &str {
        &self.title
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quad_instance_is_32_bytes_pod() {
        let q = GpuQuadInstance {
            dst: [10.0, 20.0, 80.0, 80.0],
            uv: [0, 0, 79, 79],
            layer: 1,
            flags: 1,
            tint: [255, 255, 255, 255],
        };
        let bytes = bytemuck::bytes_of(&q);
        assert_eq!(bytes.len(), 32);
        let roundtrip: &GpuQuadInstance = bytemuck::from_bytes(bytes);
        assert_eq!(*roundtrip, q);
    }

    #[test]
    fn demo_host_ticks_and_mixes_cleanly() {
        let mut host = DemoHost::new(Edition::Vanilla);
        assert_eq!(host.rgba_framebuffer().len(), FB_BYTE_LEN);
        assert!(host.tick(33.0));
        assert_eq!(host.frame_count(), 1);
        assert!(host.tick(10.0), "less than one step draws nothing new");
        assert_eq!((host.frame_count(), host.frame_serial()), (1, 1));
        assert!((host.ms_until_next_step() - 23.0).abs() < 1e-9);
        let mut buf = [1.0f32; 256];
        host.mix_audio(&mut buf);
        assert!(buf.iter().all(|&s| s == 0.0));
        host.on_key(0x41, true);
        host.mix_audio(&mut buf);
        assert!(buf.iter().any(|&s| s.abs() > 0.001));
    }
}
