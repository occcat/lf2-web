//! The game on Android: the desktop client as a library inside an activity, see `android/`. What the
//! client prints goes to the system log as `RustStdoutStderr`.
//!
//! The activity runs on the thread of the system and the game on one of its own. [`activity`] is what
//! they tell each other.

#![cfg(target_os = "android")]

mod activity;

use std::path::PathBuf;
use std::time::{Duration, Instant};

use lf2_app::scenes::SceneId;
use lf2_core::VirtualKey;
use lf2_desktop::cli::CliConfig;
use lf2_desktop::gamepads::Gamepads;
use lf2_desktop::host::DesktopEngineHost;
use lf2_desktop::places::Places;
use lf2_desktop::system::System;
use winit::event_loop::EventLoop;
use winit::platform::android::activity::{AndroidApp, MainEvent, PollEvent, WindowManagerFlags};
use winit::platform::android::EventLoopBuilderExtAndroid;

/// How long the game gets to go on after the player has typed something or has gone back, before it is
/// asked whether it waits for other text.
const AFTER_ANSWER: Duration = Duration::from_millis(300);

/// Called by the activity. When it returns, the activity ends.
#[no_mangle]
fn android_main(app: AndroidApp) {
    lf2_desktop::direct::outlive_mistakes();
    if let Err(err) = play(&app) {
        activity::show_error(&app, &err);
        // Until the player has read it. The system waits for answers meanwhile.
        let mut is_over = false;
        while !is_over {
            app.poll_events(None, |event| {
                is_over |= matches!(event, PollEvent::Main(MainEvent::Destroy));
            });
        }
    }
}

fn play(app: &AndroidApp) -> Result<(), String> {
    let chosen = activity::take_choice().ok_or("nobody has chosen a game")?;
    let args = ["--assets", &chosen.game, "--edition", &chosen.edition];
    let cfg = CliConfig::parse_args(args)?;
    let files = PathBuf::from(chosen.files);
    let places = Places {
        settings: Some(files.join("settings")),
        borrowed: Some(files.join("borrowed")),
        cache: chosen.cache.into(),
    };
    let phone = Phone {
        app: app.clone(),
        is_lit: false,
        takes_text: false,
        answered_at: None,
    };
    lf2_desktop::run_game(cfg, &places, Box::new(phone))
}

/// What the game runs on.
struct Phone {
    app: AndroidApp,
    /// The screen stays on, though nobody touches it.
    is_lit: bool,
    /// The player has been asked for the text that the game waits for.
    takes_text: bool,
    /// When the player has typed something or has gone back.
    answered_at: Option<Instant>,
}

impl System for Phone {
    fn event_loop(&mut self) -> Result<EventLoop<()>, String> {
        let mut builder = EventLoop::builder();
        let event_loop = builder.with_android_app(self.app.clone()).build();
        event_loop.map_err(|err| format!("no event loop: {err}"))
    }

    fn gamepads(&mut self) -> Gamepads {
        Gamepads::new(activity::next_pad_event)
    }

    fn attend(&mut self, host: &mut dyn DesktopEngineHost) {
        let told = activity::take_told();
        for _ in 0..told.backs {
            let key = key_of_back(host);
            tap(host, key);
            self.answered_at = Some(Instant::now());
        }
        if let Some(text) = told.text {
            // Without any text, what is there already is taken.
            host.on_paste(&text);
            tap(host, VirtualKey::Return);
            self.answered_at = Some(Instant::now());
        }

        let (mut is_title, mut is_match) = (false, false);
        if let Some(game) = host.game() {
            let router = &game.router;
            is_title = router.scene == SceneId::Title && !router.title.about_open;
            is_match =
                game.is_online() || matches!(router.scene, SceneId::Loading | SceneId::Battle);
        }
        activity::set_back_leaves(is_title);
        if is_match != self.is_lit {
            self.is_lit = is_match;
            let flag = WindowManagerFlags::KEEP_SCREEN_ON;
            let none = WindowManagerFlags::empty();
            let (on, off) = if is_match { (flag, none) } else { (none, flag) };
            self.app.set_window_flags(on, off);
        }
        if let Some(at) = self.answered_at {
            if at.elapsed() < AFTER_ANSWER {
                return;
            }
            self.answered_at = None;
            self.takes_text = false;
        }
        let takes_text = host.takes_text();
        if takes_text && !self.takes_text {
            activity::ask_for_text(&self.app);
        }
        self.takes_text = takes_text;
    }
}

fn tap(host: &mut dyn DesktopEngineHost, key: VirtualKey) {
    host.on_key(key.as_u8(), true);
    host.on_key(key.as_u8(), false);
}

/// What the Back key of the system stands for. `Escape` does nothing in a match on this phone alone,
/// so Back pauses it there, and ends it when it is paused.
fn key_of_back(host: &mut dyn DesktopEngineHost) -> VirtualKey {
    match host.game() {
        Some(game) if game.router.scene == SceneId::Battle && !game.is_online() => {
            // The ending cannot be paused.
            if game.world.battle_paused || game.world.curtain_active {
                VirtualKey::F4
            } else {
                VirtualKey::F1
            }
        }
        _ => VirtualKey::Escape,
    }
}
