//! Where the port differs from the original on purpose. The reasons are in
//! `docs/original-parity.md`, and a place that is added or removed here belongs there as well.

use crate::finding::Finding;
use lf2_core::Edition::{self, Kate1, Kate2, Kate3, Ntsd};

const REASONS: &str = "docs/original-parity.md";

type Place = (&'static [Edition], u32, &'static [u32]);

/// Editions, object and frames of what the authors mistyped and only the port reads as meant.
pub const FRAMES: [Place; 16] = [
    // The number is missing.
    (&[Kate2, Kate3], 30, &[319]),
    // The name is missing.
    (&[Kate1, Kate2, Kate3], 7, &[317]),
    (&[Kate1, Kate2, Kate3], 4, &[332, 333]),
    (&[Ntsd], 220, &[10, 20, 30, 31]),
    (&[Ntsd], 446, &[10, 20, 30, 31]),
    // The end of a frame is mistyped, so that the original loses the next one.
    (&[Kate1, Kate2, Kate3], 225, &[153, 154, 173, 174]),
    (&[Ntsd], 10, &[292, 293]),
    (&[Ntsd], 416, &[66, 67]),
    // The end of an attack is missing, so that the original reads on into the next frame.
    (&[Ntsd], 500, &[48, 49]),
    (&[Ntsd], 501, &[48, 49]),
    (&[Ntsd], 502, &[48, 49]),
    (&[Ntsd], 120, &[49]),
    (&[Ntsd], 506, &[49]),
    // `wait:01` without a space, and frames that have no `wait:` at all. Both read as 1, not 0.
    (&[Ntsd], 200, &[86]),
    (&[Ntsd], 401, &[30, 40]),
    (&[Ntsd], 422, &[49]),
];

pub fn mark(edition: Edition, findings: &mut [Finding]) {
    for finding in findings {
        let number = |key| finding.number(key).and_then(|n| u32::try_from(n).ok());
        let kept = match finding.issue {
            "read-differently" | "frame-only-in-port" => FRAMES.iter().any(|place| {
                place.0.contains(&edition)
                    && number("object") == Some(place.1)
                    && number("frame").is_some_and(|frame| place.2.contains(&frame))
            }),
            // Drawn in the usual colours rather than not at all.
            "shifted-only-in-port" => true,
            _ => false,
        };
        if kept {
            finding.known = Some(REASONS);
        }
    }
}
