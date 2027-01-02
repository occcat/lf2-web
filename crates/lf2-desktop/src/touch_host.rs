//! The touch screen of [`AppDesktopHost`]: passes fingers on to the game or to the menu of the keys,
//! and says what is drawn over the picture.

use std::path::PathBuf;

use lf2_app::touch::Area;
use lf2_app::{TouchLayout, TouchPhase, TouchSettings, TouchView};
use lf2_core::constants::VirtualKey;

use crate::app_host::{report_unwritten, AppDesktopHost};
use crate::gamepads::PadEvent;
use crate::host::{WindowArea, FB_HEIGHT, FB_WIDTH};
use crate::input::letterbox_rect;
use crate::overlay::Shape;
use crate::saved_touch;
use crate::scaler::PictureRect;
use crate::touch_keys::{draw_keys, Look};
use crate::touch_panel::{Canvas, Panel, PanelAct, PanelKey, PanelPlace, PanelState};

/// How long the keys take to appear or to go away.
const FADE_MS: f64 = 180.0;
/// The mouse is a finger of the menu too.
const MOUSE: u64 = u64::MAX;
/// What is darker behind the menu: as in the design, the picture only.
const SHADE: [u8; 4] = [0, 0, 0, 153];

/// Everything that decides what is drawn over the picture.
#[derive(Clone, Debug, PartialEq)]
struct Sight {
    layout: TouchLayout,
    view: TouchView,
    look: Look,
    panel: Option<(Panel, PanelState)>,
}

#[derive(Default)]
pub(crate) struct TouchScreenHost {
    window: WindowArea,
    /// How much of the keys there is to see, from 0 to 1.
    shown: f32,
    panel: Option<Panel>,
    /// The game was not paused before the menu opened.
    has_paused: bool,
    /// The button of the mouse that the menu knows about is down.
    mouse_down: bool,
    /// Where the settings are kept, and what is written there.
    kept: Option<(PathBuf, TouchSettings)>,
    drawn: Option<Sight>,
    shapes: Vec<Shape>,
}

impl TouchScreenHost {
    /// From a pixel of the window to the units of the layout.
    fn unit(&self, (x, y): (f32, f32)) -> (f32, f32) {
        let area = &self.window;
        ((x - area.x) / area.scale, (y - area.y) / area.scale)
    }
}

impl AppDesktopHost {
    /// Goes back to the look of the keys that the player chose in an earlier run, and keeps what is
    /// new in the same directory.
    pub fn keep_touch_in(&mut self, dir: PathBuf) {
        let settings = saved_touch::read(&dir).unwrap_or_else(|err| {
            let file = saved_touch::file(&dir);
            eprintln!("[lf2-desktop] cannot read {}: {err}", file.display());
            TouchSettings::default()
        });
        self.app.set_touch_settings(settings);
        self.touch.kept = Some((dir, self.app.touch_settings()));
    }

    fn keep_touch(&mut self) {
        let settings = self.app.touch_settings();
        if let Some((dir, kept)) = self.touch.kept.as_mut() {
            if *kept != settings {
                *kept = settings;
                report_unwritten(&saved_touch::file(dir), saved_touch::write(dir, settings));
            }
        }
    }

    /// The window has another size, or another part of it can be used.
    pub(crate) fn touch_window(&mut self, window: WindowArea) {
        if self.touch.window != window {
            let (w, h) = (window.w / window.scale, window.h / window.scale);
            self.touch.window = window;
            self.app.set_touch_size(w, h);
            if let Some(panel) = self.touch.panel.as_mut() {
                // Its lines are elsewhere now.
                *panel = Panel::default();
            }
        }
    }

    /// The keys are there, or on their way.
    fn has_touch_keys(&self) -> bool {
        self.app.shows_touch_keys() || self.touch.panel.is_some()
    }

    /// Where the picture of the game goes, if that is not simply the middle of the window.
    pub(crate) fn touch_picture(&self) -> Option<PictureRect> {
        let has_size = self.touch.window.w > 0.0 && self.touch.window.h > 0.0;
        if !has_size || !self.has_touch_keys() {
            return None;
        }
        let picture = self.touch_look().rect(self.app.touch_layout().picture);
        let [x, y, w, h] = picture.map(|length| length.max(0.0) as u32);
        // Rounding may have made it a pixel larger than the window.
        Some(PictureRect { x, y, w, h }.within(self.touch.window.size))
    }

    fn touch_look(&self) -> Look {
        let window = &self.touch.window;
        Look {
            scale: window.scale,
            origin: (window.x, window.y),
            opacity: self.app.touch_settings().opacity_percent as f32 / 100.0,
            shown: self.touch.shown,
            is_english: self.app.edition().is_ntsd(),
        }
    }

    fn touch_canvas(&self) -> Canvas {
        let (look, window) = (self.touch_look(), &self.touch.window);
        let layout = self.app.touch_layout();
        Canvas {
            look,
            picture: look.rect(layout.picture),
            window: [window.x, window.y, window.w, window.h],
            menu_key: look.rect(layout.menu),
        }
    }

    fn panel_state(&self) -> PanelState {
        let app = &self.app;
        PanelState {
            place: if app.is_online() {
                let can_leave = self.room.is_some() || app.can_leave_match();
                PanelPlace::Online { can_leave }
            } else if app.in_battle() {
                PanelPlace::Match
            } else {
                PanelPlace::Menu
            },
            settings: app.touch_settings(),
            smooth: app.subtick_interpolation(),
            direct: app.router.net_lobby.direct,
            is_english: app.edition().is_ntsd(),
        }
    }

    /// Something happens to a finger, at a pixel of the window.
    pub(crate) fn touch_finger(&mut self, finger: u64, phase: TouchPhase, x: f32, y: f32) {
        if !(x.is_finite() && y.is_finite()) || self.touch.window.w <= 0.0 {
            return;
        }
        if self.touch.panel.is_some() {
            return self.press_panel(finger, phase, (x, y));
        }
        let (mut x, mut y) = self.touch.unit((x, y));
        if phase == TouchPhase::Down && !self.app.shows_touch_keys() {
            // The player has pointed to the picture where it is now. It makes room for the keys.
            let now = self.picture_without_keys();
            let then = self.app.touch_layout().picture;
            if x >= now.x && x < now.x + now.w && y >= now.y && y < now.y + now.h {
                x = then.x + (x - now.x) / now.w * then.w;
                y = then.y + (y - now.y) / now.h * then.h;
            }
        }
        if self.app.touch(finger as i64, phase, x, y) {
            self.open_panel();
        }
    }

    /// Where the picture is while there are no keys, in the units of the layout.
    fn picture_without_keys(&self) -> Area {
        let window = &self.touch.window;
        let rect = letterbox_rect(window.size.0, window.size.1);
        let (x, y) = self.touch.unit((rect.x as f32, rect.y as f32));
        Area {
            x,
            y,
            w: rect.w as f32 / window.scale,
            h: rect.h as f32 / window.scale,
        }
    }

    fn press_panel(&mut self, finger: u64, phase: TouchPhase, at: (f32, f32)) {
        let (state, canvas) = (self.panel_state(), self.touch_canvas());
        let Some(panel) = self.touch.panel.as_mut() else {
            return;
        };
        let act = match phase {
            TouchPhase::Down => {
                panel.press(&state, canvas, finger, at);
                None
            }
            TouchPhase::Up => panel.release(&state, canvas, finger, at),
            TouchPhase::Cancel => {
                panel.cancel(finger);
                None
            }
            TouchPhase::Move => None,
        };
        if let Some(act) = act {
            self.act(act);
        }
    }

    /// A match that nobody else plays waits for the player.
    fn open_panel(&mut self) {
        self.app.let_go_of_everything();
        let pauses = self.app.in_battle() && !self.app.is_online();
        self.touch.has_paused = pauses && !self.app.world.battle_paused;
        if self.touch.has_paused {
            self.app.tap_key(VirtualKey::F1);
        }
        self.touch.mouse_down = false;
        self.touch.panel = Some(Panel::default());
    }

    fn act(&mut self, act: PanelAct) {
        match act {
            PanelAct::Close => {
                self.touch.panel = None;
                if !self.touch.has_paused {
                    // It was paused before, or there is nothing to pause.
                } else if self.app.world.battle_paused {
                    self.app.tap_key(VirtualKey::F1);
                } else {
                    // The match has not come to the key yet.
                    self.app.router.input.take_fkey_latched(VirtualKey::F1);
                }
            }
            // It is paused already.
            PanelAct::Pause => self.touch.panel = None,
            PanelAct::EndMatch => {
                self.touch.panel = None;
                self.app.tap_key(VirtualKey::F4);
            }
            PanelAct::Leave => {
                self.touch.panel = None;
                if self.room.is_some() {
                    self.leave_room();
                } else {
                    self.app.tap_key(VirtualKey::Escape);
                }
            }
            PanelAct::Settings(settings) => self.app.set_touch_settings(settings),
            PanelAct::Smooth(on) => self.app.set_subtick_interpolation(on),
            PanelAct::Direct(on) => self.app.router.net_lobby.direct = on,
        }
        self.drain_app_events();
    }

    /// The player uses something else. Fingers that are still there have to come again.
    pub(crate) fn lift_fingers(&mut self) {
        self.app.release_fingers();
        if let Some(panel) = self.touch.panel.as_mut() {
            panel.cancel_all();
        }
    }

    /// A key while the menu is open. Returns false if the game should have it.
    pub(crate) fn panel_key(&mut self, vk: u8, is_down: bool) -> bool {
        const KEYS: [(VirtualKey, PanelKey); 8] = [
            (VirtualKey::Up, PanelKey::Up),
            (VirtualKey::Down, PanelKey::Down),
            (VirtualKey::Left, PanelKey::Left),
            (VirtualKey::Right, PanelKey::Right),
            (VirtualKey::Return, PanelKey::Choose),
            (VirtualKey::Space, PanelKey::Choose),
            (VirtualKey::Escape, PanelKey::Close),
            (VirtualKey::F1, PanelKey::Close),
        ];
        if self.touch.panel.is_none() || !is_down {
            return false;
        }
        let key = KEYS.iter().find(|(key, _)| key.as_u8() == vk);
        self.press_panel_key(key.map(|&(_, key)| key));
        true
    }

    /// Something happens to a gamepad while the menu is open. Returns false if the game should know.
    pub(crate) fn panel_pad(&mut self, event: &PadEvent) -> bool {
        if self.touch.panel.is_none() {
            return false;
        }
        match *event {
            PadEvent::Button {
                button,
                is_down: true,
                ..
            } => {
                // In the order of the standard mapping.
                self.press_panel_key(match button {
                    0 | 2 => Some(PanelKey::Choose),
                    1 | 8 | 9 => Some(PanelKey::Close),
                    12 => Some(PanelKey::Up),
                    13 => Some(PanelKey::Down),
                    14 => Some(PanelKey::Left),
                    15 => Some(PanelKey::Right),
                    _ => None,
                });
                true
            }
            // It would make the fighter run behind the menu.
            PadEvent::Stick { .. } => true,
            _ => false,
        }
    }

    fn press_panel_key(&mut self, key: Option<PanelKey>) {
        let state = self.panel_state();
        let panel = self.touch.panel.as_mut();
        if let Some(act) = panel
            .zip(key)
            .and_then(|(panel, key)| panel.key(&state, key))
        {
            self.act(act);
        }
    }

    /// The mouse while the menu is open. Returns false if the game should have it.
    pub(crate) fn panel_mouse(&mut self, x: i32, y: i32, buttons: u32) -> bool {
        if self.touch.panel.is_none() {
            return false;
        }
        let picture = self.touch_canvas().picture;
        let x = picture[0] + (x as f32 + 0.5) / FB_WIDTH as f32 * picture[2];
        let y = picture[1] + (y as f32 + 0.5) / FB_HEIGHT as f32 * picture[3];
        let is_down = buttons & 1 != 0;
        if is_down != std::mem::replace(&mut self.touch.mouse_down, is_down) {
            let phase = if is_down {
                TouchPhase::Down
            } else {
                TouchPhase::Up
            };
            self.press_panel(MOUSE, phase, (x, y));
        }
        true
    }

    /// Lets time go by for what is drawn over the picture, and keeps what the player has chosen.
    pub(crate) fn tick_touch(&mut self, dt_ms: f64) {
        let step = (dt_ms / FADE_MS) as f32;
        let shown = &mut self.touch.shown;
        *shown = if self.app.shows_touch_keys() || self.touch.panel.is_some() {
            (*shown + step).min(1.0)
        } else {
            (*shown - step).max(0.0)
        };
        self.keep_touch();
    }

    fn sight(&self) -> Option<Sight> {
        if self.touch.shown <= 0.0 || self.touch.window.w <= 0.0 {
            return None;
        }
        let panel = self.touch.panel.clone();
        Some(Sight {
            layout: *self.app.touch_layout(),
            view: self.app.touch_view(),
            look: self.touch_look(),
            panel: panel.map(|panel| (panel, self.panel_state())),
        })
    }

    /// Whether [`Self::touch_shapes`] would return something else than the last time.
    pub(crate) fn touch_changes(&self) -> bool {
        let goal = f32::from(u8::from(self.has_touch_keys()));
        self.touch.shown != goal || self.sight() != self.touch.drawn
    }

    /// What is drawn over the picture, and over what is beside it.
    pub(crate) fn touch_shapes(&mut self) -> &[Shape] {
        let sight = self.sight();
        if sight != self.touch.drawn {
            let canvas = self.touch_canvas();
            let shapes = &mut self.touch.shapes;
            shapes.clear();
            if let Some(sight) = &sight {
                if sight.panel.is_some() {
                    shapes.push(Shape::block(canvas.picture, SHADE));
                }
                draw_keys(shapes, &sight.layout, &sight.view, sight.look);
                if let Some((panel, state)) = &sight.panel {
                    panel.draw(shapes, state, canvas);
                }
            }
            self.touch.drawn = sight;
        }
        &self.touch.shapes
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use lf2_app::{Lf2App, SceneId, TitleScene};
    use lf2_core::constants::Edition;
    use lf2_core::CtrlAction;
    use lf2_testkit::synthetic::synthetic_vfs;

    use super::*;
    use crate::host::DesktopEngineHost;
    use crate::touch_panel::targets;

    const TICK_MS: f64 = 33.0;

    /// A phone of 915x412 units with three pixels for each.
    fn phone() -> AppDesktopHost {
        let mut app = Lf2App::new(Edition::Vanilla, false);
        app.vfs = synthetic_vfs();
        assert!(app.load_edition_internal(Edition::Vanilla, false) > 0);
        app.set_gpu_drawing(true);
        let mut host = AppDesktopHost::new(app, PathBuf::new(), 0);
        host.on_window(WindowArea::whole((2745, 1236), 3.0));
        host
    }

    fn fight() -> AppDesktopHost {
        let mut host = phone();
        host.app.quick_vs(6, 7, 0);
        assert!(host.app.in_battle());
        host
    }

    fn tick(host: &mut AppDesktopHost, times: u32) {
        for _ in 0..times {
            assert!(host.tick(TICK_MS));
        }
    }

    fn tap(host: &mut AppDesktopHost, (x, y): (f32, f32)) {
        for phase in [TouchPhase::Down, TouchPhase::Up] {
            host.on_finger(3, phase, x, y);
            tick(host, 2);
        }
    }

    /// The middle of an area of the layout, in pixels.
    fn pixel(area: Area) -> (f32, f32) {
        let scale = 3.0;
        (
            (area.x + area.w / 2.0) * scale,
            (area.y + area.h / 2.0) * scale,
        )
    }

    fn open_menu(host: &mut AppDesktopHost) {
        let menu = pixel(host.app.touch_layout().menu);
        tap(host, menu);
        assert!(host.touch.panel.is_some());
    }

    /// Taps one of the places of a line of the menu, see [`targets`].
    fn choose(host: &mut AppDesktopHost, name: &str, which: usize) {
        let at = targets(&host.panel_state(), host.touch_canvas(), name)[which];
        tap(host, at);
    }

    fn attacks(host: &AppDesktopHost) -> bool {
        let router = &host.app.router;
        let attack = CtrlAction::Attack;
        router
            .input
            .is_player_key_down(&router.control_cfg, 0, attack)
    }

    #[test]
    fn a_finger_is_where_the_pixels_of_the_window_say() {
        let mut host = fight();
        assert_eq!(host.picture_rect(), None, "nobody has touched the screen");
        assert!(host.overlay().is_empty());

        let key = host.app.touch_layout().keys[0];
        let (x, y) = (key.x * 3.0, key.y * 3.0);
        host.on_finger(1 << 40, TouchPhase::Down, x, y);
        assert!(host.wants_frame());
        tick(&mut host, 1);
        assert!(attacks(&host));
        let picture = host.picture_rect().expect("there are keys");
        assert_eq!((picture.y, picture.h), (0, 1236));
        assert!((405..=411).contains(&picture.x), "{picture:?}");
        let covers = |shape: &Shape| {
            let [left, top, w, h] = shape.rect();
            x > left && x < left + w && y > top && y < top + h
        };
        assert!(host.overlay().iter().any(covers), "the key is drawn there");

        host.on_finger(1 << 40, TouchPhase::Up, x, y);
        tick(&mut host, 1);
        assert!(!attacks(&host));
        // What makes no sense does not break anything.
        for (x, y) in [(f32::NAN, 5.0), (1e30, -1e30)] {
            host.on_finger(1, TouchPhase::Down, x, y);
            host.on_finger(1, TouchPhase::Up, x, y);
        }
        tick(&mut host, 1);
    }

    #[test]
    fn a_window_that_others_cover_has_no_fingers() {
        let mut host = fight();
        let key = host.app.touch_layout().keys[0];
        let at = (key.x * 3.0, key.y * 3.0);
        host.on_finger(1, TouchPhase::Down, at.0, at.1);
        tick(&mut host, 1);
        host.on_focus_lost();
        tick(&mut host, 1);
        assert!(!attacks(&host));

        open_menu(&mut host);
        let pause = targets(&host.panel_state(), host.touch_canvas(), "Pause")[0];
        host.on_finger(1, TouchPhase::Down, pause.0, pause.1);
        host.on_focus_lost();
        host.on_finger(1, TouchPhase::Up, pause.0, pause.1);
        assert!(host.touch.panel.is_some());
    }

    #[test]
    fn a_window_without_a_size_has_no_keys() {
        let mut host = fight();
        host.on_window(WindowArea::whole((0, 0), f64::NAN));
        host.on_finger(1, TouchPhase::Down, 5.0, 5.0);
        tick(&mut host, 20);
        assert_eq!(host.picture_rect(), None);
        assert!(host.overlay().is_empty());
    }

    /// The picture makes room for the keys as soon as they come. The finger is for what was below
    /// it before.
    #[test]
    fn the_first_finger_hits_what_it_points_to() {
        let mut host = phone();
        assert_eq!(host.app.router.scene, SceneId::Title);
        let before = letterbox_rect(2745, 1236);
        // Near the right edge of the first line, which will be somewhere else.
        let (x, y) = (540, TitleScene::layout(Edition::Vanilla).hit_base_y + 14);
        let scale = before.w as f32 / FB_WIDTH as f32;
        let at = (
            before.x as f32 + (x as f32 + 0.5) * scale,
            before.y as f32 + (y as f32 + 0.5) * scale,
        );
        host.on_finger(1, TouchPhase::Down, at.0, at.1);
        assert_ne!(host.picture_rect(), Some(before));
        tick(&mut host, 1);
        host.on_finger(1, TouchPhase::Up, at.0, at.1);
        tick(&mut host, 1);
        assert_ne!(host.app.router.scene, SceneId::Title);
    }

    #[test]
    fn keys_go_when_somebody_uses_the_keyboard_and_then_nothing_is_drawn_again() {
        let mut host = fight();
        host.app.set_subtick_interpolation(false);
        host.on_finger(1, TouchPhase::Down, 1000.0, 600.0);
        host.on_finger(1, TouchPhase::Up, 1000.0, 600.0);
        let settle = |host: &mut AppDesktopHost| {
            tick(host, 10);
            host.overlay();
        };
        settle(&mut host);
        assert!(!host.touch_changes());
        let strong = host.overlay().to_vec();

        host.on_key(b'Q', true);
        tick(&mut host, 1);
        assert!(host.touch_changes());
        let weak = host.overlay().to_vec();
        assert_eq!(weak.len(), strong.len());
        assert_ne!(weak, strong);
        settle(&mut host);
        assert!(host.overlay().is_empty());
        assert!(!host.touch_changes());
        assert_eq!(host.picture_rect(), None);
    }

    #[test]
    fn a_match_waits_while_the_menu_is_open() {
        let mut host = fight();
        open_menu(&mut host);
        assert!(host.app.world.battle_paused);
        choose(&mut host, "Resume", 0);
        assert!(host.touch.panel.is_none());
        assert!(!host.app.world.battle_paused);
        assert!(host.app.shows_touch_keys(), "it was a finger that did it");

        // It stays paused if the player wants that, or had paused it before.
        open_menu(&mut host);
        choose(&mut host, "Pause", 0);
        assert!(host.touch.panel.is_none() && host.app.world.battle_paused);
        open_menu(&mut host);
        choose(&mut host, "Resume", 0);
        assert!(host.app.world.battle_paused);

        open_menu(&mut host);
        choose(&mut host, "End match", 0);
        assert!(host.touch.panel.is_none());
        assert!(!host.app.world.battle_paused);
        assert!(host.app.world.round_counter >= 350, "the scores are there");
    }

    #[test]
    fn a_menu_that_is_closed_at_once_leaves_no_pause_behind() {
        let mut host = fight();
        let menu = pixel(host.app.touch_layout().menu);
        host.on_finger(1, TouchPhase::Down, menu.0, menu.1);
        host.on_finger(1, TouchPhase::Up, menu.0, menu.1);
        assert!(host.touch.panel.is_some());
        host.on_key(VirtualKey::Escape.as_u8(), true);
        tick(&mut host, 4);
        assert!(host.touch.panel.is_none() && !host.app.world.battle_paused);
    }

    #[test]
    fn nothing_reaches_the_game_through_the_menu() {
        let mut host = fight();
        let key = host.app.touch_layout().keys[0];
        let on_key = (key.x * 3.0, key.y * 3.0);
        host.on_finger(1, TouchPhase::Down, on_key.0, on_key.1);
        tick(&mut host, 1);
        assert!(attacks(&host));
        open_menu(&mut host);
        assert!(!attacks(&host), "it lets go of the other finger");

        let attack = host.app.router.control_cfg.players[0].keys[CtrlAction::Attack as usize];
        host.on_key(attack as u8, true);
        host.on_pad(PadEvent::Connected(0));
        for button in 0..16 {
            if ![0, 1, 2, 8, 9].contains(&button) {
                let is_down = true;
                host.on_pad(PadEvent::Button {
                    pad: 0,
                    button,
                    is_down,
                });
            }
        }
        host.on_pad(PadEvent::Stick {
            pad: 0,
            x: 1.0,
            y: 0.0,
        });
        tick(&mut host, 2);
        assert!(host.touch.panel.is_some());
        assert!(!attacks(&host));
        // Neither does a finger on a key beside the menu. The one that has opened it closes it.
        tap(&mut host, on_key);
        assert!(host.touch.panel.is_some());
        assert!(!attacks(&host));
        let menu = pixel(host.app.touch_layout().menu);
        tap(&mut host, menu);
        assert!(host.touch.panel.is_none());
        assert!(!attacks(&host));
    }

    #[test]
    fn keyboards_gamepads_and_mice_can_use_the_menu() {
        let mut host = fight();
        let size = |host: &AppDesktopHost| host.app.touch_settings().size_percent;
        open_menu(&mut host);
        for key in [
            VirtualKey::Down,
            VirtualKey::Down,
            VirtualKey::Down,
            VirtualKey::Right,
        ] {
            host.on_key(key.as_u8(), true);
            host.on_key(key.as_u8(), false);
        }
        assert_eq!(size(&host), 125);
        for button in [14, 14] {
            for is_down in [true, false] {
                host.on_pad(PadEvent::Button {
                    pad: 0,
                    button,
                    is_down,
                });
            }
        }
        assert_eq!(size(&host), 80);

        let (_, _, right) = {
            let [name, left, right] =
                targets(&host.panel_state(), host.touch_canvas(), "Button size");
            (name, left, right)
        };
        let picture = host.touch_canvas().picture;
        let x = ((right.0 - picture[0]) / picture[2] * FB_WIDTH as f32) as i32;
        let y = ((right.1 - picture[1]) / picture[3] * FB_HEIGHT as f32) as i32;
        for buttons in [0, 1, 1, 0] {
            host.on_mouse(x, y, buttons);
        }
        assert_eq!(size(&host), 100);
        host.on_key(VirtualKey::Escape.as_u8(), true);
        assert!(host.touch.panel.is_none());
    }

    #[test]
    fn settings_last_until_the_next_run() {
        let root = std::env::temp_dir().join(format!("lf2_touch_test_{}", std::process::id()));
        let start = || {
            let mut host = phone();
            host.keep_touch_in(root.clone());
            host
        };
        let mut host = start();
        assert_eq!(host.app.touch_settings(), TouchSettings::default());
        open_menu(&mut host);
        assert!(!root.exists(), "nothing has changed");
        choose(&mut host, "Button size", 2);
        choose(&mut host, "Button opacity", 1);
        let middle = host.app.touch_layout().stick.x;
        choose(&mut host, "Swap sides", 0);
        assert!(host.app.touch_layout().stick.x > middle);
        let (smooth, direct) = (
            host.app.subtick_interpolation(),
            host.app.router.net_lobby.direct,
        );
        choose(&mut host, "Smooth", 0);
        choose(&mut host, "Direct", 0);
        assert_eq!(host.app.subtick_interpolation(), !smooth);
        assert_eq!(host.app.router.net_lobby.direct, !direct);

        let expected = TouchSettings {
            size_percent: 125,
            opacity_percent: 50,
            is_swapped: true,
        };
        assert_eq!(start().app.touch_settings(), expected);
        fs::write(saved_touch::file(&root), "size -5\nopacity 1000000\n").unwrap();
        let settings = start().app.touch_settings();
        assert_eq!((settings.size_percent, settings.opacity_percent), (60, 100));
        fs::remove_dir_all(&root).unwrap();
    }
}
