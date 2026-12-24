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
    //! Nothing here asks the system's math library, whose answers differ between platforms, most
    //! of all where the C standard leaves them open. Expected values are either prescribed by that
    //! standard (C17 annex F.10, which Lua's `math` inherits) or were computed with 60 digits by
    //! mpmath.

    use super::*;

    type Unary = fn(f64) -> f64;
    /// Arguments and results.
    type Cases = &'static [(f64, f64)];

    /// Numbers of every magnitude and sign, the same in every run.
    fn samples(range: f64) -> impl Iterator<Item = f64> {
        let mut seed = 0x9e37_79b9_7f4a_7c15u64;
        (0..40_000).map(move |i| {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            let unit = (seed >> 11) as f64 / (1u64 << 53) as f64 * 2.0 - 1.0;
            unit * range / f64::from(1u32 << (i % 24))
        })
    }

    /// The point of this module: every platform gets the same bits. Whoever changes a function on
    /// purpose has to renew its digest, and the online version along with it.
    #[test]
    fn every_platform_gets_the_same_bits() {
        let functions: [(&str, f64, Unary, u64); 13] = [
            ("sin", 40.0, sin, 0x381f_6592_ce6d_04a7),
            ("cos", 40.0, cos, 0x34d1_dadd_124f_28cd),
            ("sin, large", 9e8, sin, 0x0446_b797_6801_70ce),
            ("tan", 1.5, tan, 0x8a56_f850_fa11_3448),
            ("atan", 50.0, atan, 0xbc17_755c_f4e5_21b9),
            ("asin", 1.0, asin, 0x8c21_2633_278d_9499),
            ("acos", 1.0, acos, 0x1c3c_4e49_1423_642e),
            ("exp", 700.0, exp, 0x584a_6ca8_1bba_28ea),
            ("ln", 1e6, |x| ln(x.abs()), 0x7864_922e_25c2_0b1b),
            ("atan2", 3.0, |x| atan2(x, -0.7), 0x5802_a4f6_a614_16b6),
            (
                "pow, base",
                90.0,
                |x| pow(x.abs(), 2.7),
                0x09ef_07a9_c898_17e7,
            ),
            (
                "pow, exponent",
                90.0,
                |x| pow(1.01, x),
                0xe75d_c684_a9bc_1158,
            ),
            ("pow, whole", 9.0, |x| pow(x, -7.0), 0xd992_965f_478c_8cec),
        ];
        for (name, range, f, digest) in functions {
            let bits = samples(range).fold(0u64, |hash, x| {
                (hash.rotate_left(5) ^ f(x).to_bits()).wrapping_mul(0x517c_c1b7_2722_0a95)
            });
            assert_eq!(bits, digest, "{name}: {bits:#018x}");
        }
    }

    #[test]
    fn results_are_exact_to_the_last_digits() {
        let functions: [(&str, Unary, Cases); 8] = [
            (
                "sin",
                sin,
                &[
                    (1e-09, 1e-09),
                    (0.3, 0.29552020666133955),
                    (1.6, 0.9995736030415051),
                    (3.1, 0.04158066243329049),
                    (-20.5, -0.9968297942787993),
                    (40.0, 0.7451131604793488),
                    (899999.5, 0.7323779200220972),
                ],
            ),
            (
                "cos",
                cos,
                &[
                    (1e-09, 1.0),
                    (0.3, 0.955336489125606),
                    (1.6, -0.029199522301288815),
                    (3.1, -0.9991351502732795),
                    (-20.5, -0.07956356727854007),
                    (40.0, -0.6669380616522619),
                    (899999.5, -0.6808983641220667),
                ],
            ),
            (
                "tan",
                tan,
                &[
                    (1e-09, 1e-09),
                    (0.3, 0.30933624960962325),
                    (1.5, 14.101419947171719),
                    (-1.2, -2.5721516221263188),
                    (1.6, -34.232532735557314),
                    (40.0, -1.117214930923896),
                ],
            ),
            (
                "atan",
                atan,
                &[
                    (2e-09, 2e-09),
                    (0.3, 0.2914567944778671),
                    (0.99, 0.7803730800666359),
                    (1.01, 0.7903732467283023),
                    (-7.5, -1.4382447944982226),
                    (1000000.0, 1.5707953267948966),
                ],
            ),
            (
                "asin",
                asin,
                &[
                    (2e-09, 2e-09),
                    (0.3, 0.3046926540153975),
                    (-0.7, -0.775397496610753),
                    (0.99, 1.4292568534704693),
                    (0.999999, 1.5693821131146521),
                ],
            ),
            (
                "acos",
                acos,
                &[
                    (2e-09, 1.5707963247948966),
                    (0.3, 1.2661036727794992),
                    (-0.7, 2.3461938234056494),
                    (0.99, 0.1415394733244273),
                    (0.999999, 0.0014142136802445852),
                ],
            ),
            (
                "exp",
                exp,
                &[
                    (-700.0, 9.85967654375977e-305),
                    (-3.3, 0.036883167401240015),
                    (-1e-09, 0.999999999),
                    (0.3, 1.3498588075760032),
                    (12.5, 268337.2865208745),
                    (700.0, 1.0142320547350045e+304),
                ],
            ),
            (
                "ln",
                ln,
                &[
                    (5e-324, -744.4400719213812),
                    (1e-300, -690.7755278982137),
                    (0.3, -1.2039728043259361),
                    (0.999999, -1.000000500029089e-06),
                    (1.4, 0.3364722366212129),
                    (1.42, 0.35065687161316933),
                    (1000000.0, 13.815510557964274),
                    (1e+300, 690.7755278982137),
                ],
            ),
        ];
        let assert_close = |what: String, result: f64, exact: f64, error: f64| {
            let off = ((result - exact) / exact).abs();
            assert!(off < error, "{what} is {result}, not {exact}");
        };
        for (name, f, cases) in functions {
            for &(x, exact) in cases {
                assert_close(format!("{name}({x})"), f(x), exact, 1e-15);
            }
        }
        for (y, x, exact) in [
            (1e-9, -0.7, 3.1415926521612216),
            (0.3, -0.7, 2.7367008673047097),
            (-3.0, -0.7, -1.800028260071892),
            (2.0, 3.0, 0.5880026035475675),
            (-5.0, 1e-3, -1.5705963267975633),
        ] {
            assert_close(format!("atan2({y}, {x})"), atan2(y, x), exact, 1e-15);
        }
        for (x, y, exact) in [
            (0.1, 2.7, 0.001995262314968879),
            (90.0, 2.7, 188996.94122039006),
            (1e-300, 0.3, 1.0000000000000076e-90),
            (1.01, 90.0, 2.4486326746484814),
            (1.01, -1234.5, 4.6266224975608015e-06),
            (-9.0, -7.0, -2.0907515812876897e-07),
            (-1.7, 9.0, -118.58787649699997),
            (3.0, 40.0, 1.2157665459056929e+19),
            (-1.5, 101.0, -6.098417663028229e+17),
        ] {
            assert_close(format!("{x} ^ {y}"), pow(x, y), exact, 1e-13);
        }
    }

    /// Equal, down to the sign of a zero.
    fn assert_is(what: String, result: f64, expected: f64) {
        let same = result == expected && result.is_sign_negative() == expected.is_sign_negative();
        assert!(
            same || result.is_nan() && expected.is_nan(),
            "{what} is {result}, not {expected}"
        );
    }

    const INF: f64 = f64::INFINITY;
    const NAN: f64 = f64::NAN;
    /// The smallest number above zero.
    const TINY: f64 = f64::from_bits(1);

    #[test]
    fn special_arguments_follow_the_standard() {
        let functions: [(&str, Unary, Cases); 8] = [
            (
                "sin",
                sin,
                &[(0.0, 0.0), (-0.0, -0.0), (TINY, TINY), (INF, NAN)],
            ),
            ("cos", cos, &[(0.0, 1.0), (TINY, 1.0), (-INF, NAN)]),
            (
                "tan",
                tan,
                &[(0.0, 0.0), (-0.0, -0.0), (TINY, TINY), (INF, NAN)],
            ),
            (
                "atan",
                atan,
                &[
                    (-0.0, -0.0),
                    (TINY, TINY),
                    (INF, FRAC_PI_2),
                    (-INF, -FRAC_PI_2),
                ],
            ),
            (
                "asin",
                asin,
                &[
                    (-0.0, -0.0),
                    (TINY, TINY),
                    (1.0, FRAC_PI_2),
                    (1.5, NAN),
                    (INF, NAN),
                ],
            ),
            (
                "acos",
                acos,
                &[
                    (1.0, 0.0),
                    (0.0, FRAC_PI_2),
                    (-1.0, PI),
                    (-1.5, NAN),
                    (INF, NAN),
                ],
            ),
            (
                "exp",
                exp,
                &[
                    (-0.0, 1.0),
                    (INF, INF),
                    (-INF, 0.0),
                    (1e300, INF),
                    (-1e300, 0.0),
                ],
            ),
            (
                "ln",
                ln,
                &[
                    (1.0, 0.0),
                    (0.0, -INF),
                    (-0.0, -INF),
                    (INF, INF),
                    (-1.0, NAN),
                    (-INF, NAN),
                ],
            ),
        ];
        for (name, f, cases) in functions {
            for &(x, expected) in cases {
                assert_is(format!("{name}({x})"), f(x), expected);
            }
            assert_is(format!("{name}(nan)"), f(NAN), NAN);
        }
        // Too large to be reduced exactly, but still an angle.
        for f in [sin, cos, tan] {
            assert!(f(1e300).is_finite());
        }
    }

    #[test]
    fn special_angles_follow_the_standard() {
        for (y, x, expected) in [
            (0.0, 0.0, 0.0),
            (0.0, 3.0, 0.0),
            (0.0, INF, 0.0),
            (0.0, -0.0, PI),
            (0.0, -3.0, PI),
            (0.0, -INF, PI),
            (2.0, 0.0, FRAC_PI_2),
            (2.0, -0.0, FRAC_PI_2),
            (2.0, INF, 0.0),
            (2.0, -INF, PI),
            (INF, 2.0, FRAC_PI_2),
            (INF, -2.0, FRAC_PI_2),
            (INF, INF, FRAC_PI_4),
            (INF, -INF, 3.0 * FRAC_PI_4),
            (1e300, 1e-300, FRAC_PI_2),
            (1e-300, 1e300, 0.0),
            (TINY, 1.0, TINY),
            (TINY, -2.0, PI),
            // The standard says nothing about this one, and Windows answers TINY. The angle is
            // TINY / 2 - TINY^3 / 24, a little less than halfway from 0 to TINY, so 0 is the
            // nearest number, which IEEE 754 (9.2) recommends as the result.
            (TINY, 2.0, 0.0),
            (TINY, 3.0, 0.0),
        ] {
            assert_is(format!("atan2({y}, {x})"), atan2(y, x), expected);
            assert_is(format!("atan2(-{y}, {x})"), atan2(-y, x), -expected);
        }
        for x in [0.0, 1.0, INF, NAN] {
            assert_is(format!("atan2(nan, {x})"), atan2(NAN, x), NAN);
            assert_is(format!("atan2({x}, nan)"), atan2(x, NAN), NAN);
        }
    }

    #[test]
    fn special_powers_follow_the_standard() {
        for x in [0.0, -0.0, 1.0, -2.0, TINY, INF, -INF, NAN] {
            assert_is(format!("{x} ^ 0"), pow(x, 0.0), 1.0);
            assert_is(format!("{x} ^ -0"), pow(x, -0.0), 1.0);
            assert_is(format!("1 ^ {x}"), pow(1.0, x), 1.0);
        }
        for (x, y, expected) in [
            (0.0, 3.0, 0.0),
            (-0.0, 3.0, -0.0),
            (-0.0, 2.0, 0.0),
            (-0.0, 0.5, 0.0),
            (0.0, INF, 0.0),
            (0.0, -3.0, INF),
            (-0.0, -3.0, -INF),
            (-0.0, -2.0, INF),
            (-0.0, -0.5, INF),
            (0.0, -INF, INF),
            (-1.0, INF, 1.0),
            (-1.0, -INF, 1.0),
            (0.5, INF, 0.0),
            (-0.5, -INF, INF),
            (-2.0, INF, INF),
            (2.0, -INF, 0.0),
            (INF, 0.5, INF),
            (INF, -0.5, 0.0),
            (-INF, 3.0, -INF),
            (-INF, 2.0, INF),
            (-INF, 0.5, INF),
            (-INF, -3.0, -0.0),
            (-INF, -2.0, 0.0),
            (-2.0, 0.5, NAN),
            (-2.0, -1.5, NAN),
            (NAN, 2.0, NAN),
            (2.0, NAN, NAN),
            // Beyond the largest and below the smallest number.
            (1e300, 2.0, INF),
            (-1e300, 3.0, -INF),
            (1e300, -2.0, 0.0),
            (-1e300, -3.0, -0.0),
            (TINY, 2.0, 0.0),
            (TINY, -1.0, INF),
            // Exact results.
            (4.0, 0.5, 2.0),
            (2.0, 10.0, 1024.0),
            (2.0, 60.0, 1_152_921_504_606_846_976.0),
            (-3.0, 3.0, -27.0),
            (2.0, -1.0, 0.5),
        ] {
            assert_is(format!("{x} ^ {y}"), pow(x, y), expected);
        }
    }
}
