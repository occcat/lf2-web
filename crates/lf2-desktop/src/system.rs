//! What the systems do differently around the game, as far as `winit`, `wgpu` and `cpal` leave it to
//! the program.

use winit::event_loop::EventLoop;

use crate::gamepads::Gamepads;
use crate::host::DesktopEngineHost;

/// The system that the game runs on.
pub trait System {
    /// The event loop for the window. A run without a window does not ask for it.
    fn event_loop(&mut self) -> Result<EventLoop<()>, String>;

    fn gamepads(&mut self) -> Gamepads;

    /// Called each time before the game goes on. Here the system can pass on what it was told apart
    /// from the events of the window, and see what the game wants from it.
    fn attend(&mut self, _host: &mut dyn DesktopEngineHost) {}
}

/// Windows, macOS or Linux.
pub struct Computer;

impl System for Computer {
    fn event_loop(&mut self) -> Result<EventLoop<()>, String> {
        EventLoop::new().map_err(|err| format!("winit EventLoop::new failed: {err}"))
    }

    fn gamepads(&mut self) -> Gamepads {
        Gamepads::of_system()
    }
}
