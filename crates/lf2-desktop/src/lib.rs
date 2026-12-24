#![forbid(unsafe_code)]
#![warn(clippy::unwrap_used, clippy::expect_used)]

//! LF2 64-bit Cross-Platform Native Desktop Host (macOS Metal / Windows DX12 / Linux Vulkan).
//!
//! 100% pure Rust with zero C/C++ runtime dependencies:
//! - Windowing & input: `winit 0.30`
//! - GPU rendering: `wgpu 30` (both `794x550` RGBA8888 presenter & `2048x2048xN` `Texture2DArray` instanced quad shader)
//! - Low-latency audio: `cpal 0.18` (`128`-frame buffer with graceful silent fallback)
//! - MP3 BGM playback: `symphonia` (`mp3` + `pcm`, pure Rust)
//! - Hot-reload watcher: `notify 9`

pub mod app_host;
pub mod bgm;
pub mod cli;
pub mod host;
pub mod sfx;

pub use app_host::{mount_assets_into_vfs, AppDesktopHost};

#[cfg(not(target_arch = "wasm32"))]
pub mod audio;
#[cfg(not(target_arch = "wasm32"))]
pub mod gpu;
#[cfg(not(target_arch = "wasm32"))]
pub mod input;
#[cfg(not(target_arch = "wasm32"))]
pub mod pacing;
pub mod runner;
#[cfg(not(target_arch = "wasm32"))]
pub mod watcher;

#[cfg(not(target_arch = "wasm32"))]
pub use runner::{run_headless, run_with_host, HeadlessSummary};
