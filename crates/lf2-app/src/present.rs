//! Presentation scheduling: decides when [`Lf2App`] has to draw, and tells hosts when there is
//! something new to show.
//!
//! Logic runs at a fixed 30 Hz while displays refresh at 60–240 Hz, so most display frames have
//! nothing new. The contract, for the software framebuffer as well as any GPU backend:
//!
//! * Everything that can change the picture calls [`Lf2App::request_redraw`]: finished logic
//!   ticks, menu input and cursor movement, display toggles, hot-reloaded assets. Code that edits
//!   public fields such as `app.renderer` directly has to call it as well.
//! * [`Lf2App::tick_with_dt_ms`] draws only if [`Lf2App::needs_render`], so at most once per call
//!   however many logic ticks it ran. [`Lf2App::render`] always draws.
//! * Every draw changes [`Lf2App::frame_serial`]. Hosts remember the serial they last presented
//!   and upload/present only when it differs. A host that lost its surface contents (resize,
//!   context loss) presents the current picture again without asking for a redraw.
//! * [`Lf2App::ms_until_next_step`] tells hosts that own their event loop how long they may sleep.
//!   A host may also pass [`Lf2App::tick_with_dt_ms`] any smaller step, for example once per
//!   display frame; logic ticks still run at the same times.
//!
//! Drawing never advances game or animation state. Background layers and hit sparks move with
//! simulated ticks, so the same tick can be drawn zero, one, or many times.

use crate::battle_render::has_layered_background;
use crate::engine::Lf2App;
use lf2_core::TICK_STEP_BATTLE_MS;
use lf2_data::{AssetDb, BackgroundDef};

const TICK_STEP_FAST_MS: f64 = 3.0;
/// Shortest sleep suggested to hosts. F5 fast-forward ticks are bundled into one picture per
/// this many milliseconds instead of waking the host for each of them.
const MIN_PICTURE_MS: f64 = 16.0;

/// Redraw bookkeeping owned by [`Lf2App`].
#[derive(Clone, Copy, Debug)]
pub(crate) struct PresentState {
    dirty: bool,
    serial: u32,
    /// The last finished tick left a battle on a layered background, so the counter value that
    /// belongs to it is used up and the next simulated tick moves on to the following one.
    bg_anim_due: bool,
}

impl PresentState {
    pub(crate) const fn new() -> Self {
        Self {
            dirty: true,
            serial: 0,
            bg_anim_due: false,
        }
    }
}

impl Lf2App {
    /// Marks the current picture as outdated. Cheap; may be called any number of times.
    #[inline]
    pub fn request_redraw(&mut self) {
        self.present.dirty = true;
    }

    /// Whether the next [`Self::tick_with_dt_ms`] draws even if no logic tick is due: something
    /// called [`Self::request_redraw`], or sub-tick interpolation is moving a battle.
    #[inline]
    pub fn needs_render(&self) -> bool {
        self.present.dirty || self.is_interpolating()
    }

    /// Whether every display frame shows different (interpolated) positions.
    #[inline]
    pub fn is_interpolating(&self) -> bool {
        self.subtick_interpolation && self.in_battle()
    }

    /// Number of pictures drawn so far (wrapping). Compare for equality only.
    #[inline]
    pub fn frame_serial(&self) -> u32 {
        self.present.serial
    }

    /// Milliseconds a host may wait before it has to call [`Self::tick_with_dt_ms`] again to keep
    /// the logic on time.
    pub fn ms_until_next_step(&self) -> f64 {
        if self.is_prewarming() {
            return 0.0;
        }
        let step = self.logic_step_ms().max(MIN_PICTURE_MS);
        if self.online.active {
            // Lockstep ticks run when `online_step` is called, not on this clock.
            return step;
        }
        (step - self.accumulator_ms).max(0.0)
    }

    /// Current logic tick length: `33ms`, `3ms` in F5 fast-forward, or paced by rollback netplay.
    pub(crate) fn logic_step_ms(&self) -> f64 {
        if let Some(rb) = self.rollback.as_ref() {
            let pacing_ms = f64::from(rb.last_report.recommended_pacing_us) / 1000.0;
            (TICK_STEP_BATTLE_MS as f64 + pacing_ms).max(16.0)
        } else if self.in_battle() && self.world.fast_forward {
            TICK_STEP_FAST_MS
        } else {
            TICK_STEP_BATTLE_MS as f64
        }
    }

    pub(crate) fn mark_presented(&mut self) {
        self.present.dirty = false;
        self.present.serial = self.present.serial.wrapping_add(1);
    }

    /// Ends one logic tick of any kind (local, lockstep online, rollback, menu).
    pub(crate) fn finish_logic_tick(&mut self) {
        self.request_redraw();
        self.prewarm.ticked = true;
        self.plan_surprises();
        self.present.bg_anim_due = self.in_battle()
            && self.db.as_ref().is_some_and(|db| {
                has_layered_background(active_background(
                    db,
                    self.active_bg_id,
                    self.world.bg_index,
                ))
            });
    }

    /// Moves the background animation by one tick. Called for simulated ticks only, so F1 pause
    /// freezes it and each F2 single-stepped tick moves it once.
    pub(crate) fn advance_bg_anim(&mut self) {
        if std::mem::take(&mut self.present.bg_anim_due) {
            self.renderer.advance_bg_anim();
        }
    }

    /// Restarts the background animation; the next simulated tick shows its first phase.
    pub(crate) fn reset_bg_anim(&mut self) {
        self.renderer.reset_bg_anim();
        self.present.bg_anim_due = false;
    }
}

/// Resolves the arena shown for `active_bg_id`, falling back to the world's index and then to
/// the built-in Default Arena.
pub(crate) fn active_background(
    db: &AssetDb,
    active_bg_id: i32,
    bg_index: usize,
) -> &BackgroundDef {
    db.background_by_id(active_bg_id)
        .or_else(|| db.backgrounds.get(bg_index))
        .unwrap_or(&db.default_arena)
}
