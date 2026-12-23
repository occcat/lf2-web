//! Desktop event loop & headless verification runner bridging `winit`, `wgpu`, `cpal`, and `notify`.

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use lf2_core::constants::{MAX_ACCUMULATOR_LAG_MS, TICK_STEP_BATTLE_MS};
use lf2_core::hash::fnv1a64;
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{ElementState, MouseButton, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::KeyCode;
use winit::window::{Fullscreen, Window, WindowId};

use crate::audio::{DesktopAudio, SharedAudioState, TARGET_AUDIO_BUFFER_FRAMES};
use crate::bgm::BgmPlayer;
use crate::cli::CliConfig;
use crate::gpu::DesktopGpu;
use crate::host::{DesktopEngineHost, FB_BYTE_LEN, FB_HEIGHT, FB_WIDTH};
use crate::input::{map_cursor_to_logical, physical_key_to_vk};
use crate::watcher::HotReloadWatcher;

/// Summary produced by headless / `--test --frames N` execution.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HeadlessSummary {
    pub frames_run: u64,
    pub fb_bytes: usize,
    pub fb_hash_hex: String,
    pub audio_frames_mixed: usize,
    pub watcher_active: bool,
}

/// Run the desktop host either in headless smoke mode (`--headless` / `--test`) or in full
/// windowed GPU + audio mode.
pub fn run_with_host<H: DesktopEngineHost>(cfg: CliConfig, host: H) -> Result<(), String> {
    if cfg.headless {
        let summary = run_headless(&cfg, host)?;
        println!(
            "{{\"mode\":\"headless\",\"edition\":\"{}\",\"frames\":{},\"fbBytes\":{},\"fbHash\":\"{}\",\"audioFramesMixed\":{},\"watcherActive\":{}}}",
            cfg.edition.as_str(),
            summary.frames_run,
            summary.fb_bytes,
            summary.fb_hash_hex,
            summary.audio_frames_mixed,
            summary.watcher_active
        );
        return Ok(());
    }

    let bgm = BgmPlayer::new(cfg.assets_dir.clone(), cfg.edition, 44_100);
    let shared = Arc::new(Mutex::new(SharedAudioState::new(host, bgm)));
    let watcher = HotReloadWatcher::start(&cfg.assets_dir);
    let audio = DesktopAudio::start(Arc::clone(&shared), cfg.no_audio);

    let event_loop = EventLoop::new().map_err(|e| format!("winit EventLoop::new failed: {e}"))?;
    event_loop.set_control_flow(ControlFlow::Poll);

    let mut app = DesktopApp {
        cfg,
        shared,
        watcher,
        _audio: audio,
        window: None,
        gpu: None,
        gpu_error: None,
        last_instant: Instant::now(),
        accumulator_ms: 0.0,
        rendered_frames: 0,
        held_vks: BTreeSet::new(),
        alt_down: false,
        mouse_buttons: 0,
        last_cursor_phys: (0.0, 0.0),
    };

    event_loop
        .run_app(&mut app)
        .map_err(|e| format!("winit run_app failed: {e}"))?;

    if let Some(err) = app.gpu_error {
        return Err(err);
    }
    Ok(())
}

/// Deterministic headless runner exercising tick stepping, framebuffer generation, 128-frame
/// stereo audio mixing, BGM commands, and hot-reload polling without opening an OS window.
pub fn run_headless<H: DesktopEngineHost>(
    cfg: &CliConfig,
    host: H,
) -> Result<HeadlessSummary, String> {
    let target_frames = cfg.max_frames.unwrap_or(30);
    let bgm = BgmPlayer::new(cfg.assets_dir.clone(), cfg.edition, 44_100);
    let mut state = SharedAudioState::new(host, bgm);
    let watcher = HotReloadWatcher::start(&cfg.assets_dir);

    let mut frames_run = 0u64;
    let mut audio_buf = vec![0.0f32; TARGET_AUDIO_BUFFER_FRAMES as usize * 2];
    let mut audio_frames_mixed = 0usize;

    for _ in 0..target_frames {
        let changed = watcher.drain_changes();
        if !changed.is_empty() {
            state.host.on_files_changed(&changed);
        }
        let keep_going = state.host.tick(TICK_STEP_BATTLE_MS as f64);
        frames_run += 1;
        while let Some(cmd) = state.host.take_bgm_command() {
            state.apply_bgm_command(cmd);
        }
        state.render_stereo_f32(&mut audio_buf);
        audio_frames_mixed += TARGET_AUDIO_BUFFER_FRAMES as usize;
        if !keep_going {
            break;
        }
    }

    let fb = state.host.rgba_framebuffer();
    if fb.len() < FB_BYTE_LEN {
        return Err(format!(
            "framebuffer too small: got {} bytes, expected >= {FB_BYTE_LEN}",
            fb.len()
        ));
    }
    let fb_hash = fnv1a64(&fb[..FB_BYTE_LEN]);
    Ok(HeadlessSummary {
        frames_run,
        fb_bytes: FB_BYTE_LEN,
        fb_hash_hex: format!("{fb_hash:016x}"),
        audio_frames_mixed,
        watcher_active: watcher.is_active(),
    })
}

struct DesktopApp<H: DesktopEngineHost> {
    cfg: CliConfig,
    shared: Arc<Mutex<SharedAudioState<H>>>,
    watcher: HotReloadWatcher,
    _audio: DesktopAudio,
    window: Option<Arc<Window>>,
    gpu: Option<DesktopGpu>,
    gpu_error: Option<String>,
    last_instant: Instant,
    accumulator_ms: f64,
    rendered_frames: u64,
    held_vks: BTreeSet<u8>,
    alt_down: bool,
    mouse_buttons: u32,
    last_cursor_phys: (f64, f64),
}

impl<H: DesktopEngineHost> DesktopApp<H> {
    fn toggle_fullscreen(&self) {
        let Some(win) = self.window.as_ref() else {
            return;
        };
        if win.fullscreen().is_some() {
            win.set_fullscreen(None);
        } else {
            win.set_fullscreen(Some(Fullscreen::Borderless(None)));
        }
    }

    fn release_all_keys(&mut self) {
        if self.held_vks.is_empty() {
            return;
        }
        if let Ok(mut guard) = self.shared.lock() {
            for vk in self.held_vks.iter().copied() {
                guard.host.on_key(vk, false);
            }
        }
        self.held_vks.clear();
        self.alt_down = false;
    }

    fn step_and_render(&mut self, event_loop: &ActiveEventLoop) {
        let now = Instant::now();
        let dt_ms = (now - self.last_instant)
            .as_secs_f64()
            .mul_add(1000.0, 0.0)
            .min(MAX_ACCUMULATOR_LAG_MS as f64);
        self.last_instant = now;
        self.accumulator_ms += dt_ms;

        let changed = self.watcher.drain_changes();
        let mut should_exit = false;
        let step_ms = TICK_STEP_BATTLE_MS as f64;

        if let Ok(mut guard) = self.shared.lock() {
            if !changed.is_empty() {
                guard.host.on_files_changed(&changed);
            }
            while self.accumulator_ms >= step_ms {
                self.accumulator_ms -= step_ms;
                if !guard.host.tick(step_ms) {
                    should_exit = true;
                    break;
                }
                while let Some(cmd) = guard.host.take_bgm_command() {
                    guard.apply_bgm_command(cmd);
                }
            }
            if !should_exit {
                if let Some(gpu) = self.gpu.as_mut() {
                    let atlas = guard.host.gpu_atlas_frame();
                    let fb = guard.host.rgba_framebuffer();
                    if let Err(err) = gpu.render(fb, atlas) {
                        self.gpu_error = Some(err);
                        should_exit = true;
                    } else {
                        self.rendered_frames += 1;
                    }
                }
            }
        }

        if let Some(limit) = self.cfg.max_frames {
            if self.rendered_frames >= limit {
                should_exit = true;
            }
        }

        if should_exit {
            event_loop.exit();
        } else {
            // Brief yield prevents busy-spinning on non-vsynced surfaces while keeping <1ms response.
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

impl<H: DesktopEngineHost> ApplicationHandler for DesktopApp<H> {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let title = self
            .shared
            .lock()
            .map(|g| g.host.window_title().to_string())
            .unwrap_or_else(|_| "LF2 · Pure Rust 64-Bit".to_string());

        let scale = self.cfg.scale.clamp(1, 4);
        let mut attrs = Window::default_attributes()
            .with_title(title)
            .with_inner_size(LogicalSize::new(FB_WIDTH * scale, FB_HEIGHT * scale))
            .with_min_inner_size(LogicalSize::new(FB_WIDTH / 2, FB_HEIGHT / 2));
        if self.cfg.fullscreen {
            attrs = attrs.with_fullscreen(Some(Fullscreen::Borderless(None)));
        }

        match event_loop.create_window(attrs) {
            Ok(win) => {
                let win = Arc::new(win);
                match DesktopGpu::new(Arc::clone(&win), self.cfg.linear_filter) {
                    Ok(gpu) => {
                        let (adapter, backend) = gpu.adapter_summary();
                        eprintln!(
                            "[lf2-desktop] GPU initialized: {adapter} ({backend}), audio={}",
                            if self._audio.is_silent() {
                                "silent"
                            } else {
                                "cpal-128f"
                            }
                        );
                        self.gpu = Some(gpu);
                        self.window = Some(win);
                        self.last_instant = Instant::now();
                    }
                    Err(err) => {
                        self.gpu_error = Some(err);
                        event_loop.exit();
                    }
                }
            }
            Err(err) => {
                self.gpu_error = Some(format!("create_window failed: {err}"));
                event_loop.exit();
            }
        }
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        _window_id: WindowId,
        event: WindowEvent,
    ) {
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::Focused(false) => self.release_all_keys(),
            WindowEvent::Resized(new_size) => {
                if let Some(gpu) = self.gpu.as_mut() {
                    gpu.resize(new_size.width, new_size.height);
                }
            }
            WindowEvent::KeyboardInput { event, .. } => {
                let down = event.state == ElementState::Pressed;
                if matches!(
                    event.physical_key,
                    winit::keyboard::PhysicalKey::Code(KeyCode::AltLeft | KeyCode::AltRight)
                ) {
                    self.alt_down = down;
                }
                if down && !event.repeat {
                    let is_f11 = event.physical_key == winit::keyboard::PhysicalKey::Code(KeyCode::F11);
                    let is_alt_enter = self.alt_down
                        && matches!(
                            event.physical_key,
                            winit::keyboard::PhysicalKey::Code(KeyCode::Enter | KeyCode::NumpadEnter)
                        );
                    if is_f11 || is_alt_enter {
                        self.toggle_fullscreen();
                        return;
                    }
                }
                if let Some(vk) = physical_key_to_vk(event.physical_key) {
                    let raw = vk.as_u8();
                    if down {
                        self.held_vks.insert(raw);
                    } else {
                        self.held_vks.remove(&raw);
                    }
                    if let Ok(mut guard) = self.shared.lock() {
                        guard.host.on_key(raw, down);
                    }
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                self.last_cursor_phys = (position.x, position.y);
                if let Some(gpu) = self.gpu.as_ref() {
                    let (w, h) = gpu.surface_size();
                    let (lx, ly) = map_cursor_to_logical(position.x, position.y, w, h);
                    if let Ok(mut guard) = self.shared.lock() {
                        guard.host.on_mouse(lx, ly, self.mouse_buttons);
                    }
                }
            }
            WindowEvent::MouseInput { state, button, .. } => {
                let bit = match button {
                    MouseButton::Left => 1u32,
                    MouseButton::Right => 2u32,
                    MouseButton::Middle => 4u32,
                    _ => 0u32,
                };
                if bit != 0 {
                    if state == ElementState::Pressed {
                        self.mouse_buttons |= bit;
                    } else {
                        self.mouse_buttons &= !bit;
                    }
                    if let Some(gpu) = self.gpu.as_ref() {
                        let (w, h) = gpu.surface_size();
                        let (lx, ly) = map_cursor_to_logical(
                            self.last_cursor_phys.0,
                            self.last_cursor_phys.1,
                            w,
                            h,
                        );
                        if let Ok(mut guard) = self.shared.lock() {
                            guard.host.on_mouse(lx, ly, self.mouse_buttons);
                        }
                    }
                }
            }
            WindowEvent::RedrawRequested => {
                self.step_and_render(event_loop);
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, _event_loop: &ActiveEventLoop) {
        if let Some(win) = self.window.as_ref() {
            win.request_redraw();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::DemoHost;
    use lf2_core::constants::{Edition, VirtualKey};

    #[test]
    fn headless_runner_completes_30_frames_deterministically() {
        let cfg = CliConfig::parse_args(["--headless", "--frames", "30", "--no-audio"])
            .expect("valid cli");
        let a = run_headless(&cfg, DemoHost::new(Edition::Vanilla)).expect("run A");
        let b = run_headless(&cfg, DemoHost::new(Edition::Vanilla)).expect("run B");
        assert_eq!(a.frames_run, 30);
        assert_eq!(a.fb_bytes, FB_BYTE_LEN);
        assert_eq!(a.audio_frames_mixed, 30 * TARGET_AUDIO_BUFFER_FRAMES as usize);
        assert_eq!(a.fb_hash_hex, b.fb_hash_hex, "deterministic framebuffer hash");
        assert_eq!(VirtualKey::F11.as_u8(), 0x7A);
    }
}
