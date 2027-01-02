//! Host interface connecting the pure-Rust LF2 engine (`lf2-app`) to the 64-bit desktop shell.

use std::path::PathBuf;

use lf2_app::{Lf2App, TouchPhase};
use lf2_core::constants::{Edition, WINDOW_HEIGHT, WINDOW_WIDTH};

use crate::gamepads::PadEvent;
use crate::overlay::Shape;
use crate::scaler::PictureRect;
use crate::sfx::SfxSender;

/// Logical framebuffer width (`794 px`).
pub const FB_WIDTH: u32 = WINDOW_WIDTH as u32;
/// Logical framebuffer height (`550 px`).
pub const FB_HEIGHT: u32 = WINDOW_HEIGHT as u32;
/// Total RGBA8888 framebuffer byte count (`794 * 550 * 4 = 1,746,800`).
pub const FB_BYTE_LEN: usize = (FB_WIDTH as usize) * (FB_HEIGHT as usize) * 4;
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
    /// The tracks of this edition are meant from now on.
    Edition(Edition),
}

/// A window, and the part of it that nothing else covers: a phone can have a camera in its screen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WindowArea {
    /// The pixels of the whole window.
    pub size: (u32, u32),
    /// The part that can be used, in pixels.
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    /// How many pixels are as long as one on an old screen.
    pub scale: f32,
}

impl WindowArea {
    /// A window that can be used up to its edges.
    pub fn whole((width, height): (u32, u32), scale: f64) -> Self {
        let scale = scale as f32;
        Self {
            size: (width, height),
            x: 0.0,
            y: 0.0,
            w: width as f32,
            h: height as f32,
            scale: if scale.is_finite() {
                scale.clamp(0.25, 16.0)
            } else {
                1.0
            },
        }
    }
}

impl Default for WindowArea {
    /// There is no window yet.
    fn default() -> Self {
        Self::whole((0, 0), 1.0)
    }
}

/// What the desktop shell runs: the game, or [`crate::notice::NoticeHost`].
pub trait DesktopEngineHost: 'static {
    /// Receive a Win32-compatible virtual key transition (`0..=255`).
    fn on_key(&mut self, vk: u8, down: bool);

    /// Something happened to a gamepad.
    fn on_pad(&mut self, _event: PadEvent) {}

    /// The window no longer gets the keys. Those that were down have been let go of.
    fn on_focus_lost(&mut self) {}

    /// Whether the keys of a paste mean one right now. Otherwise they are keys of the game.
    fn takes_text(&self) -> bool {
        false
    }

    /// Receive the text of the clipboard, when the player pastes it.
    fn on_paste(&mut self, _text: &str) {}

    /// Receive logical mouse coordinates in `0..794 x 0..550` and DOM-style button bitmask
    /// (`1 = left`, `2 = right`, `4 = middle`).
    fn on_mouse(&mut self, x: i32, y: i32, buttons: u32);

    /// The window has this size from now on.
    fn on_window(&mut self, _area: WindowArea) {}

    /// Something happens to a finger on a touch screen, at a pixel of the window.
    fn on_finger(&mut self, _finger: u64, _phase: TouchPhase, _x: f32, _y: f32) {}

    /// Where the picture goes in the window, if that is not simply the middle.
    fn picture_rect(&self) -> Option<PictureRect> {
        None
    }

    /// What is drawn over the window after the picture. [`Self::wants_frame`] says when it changes.
    fn overlay(&mut self) -> &[Shape] {
        &[]
    }

    /// Advance the clock by `dt_ms` milliseconds: run the logic ticks that became due (possibly
    /// none) and redraw if the picture changed. Return `false` to request a clean exit.
    fn tick(&mut self, dt_ms: f64) -> bool;

    /// Whether the game asked to enter or leave fullscreen since the last call.
    fn take_fullscreen_toggle(&mut self) -> bool {
        false
    }

    /// Milliseconds the event loop may sleep before the next logic tick is due.
    fn ms_until_next_step(&self) -> f64;

    /// Whether a run without a window has to keep to the clock, because it talks to others.
    /// Otherwise it runs its ticks as fast as it can, and is the same every time.
    fn runs_in_real_time(&self) -> bool {
        false
    }

    /// Whether others play with this game right now, so that theirs stop when it is late.
    fn others_wait(&self) -> bool {
        false
    }

    /// Why the run did not do what it was started for, once that is clear. A run without a window
    /// ends with it as its error.
    fn failure(&self) -> Option<String> {
        None
    }

    /// Identifies the current picture. Changes whenever [`Self::tick`] draws a new one, so equal
    /// values mean there is nothing to upload. Compare for equality only.
    fn frame_serial(&self) -> u32;

    /// Whether [`Self::tick`] would draw a new picture before the next logic tick, because of
    /// input or because movement is interpolated between ticks. Or [`Self::overlay`] is not what it
    /// was.
    fn wants_frame(&self) -> bool {
        false
    }

    /// Return the current `794 x 550` RGBA8888 picture (`1,746,800` bytes), drawn by the CPU.
    fn rgba_framebuffer(&mut self) -> &[u8];

    /// The game itself, if there is one. A GPU can draw its pictures, see `lf2_app::gpu`.
    fn game(&mut self) -> Option<&mut Lf2App> {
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

    /// What is played right now, if that is not what the program was started for.
    fn edition(&self) -> Option<Edition> {
        None
    }

    /// Optional window title override.
    fn window_title(&self) -> &str {
        "LF2 · Pure Rust 64-Bit"
    }
}

#[cfg(test)]
const DEMO_STEP_MS: f64 = lf2_core::constants::TICK_STEP_BATTLE_MS as f64;

/// Stands in for the game in tests: draws a moving pattern and hums while a key is held.
#[cfg(test)]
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

#[cfg(test)]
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

#[cfg(test)]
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

    fn rgba_framebuffer(&mut self) -> &[u8] {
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
