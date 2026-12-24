//! When the windowed event loop presents, and how long it may sleep. Kept free of `winit` and
//! `wgpu` so the rules can be tested without a window.

use crate::gpu::PresentOutcome;

/// Longest sleep while an audio device is playing: the sound-effect ring holds about 46 ms.
const AUDIO_REFILL_MS: f64 = 16.0;

/// Tracks what the window shows. The host's `frame_serial` says what it should show.
#[derive(Debug, Default)]
pub struct PresentGate {
    /// Picture on screen; `None` if the window has to be painted again.
    shown: Option<u32>,
    occluded: bool,
    /// The surface refused the last frame. Wait for the next logic tick instead of spinning.
    backing_off: bool,
}

impl PresentGate {
    /// The window contents were lost or no longer fit (resize, becoming visible again).
    pub fn invalidate(&mut self) {
        self.shown = None;
        self.backing_off = false;
    }

    pub fn set_occluded(&mut self, occluded: bool) {
        self.occluded = occluded;
        if !occluded {
            self.invalidate();
        }
    }

    /// Call when a logic tick was due, so a refused frame is tried again.
    pub fn on_logic_tick(&mut self) {
        self.backing_off = false;
    }

    /// Whether picture `serial` is on screen already.
    pub fn is_shown(&self, serial: u32) -> bool {
        self.shown == Some(serial)
    }

    /// Whether the window needs a repaint: the current picture is not on screen yet, or the host
    /// wants to draw another one before the next logic tick.
    pub fn needs_redraw(&self, serial: u32, host_wants_frame: bool) -> bool {
        !self.occluded && !self.backing_off && (host_wants_frame || !self.is_shown(serial))
    }

    pub fn finish(&mut self, serial: u32, outcome: PresentOutcome) {
        match outcome {
            PresentOutcome::Presented => self.shown = Some(serial),
            PresentOutcome::Skipped => self.backing_off = true,
        }
    }
}

/// How long the event loop may sleep when `ms_until_next_step` are left before the next tick.
pub fn sleep_ms(ms_until_next_step: f64, audio_playing: bool) -> f64 {
    if audio_playing {
        ms_until_next_step.min(AUDIO_REFILL_MS)
    } else {
        ms_until_next_step
    }
    .max(0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presents_each_picture_once() {
        let mut gate = PresentGate::default();
        assert!(gate.needs_redraw(7, false), "nothing shown yet");
        gate.finish(7, PresentOutcome::Presented);
        assert!(!gate.needs_redraw(7, false));
        assert!(gate.needs_redraw(8, false));
        assert!(gate.needs_redraw(7, true), "interpolation or menu input");
    }

    #[test]
    fn repaints_after_resize_and_when_visible_again() {
        let mut gate = PresentGate::default();
        gate.finish(1, PresentOutcome::Presented);
        gate.invalidate();
        assert!(gate.needs_redraw(1, false));
        gate.finish(1, PresentOutcome::Presented);

        gate.set_occluded(true);
        assert!(
            !gate.needs_redraw(2, true),
            "hidden windows are not painted"
        );
        gate.set_occluded(false);
        assert!(gate.needs_redraw(1, false));
    }

    #[test]
    fn refused_frame_waits_for_the_next_tick() {
        let mut gate = PresentGate::default();
        gate.finish(3, PresentOutcome::Skipped);
        assert!(!gate.needs_redraw(3, true), "no busy retry");
        gate.on_logic_tick();
        assert!(gate.needs_redraw(3, false), "the picture is still missing");
    }

    #[test]
    fn sleeps_until_the_next_tick_unless_audio_needs_refilling() {
        assert_eq!(sleep_ms(33.0, false), 33.0);
        assert_eq!(sleep_ms(33.0, true), AUDIO_REFILL_MS);
        assert_eq!(sleep_ms(5.0, true), 5.0);
        assert_eq!(sleep_ms(-1.0, false), 0.0);
    }
}
