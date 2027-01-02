//! The icon of the window, which is that of the game. Windows takes it from the program, where
//! `build.rs` has put it. On macOS it belongs to the app, not to the window.

use lf2_core::constants::Edition;
use winit::window::{Window, WindowAttributes};

#[cfg(windows)]
mod windows {
    use super::Edition;
    use winit::dpi::PhysicalSize;
    use winit::platform::windows::IconExtWindows;
    use winit::window::Icon;

    /// There is none if the program was built without icons.
    fn load(edition: Edition, side: f64) -> Option<Icon> {
        let number = match edition {
            Edition::Ntsd => 2,
            _ => 1,
        };
        let side = side.round() as u32;
        Icon::from_resource(number, Some(PhysicalSize::new(side, side))).ok()
    }

    /// The ones for the title and for the taskbar.
    pub fn both(edition: Edition, scale: f64) -> (Option<Icon>, Option<Icon>) {
        (load(edition, 16.0 * scale), load(edition, 32.0 * scale))
    }
}

/// Gives a new window the icon of `edition`, on a screen that enlarges everything by `scale`.
#[cfg_attr(not(windows), allow(unused_variables))]
pub fn with_icon(attributes: WindowAttributes, edition: Edition, scale: f64) -> WindowAttributes {
    #[cfg(windows)]
    {
        use winit::platform::windows::WindowAttributesExtWindows;
        let (small, large) = windows::both(edition, scale);
        attributes.with_window_icon(small).with_taskbar_icon(large)
    }
    #[cfg(not(windows))]
    attributes
}

/// Another edition is played in the window from now on.
#[cfg_attr(not(windows), allow(unused_variables))]
pub fn change(window: &Window, edition: Edition) {
    #[cfg(windows)]
    {
        use winit::platform::windows::WindowExtWindows;
        let (small, large) = windows::both(edition, window.scale_factor());
        window.set_window_icon(small);
        window.set_taskbar_icon(large);
    }
}
