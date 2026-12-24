//! Elementary functions made of nothing but IEEE basic operations and square roots, which every
//! platform rounds alike. The standard library asks the system's math library instead, and those
//! disagree in the last digits.
//!
//! Results are within a few units in the last place, `pow` within about 13 digits. `sin`, `cos`
//! and `tan` of angles beyond a million are less exact, but still the same everywhere.

use std::f64::consts::{FRAC_PI_2, FRAC_PI_4, PI, SQRT_2, TAU};

const LN_2_HIGH: f64 = f64::from_bits(0x3fe6_2e42_fee0_0000);
const LN_2_LOW: f64 = f64::from_bits(0x3dea_39ef_3579_3c76);

/// `c[0] + c[1] z + c[2] z^2 ...`
fn polynomial<const N: usize>(z: f64, c: &[f64; N]) -> f64 {
    c.iter().rev().fold(0.0, |sum, c| sum * z + c)
}

/// `1 / start!, -1 / (start + 2)!, 1 / (start + 4)! ...`
const fn alternating_factorials<const N: usize>(start: u32) -> [f64; N] {
    let mut c = [0.0; N];
    let (mut factorial, mut n, mut i) = (1.0, 1, 0);
    while i < N {
        while n <= start + 2 * i as u32 {
            factorial *= n as f64;
            n += 1;
        }
        c[i] = if i % 2 == 0 { 1.0 } else { -1.0 } / factorial;
        i += 1;
    }
    c
}

/// `sign^i / (2 i + 1)`, the coefficients of the arc tangent and of the logarithm.
const fn odd_reciprocals<const N: usize>(sign: f64) -> [f64; N] {
    let mut c = [0.0; N];
    let (mut s, mut i) = (1.0, 0);
    while i < N {
        c[i] = s / (2 * i + 1) as f64;
        s *= sign;
        i += 1;
    }
    c
}

/// Sine and cosine.
fn sin_cos(x: f64) -> (f64, f64) {
    // pi / 2 in three parts. The first two are short enough to be multiplied without rounding.
    const PARTS: [f64; 3] = [
        f64::from_bits(0x3ff9_21fb_5440_0000),
        f64::from_bits(0x3dd0_b461_1a60_0000),
        f64::from_bits(0x3ba3_198a_2e03_7073),
    ];
    const SIN: [f64; 9] = alternating_factorials(3);
    const COS: [f64; 9] = alternating_factorials(4);

    let x = if x.abs() > 1e6 { x % TAU } else { x };
    let quarters = (x / FRAC_PI_2 + 0.5).floor();
    let r = PARTS.iter().fold(x, |r, part| r - quarters * part);
    let z = r * r;
    let sin = r - r * z * polynomial(z, &SIN);
    let cos = 1.0 - (0.5 * z - z * z * polynomial(z, &COS));
    match quarters.rem_euclid(4.0) as u8 {
        0 => (sin, cos),
        1 => (cos, -sin),
        2 => (-sin, -cos),
        _ => (-cos, sin),
    }
}

pub fn sin(x: f64) -> f64 {
    if x == 0.0 {
        return x;
    }
    sin_cos(x).0
}

pub fn cos(x: f64) -> f64 {
    sin_cos(x).1
}

pub fn tan(x: f64) -> f64 {
    if x == 0.0 {
        return x;
    }
    let (sin, cos) = sin_cos(x);
    sin / cos
}

pub fn atan(x: f64) -> f64 {
    const SERIES: [f64; 13] = odd_reciprocals(-1.0);
    let size = x.abs();
    if x.is_nan() || size < 1e-9 {
        return x;
    }
    let mut t = if size > 1.0 { 1.0 / size } else { size };
    // atan(t) = 2 atan(t / (1 + sqrt(1 + t^2))), twice.
    for _ in 0..2 {
        t /= 1.0 + (1.0 + t * t).sqrt();
    }
    let angle = 4.0 * t * polynomial(t * t, &SERIES);
    let angle = if size > 1.0 { FRAC_PI_2 - angle } else { angle };
    angle.copysign(x)
}

pub fn atan2(y: f64, x: f64) -> f64 {
    if x.is_nan() || y.is_nan() {
        return f64::NAN;
    }
    let angle = if y == 0.0 {
        0.0
    } else if x.is_infinite() && y.is_infinite() {
        FRAC_PI_4
    } else {
        atan((y / x).abs())
    };
    let angle = if x.is_sign_negative() {
        PI - angle
    } else {
        angle
    };
    angle.copysign(y)
}

pub fn asin(x: f64) -> f64 {
    atan2(x, ((1.0 - x) * (1.0 + x)).sqrt())
}

pub fn acos(x: f64) -> f64 {
    atan2(((1.0 - x) * (1.0 + x)).sqrt(), x)
}

pub fn exp(x: f64) -> f64 {
    const SERIES: [f64; 15] = {
        let mut c = [1.0; 15];
        let mut i = 1;
        while i < 15 {
            c[i] = c[i - 1] / i as f64;
            i += 1;
        }
        c
    };
    if x.is_nan() {
        return x;
    }
    if x > 709.8 {
        return f64::INFINITY;
    }
    if x < -745.2 {
        return 0.0;
    }
    let doublings = (x / std::f64::consts::LN_2 + 0.5).floor();
    let r = (x - doublings * LN_2_HIGH) - doublings * LN_2_LOW;
    // In two steps, because 2^1024 and 2^-1075 are out of range.
    let half = (doublings / 2.0).floor();
    let power_of_two = |n: f64| f64::from_bits(((n as i64 + 1023) as u64) << 52);
    polynomial(r, &SERIES) * power_of_two(half) * power_of_two(doublings - half)
}

pub fn ln(x: f64) -> f64 {
    const SERIES: [f64; 12] = odd_reciprocals(1.0);
    if x.is_nan() || x < 0.0 {
        return f64::NAN;
    }
    if x == 0.0 {
        return f64::NEG_INFINITY;
    }
    if x.is_infinite() {
        return x;
    }
    let (x, shift) = if x.is_normal() {
        (x, 0.0)
    } else {
        (x * (1u64 << 54) as f64, -54.0)
    };
    let exponent = (x.to_bits() >> 52) as i64 - 1023;
    let mantissa = f64::from_bits(x.to_bits() & !(0x7ff << 52) | 1023 << 52);
    let (mantissa, exponent) = if mantissa > SQRT_2 {
        (mantissa / 2.0, exponent + 1)
    } else {
        (mantissa, exponent)
    };
    let exponent = exponent as f64 + shift;
    // ln(1 + f) = 2 s + 2 s^3 / 3 + 2 s^5 / 5 ..., arranged so that f, which is exact, dominates.
    let f = mantissa - 1.0;
    let s = f / (2.0 + f);
    let half_square = 0.5 * f * f;
    let rest = 2.0 * (polynomial(s * s, &SERIES) - 1.0);
    exponent * LN_2_HIGH - ((half_square - (s * (half_square + rest) + exponent * LN_2_LOW)) - f)
}

pub fn pow(x: f64, y: f64) -> f64 {
    if y == 0.0 || x == 1.0 {
        return 1.0;
    }
    if x.is_nan() || y.is_nan() {
        return f64::NAN;
    }
    if y == 0.5 && x >= 0.0 {
        return x.sqrt().abs();
    }
    let whole = y == y.trunc();
    if whole && y.abs() <= 64.0 {
        let (mut result, mut square, mut n) = (1.0, x, y.abs() as u32);
        while n > 0 {
            if n % 2 == 1 {
                result *= square;
            }
            square *= square;
            n /= 2;
        }
        if result.is_normal() {
            return if y < 0.0 { 1.0 / result } else { result };
        }
    }
    if x < 0.0 && x.is_finite() && !whole {
        return f64::NAN;
    }
    let size = if x.abs() == 1.0 {
        1.0
    } else {
        exp(y * ln(x.abs()))
    };
    if x.is_sign_negative() && (y % 2.0).abs() == 1.0 {
        -size
    } else {
        size
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Numbers of every magnitude and sign, the same in every run.
    fn samples(range: f64) -> impl Iterator<Item = f64> {
        let mut seed = 0x9e37_79b9_7f4a_7c15u64;
        (0..40_000).map(move |i| {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            let unit = (seed >> 11) as f64 / (1u64 << 53) as f64 * 2.0 - 1.0;
            unit * range * f64::powi(0.5, i % 24)
        })
    }

    /// Largest difference, relative to the result or to `floor` if that is larger.
    fn worst(
        range: f64,
        floor: f64,
        ours: impl Fn(f64) -> f64,
        reference: impl Fn(f64) -> f64,
    ) -> f64 {
        samples(range)
            .map(|x| {
                let (a, b) = (ours(x), reference(x));
                (a - b).abs() / b.abs().max(floor)
            })
            .fold(0.0, f64::max)
    }

    #[test]
    fn results_agree_with_the_system_library() {
        assert!(worst(40.0, 1e-3, sin, f64::sin) < 1e-15);
        assert!(worst(40.0, 1e-3, cos, f64::cos) < 1e-15);
        assert!(worst(9e5, 1e-3, sin, f64::sin) < 1e-13);
        assert!(worst(1.5, 1e-300, tan, f64::tan) < 1e-15);
        assert!(worst(50.0, 1e-300, atan, f64::atan) < 1e-15);
        assert!(worst(1.0, 1e-300, asin, f64::asin) < 1e-15);
        assert!(worst(1.0, 1e-3, acos, f64::acos) < 1e-15);
        assert!(worst(700.0, 1e-300, exp, f64::exp) < 1e-15);
        assert!(worst(1e6, 1e-300, |x| ln(x.abs()), |x| x.abs().ln()) < 1e-15);
        assert!(worst(3.0, 1e-300, |x| atan2(x, -0.7), |x| x.atan2(-0.7)) < 1e-15);
        assert!(worst(90.0, 1e-300, |x| pow(x.abs(), 2.7), |x| x.abs().powf(2.7)) < 1e-13);
        assert!(worst(90.0, 1e-300, |x| pow(1.01, x), |x| 1.01f64.powf(x)) < 1e-13);
        for n in [-7, -2, -1, 2, 3, 9, 40] {
            let power = f64::from(n);
            assert!(worst(9.0, 1e-300, |x| pow(x, power), |x| x.powf(power)) < 1e-14);
        }
    }

    #[test]
    fn special_values_match_the_standard() {
        let odd = [
            0.0,
            -0.0,
            1.0,
            -1.0,
            0.5,
            -0.5,
            2.0,
            -2.0,
            3.0,
            -3.0,
            1e300,
            -1e300,
            5e-324,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::NAN,
        ];
        let same = |a: f64, b: f64| {
            a.is_nan() && b.is_nan()
                || a == b && a.is_sign_negative() == b.is_sign_negative()
                || a != 0.0 && b != 0.0 && (a / b - 1.0).abs() < 1e-13
        };
        type Pair = (&'static str, fn(f64) -> f64, fn(f64) -> f64);
        let functions: [Pair; 6] = [
            ("atan", atan, f64::atan),
            ("asin", asin, f64::asin),
            ("acos", acos, f64::acos),
            ("exp", exp, f64::exp),
            ("ln", ln, f64::ln),
            (
                "sin",
                |x| sin(x.clamp(-3.0, 3.0)),
                |x| x.clamp(-3.0, 3.0).sin(),
            ),
        ];
        for a in odd {
            for (name, ours, reference) in functions {
                assert!(same(ours(a), reference(a)), "{name}({a}) = {}", ours(a));
            }
            for b in odd {
                assert!(
                    same(atan2(a, b), a.atan2(b)),
                    "atan2({a}, {b}) = {}",
                    atan2(a, b)
                );
                assert!(same(pow(a, b), a.powf(b)), "{a} ^ {b} = {}", pow(a, b));
            }
        }
        for f in [sin, cos, tan] {
            assert!(f(f64::INFINITY).is_nan() && f(f64::NAN).is_nan());
            assert!(f(1e300).is_finite());
        }
        assert_eq!(pow(4.0, 0.5), 2.0);
        assert_eq!(pow(2.0, 10.0), 1024.0);
        assert_eq!(pow(2.0, 60.0), 1_152_921_504_606_846_976.0);
    }
}
