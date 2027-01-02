//! Desktop event loop & headless verification runner bridging `winit`, `wgpu`, `cpal`, and `notify`.

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use lf2_core::constants::{MAX_ACCUMULATOR_LAG_MS, TICK_STEP_BATTLE_MS};
use lf2_core::hash::fnv1a64;
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{ElementState, MouseButton, TouchPhase, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::KeyCode;
use winit::window::{Fullscreen, Window, WindowId};

use crate::audio::{
    AudioSink, DesktopAudio, SharedAudioState, TARGET_AUDIO_BUFFER_FRAMES, TARGET_QUEUED_SFX_FRAMES,
};
use crate::bgm::BgmPlayer;
use crate::cli::CliConfig;
use crate::gpu::{AdapterChoice, DesktopGpu};
use crate::host::{DesktopEngineHost, FB_BYTE_LEN, FB_HEIGHT, FB_WIDTH};
use crate::input::{map_cursor_to_logical, physical_key_to_vk};
use crate::on_time::OnTime;
use crate::pacing::{sleep_ms, PresentGate};
use crate::watcher::HotReloadWatcher;

/// Give up after the graphics driver has failed this often.
const MAX_GPU_FAILURES: u32 = 4;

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

    let event_loop = EventLoop::new().map_err(|e| format!("winit EventLoop::new failed: {e}"))?;
    run_in_window(cfg, host, event_loop)
}

/// Like [`run_with_host`] with a window, on an event loop that the caller made.
pub fn run_in_window<H: DesktopEngineHost>(
    cfg: CliConfig,
    host: H,
    event_loop: EventLoop<()>,
) -> Result<(), String> {
    let bgm = BgmPlayer::new(cfg.assets_dir.clone(), cfg.edition, 44_100);
    let audio_sink = Arc::new(Mutex::new(AudioSink::new(bgm)));
    let watcher = HotReloadWatcher::start(&cfg.assets_dir);
    let audio = DesktopAudio::start(Arc::clone(&audio_sink), cfg.no_audio);

    let mut app = DesktopApp {
        cfg,
        host,
        audio_sink,
        sfx_mix_buf: vec![0.0f32; TARGET_QUEUED_SFX_FRAMES * 2],
        watcher,
        _audio: audio,
        window: None,
        title: String::new(),
        gpu: None,
        gpu_failures: 0,
        gpu_error: None,
        gate: PresentGate::default(),
        last_instant: Instant::now(),
        on_time: None,
        drawn_frames: 0,
        held_vks: BTreeSet::new(),
        alt_down: false,
        paste_key_down: false,
        mouse_buttons: 0,
        last_cursor_phys: (0.0, 0.0),
        finger: None,
        times: FrameTimes::default(),
        asleep: false,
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
    // A host that talks to others runs until it is done, unless `--frames` says otherwise.
    let real_time = host.runs_in_real_time();
    let unlimited = if real_time { u64::MAX } else { 30 };
    let target_frames = cfg.max_frames.unwrap_or(unlimited);
    let bgm = BgmPlayer::new(cfg.assets_dir.clone(), cfg.edition, 44_100);
    let mut state = SharedAudioState::new(host, bgm);
    let mut last_tick = Instant::now();
    let watcher = HotReloadWatcher::start(&cfg.assets_dir);

    let mut frames_run = 0u64;
    let mut audio_buf = vec![0.0f32; TARGET_AUDIO_BUFFER_FRAMES as usize * 2];
    let mut audio_frames_mixed = 0usize;

    for _ in 0..target_frames {
        let changed = watcher.drain_changes();
        if !changed.is_empty() {
            state.host.on_files_changed(&changed);
        }
        let dt_ms = if real_time {
            let wait_ms = state.host.ms_until_next_step().clamp(0.0, 100.0);
            std::thread::sleep(Duration::from_secs_f64(wait_ms / 1000.0));
            let before = std::mem::replace(&mut last_tick, Instant::now());
            (last_tick - before).as_secs_f64() * 1000.0
        } else {
            TICK_STEP_BATTLE_MS as f64
        };
        let keep_going = state.host.tick(dt_ms);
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

    if let Some(failure) = state.host.failure() {
        return Err(failure);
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
    host: H,
    audio_sink: Arc<Mutex<AudioSink>>,
    sfx_mix_buf: Vec<f32>,
    watcher: HotReloadWatcher,
    _audio: DesktopAudio,
    window: Option<Arc<Window>>,
    /// What the window is called at the moment.
    title: String,
    gpu: Option<DesktopGpu>,
    gpu_failures: u32,
    gpu_error: Option<String>,
    gate: PresentGate,
    /// When the host was last given time.
    last_instant: Instant,
    /// There while others wait for this program, even if nobody sees its window.
    on_time: Option<OnTime>,
    /// Pictures the host has drawn, for `--frames N`.
    drawn_frames: u64,
    held_vks: BTreeSet<u8>,
    alt_down: bool,
    /// Command on a Mac and Control elsewhere is down: the key that pastes with V.
    paste_key_down: bool,
    mouse_buttons: u32,
    last_cursor_phys: (f64, f64),
    /// The finger that stands in for the mouse.
    finger: Option<u64>,
    times: FrameTimes,
    /// The system took the window's surface away, as Android does in the background.
    asleep: bool,
}

/// What M4a measures: how long pictures take, printed every five seconds.
#[derive(Default)]
struct FrameTimes {
    since: Option<Instant>,
    last: Option<Instant>,
    gaps_us: Vec<u32>,
    work_us: Vec<u32>,
    any: bool,
}

impl FrameTimes {
    fn add(&mut self, began: Instant) {
        let now = Instant::now();
        if !self.any {
            self.any = true;
            eprintln!("[lf2-times] first picture presented");
        }
        if let Some(last) = self.last.replace(now) {
            self.gaps_us.push((now - last).as_micros() as u32);
        }
        self.work_us.push((now - began).as_micros() as u32);
        let since = *self.since.get_or_insert(now);
        if (now - since).as_secs_f64() < 5.0 {
            return;
        }
        let line = |name: &str, all: &mut Vec<u32>| {
            all.sort_unstable();
            let at = |part: f64| {
                let i = ((all.len() - 1) as f64 * part) as usize;
                f64::from(all[i]) / 1000.0
            };
            let text = format!(
                "{name} p50 {:.1} p95 {:.1} p99 {:.1} max {:.1} ms",
                at(0.5),
                at(0.95),
                at(0.99),
                at(1.0)
            );
            all.clear();
            text
        };
        let count = self.work_us.len() as f64 / (now - since).as_secs_f64();
        let gaps = line("between", &mut self.gaps_us);
        let work = line("work", &mut self.work_us);
        eprintln!("[lf2-times] {count:.1} pictures/s, {gaps}; {work}");
        self.since = Some(now);
    }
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
        for vk in self.held_vks.iter().copied() {
            self.host.on_key(vk, false);
        }
        self.held_vks.clear();
        self.alt_down = false;
        self.paste_key_down = false;
    }

    fn pump_audio_ring(&mut self) {
        if self._audio.is_silent() {
            return;
        }
        if let Some(sfx) = self._audio.sfx_mut() {
            if self.host.stream_sfx(sfx) {
                return;
            }
        }
        let needed_frames = self
            .audio_sink
            .lock()
            .map(|s| TARGET_QUEUED_SFX_FRAMES.saturating_sub(s.available_frames()))
            .unwrap_or(0);
        if needed_frames < TARGET_AUDIO_BUFFER_FRAMES as usize {
            return;
        }
        let frames = needed_frames.min(TARGET_QUEUED_SFX_FRAMES);
        let len = frames * 2;
        if self.sfx_mix_buf.len() < len {
            self.sfx_mix_buf.resize(len, 0.0);
        }
        self.host.mix_audio(&mut self.sfx_mix_buf[..len]);
        if let Ok(mut sink) = self.audio_sink.lock() {
            sink.push_sfx_stereo(&self.sfx_mix_buf[..len]);
        }
    }

    /// Opens the window's graphics device, falling back to a software implementation. After repeated
    /// failures the software implementation comes first.
    fn start_gpu(&mut self, win: &Arc<Window>) -> Result<(), String> {
        let mut choices = [AdapterChoice::Hardware, AdapterChoice::Software];
        if self.gpu_failures > 1 {
            choices.reverse();
        }
        let mut errors = Vec::new();
        for choice in choices {
            match DesktopGpu::new(Arc::clone(win), choice, self.cfg.linear_filter) {
                Ok(mut gpu) => {
                    let drawing = match self.host.gpu_drawing() {
                        None => "CPU".to_string(),
                        Some(app) if self.cfg.cpu_drawing => {
                            app.set_gpu_drawing(false);
                            "CPU (--render cpu)".to_string()
                        }
                        Some(app) => match gpu.start_drawing(app) {
                            Ok(()) => "GPU".to_string(),
                            Err(err) => format!("CPU ({err})"),
                        },
                    };
                    let (adapter, backend) = gpu.adapter_summary();
                    let audio = if self._audio.is_silent() {
                        "silent"
                    } else {
                        "cpal-128f"
                    };
                    eprintln!(
                        "[lf2-desktop] GPU initialized: {adapter} ({backend}, {choice:?}), drawing={drawing}, audio={audio}"
                    );
                    self.gpu = Some(gpu);
                    self.gate.invalidate();
                    return Ok(());
                }
                Err(err) => errors.push(format!("{choice:?}: {err}")),
            }
        }
        Err(errors.join("; "))
    }

    /// Opens the graphics device again that [`ApplicationHandler::suspended`] closed.
    fn wake(&mut self, event_loop: &ActiveEventLoop, win: &Arc<Window>) {
        if !std::mem::take(&mut self.asleep) {
            return;
        }
        let began = Instant::now();
        if let Err(err) = self.start_gpu(win) {
            self.gpu_error = Some(err);
            event_loop.exit();
            return;
        }
        self._audio.set_paused(false);
        self.last_instant = Instant::now();
        eprintln!("[lf2-life] awake, {} ms", began.elapsed().as_millis());
    }

    /// Replaces the graphics device after an error. The game keeps its state.
    fn restart_gpu(&mut self, err: &str) -> Result<(), String> {
        // The window can only have one surface at a time.
        self.gpu = None;
        self.gpu_failures += 1;
        eprintln!("[lf2-desktop] GPU failure {}: {err}", self.gpu_failures);
        match self.window.clone() {
            Some(win) if self.gpu_failures < MAX_GPU_FAILURES => self.start_gpu(&win),
            _ => Err(err.to_string()),
        }
    }

    fn ms_since_tick(&self) -> f64 {
        self.last_instant.elapsed().as_secs_f64() * 1000.0
    }

    /// Hands the elapsed time to the host, which runs the logic ticks that became due and redraws
    /// if the picture changed. Returns `false` if the host wants to quit.
    fn advance_host(&mut self) -> bool {
        let now = Instant::now();
        let dt_ms = (now - self.last_instant).as_secs_f64() * 1000.0;
        self.last_instant = now;

        let changed = self.watcher.drain_changes();
        if !changed.is_empty() {
            self.host.on_files_changed(&changed);
        }
        let serial = self.host.frame_serial();
        let keep_going = self.host.tick(dt_ms.min(MAX_ACCUMULATOR_LAG_MS as f64));
        if self.host.frame_serial() != serial {
            self.drawn_frames += 1;
        }
        if self.host.take_fullscreen_toggle() {
            self.toggle_fullscreen();
        }
        // A room can bring another edition along.
        if let Some(win) = self
            .window
            .as_ref()
            .filter(|_| self.host.window_title() != self.title)
        {
            self.title = self.host.window_title().to_string();
            win.set_title(&self.title);
        }
        while let Some(cmd) = self.host.take_bgm_command() {
            if let Ok(mut sink) = self.audio_sink.lock() {
                sink.apply_bgm_command(cmd);
            }
        }
        keep_going
    }

    /// Paints the window. Called only when [`PresentGate`] or the OS asked for it.
    fn redraw(&mut self, event_loop: &ActiveEventLoop) {
        let began = Instant::now();
        // A picture drawn by a logic tick just now goes out as it is. Otherwise this display
        // frame is the moment to draw menu input or interpolated movement.
        if self.gate.is_shown(self.host.frame_serial())
            && self.host.wants_frame()
            && !self.advance_host()
        {
            event_loop.exit();
            return;
        }
        let Some(gpu) = self.gpu.as_mut() else {
            return;
        };
        let serial = self.host.frame_serial();
        match gpu.render(&mut self.host, serial) {
            Ok(outcome) => {
                self.gate.finish(serial, outcome);
                if outcome == crate::gpu::PresentOutcome::Presented {
                    self.times.add(began);
                }
            }
            Err(err) => {
                if let Err(err) = self.restart_gpu(&err) {
                    self.gpu_error = Some(err);
                    event_loop.exit();
                }
            }
        }
    }
}

/// The scale to open the window with: `requested` unless the screen is too small for it.
fn start_scale(event_loop: &ActiveEventLoop, requested: u32) -> f64 {
    let requested = requested.clamp(1, 4);
    let monitor = event_loop
        .primary_monitor()
        .or_else(|| event_loop.available_monitors().next());
    let Some(monitor) = monitor else {
        return f64::from(requested);
    };
    let screen = monitor.size();
    let ui_scale = monitor.scale_factor();
    let scale = fitting_scale(requested, (screen.width, screen.height), ui_scale);
    if scale < f64::from(requested) {
        let px = |px: u32| (f64::from(px * requested) * ui_scale).round();
        eprintln!(
            "[lf2-desktop] --scale {requested} needs {}x{} pixels at a display scaling of {:.0}%, the screen has {}x{}. Using {scale:.2}",
            px(FB_WIDTH),
            px(FB_HEIGHT),
            ui_scale * 100.0,
            screen.width,
            screen.height
        );
    }
    scale
}

/// Logical height kept free for the title bar.
const TITLE_BAR_HEIGHT: f64 = 32.0;

/// The largest whole scale up to `requested` with which the window fits on a screen of `screen`
/// physical pixels, where the system enlarges everything by `ui_scale`. If not even 1 fits, the
/// fraction that does.
fn fitting_scale(requested: u32, screen: (u32, u32), ui_scale: f64) -> f64 {
    let width = f64::from(screen.0) / ui_scale;
    let height = f64::from(screen.1) / ui_scale - TITLE_BAR_HEIGHT;
    let fits = (width / f64::from(FB_WIDTH)).min(height / f64::from(FB_HEIGHT));
    if fits >= 1.0 {
        fits.floor().min(f64::from(requested))
    } else {
        // The window has a minimum size, and some virtual screens claim to have none.
        fits.max(0.5)
    }
}

impl<H: DesktopEngineHost> ApplicationHandler for DesktopApp<H> {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if let Some(win) = self.window.clone() {
            self.wake(event_loop, &win);
            return;
        }
        self.title = self.host.window_title().to_string();

        let scale = start_scale(event_loop, self.cfg.scale);
        let size = |px: u32| f64::from(px) * scale;
        let mut attrs = Window::default_attributes()
            .with_title(&*self.title)
            .with_inner_size(LogicalSize::new(size(FB_WIDTH), size(FB_HEIGHT)))
            .with_min_inner_size(LogicalSize::new(FB_WIDTH / 2, FB_HEIGHT / 2));
        if self.cfg.fullscreen {
            attrs = attrs.with_fullscreen(Some(Fullscreen::Borderless(None)));
        }

        match event_loop.create_window(attrs) {
            Ok(win) => {
                let win = Arc::new(win);
                if let Err(err) = self.start_gpu(&win) {
                    self.gpu_error = Some(err);
                    event_loop.exit();
                    return;
                }
                self.window = Some(win);
                self.last_instant = Instant::now();
            }
            Err(err) => {
                self.gpu_error = Some(format!("create_window failed: {err}"));
                event_loop.exit();
            }
        }
    }

    fn suspended(&mut self, _event_loop: &ActiveEventLoop) {
        if std::env::var_os("LF2_KEEP_RUNNING").is_some() {
            return;
        }
        let began = Instant::now();
        self.asleep = true;
        self.release_all_keys();
        self.host.on_focus_lost();
        self.finger = None;
        // The surface belongs to a window that is gone after this.
        self.gpu = None;
        self._audio.set_paused(true);
        eprintln!("[lf2-life] suspended, {} ms", began.elapsed().as_millis());
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        _window_id: WindowId,
        event: WindowEvent,
    ) {
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::Focused(false) => {
                self.release_all_keys();
                self.host.on_focus_lost();
            }
            WindowEvent::Resized(new_size) => {
                if let Some(gpu) = self.gpu.as_mut() {
                    gpu.resize(new_size.width, new_size.height);
                }
                self.gate.invalidate();
            }
            WindowEvent::Occluded(occluded) => self.gate.set_occluded(occluded),
            WindowEvent::ModifiersChanged(modifiers) => {
                let state = modifiers.state();
                self.paste_key_down = if cfg!(target_os = "macos") {
                    state.super_key()
                } else {
                    state.control_key()
                };
            }
            WindowEvent::KeyboardInput { event, .. } => {
                let down = event.state == ElementState::Pressed;
                // While the player types an address, the V of a paste is not a letter of it.
                // Everywhere else both keys may be controls of a player.
                let is_v = matches!(
                    event.physical_key,
                    winit::keyboard::PhysicalKey::Code(KeyCode::KeyV)
                );
                if down && is_v && self.paste_key_down && self.host.takes_text() {
                    if let Some(text) = crate::clipboard::read_text().filter(|_| !event.repeat) {
                        self.host.on_paste(&text);
                    }
                    return;
                }
                if matches!(
                    event.physical_key,
                    winit::keyboard::PhysicalKey::Code(KeyCode::AltLeft | KeyCode::AltRight)
                ) {
                    self.alt_down = down;
                }
                // F11 belongs to the game, where it lowers the volume.
                let is_enter = matches!(
                    event.physical_key,
                    winit::keyboard::PhysicalKey::Code(KeyCode::Enter | KeyCode::NumpadEnter)
                );
                if down && !event.repeat && self.alt_down && is_enter {
                    self.toggle_fullscreen();
                    return;
                }
                if let Some(vk) = physical_key_to_vk(event.physical_key) {
                    let raw = vk.as_u8();
                    if down {
                        self.held_vks.insert(raw);
                    } else {
                        self.held_vks.remove(&raw);
                    }
                    self.host.on_key(raw, down);
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                self.last_cursor_phys = (position.x, position.y);
                if let Some(gpu) = self.gpu.as_ref() {
                    let (w, h) = gpu.surface_size();
                    let (lx, ly) = map_cursor_to_logical(position.x, position.y, w, h);
                    self.host.on_mouse(lx, ly, self.mouse_buttons);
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
                        self.host.on_mouse(lx, ly, self.mouse_buttons);
                    }
                }
            }
            WindowEvent::Touch(touch) => {
                let down = match touch.phase {
                    TouchPhase::Started if self.finger.is_none() => {
                        self.finger = Some(touch.id);
                        true
                    }
                    TouchPhase::Moved if self.finger == Some(touch.id) => true,
                    TouchPhase::Ended | TouchPhase::Cancelled if self.finger == Some(touch.id) => {
                        self.finger = None;
                        false
                    }
                    _ => return,
                };
                if let Some(gpu) = self.gpu.as_ref() {
                    let (w, h) = gpu.surface_size();
                    let (x, y) = map_cursor_to_logical(touch.location.x, touch.location.y, w, h);
                    eprintln!("[lf2-touch] {:?} {x},{y}", touch.phase);
                    self.host.on_mouse(x, y, u32::from(down));
                }
            }
            WindowEvent::RedrawRequested => {
                self.redraw(event_loop);
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        let Some(win) = self.window.clone() else {
            return;
        };
        if self.asleep {
            event_loop.set_control_flow(ControlFlow::Wait);
            return;
        }
        let reached_limit = |app: &Self| {
            app.cfg
                .max_frames
                .is_some_and(|limit| app.drawn_frames >= limit)
        };
        if reached_limit(self) {
            event_loop.exit();
            return;
        }
        if self.ms_since_tick() >= self.host.ms_until_next_step() {
            if !self.advance_host() {
                event_loop.exit();
                return;
            }
            self.gate.on_logic_tick();
            let others_wait = self.host.others_wait();
            if others_wait != self.on_time.is_some() {
                self.on_time = others_wait.then(OnTime::begin);
            }
        }
        self.pump_audio_ring();

        if self
            .gate
            .needs_redraw(self.host.frame_serial(), self.host.wants_frame())
        {
            win.request_redraw();
        }
        let left_ms = self.host.ms_until_next_step() - self.ms_since_tick();
        let wait_ms = sleep_ms(left_ms, !self._audio.is_silent());
        event_loop.set_control_flow(ControlFlow::WaitUntil(
            Instant::now() + Duration::from_secs_f64(wait_ms / 1000.0),
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::DemoHost;
    use lf2_core::constants::Edition;

    #[test]
    fn headless_runner_completes_30_frames_deterministically() {
        let cfg = CliConfig::parse_args(["--headless", "--frames", "30", "--no-audio"])
            .expect("valid cli");
        let a = run_headless(&cfg, DemoHost::new(Edition::Vanilla)).expect("run A");
        let b = run_headless(&cfg, DemoHost::new(Edition::Vanilla)).expect("run B");
        assert_eq!(a.frames_run, 30);
        assert_eq!(a.fb_bytes, FB_BYTE_LEN);
        assert_eq!(
            a.audio_frames_mixed,
            30 * TARGET_AUDIO_BUFFER_FRAMES as usize
        );
        assert_eq!(
            a.fb_hash_hex, b.fb_hash_hex,
            "deterministic framebuffer hash"
        );
    }

    #[test]
    fn a_window_larger_than_the_screen_is_scaled_down() {
        let uhd = (3840, 2160);
        assert_eq!(fitting_scale(1, uhd, 2.0), 1.0);
        assert_eq!(fitting_scale(2, uhd, 2.0), 1.0, "3176x2200 is too high");
        assert_eq!(fitting_scale(4, uhd, 2.0), 1.0);
        assert_eq!(fitting_scale(2, uhd, 1.0), 2.0, "what fits stays as it is");
        assert_eq!(fitting_scale(4, uhd, 1.0), 3.0);
        assert_eq!(fitting_scale(3, (2560, 1440), 1.0), 2.0);
        // The title bar needs room as well.
        assert_eq!(fitting_scale(2, (1600, 1131), 1.0), 1.0);
        assert_eq!(fitting_scale(2, (1600, 1132), 1.0), 2.0);
        // Full HD enlarged to 200% has no room even for the original size.
        let scale = fitting_scale(1, (1920, 1080), 2.0);
        assert!((0.9..0.93).contains(&scale), "{scale}");
        assert_eq!(fitting_scale(1, (0, 0), 1.0), 0.5);
    }
}
