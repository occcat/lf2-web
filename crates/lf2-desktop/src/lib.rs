#![forbid(unsafe_code)]
#![warn(clippy::unwrap_used, clippy::expect_used)]

//! LF2 64-bit Cross-Platform Native Desktop Host (macOS Metal / Windows DX12 / Linux Vulkan).
//!
//! 100% pure Rust with zero C/C++ runtime dependencies:
//! - Windowing & input: `winit 0.30`
//! - Gamepads: `gilrs 0.11` on Windows and macOS
//! - Presentation: `wgpu 30` draws the `794x550` picture (or uploads the one of the software
//!   rasterizer) and enlarges it to the window
//! - Low-latency audio: `cpal 0.18` (`128`-frame buffer with graceful silent fallback)
//! - MP3 BGM playback: `symphonia` (`mp3` + `pcm`, pure Rust)
//! - Hot-reload watcher: `notify 9`

pub mod android_pads;
pub mod app_host;
pub mod bgm;
#[cfg(not(target_arch = "wasm32"))]
mod borrow;
pub mod cli;
#[cfg(not(target_arch = "wasm32"))]
pub mod clipboard;
#[cfg(not(target_arch = "wasm32"))]
pub mod direct;
#[cfg(test)]
mod file_relay_double;
pub mod host;
mod icon;
#[cfg(not(target_arch = "wasm32"))]
mod incoming;
#[cfg(not(target_arch = "wasm32"))]
mod lend;
pub mod library;
#[cfg(not(target_arch = "wasm32"))]
pub mod netplay;
pub mod notice;
#[cfg(not(target_arch = "wasm32"))]
pub mod room;
#[cfg(not(target_arch = "wasm32"))]
mod room_host;
#[cfg(not(target_arch = "wasm32"))]
pub mod room_link;
pub mod saved_choice;
pub mod saved_controls;
pub mod saved_servers;
pub mod saved_touch;
pub mod sfx;
mod touch_host;
pub mod touch_keys;
pub mod touch_panel;

pub use app_host::AppDesktopHost;
pub use library::Library;

#[cfg(not(target_arch = "wasm32"))]
pub mod audio;
#[cfg(not(target_arch = "wasm32"))]
pub mod compositor;
pub mod gamepads;
#[cfg(not(target_arch = "wasm32"))]
pub mod gpu;
#[cfg(not(target_arch = "wasm32"))]
pub mod input;
#[cfg(not(target_arch = "wasm32"))]
pub mod offscreen;
#[cfg(not(target_arch = "wasm32"))]
mod on_time;
pub mod overlay;
pub mod overlay_text;
#[cfg(not(target_arch = "wasm32"))]
pub mod pacing;
pub mod places;
pub mod runner;
#[cfg(not(target_arch = "wasm32"))]
pub mod scaler;
#[cfg(not(target_arch = "wasm32"))]
mod start;
#[cfg(not(target_arch = "wasm32"))]
pub mod system;
#[cfg(not(target_arch = "wasm32"))]
pub mod watcher;

#[cfg(not(target_arch = "wasm32"))]
pub use runner::{run_headless, run_with_host, HeadlessSummary};
#[cfg(not(target_arch = "wasm32"))]
pub use start::run_game;
