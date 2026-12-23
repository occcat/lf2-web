//! 64-bit collision AABB primitives safe against Win32 VC6 32-bit wrapped coordinates.

/// Axis-aligned 2D bounding box with `i64` coordinates to prevent `i32` subtraction overflow
/// when mods encode off-screen condition channels via VC6 32-bit wrapped integers.
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq, Hash)]
pub struct Aabb64 {
    pub x: i64,
    pub y: i64,
    pub w: i64,
    pub h: i64,
}

impl Aabb64 {
    #[inline]
    pub const fn new(x: i64, y: i64, w: i64, h: i64) -> Self {
        Self { x, y, w, h }
    }

    #[inline]
    pub const fn from_i32(x: i32, y: i32, w: i32, h: i32) -> Self {
        Self {
            x: x as i64,
            y: y as i64,
            w: w as i64,
            h: h as i64,
        }
    }

    /// Checks whether two bounding boxes overlap using exact LF2 `0x004171c0` semantics.
    #[inline]
    pub const fn overlaps(&self, other: &Aabb64) -> bool {
        is_itr_bdy_overlap(
            self.x, self.y, self.w, self.h, other.x, other.y, other.w, other.h,
        )
    }

    #[inline]
    pub const fn center_x(&self) -> i64 {
        self.x + self.w / 2
    }

    #[inline]
    pub const fn center_y(&self) -> i64 {
        self.y + self.h / 2
    }
}

/// 2D bounding box intersection between BDY and ITR using overflow-safe arithmetic.
///
/// Parity: `0x004171c0` (`is_itr_bdy_overlap`, widened to `i64` so VC6-wrapped coordinates such as
/// `-604552159` or `i32::MIN` never wrap on subtraction).
#[inline]
#[allow(clippy::too_many_arguments)]
pub const fn is_itr_bdy_overlap(
    bx: i64,
    by: i64,
    bw: i64,
    bh: i64,
    ix: i64,
    iy: i64,
    iw: i64,
    ih: i64,
) -> bool {
    let dx1 = (ix as i128) - (bx as i128);
    let dx2 = (bx as i128) - (ix as i128);
    if dx1 < (bw as i128) && dx2 < (iw as i128) {
        let dy1 = (iy as i128) - (by as i128);
        let dy2 = (by as i128) - (iy as i128);
        return dy1 < (bh as i128) && dy2 < (ih as i128);
    }
    false
}

/// Clamps computed hit-spark world coordinates to `[-100_000, 100_000]` after `i64` intersection math.
#[inline]
pub const fn clamp_spark_coord(val: i64) -> i32 {
    if val > 100_000 {
        100_000
    } else if val < -100_000 {
        -100_000
    } else {
        val as i32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn basic_overlap_and_touching_edges() {
        let a = Aabb64::from_i32(10, 20, 30, 40);
        let b = Aabb64::from_i32(39, 59, 10, 10);
        let c = Aabb64::from_i32(40, 20, 10, 10);
        assert!(a.overlaps(&b));
        assert!(!a.overlaps(&c), "touching edge is non-overlapping in LF2");
    }

    #[test]
    fn vc6_wrapped_extreme_coordinates_never_overflow() {
        // Real NTSD wrapped channel coordinate (-6842487454687 -> -604552159) vs normal player y = 0
        let player_bdy = Aabb64::from_i32(100, -80, 40, 80);
        let offscreen_itr = Aabb64::from_i32(100, -604_552_159, 50, 50);
        assert!(!player_bdy.overlaps(&offscreen_itr));

        // Extreme i32::MIN vs i32::MAX would overflow signed 32-bit subtraction
        let min_box = Aabb64::from_i32(i32::MIN, i32::MIN, 50, 50);
        let max_box = Aabb64::from_i32(i32::MAX - 10, i32::MAX - 10, 50, 50);
        assert!(!min_box.overlaps(&max_box));
        assert!(min_box.overlaps(&Aabb64::from_i32(i32::MIN + 10, i32::MIN + 10, 5, 5)));
        assert_eq!(clamp_spark_coord(-604_552_159), -100_000);
        assert_eq!(clamp_spark_coord(500), 500);
    }
}
