//! The `RenderCommand` stream that scenes record and every renderer draws.

use crate::sprite::Rect;

/// Opaque handle to a loaded texture inside `TextureCache`.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TextureId(pub u32);

/// Blend mode shared across software and GPU backends.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash)]
pub enum BlendMode {
    /// Standard source-over alpha blending.
    #[default]
    Alpha,
    /// Direct opaque copy (ignores alpha / replaces destination).
    Opaque,
    /// Additive glow blend for hit sparks / energy flashes.
    Additive,
}

/// Platform-independent drawing command consumed by [`crate::Software794x550Renderer`] and, for
/// GPUs, by [`crate::FrameComposer`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RenderCommand {
    /// Clears the entire `794×550` surface to `0x00RRGGBB`.
    Clear { rgb24: u32 },
    /// Solid or translucent axis-aligned filled rectangle.
    FillRect {
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        rgba: u32,
        blend: BlendMode,
    },
    /// 1px axis-aligned rectangle outline.
    StrokeRect {
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        rgba: u32,
        blend: BlendMode,
    },
    /// Blits a cached texture or subrect with optional horizontal flip and alpha modulation.
    BlitSprite {
        texture: TextureId,
        src: Option<Rect>,
        dst_x: i32,
        dst_y: i32,
        flip_x: bool,
        alpha: u8,
        blend: BlendMode,
    },
    /// Draws text with the built-in 8×10 font and optional drop shadow.
    DrawText {
        text: String,
        x: i32,
        y: i32,
        rgba: u32,
        scale: i32,
        shadow: bool,
    },
    /// Draws text with the built-in 8×10 font on an opaque BGR background box (`0x00401290`).
    DrawTextOpaque {
        text: String,
        x: i32,
        y: i32,
        bg_bgr: u32,
        fg_bgr: u32,
        scale: i32,
    },
}
