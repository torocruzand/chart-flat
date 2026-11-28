//! Stage 4: animation and state interpolation.
//!
//! A [`ChartState`] is a snapshot of what the marks show: one y value per
//! drawn point and one opacity per series. An [`AnimationState`] tweens
//! between two snapshots with an [`Easing`] curve; the host advances it
//! once per frame and draws the current snapshot with
//! [`Chart::render_state_into`](crate::Chart::render_state_into).
//! Invariants:
//!
//! * **Scales do not move during a transition.** The layout derives axes
//!   from the chart's data, not from the interpolated values, so ticks and
//!   labels stay put while marks move.
//! * **No allocation per frame in steady state.** [`AnimationState::advance`]
//!   interpolates into a snapshot it owns, reusing its buffers; once the
//!   buffers have grown to the target's shape, a frame allocates nothing.
//! * **Hostile timing is harmless.** Non-finite or negative frame times
//!   are ignored, a non-positive or non-finite duration finishes at once,
//!   and every easing output is finite and clamped to `-1..=2`.
//! * **Shape mismatches are allowed.** Interpolating snapshots of
//!   different lengths uses the target value where the source has none;
//!   a non-finite interpolated value is replaced by the target value.
//! * **Deterministic.** The same sequence of `advance` calls gives the same
//!   values. The cubic curves are plain `f32` arithmetic and identical on
//!   every platform; the spring uses `exp`, `sin` and `cos` from `std`,
//!   which can differ in the last bit between platforms.

use crate::num::clamp_f32;

/// An easing curve mapping linear progress `0..=1` to eased progress.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
#[non_exhaustive]
pub enum Easing {
    /// Constant speed.
    Linear,
    /// Cubic ease-in (slow start).
    CubicIn,
    /// Cubic ease-out (slow end).
    CubicOut,
    /// Cubic ease-in-out (slow start and end).
    #[default]
    CubicInOut,
    /// A damped spring that settles on the target at the end of the
    /// transition.
    Spring {
        /// Oscillations over the duration (clamped to `0.1..=20`).
        frequency: f32,
        /// Damping ratio: below 1 overshoots, 1 or more does not
        /// (clamped to `0.05..=4`).
        damping: f32,
    },
}

impl Easing {
    /// A gently overshooting spring (1.2 oscillations, damping 0.55).
    pub const SPRING: Easing = Easing::Spring {
        frequency: 1.2,
        damping: 0.55,
    };

    /// Eased progress for linear progress `t` (clamped to `0..=1`; NaN is
    /// 0). The result is finite and within `-1..=2`, and exactly `0` at
    /// `t = 0` and `1` at `t = 1`.
    ///
    /// ```
    /// use chart_flat::anim::Easing;
    ///
    /// assert_eq!(Easing::CubicInOut.ease(0.5), 0.5);
    /// assert_eq!(Easing::SPRING.ease(1.0), 1.0);
    /// assert_eq!(Easing::Linear.ease(f32::NAN), 0.0);
    /// ```
    #[must_use]
    pub fn ease(self, t: f32) -> f32 {
        let t = clamp_f32(t, 0.0, 1.0);
        if t >= 1.0 {
            return 1.0;
        }
        let y = match self {
            Easing::Linear => t,
            Easing::CubicIn => t * t * t,
            Easing::CubicOut => {
                let u = 1.0 - t;
                1.0 - u * u * u
            }
            Easing::CubicInOut => {
                if t < 0.5 {
                    4.0 * t * t * t
                } else {
                    let u = -2.0 * t + 2.0;
                    1.0 - u * u * u / 2.0
                }
            }
            Easing::Spring { frequency, damping } => spring(t, frequency, damping),
        };
        if y.is_finite() { clamp_f32(y, -1.0, 2.0) } else { t }
    }
}

/// Step response of a damped harmonic oscillator, blended so it reaches
/// exactly 1 at `t = 1`.
fn spring(t: f32, frequency: f32, damping: f32) -> f32 {
    let f = clamp_f32(frequency, 0.1, 20.0);
    let z = clamp_f32(damping, 0.05, 4.0);
    let w = std::f32::consts::TAU * f;
    let raw = |t: f32| {
        if z < 1.0 {
            let wd = w * (1.0 - z * z).sqrt();
            1.0 - (-z * w * t).exp() * ((wd * t).cos() + z * w / wd * (wd * t).sin())
        } else {
            1.0 - (-w * t).exp() * (1.0 + w * t)
        }
    };
    // Remove the residual at t = 1 linearly so the curve lands on 1.
    raw(t) + (1.0 - raw(1.0)) * t
}

/// A snapshot of the values the marks show.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct ChartState {
    /// Per series, the y value of each drawn point (after sanitization and
    /// downsampling), in data units.
    pub values: Vec<Vec<f64>>,
    /// Per series opacity (`0..=1`); missing entries mean 1.
    pub opacity: Vec<f32>,
}

impl ChartState {
    /// The same shape as `self` with every value replaced by `baseline`
    /// and full opacity: the usual start of an entry animation.
    #[must_use]
    pub fn with_baseline(&self, baseline: f64) -> ChartState {
        ChartState {
            values: self.values.iter().map(|s| vec![baseline; s.len()]).collect(),
            opacity: vec![1.0; self.opacity.len()],
        }
    }

    /// Interpolates from `from` to `to` at eased progress `t`, writing into
    /// `self` and reusing its buffers.
    pub fn lerp_into(&mut self, from: &ChartState, to: &ChartState, t: f32) {
        let t64 = f64::from(t);
        self.values.resize_with(to.values.len(), Vec::new);
        for (i, (out, target)) in self.values.iter_mut().zip(&to.values).enumerate() {
            let source = from.values.get(i).map_or(&[][..], Vec::as_slice);
            out.clear();
            out.extend(target.iter().enumerate().map(|(j, &b)| {
                let a = source.get(j).copied().unwrap_or(b);
                let v = a * (1.0 - t64) + b * t64;
                if v.is_finite() { v } else { b }
            }));
        }
        self.opacity.clear();
        self.opacity.extend(to.opacity.iter().enumerate().map(|(i, &b)| {
            let a = from.opacity.get(i).copied().unwrap_or(b);
            clamp_f32(a + (b - a) * t, 0.0, 1.0)
        }));
    }
}

/// A running transition between two [`ChartState`]s.
#[derive(Clone, Debug, PartialEq)]
pub struct AnimationState {
    from: ChartState,
    to: ChartState,
    current: ChartState,
    easing: Easing,
    duration: f32,
    elapsed: f32,
}

impl AnimationState {
    /// A transition from `from` to `to` over `duration` seconds.
    #[must_use]
    pub fn new(from: ChartState, to: ChartState, duration: f32, easing: Easing) -> Self {
        let duration = if duration.is_finite() && duration > 0.0 {
            duration
        } else {
            0.0
        };
        let mut s = AnimationState {
            current: from.clone(),
            from,
            to,
            easing,
            duration,
            elapsed: 0.0,
        };
        s.update();
        s
    }

    /// Advances by `dt` seconds (ignored unless finite and positive) and
    /// returns `true` while the transition is still running.
    pub fn advance(&mut self, dt: f32) -> bool {
        if dt.is_finite() && dt > 0.0 {
            self.elapsed = (self.elapsed + dt).min(self.duration);
        }
        self.update();
        !self.is_finished()
    }

    /// Starts a new transition from the current values to `to`, keeping the
    /// easing and duration (for data that changes mid-animation).
    pub fn retarget(&mut self, to: ChartState) {
        std::mem::swap(&mut self.from, &mut self.current);
        self.to = to;
        self.elapsed = 0.0;
        self.update();
    }

    /// Linear progress in `0..=1`.
    #[must_use]
    pub fn progress(&self) -> f32 {
        if self.duration > 0.0 {
            clamp_f32(self.elapsed / self.duration, 0.0, 1.0)
        } else {
            1.0
        }
    }

    /// `true` once the target has been reached.
    #[must_use]
    pub fn is_finished(&self) -> bool {
        self.progress() >= 1.0
    }

    /// The interpolated snapshot to draw this frame.
    #[must_use]
    pub fn state(&self) -> &ChartState {
        &self.current
    }

    /// The target snapshot.
    #[must_use]
    pub fn target(&self) -> &ChartState {
        &self.to
    }

    /// Recomputes `current` for the present progress.
    fn update(&mut self) {
        let t = self.easing.ease(self.progress());
        let mut current = std::mem::take(&mut self.current);
        current.lerp_into(&self.from, &self.to, t);
        self.current = current;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn easings_hit_endpoints() {
        for e in [
            Easing::Linear,
            Easing::CubicIn,
            Easing::CubicOut,
            Easing::CubicInOut,
            Easing::SPRING,
            Easing::Spring {
                frequency: f32::NAN,
                damping: f32::INFINITY,
            },
        ] {
            assert_eq!(e.ease(0.0).abs(), 0.0, "{e:?}");
            assert_eq!(e.ease(1.0), 1.0, "{e:?}");
            for i in 0..=100 {
                let y = e.ease(i as f32 / 100.0);
                assert!(y.is_finite() && (-1.0..=2.0).contains(&y));
            }
        }
    }

    #[test]
    fn transition_reaches_target_and_ignores_bad_dt() {
        let to = ChartState {
            values: vec![vec![10.0, 20.0]],
            opacity: vec![1.0],
        };
        let from = to.with_baseline(0.0);
        let mut a = AnimationState::new(from, to.clone(), 0.5, Easing::Linear);
        assert!(a.advance(f32::NAN));
        assert!(a.advance(-1.0));
        assert!(a.advance(0.25));
        assert_eq!(a.state().values[0], vec![5.0, 10.0]);
        assert!(!a.advance(1.0));
        assert_eq!(a.state(), &to);
    }

    #[test]
    fn zero_duration_finishes() {
        let to = ChartState {
            values: vec![vec![1.0]],
            opacity: vec![],
        };
        let a = AnimationState::new(ChartState::default(), to.clone(), f32::NAN, Easing::SPRING);
        assert!(a.is_finished());
        assert_eq!(a.state(), &to);
    }
}
