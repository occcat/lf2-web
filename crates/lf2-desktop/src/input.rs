//! `winit` keyboard & mouse translation into LF2 Win32 virtual keys and `794x550` logical space.

use lf2_core::constants::VirtualKey;
use winit::keyboard::{KeyCode, PhysicalKey};

use crate::host::{FB_HEIGHT, FB_WIDTH};
use crate::scaler::PictureRect;

/// Map a `winit` physical key code into an LF2 Win32 [`VirtualKey`].
pub const fn physical_key_to_vk(physical: PhysicalKey) -> Option<VirtualKey> {
    let PhysicalKey::Code(code) = physical else {
        return None;
    };
    keycode_to_vk(code)
}

/// Map a `winit::keyboard::KeyCode` into an LF2 Win32 [`VirtualKey`].
pub const fn keycode_to_vk(code: KeyCode) -> Option<VirtualKey> {
    match code {
        KeyCode::Backspace => Some(VirtualKey::Backspace),
        KeyCode::Tab => Some(VirtualKey::Tab),
        KeyCode::Enter | KeyCode::NumpadEnter => Some(VirtualKey::Return),
        KeyCode::ShiftLeft | KeyCode::ShiftRight => Some(VirtualKey::Shift),
        KeyCode::ControlLeft | KeyCode::ControlRight => Some(VirtualKey::Control),
        KeyCode::AltLeft | KeyCode::AltRight => Some(VirtualKey::Menu),
        KeyCode::Pause => Some(VirtualKey::Pause),
        KeyCode::CapsLock => Some(VirtualKey::CapsLock),
        KeyCode::Escape => Some(VirtualKey::Escape),
        KeyCode::Space => Some(VirtualKey::Space),
        KeyCode::PageUp => Some(VirtualKey::PageUp),
        KeyCode::PageDown => Some(VirtualKey::PageDown),
        KeyCode::End => Some(VirtualKey::End),
        KeyCode::Home => Some(VirtualKey::Home),
        KeyCode::ArrowLeft => Some(VirtualKey::Left),
        KeyCode::ArrowUp => Some(VirtualKey::Up),
        KeyCode::ArrowRight => Some(VirtualKey::Right),
        KeyCode::ArrowDown => Some(VirtualKey::Down),
        KeyCode::Insert => Some(VirtualKey::Insert),
        KeyCode::Delete => Some(VirtualKey::Delete),

        KeyCode::Digit0 => Some(VirtualKey::Key0),
        KeyCode::Digit1 => Some(VirtualKey::Key1),
        KeyCode::Digit2 => Some(VirtualKey::Key2),
        KeyCode::Digit3 => Some(VirtualKey::Key3),
        KeyCode::Digit4 => Some(VirtualKey::Key4),
        KeyCode::Digit5 => Some(VirtualKey::Key5),
        KeyCode::Digit6 => Some(VirtualKey::Key6),
        KeyCode::Digit7 => Some(VirtualKey::Key7),
        KeyCode::Digit8 => Some(VirtualKey::Key8),
        KeyCode::Digit9 => Some(VirtualKey::Key9),

        KeyCode::KeyA => Some(VirtualKey::A),
        KeyCode::KeyB => Some(VirtualKey::B),
        KeyCode::KeyC => Some(VirtualKey::C),
        KeyCode::KeyD => Some(VirtualKey::D),
        KeyCode::KeyE => Some(VirtualKey::E),
        KeyCode::KeyF => Some(VirtualKey::F),
        KeyCode::KeyG => Some(VirtualKey::G),
        KeyCode::KeyH => Some(VirtualKey::H),
        KeyCode::KeyI => Some(VirtualKey::I),
        KeyCode::KeyJ => Some(VirtualKey::J),
        KeyCode::KeyK => Some(VirtualKey::K),
        KeyCode::KeyL => Some(VirtualKey::L),
        KeyCode::KeyM => Some(VirtualKey::M),
        KeyCode::KeyN => Some(VirtualKey::N),
        KeyCode::KeyO => Some(VirtualKey::O),
        KeyCode::KeyP => Some(VirtualKey::P),
        KeyCode::KeyQ => Some(VirtualKey::Q),
        KeyCode::KeyR => Some(VirtualKey::R),
        KeyCode::KeyS => Some(VirtualKey::S),
        KeyCode::KeyT => Some(VirtualKey::T),
        KeyCode::KeyU => Some(VirtualKey::U),
        KeyCode::KeyV => Some(VirtualKey::V),
        KeyCode::KeyW => Some(VirtualKey::W),
        KeyCode::KeyX => Some(VirtualKey::X),
        KeyCode::KeyY => Some(VirtualKey::Y),
        KeyCode::KeyZ => Some(VirtualKey::Z),

        KeyCode::Numpad0 => Some(VirtualKey::Numpad0),
        KeyCode::Numpad1 => Some(VirtualKey::Numpad1),
        KeyCode::Numpad2 => Some(VirtualKey::Numpad2),
        KeyCode::Numpad3 => Some(VirtualKey::Numpad3),
        KeyCode::Numpad4 => Some(VirtualKey::Numpad4),
        KeyCode::Numpad5 => Some(VirtualKey::Numpad5),
        KeyCode::Numpad6 => Some(VirtualKey::Numpad6),
        KeyCode::Numpad7 => Some(VirtualKey::Numpad7),
        KeyCode::Numpad8 => Some(VirtualKey::Numpad8),
        KeyCode::Numpad9 => Some(VirtualKey::Numpad9),
        KeyCode::NumpadMultiply => Some(VirtualKey::Multiply),
        KeyCode::NumpadAdd => Some(VirtualKey::Add),
        KeyCode::NumpadSubtract => Some(VirtualKey::Subtract),
        KeyCode::NumpadDecimal => Some(VirtualKey::Decimal),
        KeyCode::NumpadDivide => Some(VirtualKey::Divide),

        KeyCode::F1 => Some(VirtualKey::F1),
        KeyCode::F2 => Some(VirtualKey::F2),
        KeyCode::F3 => Some(VirtualKey::F3),
        KeyCode::F4 => Some(VirtualKey::F4),
        KeyCode::F5 => Some(VirtualKey::F5),
        KeyCode::F6 => Some(VirtualKey::F6),
        KeyCode::F7 => Some(VirtualKey::F7),
        KeyCode::F8 => Some(VirtualKey::F8),
        KeyCode::F9 => Some(VirtualKey::F9),
        KeyCode::F10 => Some(VirtualKey::F10),
        KeyCode::F11 => Some(VirtualKey::F11),
        KeyCode::F12 => Some(VirtualKey::F12),

        KeyCode::Semicolon => Some(VirtualKey::Oem1),
        KeyCode::Equal => Some(VirtualKey::OemPlus),
        KeyCode::Comma => Some(VirtualKey::OemComma),
        KeyCode::Minus => Some(VirtualKey::OemMinus),
        KeyCode::Period => Some(VirtualKey::OemPeriod),
        KeyCode::Slash => Some(VirtualKey::Oem2),
        KeyCode::Backquote => Some(VirtualKey::Oem3),
        KeyCode::BracketLeft => Some(VirtualKey::Oem4),
        KeyCode::Backslash => Some(VirtualKey::Oem5),
        KeyCode::BracketRight => Some(VirtualKey::Oem6),
        KeyCode::Quote => Some(VirtualKey::Oem7),
        _ => None,
    }
}

/// Compute aspect-ratio-preserving NDC scale `[scale_x, scale_y]` for a `794x550` viewport inside
/// a physical window of `(win_w, win_h)`.
pub fn letterbox_ndc_scale(win_w: u32, win_h: u32) -> [f32; 2] {
    if win_w == 0 || win_h == 0 {
        return [1.0, 1.0];
    }
    let target_aspect = (FB_WIDTH as f32) / (FB_HEIGHT as f32);
    let window_aspect = (win_w as f32) / (win_h as f32);
    if window_aspect > target_aspect {
        // Pillarbox (bars left/right)
        [target_aspect / window_aspect, 1.0]
    } else {
        // Letterbox (bars top/bottom)
        [1.0, window_aspect / target_aspect]
    }
}

/// The largest centred rectangle with the picture's proportions inside a window, in whole pixels.
pub fn letterbox_rect(win_w: u32, win_h: u32) -> PictureRect {
    let [sx, sy] = letterbox_ndc_scale(win_w, win_h);
    let fit = |win: u32, scale: f32| ((win as f32 * scale).round() as u32).min(win);
    let (w, h) = (fit(win_w, sx), fit(win_h, sy));
    PictureRect {
        x: (win_w - w) / 2,
        y: (win_h - h) / 2,
        w,
        h,
    }
}

/// Map physical window cursor coordinates into clamped `794x550` logical coordinates, respecting
/// aspect-ratio letterboxing/pillarboxing.
pub fn map_cursor_to_logical(phys_x: f64, phys_y: f64, win_w: u32, win_h: u32) -> (i32, i32) {
    if win_w == 0 || win_h == 0 {
        return (0, 0);
    }
    let [sx, sy] = letterbox_ndc_scale(win_w, win_h);
    let view_w = (win_w as f64) * (sx as f64);
    let view_h = (win_h as f64) * (sy as f64);
    let off_x = ((win_w as f64) - view_w) * 0.5;
    let off_y = ((win_h as f64) - view_h) * 0.5;

    let nx = ((phys_x - off_x) / view_w).clamp(0.0, 1.0);
    let ny = ((phys_y - off_y) / view_h).clamp(0.0, 1.0);
    let lx = ((nx * (FB_WIDTH as f64)).floor() as i32).clamp(0, (FB_WIDTH - 1) as i32);
    let ly = ((ny * (FB_HEIGHT as f64)).floor() as i32).clamp(0, (FB_HEIGHT - 1) as i32);
    (lx, ly)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_core_and_numpad_keys() {
        assert_eq!(keycode_to_vk(KeyCode::KeyW), Some(VirtualKey::W));
        assert_eq!(keycode_to_vk(KeyCode::ArrowUp), Some(VirtualKey::Up));
        assert_eq!(keycode_to_vk(KeyCode::Numpad8), Some(VirtualKey::Numpad8));
        assert_eq!(keycode_to_vk(KeyCode::NumpadAdd), Some(VirtualKey::Add));
        assert_eq!(keycode_to_vk(KeyCode::Insert), Some(VirtualKey::Insert));
        assert_eq!(keycode_to_vk(KeyCode::Home), Some(VirtualKey::Home));
        assert_eq!(keycode_to_vk(KeyCode::Delete), Some(VirtualKey::Delete));
        assert_eq!(keycode_to_vk(KeyCode::F11), Some(VirtualKey::F11));
    }

    #[test]
    fn maps_letterboxed_4k_cursor_coordinates() {
        // 1920x1080 pillarboxed around 794:550 (~1559.13 x 1080 centered at x=180.44..1739.56)
        let [sx, sy] = letterbox_ndc_scale(1920, 1080);
        assert!(sx < 1.0 && (sy - 1.0).abs() < 1e-6);
        let center = map_cursor_to_logical(960.0, 540.0, 1920, 1080);
        assert!((center.0 - 397).abs() <= 1);
        assert!((center.1 - 275).abs() <= 1);
        assert_eq!(map_cursor_to_logical(0.0, 0.0, 1920, 1080), (0, 0));
        assert_eq!(
            map_cursor_to_logical(1920.0, 1080.0, 1920, 1080),
            (793, 549)
        );
    }
    #[test]
    fn picture_fills_the_window_in_whole_pixels() {
        let rect = |x, y, w, h| PictureRect { x, y, w, h };
        assert_eq!(letterbox_rect(794, 550), rect(0, 0, 794, 550));
        assert_eq!(letterbox_rect(1588, 1100), rect(0, 0, 1588, 1100));
        assert_eq!(letterbox_rect(1920, 1080), rect(180, 0, 1559, 1080));
        assert_eq!(letterbox_rect(794, 1000), rect(0, 225, 794, 550));
        assert_eq!(letterbox_rect(1, 1), rect(0, 0, 1, 1));
    }
}
