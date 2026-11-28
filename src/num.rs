//! Panic-free numeric helpers shared by every module.
//!
//! `f32::clamp` and `f64::clamp` panic on a NaN or inverted bound, so
//! `clippy.toml` bans them. The helpers here have the same results for
//! ordinary input and never panic: a NaN value maps to the lower bound,
//! which keeps hostile data from reaching casts, divisions or the
//! rasterizer as a non-finite coordinate.

/// The largest pixel coordinate chart-flat emits. Data mapped further off
/// screen is pinned here, so extreme scales never produce an infinite or
/// overflowing coordinate in the scene.
pub(crate) const MAX_COORD: f32 = 1.0e6;

/// Clamps `v` into `lo..=hi`; a NaN `v` gives `lo`. Bounds must satisfy
/// `lo <= hi` (callers pass constants or values already ordered).
#[must_use]
pub(crate) fn clamp_f64(v: f64, lo: f64, hi: f64) -> f64 {
    if v.is_nan() { lo } else { v.max(lo).min(hi) }
}

/// [`clamp_f64`] for `f32`.
#[must_use]
pub(crate) fn clamp_f32(v: f32, lo: f32, hi: f32) -> f32 {
    if v.is_nan() { lo } else { v.max(lo).min(hi) }
}

/// Converts a pixel position computed in `f64` to a finite `f32` inside
/// `±MAX_COORD`.
#[must_use]
pub(crate) fn to_px(v: f64) -> f32 {
    clamp_f64(v, -f64::from(MAX_COORD), f64::from(MAX_COORD)) as f32
}

/// Converts a finite or non-finite `f32` to a `usize` count, clamped to
/// `0..=max`.
#[must_use]
pub(crate) fn to_count(v: f32, max: usize) -> usize {
    if v.is_nan() || v <= 0.0 {
        return 0;
    }
    let max_f = max as f32;
    if v >= max_f { max } else { v as usize }
}

/// `10^e`, correctly rounded and identical on every platform: Rust's
/// float parser is correctly rounded and implemented in `core`, while
/// std's `powf` / `powi` can differ in the last bit between platforms.
/// `e` is clamped to `-400..=400` (beyond ±308 the result is 0 or
/// infinite).
#[must_use]
pub(crate) fn pow10(e: i32) -> f64 {
    let e = e.clamp(-400, 400);
    format!("1e{e}").parse().unwrap_or(1.0)
}

/// `floor(log10(x))` for finite positive `x`, corrected against [`pow10`]
/// so it does not depend on the platform's `log10` rounding. Returns 0 for
/// other input.
#[must_use]
pub(crate) fn floor_log10(x: f64) -> i32 {
    if !x.is_finite() || x <= 0.0 {
        return 0;
    }
    let mut e = clamp_f64(x.log10().floor(), -330.0, 310.0) as i32;
    // One step either way absorbs any last-bit error in log10.
    if pow10(e) > x {
        e -= 1;
    } else if pow10(e + 1) <= x {
        e += 1;
    }
    e
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clamp_never_panics() {
        assert_eq!(clamp_f64(f64::NAN, 0.0, 1.0), 0.0);
        assert_eq!(clamp_f64(f64::INFINITY, 0.0, 1.0), 1.0);
        assert_eq!(clamp_f32(-5.0, 0.0, 1.0), 0.0);
        assert_eq!(to_px(f64::NEG_INFINITY), -MAX_COORD);
        assert_eq!(to_count(f32::NAN, 9), 0);
        assert_eq!(to_count(1e30, 9), 9);
        assert_eq!(to_count(3.7, 9), 3);
    }

    #[test]
    fn exact_powers_of_ten() {
        assert_eq!(pow10(0), 1.0);
        assert_eq!(pow10(22), 1e22);
        assert_eq!(pow10(-3), 1.0 / 1000.0);
        for (x, e) in [
            (1.0, 0),
            (999.999, 2),
            (1000.0, 3),
            (0.001, -3),
            (0.0099, -3),
            (1e300, 300),
        ] {
            assert_eq!(floor_log10(x), e, "{x}");
        }
        assert_eq!(floor_log10(f64::NAN), 0);
    }
}
