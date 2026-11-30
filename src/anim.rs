//! Stage 4: animation and state interpolation.
//!
//! A [`ChartState`] is a snapshot of what the marks show: per drawn point
//! a y value, an x value and a marker scale, per series an opacity, and
//! how much of the chart is revealed. An [`AnimationState`] tweens between
//! two snapshots with an [`Easing`] curve; the host advances it once per
//! frame and draws the current snapshot with
//! [`Chart::render_state_into`](crate::Chart::render_state_into).
//!
//! What each chart type can animate (start states are listed on
//! [`ChartState`]):
//!
//! | Chart | Entry | Data update |
//! |---|---|---|
//! | Line, area | rise from the baseline; left-to-right draw ([`ChartState::reveal`]) | points morph, a changed length resampled along x ([`Chart::transition_from`](crate::Chart::transition_from)) |
//! | Bars (grouped, stacked) | grow from the baseline | values morph; new bars grow from the baseline |
//! | Scatter, bubble | radii grow from 0 ([`ChartState::marker_scale`]) | positions morph; new points grow from radius 0 |
//! | Pie, donut | sweep from the start angle (12 o'clock by default) | slice weights morph, the pie keeping its arc |
//! | Hiding or showing a series | | the series fades ([`ChartState::visibility`]); bars narrow or widen in their group, stacked segments shrink or grow, and the axes follow ([`ChartState::y_domain`]); hidden pie slices shrink to nothing |
//! | Sparkline | as its line, area or bars; highlight dots follow the drawn marks | as its marks |
//!
//! Invariants:
//!
//! * **Margins and ticks come from the target.** The layout derives the
//!   axes, tick values and margins from the chart's data, never from the
//!   interpolated values, so nothing drifts while values count up. What a
//!   transition between two charts changes is interpolated instead: the
//!   scales' domains ([`ChartState::y_domain`], [`ChartState::x_domain`])
//!   and the plot rectangle ([`ChartState::plot`]), so gridlines, tick
//!   labels, margins and marks slide together. Ticks that fall outside the
//!   plot are left out.
//! * **No allocation per frame in steady state.** [`AnimationState::advance`]
//!   interpolates into a snapshot it owns, reusing its buffers; once the
//!   buffers have grown to the target's shape, a frame allocates nothing.
//!   Drawing a frame lays the chart out again (the layout's vectors are
//!   rebuilt, not grown), but reuses the chart's cached sanitized data, so
//!   a frame never re-reads the caller's input.
//! * **Geometry stays valid at every progress.** Bars keep their stack
//!   direction and only the outer segment of each stack is rounded; marker
//!   rings keep their width; pie slices stay inside their sector down to
//!   nothing and up to a full turn.
//! * **Hostile timing is harmless.** Non-finite or negative frame times
//!   are ignored, a non-positive or non-finite duration finishes at once,
//!   and every easing output is finite and clamped to `-1..=2`.
//! * **Shape mismatches are allowed.** Interpolating snapshots of
//!   different lengths uses the target value where the source has none;
//!   a non-finite interpolated value is replaced by the target value.
//!   [`Chart::transition_from`](crate::Chart::transition_from) builds a
//!   source of the target's shape, so nothing snaps.
//! * **Deterministic.** The same sequence of `advance` calls gives the same
//!   values. The polynomial curves are plain `f32` arithmetic and
//!   identical on every platform; the spring uses `exp`, `sin` and `cos`
//!   from `std`, which can differ in the last bit between platforms.

use svg_flat::Rect;

use crate::data::{DataPoint, Mark};
use crate::num::{clamp_f32, clamp_f64};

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
    /// Quartic ease-out (`1 - (1 - t)⁴`): a fast start and a long, soft
    /// landing. Chart.js's default easing (`easeOutQuart`).
    QuartOut,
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
            Easing::QuartOut => {
                let u = 1.0 - t;
                1.0 - u * u * u * u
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

/// Largest marker scale a [`ChartState`] carries; interpolated scales
/// (a spring overshoots) are clamped to `0..=MAX_MARKER_SCALE`.
pub const MAX_MARKER_SCALE: f32 = 2.0;

/// Most hovered marks a [`ChartState`] carries; further entries are
/// ignored.
pub const MAX_HOVER_MARKS: usize = 64;

/// A hovered mark and how strongly it is emphasized (see
/// [`ChartState::hover`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hover {
    /// Index of the series.
    pub series: usize,
    /// Index of the point (or bar, or slice) in the caller's data.
    pub index: usize,
    /// Emphasis, `0..=1`: 1 is fully hovered.
    pub amount: f32,
}

/// A snapshot of what the marks show: the frame a transition draws.
///
/// Every per-series vector is indexed by series; every per-point vector by
/// drawn point (after sanitization and downsampling, see
/// [`Chart::state`](crate::Chart::state)). A missing entry, or one whose
/// length does not match the series' drawn points, means "draw the data":
/// hostile or stale snapshots degrade to the static chart, never to a
/// panic.
///
/// The usual entry animations start from a modified copy of the target
/// ([`Chart::state`](crate::Chart::state)):
///
/// | Effect | Start state |
/// |---|---|
/// | Bars, lines and areas rise from the baseline | [`with_baseline`](Self::with_baseline) or [`Chart::entry_state`](crate::Chart::entry_state) |
/// | Lines and areas draw from left to right | [`with_reveal(0.0)`](Self::with_reveal) |
/// | Scatter points and bubbles grow from radius 0 | [`with_marker_scale(0.0)`](Self::with_marker_scale) |
/// | A pie or donut sweeps open clockwise from 12 o'clock | [`with_baseline(0.0)`](Self::with_baseline) or [`with_reveal(0.0)`](Self::with_reveal) |
/// | One dataset morphs into another | [`Chart::transition_from`](crate::Chart::transition_from) |
#[derive(Clone, Debug, PartialEq)]
pub struct ChartState {
    /// Per series, the y value of each drawn point (or bar, or slice), in
    /// data units.
    pub values: Vec<Vec<f64>>,
    /// Per series, the x value of each drawn point, in data units. Used by
    /// line, area, scatter and bubble series (bars keep their category
    /// slot); an empty entry means the data's x values.
    pub xs: Vec<Vec<f64>>,
    /// Per series, a radius multiplier for each scatter point or bubble
    /// (`0..=`[`MAX_MARKER_SCALE`], 1 is the data's radius). A marker at
    /// scale 0 is not drawn and cannot be hit; its surface ring keeps its
    /// full width at every other scale. An empty entry means 1.
    pub marker_scale: Vec<Vec<f32>>,
    /// Per series opacity (`0..=1`); missing entries mean 1.
    pub opacity: Vec<f32>,
    /// How much of the chart is drawn (`0..=1`, 1 for all of it). Lines
    /// and areas are cut at `plot.x0 + reveal × plot width`, ending at an
    /// interpolated point on the cut, and scatter points, bubbles and bars
    /// right of the cut are left out, so the chart draws itself from left
    /// to right. A pie or donut sweeps from its start angle (12 o'clock by
    /// default) to `reveal` of its arc, every slice keeping its share.
    /// Non-finite values mean 1.
    pub reveal: f32,
    /// Per series presence (`0..=1`): 1 for a shown series, 0 for one
    /// hidden with [`Chart::hidden_series`](crate::Chart::hidden_series).
    /// In between, the series fades (its opacity is multiplied by it), its
    /// bars narrow within their group and its stacked segments shrink, so
    /// hiding or showing a series animates. Missing entries mean the
    /// chart's own visibility.
    pub visibility: Vec<f32>,
    /// The y scale's domain, in data units, for linear, log and time
    /// scales: animating it moves the gridlines, tick labels and marks
    /// together when a transition changes the axis range (tick values and
    /// margins stay the target's). `None`, or an invalid domain, means the
    /// chart's own.
    pub y_domain: Option<(f64, f64)>,
    /// The x scale's domain, as [`y_domain`](Self::y_domain) (categorical
    /// axes keep their own).
    pub x_domain: Option<(f64, f64)>,
    /// The secondary y scale's domain, as [`y_domain`](Self::y_domain).
    pub y2_domain: Option<(f64, f64)>,
    /// The plot rectangle in pixels: animating it lets the margins follow
    /// a transition (tick labels of a different width, a legend that
    /// wraps differently) instead of snapping on the first frame. `None`,
    /// or a rectangle that is empty, not finite or not inside the canvas,
    /// means the chart's own. Pies keep their own.
    pub plot: Option<Rect>,
    /// Hovered marks and their emphasis (at most [`MAX_HOVER_MARKS`]): a
    /// point grows and gets a halo, a bar lightens, a slice grows outward,
    /// and the crosshair follows. [`Chart::state`](crate::Chart::state) fills
    /// it from [`Chart::hover_at`](crate::Chart::hover_at) at emphasis 1,
    /// so retargeting an animation to a new pointer fades the old mark out
    /// and the new one in.
    pub hover: Vec<Hover>,
}

impl Default for ChartState {
    fn default() -> Self {
        ChartState {
            values: Vec::new(),
            xs: Vec::new(),
            marker_scale: Vec::new(),
            opacity: Vec::new(),
            reveal: 1.0,
            visibility: Vec::new(),
            y_domain: None,
            x_domain: None,
            y2_domain: None,
            plot: None,
            hover: Vec::new(),
        }
    }
}

impl ChartState {
    /// A snapshot drawing `values` (one vector per series), everything else
    /// at its default: the data's x values, full-size markers, full
    /// opacity, fully revealed.
    #[must_use]
    pub fn from_values(values: Vec<Vec<f64>>) -> ChartState {
        ChartState {
            values,
            ..ChartState::default()
        }
    }

    /// The same snapshot with every value replaced by `baseline` and full
    /// opacity: the usual start of an entry animation (bars, lines and
    /// areas rise from `baseline`; a pie at 0 sweeps open). x values,
    /// marker scales, visibility, domains and the reveal are kept.
    #[must_use]
    pub fn with_baseline(&self, baseline: f64) -> ChartState {
        ChartState {
            values: self.values.iter().map(|s| vec![baseline; s.len()]).collect(),
            opacity: vec![1.0; self.opacity.len()],
            ..self.clone()
        }
    }

    /// The same snapshot drawn up to `reveal` (see
    /// [`reveal`](Self::reveal)); `with_reveal(0.0)` starts a left-to-right
    /// draw or a pie sweep.
    #[must_use]
    pub fn with_reveal(&self, reveal: f32) -> ChartState {
        ChartState {
            reveal: if reveal.is_finite() {
                clamp_f32(reveal, 0.0, 1.0)
            } else {
                1.0
            },
            ..self.clone()
        }
    }

    /// The same snapshot with every scatter point and bubble at radius
    /// multiplier `scale`; `with_marker_scale(0.0)` starts markers growing
    /// from nothing.
    #[must_use]
    pub fn with_marker_scale(&self, scale: f32) -> ChartState {
        let scale = clamp_f32(scale, 0.0, MAX_MARKER_SCALE);
        ChartState {
            marker_scale: self.marker_scale.iter().map(|s| vec![scale; s.len()]).collect(),
            ..self.clone()
        }
    }

    /// Interpolates from `from` to `to` at eased progress `t`, writing into
    /// `self` and reusing its buffers (no allocation once they have grown
    /// to `to`'s shape). The result has `to`'s shape: where `from` has no
    /// value the target value is used, and a non-finite interpolated value
    /// is replaced by the target value. Use
    /// [`Chart::transition_from`](crate::Chart::transition_from) to get a
    /// `from` of the right shape when the data changes length.
    pub fn lerp_into(&mut self, from: &ChartState, to: &ChartState, t: f32) {
        lerp_rows_f64(&mut self.values, &from.values, &to.values, f64::from(t));
        lerp_rows_f64(&mut self.xs, &from.xs, &to.xs, f64::from(t));
        lerp_rows_f32(
            &mut self.marker_scale,
            &from.marker_scale,
            &to.marker_scale,
            t,
            MAX_MARKER_SCALE,
        );
        lerp_row_f32(&mut self.opacity, &from.opacity, &to.opacity, t, 1.0);
        lerp_row_f32(&mut self.visibility, &from.visibility, &to.visibility, t, 1.0);
        let (a, b) = (finite_or(from.reveal, 1.0), finite_or(to.reveal, 1.0));
        self.reveal = clamp_f32(a + (b - a) * t, 0.0, 1.0);
        self.y_domain = lerp_domain(from.y_domain, to.y_domain, f64::from(t));
        self.x_domain = lerp_domain(from.x_domain, to.x_domain, f64::from(t));
        self.y2_domain = lerp_domain(from.y2_domain, to.y2_domain, f64::from(t));
        self.plot = lerp_rect(from.plot, to.plot, t);
        lerp_hover(&mut self.hover, &from.hover, &to.hover, t);
    }
}

/// Interpolates hover emphasis into `out`, reusing its buffer: marks in
/// `to` move from their amount in `from` (0 when absent), marks only in
/// `from` fade to 0; marks at 0 are dropped. Bounded by
/// [`MAX_HOVER_MARKS`] on each side.
fn lerp_hover(out: &mut Vec<Hover>, from: &[Hover], to: &[Hover], t: f32) {
    out.clear();
    let amount = |v: f32| finite_or(v, 0.0).clamp_unit();
    let (from, to) = (
        from.get(..from.len().min(MAX_HOVER_MARKS)).unwrap_or(&[]),
        to.get(..to.len().min(MAX_HOVER_MARKS)).unwrap_or(&[]),
    );
    let find = |list: &[Hover], h: &Hover| {
        list.iter()
            .find(|o| (o.series, o.index) == (h.series, h.index))
            .copied()
    };
    for h in to {
        let a = find(from, h).map_or(0.0, |o| amount(o.amount));
        let v = a * (1.0 - t) + amount(h.amount) * t;
        if v > 0.0 && find(out, h).is_none() {
            out.push(Hover {
                amount: v.clamp_unit(),
                ..*h
            });
        }
    }
    for h in from {
        if find(to, h).is_none() && find(out, h).is_none() {
            let v = amount(h.amount) * (1.0 - t);
            if v > 0.0 {
                out.push(Hover {
                    amount: v.clamp_unit(),
                    ..*h
                });
            }
        }
    }
}

/// Clamping to `0..=1` (NaN is 0).
trait ClampUnit {
    fn clamp_unit(self) -> f32;
}

impl ClampUnit for f32 {
    fn clamp_unit(self) -> f32 {
        clamp_f32(self, 0.0, 1.0)
    }
}

/// `true` for a finite, non-empty rectangle.
pub(crate) fn valid_rect(r: Rect) -> bool {
    [r.x0, r.y0, r.x1, r.y1].iter().all(|v| v.is_finite()) && r.x0 < r.x1 && r.y0 < r.y1
}

/// Interpolates two rectangles; the target's when either is missing or
/// invalid (or the result is).
fn lerp_rect(from: Option<Rect>, to: Option<Rect>, t: f32) -> Option<Rect> {
    match (from, to) {
        // Equal ends stay exact (the layout of an unchanged frame must not
        // move by a rounding error).
        (Some(a), Some(b)) if a == b => Some(b),
        (Some(a), Some(b)) if valid_rect(a) && valid_rect(b) => {
            let l = |p: f32, q: f32| p * (1.0 - t) + q * t;
            let r = Rect {
                x0: l(a.x0, b.x0),
                y0: l(a.y0, b.y0),
                x1: l(a.x1, b.x1),
                y1: l(a.y1, b.y1),
            };
            Some(if valid_rect(r) { r } else { b })
        }
        _ => to,
    }
}

/// `true` for a domain a scale can use as given: finite ends, `lo < hi`.
pub(crate) fn valid_domain(d: (f64, f64)) -> bool {
    d.0.is_finite() && d.1.is_finite() && d.0 < d.1
}

/// Interpolates two domains; the target's when either is missing or
/// invalid (or the result is).
fn lerp_domain(from: Option<(f64, f64)>, to: Option<(f64, f64)>, t: f64) -> Option<(f64, f64)> {
    match (from, to) {
        (Some(a), Some(b)) if a == b => Some(b),
        (Some(a), Some(b)) if valid_domain(a) && valid_domain(b) => {
            let d = (a.0 * (1.0 - t) + b.0 * t, a.1 * (1.0 - t) + b.1 * t);
            Some(if valid_domain(d) { d } else { b })
        }
        _ => to,
    }
}

/// `v`, or `fallback` when it is not finite.
fn finite_or(v: f32, fallback: f32) -> f32 {
    if v.is_finite() { v } else { fallback }
}

/// Row-wise interpolation of `f64` vectors into `out`, reusing its buffers.
fn lerp_rows_f64(out: &mut Vec<Vec<f64>>, from: &[Vec<f64>], to: &[Vec<f64>], t: f64) {
    out.resize_with(to.len(), Vec::new);
    for (i, (row, target)) in out.iter_mut().zip(to).enumerate() {
        let source = from.get(i).map_or(&[][..], Vec::as_slice);
        row.clear();
        row.extend(target.iter().enumerate().map(|(j, &b)| {
            let a = source.get(j).copied().unwrap_or(b);
            // `a(1 - t) + bt` cannot overflow for finite `a`, `b` and
            // `t` in `0..=1`, unlike `a + (b - a)t`.
            let v = a * (1.0 - t) + b * t;
            if v.is_finite() { v } else { b }
        }));
    }
}

/// Row-wise interpolation of `f32` vectors into `out`, clamped to
/// `0..=max`.
fn lerp_rows_f32(out: &mut Vec<Vec<f32>>, from: &[Vec<f32>], to: &[Vec<f32>], t: f32, max: f32) {
    out.resize_with(to.len(), Vec::new);
    for (i, (row, target)) in out.iter_mut().zip(to).enumerate() {
        lerp_row_f32(row, from.get(i).map_or(&[][..], Vec::as_slice), target, t, max);
    }
}

/// Interpolation of one `f32` vector into `out`, clamped to `0..=max`.
fn lerp_row_f32(out: &mut Vec<f32>, from: &[f32], to: &[f32], t: f32, max: f32) {
    out.clear();
    out.extend(to.iter().enumerate().map(|(j, &b)| {
        let b = finite_or(b, max.min(1.0));
        let a = finite_or(from.get(j).copied().unwrap_or(b), b);
        clamp_f32(a * (1.0 - t) + b * t, 0.0, max)
    }));
}

/// The drawn series of a chart, as the morph alignment needs them.
pub(crate) struct SeriesData<'a> {
    pub(crate) mark: Mark,
    pub(crate) points: &'a [DataPoint],
}

/// The start of a transition from `prev` to `next`, in `next`'s shape
/// (see [`Chart::transition_from`](crate::Chart::transition_from)).
/// `entry` is `next`'s entry state, used for series and points that have
/// no counterpart in `prev`. Linear in the drawn points, plus a binary
/// search per point when a line is resampled.
pub(crate) fn morph_source(prev: &[SeriesData<'_>], next: &[SeriesData<'_>], entry: &ChartState) -> ChartState {
    let mut out = entry.clone();
    out.reveal = 1.0;
    for (i, n) in next.iter().enumerate() {
        let Some(p) = prev.get(i).filter(|p| p.mark == n.mark && !p.points.is_empty()) else {
            continue;
        };
        let (Some(values), Some(xs)) = (out.values.get_mut(i), out.xs.get_mut(i)) else {
            continue;
        };
        match n.mark {
            Mark::Line | Mark::Area => resample(p.points, n.points, values),
            Mark::Bar => {
                for (v, q) in values.iter_mut().zip(p.points) {
                    *v = q.y;
                }
            }
            Mark::Scatter | Mark::Bubble => {
                let scales = out.marker_scale.get_mut(i);
                let mut scales = scales.map(|s| s.iter_mut());
                for ((v, x), q) in values.iter_mut().zip(xs.iter_mut()).zip(p.points) {
                    *v = q.y;
                    *x = q.x;
                    if let Some(s) = scales.as_mut().and_then(Iterator::next) {
                        *s = 1.0;
                    }
                }
            }
            Mark::Pie => rescale_pie(p.points, n.points, values),
            // Matched by index; new vertices and slices grow from 0.
            Mark::Radar | Mark::PolarArea => {
                for (v, q) in values.iter_mut().zip(p.points) {
                    *v = q.y;
                }
            }
        }
    }
    out
}

/// Writes `prev` evaluated at each x of `next` into `values`: linear
/// interpolation between `prev`'s neighbours (so its gaps are bridged, never
/// snapped), held flat past its ends. A `prev` whose x values are not
/// sorted is matched by index instead.
fn resample(prev: &[DataPoint], next: &[DataPoint], values: &mut [f64]) {
    let sorted = prev.windows(2).all(|w| matches!(w, [a, b] if a.x <= b.x));
    for (j, (v, q)) in values.iter_mut().zip(next).enumerate() {
        if !sorted {
            if let Some(p) = prev.get(j) {
                *v = p.y;
            }
            continue;
        }
        let k = prev.partition_point(|p| p.x < q.x);
        *v = match (k.checked_sub(1).and_then(|a| prev.get(a)), prev.get(k)) {
            (Some(a), Some(b)) => {
                let t = clamp_f64((q.x - a.x) / (b.x - a.x), 0.0, 1.0);
                a.y * (1.0 - t) + b.y * t
            }
            (Some(a), None) => a.y,
            (None, Some(b)) => b.y,
            (None, None) => *v,
        };
    }
}

/// Writes `prev`'s slice values, matched by index and scaled so they add up
/// to `next`'s total, into `values`: the pie stays a full circle while
/// slice weights morph. Slices new in `next` start at 0.
fn rescale_pie(prev: &[DataPoint], next: &[DataPoint], values: &mut [f64]) {
    // Sums of values divided by their largest one cannot overflow.
    let max = |pts: &[DataPoint]| pts.iter().map(|p| p.y).fold(0.0f64, f64::max);
    let (pmax, nmax) = (max(prev), max(next));
    if !(pmax > 0.0 && nmax > 0.0) {
        return;
    }
    let matched = prev.len().min(next.len());
    let psum: f64 = prev.iter().take(matched).map(|p| p.y / pmax).sum();
    let nsum: f64 = next.iter().map(|p| p.y / nmax).sum();
    if !(psum > 0.0 && nsum.is_finite()) {
        return;
    }
    for (j, v) in values.iter_mut().enumerate() {
        *v = match prev.get(j).filter(|_| j < matched) {
            Some(p) => clamp_f64(p.y / pmax * (nsum / psum) * nmax, 0.0, f64::MAX),
            None => 0.0,
        };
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
            Easing::QuartOut,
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
            ..ChartState::default()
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
        let to = ChartState::from_values(vec![vec![1.0]]);
        let a = AnimationState::new(ChartState::default(), to.clone(), f32::NAN, Easing::SPRING);
        assert!(a.is_finished());
        assert_eq!(a.state(), &to);
    }
}
