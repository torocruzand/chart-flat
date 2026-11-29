//! Stage 2: scales and ticks.
//!
//! A [`Scale`] maps finite data values to pixel positions; [`Scale::ticks`]
//! chooses readable tick values and labels. Invariants:
//!
//! * **Domains are always usable.** [`Scale::new`] repairs any domain it is
//!   given: non-finite bounds become `0..1`, inverted bounds are swapped, an
//!   empty span is widened around its value, and magnitudes are capped at
//!   [`MAX_DOMAIN`] so `max - min` cannot overflow. A log scale clamps its
//!   lower bound to [`MIN_LOG`].
//! * **Mapping is total.** [`Scale::map`] returns a finite pixel position,
//!   pinned inside `±1e6` pixels, for every input except NaN and the
//!   values a log scale cannot show (zero or negative), which give `None`.
//! * **Ticks are bounded.** Every tick generator emits at most the
//!   `max_ticks` it is given, and stops early when the step no longer
//!   advances the value (huge magnitudes with tiny spans), falling back to
//!   the two domain ends.
//! * **Nice numbers.** Linear ticks use Heckbert's "nice numbers" (steps of
//!   1, 2 or 5 × 10ⁿ) with the domain expanded to whole steps, which is
//!   the simple form of Wilkinson's extended labeling search. Log ticks fall
//!   on powers of ten; time ticks on whole seconds, minutes, hours, days or
//!   years; categorical ticks on each band (thinned by the layout).
//! * **Deterministic ticks and labels.** Powers of ten come from Rust's
//!   correctly rounded float parser (`num::pow10`), not from `powf` or
//!   `log10`, whose last bit can vary between platforms; labels depend only
//!   on the value and the step, never on the locale or current time. Log
//!   scales map positions with `log10`, whose last-bit differences are far
//!   below `f32` pixel resolution.

use crate::num::{clamp_f64, floor_log10, pow10, to_px};

/// Largest absolute domain bound. Data beyond it is still drawn, pinned
/// to the plot edge.
pub const MAX_DOMAIN: f64 = 1.0e300;

/// Smallest lower bound of a log scale.
pub const MIN_LOG: f64 = 1.0e-300;

/// The kind of scale an axis uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum ScaleKind {
    /// Linear mapping with nice-number ticks.
    #[default]
    Linear,
    /// Base-10 logarithmic mapping; values `<= 0` are not drawn.
    Log,
    /// Linear mapping of seconds since the Unix epoch, with calendar ticks
    /// (UTC).
    Time,
    /// Equal bands, one per category; values are band indices.
    Categorical,
}

/// Configuration of one axis.
#[derive(Clone, Debug, PartialEq)]
pub struct Axis {
    title: Option<String>,
    kind: ScaleKind,
    tick_hint: usize,
    min: Option<f64>,
    max: Option<f64>,
    grid: Option<bool>,
    include_zero: bool,
    crosshair: Option<bool>,
}

impl Default for Axis {
    fn default() -> Self {
        Axis {
            title: None,
            kind: ScaleKind::Linear,
            tick_hint: 6,
            min: None,
            max: None,
            grid: None,
            include_zero: false,
            crosshair: None,
        }
    }
}

impl Axis {
    /// A linear axis with about six ticks and gridlines.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets the axis title.
    #[must_use]
    pub fn title(mut self, title: impl Into<String>) -> Self {
        self.title = Some(title.into());
        self
    }

    /// Sets the scale kind.
    #[must_use]
    pub fn kind(mut self, kind: ScaleKind) -> Self {
        self.kind = kind;
        self
    }

    /// Sets the preferred tick count (a hint; clamped to `2..=max_ticks`).
    #[must_use]
    pub fn ticks(mut self, hint: usize) -> Self {
        self.tick_hint = hint;
        self
    }

    /// Fixes the domain minimum instead of deriving it from the data.
    #[must_use]
    pub fn min(mut self, v: f64) -> Self {
        self.min = Some(v);
        self
    }

    /// Fixes the domain maximum instead of deriving it from the data.
    #[must_use]
    pub fn max(mut self, v: f64) -> Self {
        self.max = Some(v);
        self
    }

    /// Shows or hides gridlines for this axis. By default the y axis has
    /// gridlines and the x axis does not.
    #[must_use]
    pub fn grid(mut self, on: bool) -> Self {
        self.grid = Some(on);
        self
    }

    /// Extends the domain to include zero (bar charts always do).
    #[must_use]
    pub fn include_zero(mut self, on: bool) -> Self {
        self.include_zero = on;
        self
    }

    /// The title, if any.
    #[must_use]
    pub fn title_text(&self) -> Option<&str> {
        self.title.as_deref()
    }

    /// The scale kind.
    #[must_use]
    pub fn scale_kind(&self) -> ScaleKind {
        self.kind
    }

    /// The tick count hint.
    #[must_use]
    pub fn tick_hint(&self) -> usize {
        self.tick_hint
    }

    /// Shows or hides the hover crosshair on this axis (only the x axis
    /// draws one, a vertical line at the hovered x). By default it is shown
    /// for hovered line and area points only, not for bars, scatter points
    /// or bubbles; `true` shows it for every hovered mark, `false` never.
    /// [`Theme::crosshair`](crate::Theme::crosshair) sets its color (`None`
    /// turns it off everywhere).
    #[must_use]
    pub fn crosshair(mut self, on: bool) -> Self {
        self.crosshair = Some(on);
        self
    }

    /// The crosshair setting, `None` for the default (see
    /// [`crosshair`](Self::crosshair)).
    #[must_use]
    pub fn crosshair_setting(&self) -> Option<bool> {
        self.crosshair
    }

    /// The gridline setting, `None` for the axis's default (see
    /// [`grid`](Self::grid)).
    #[must_use]
    pub fn grid_setting(&self) -> Option<bool> {
        self.grid
    }

    /// Whether zero is forced into the domain.
    #[must_use]
    pub fn includes_zero(&self) -> bool {
        self.include_zero
    }

    /// The fixed bounds, if any.
    #[must_use]
    pub fn fixed_bounds(&self) -> (Option<f64>, Option<f64>) {
        (self.min, self.max)
    }
}

/// A tick: a domain value and its label.
#[derive(Clone, Debug, PartialEq)]
pub struct Tick {
    /// Domain value.
    pub value: f64,
    /// Label text.
    pub label: String,
}

/// A mapping from a data domain to a pixel range.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Scale {
    kind: ScaleKind,
    d0: f64,
    d1: f64,
    r0: f64,
    r1: f64,
}

impl Scale {
    /// A scale from `domain` to the pixel `range`, repairing the domain as
    /// described in the module docs.
    ///
    /// ```
    /// use chart_flat::scale::{Scale, ScaleKind};
    ///
    /// let s = Scale::new(ScaleKind::Linear, (f64::NAN, f64::INFINITY), (0.0, 100.0));
    /// assert_eq!(s.domain(), (0.0, 1.0));
    /// assert_eq!(s.map(0.5), Some(50.0));
    /// ```
    #[must_use]
    pub fn new(kind: ScaleKind, domain: (f64, f64), range: (f64, f64)) -> Self {
        let (d0, d1) = repair_domain(kind, domain);
        let r0 = if range.0.is_finite() { range.0 } else { 0.0 };
        let r1 = if range.1.is_finite() { range.1 } else { r0 };
        Scale { kind, d0, d1, r0, r1 }
    }

    /// The repaired domain.
    #[must_use]
    pub fn domain(&self) -> (f64, f64) {
        (self.d0, self.d1)
    }

    /// The pixel range.
    #[must_use]
    pub fn range(&self) -> (f64, f64) {
        (self.r0, self.r1)
    }

    /// The scale kind.
    #[must_use]
    pub fn kind(&self) -> ScaleKind {
        self.kind
    }

    /// Maps a domain value to a pixel position (see the module docs).
    #[must_use]
    pub fn map(&self, v: f64) -> Option<f32> {
        let t = self.normalize(v)?;
        let px = self.r0 + t * (self.r1 - self.r0);
        Some(to_px(px))
    }

    /// The position of `v` in the domain as a fraction (`0` at the start,
    /// `1` at the end), clamped to `-1e6..=1e6`.
    #[must_use]
    pub fn normalize(&self, v: f64) -> Option<f64> {
        if v.is_nan() {
            return None;
        }
        let t = match self.kind {
            ScaleKind::Log => {
                if v <= 0.0 {
                    return None;
                }
                let (l0, l1) = (self.d0.log10(), self.d1.log10());
                (v.log10() - l0) / (l1 - l0)
            }
            ScaleKind::Categorical => (v + 0.5 - self.d0) / (self.d1 - self.d0),
            ScaleKind::Linear | ScaleKind::Time => {
                let v = clamp_f64(v, -MAX_DOMAIN * 4.0, MAX_DOMAIN * 4.0);
                (v - self.d0) / (self.d1 - self.d0)
            }
        };
        Some(clamp_f64(t, -1.0e6, 1.0e6))
    }

    /// Width of one category band in pixels (categorical scales), or 0.
    #[must_use]
    pub fn band_width(&self) -> f32 {
        if self.kind != ScaleKind::Categorical {
            return 0.0;
        }
        to_px(((self.r1 - self.r0) / (self.d1 - self.d0)).abs())
    }

    /// Ticks for this scale: at most `max_ticks`, about `hint` of them.
    /// Categorical labels come from `categories` when given.
    #[must_use]
    pub fn ticks(&self, hint: usize, max_ticks: usize, categories: &[String]) -> Vec<Tick> {
        let max_ticks = max_ticks.max(2);
        let hint = hint.clamp(2, max_ticks);
        match self.kind {
            ScaleKind::Linear => linear_ticks(self.d0, self.d1, hint, max_ticks),
            ScaleKind::Log => log_ticks(self.d0, self.d1, max_ticks),
            ScaleKind::Time => time_ticks(self.d0, self.d1, hint, max_ticks),
            ScaleKind::Categorical => category_ticks(self.d0, self.d1, max_ticks, categories),
        }
    }
}

/// Repairs a domain (see the module docs).
fn repair_domain(kind: ScaleKind, (a, b): (f64, f64)) -> (f64, f64) {
    let (mut lo, mut hi) = match (a.is_finite(), b.is_finite()) {
        (true, true) => (a.min(b), a.max(b)),
        (true, false) => (a, a),
        (false, true) => (b, b),
        (false, false) => (0.0, 1.0),
    };
    lo = clamp_f64(lo, -MAX_DOMAIN, MAX_DOMAIN);
    hi = clamp_f64(hi, -MAX_DOMAIN, MAX_DOMAIN);
    match kind {
        ScaleKind::Log => {
            lo = lo.max(MIN_LOG);
            hi = hi.max(lo);
            if hi <= lo * (1.0 + 1e-12) {
                // Widen by one decade on each side.
                lo = (lo / 10.0).max(MIN_LOG);
                hi = (hi * 10.0).min(MAX_DOMAIN);
            }
        }
        ScaleKind::Categorical => {
            // Band domain: categories occupy [lo, hi + 1).
            lo = lo.floor();
            hi = hi.floor() + 1.0;
        }
        ScaleKind::Linear | ScaleKind::Time => {
            let span = hi - lo;
            if span <= hi.abs().max(lo.abs()) * 1e-12 || span == 0.0 {
                let pad = if lo == 0.0 { 1.0 } else { lo.abs() * 0.1 };
                lo -= pad;
                hi += pad;
            }
        }
    }
    (lo, hi)
}

/// Heckbert's nice number: the 1, 2, 5 (× 10ⁿ) value closest to `x`
/// (`round`) or the smallest such value `>= x` (`!round`). Returns 1 for
/// non-finite or non-positive input.
///
/// ```
/// use chart_flat::scale::nice_number;
///
/// assert_eq!(nice_number(0.37, true), 0.5);
/// assert_eq!(nice_number(13.0, false), 20.0);
/// assert_eq!(nice_number(f64::NAN, true), 1.0);
/// ```
#[must_use]
pub fn nice_number(x: f64, round: bool) -> f64 {
    if !x.is_finite() || x <= 0.0 {
        return 1.0;
    }
    let base = pow10(floor_log10(x));
    let f = x / base;
    let nf = if round {
        if f < 1.5 {
            1.0
        } else if f < 3.0 {
            2.0
        } else if f < 7.0 {
            5.0
        } else {
            10.0
        }
    } else if f <= 1.0 {
        1.0
    } else if f <= 2.0 {
        2.0
    } else if f <= 5.0 {
        5.0
    } else {
        10.0
    };
    let v = nf * base;
    if v.is_finite() && v > 0.0 { v } else { 1.0 }
}

/// The nice domain covering `lo..=hi` with about `hint` steps:
/// `(nice_lo, nice_hi, step)`.
#[must_use]
pub fn nice_domain(lo: f64, hi: f64, hint: usize) -> (f64, f64, f64) {
    // The step comes from the raw span: rounding the span up first (as in
    // Heckbert's original) can double the step on small charts.
    let span = (hi / 2.0 - lo / 2.0) * 2.0;
    let step = nice_number(span / (hint.max(2) - 1) as f64, true);
    let nlo = (lo / step).floor() * step;
    let nhi = (hi / step).ceil() * step;
    if nlo.is_finite() && nhi.is_finite() && nhi > nlo {
        (nlo, nhi, step)
    } else {
        (lo, hi, (hi - lo).max(f64::MIN_POSITIVE))
    }
}

/// Linear ticks on nice steps inside `lo..=hi`.
fn linear_ticks(lo: f64, hi: f64, hint: usize, max_ticks: usize) -> Vec<Tick> {
    let (_, _, step) = nice_domain(lo, hi, hint);
    ticks_at_step(lo, hi, step, max_ticks)
}

/// Linear ticks at the multiples of `step` inside `lo..=hi` (at most
/// `max_ticks`; the two ends when fewer than two multiples fit).
pub(crate) fn ticks_at_step(lo: f64, hi: f64, step: f64, max_ticks: usize) -> Vec<Tick> {
    let step = if step.is_finite() && step > 0.0 {
        step
    } else {
        (hi - lo).abs().max(f64::MIN_POSITIVE)
    };
    let first = (lo / step).ceil();
    let mut out = Vec::with_capacity(max_ticks.min(64));
    let decimals = decimals_for(step);
    let mut prev = f64::NAN;
    for k in 0..max_ticks {
        let v = (first + k as f64) * step;
        // Stop when the step no longer advances (precision exhausted) or
        // the domain is passed.
        if !v.is_finite() || v > hi + step * 1e-9 || v == prev {
            break;
        }
        prev = v;
        out.push(Tick {
            value: v,
            label: format_number(v, decimals, step),
        });
    }
    if out.len() < 2 {
        out.clear();
        for v in [lo, hi] {
            out.push(Tick {
                value: v,
                label: format_number(v, decimals, (hi - lo).abs()),
            });
        }
    }
    out
}

/// Decimal places needed to tell ticks `step` apart (at most 12).
pub(crate) fn decimals_for(step: f64) -> usize {
    if !step.is_finite() || step <= 0.0 || step >= 1.0 {
        return 0;
    }
    // The decimal place of the step's leading digit.
    let d = -floor_log10(step);
    usize::try_from(d).unwrap_or(0).min(12)
}

/// Formats a tick value: fixed decimals for ordinary magnitudes,
/// scientific notation for very large or very small ones. Never prints
/// `-0`.
#[must_use]
pub fn format_number(v: f64, decimals: usize, step: f64) -> String {
    if !v.is_finite() {
        return String::new();
    }
    let v = if v == 0.0 || (step.is_finite() && v.abs() < step.abs() * 1e-9) {
        0.0
    } else {
        v
    };
    if v != 0.0 && (v.abs() >= 1.0e15 || v.abs() < 1.0e-9) {
        return format!("{v:.2e}");
    }
    let s = format!("{v:.decimals$}");
    if s.starts_with('-') && s.trim_start_matches(['-', '0', '.']).is_empty() {
        s.trim_start_matches('-').to_owned()
    } else {
        s
    }
}

/// Powers-of-ten ticks, thinned to at most `max_ticks`.
fn log_ticks(lo: f64, hi: f64, max_ticks: usize) -> Vec<Tick> {
    let e1 = floor_log10(hi);
    let e0 = {
        let f = floor_log10(lo);
        if pow10(f) < lo { f + 1 } else { f }
    };
    if e1 < e0 {
        return linear_ticks(lo, hi, 2, max_ticks);
    }
    let decades = usize::try_from(e1 - e0).unwrap_or(0) + 1;
    let stride = decades.div_ceil(max_ticks).max(1);
    (e0..=e1)
        .step_by(stride)
        .take(max_ticks)
        .map(|e| {
            let v = pow10(e);
            let label = if (-3..=6).contains(&e) {
                format_number(v, usize::try_from(-e).unwrap_or(0), v)
            } else {
                format!("1e{e}")
            };
            Tick { value: v, label }
        })
        .collect()
}

/// Calendar steps for time ticks, in seconds.
const TIME_STEPS: [f64; 19] = [
    1.0,
    2.0,
    5.0,
    10.0,
    15.0,
    30.0, // seconds
    60.0,
    300.0,
    900.0,
    1800.0, // minutes
    3600.0,
    10800.0,
    21600.0,
    43200.0, // hours
    86400.0,
    172800.0,
    604800.0, // days, week
    2_592_000.0,
    31_536_000.0, // ~month, year
];

/// Time ticks on calendar-friendly steps (UTC).
fn time_ticks(lo: f64, hi: f64, hint: usize, max_ticks: usize) -> Vec<Tick> {
    let span = hi - lo;
    let wanted = span / hint as f64;
    let step = match TIME_STEPS.iter().copied().find(|&s| s >= wanted) {
        Some(s) => s,
        // Beyond a year: whole multiples of years on nice numbers.
        None => nice_number(wanted / 31_536_000.0, false) * 31_536_000.0,
    };
    let first = (lo / step).ceil();
    let mut out = Vec::new();
    let mut prev = f64::NAN;
    for k in 0..max_ticks {
        let v = (first + k as f64) * step;
        if !v.is_finite() || v > hi || v == prev {
            break;
        }
        prev = v;
        out.push(Tick {
            value: v,
            label: format_time(v, step),
        });
    }
    out
}

/// Formats seconds since the epoch (UTC) at a resolution suited to `step`.
#[must_use]
pub fn format_time(secs: f64, step: f64) -> String {
    let secs = clamp_f64(secs.floor(), -1.0e15, 1.0e15) as i64;
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let (y, m, d) = civil_from_days(days);
    let (hh, mm, ss) = (rem / 3600, (rem % 3600) / 60, rem % 60);
    if step >= 31_536_000.0 {
        format!("{y}")
    } else if step >= 2_592_000.0 {
        format!("{y}-{m:02}")
    } else if step >= 86_400.0 {
        format!("{y}-{m:02}-{d:02}")
    } else if step >= 60.0 {
        format!("{hh:02}:{mm:02}")
    } else {
        format!("{hh:02}:{mm:02}:{ss:02}")
    }
}

/// Days since 1970-01-01 to a proleptic Gregorian (year, month, day)
/// (Howard Hinnant's algorithm). Inputs are bounded by the caller.
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z.saturating_add(719_468);
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = u32::try_from(doy - (153 * mp + 2) / 5 + 1).unwrap_or(1);
    let m = u32::try_from(if mp < 10 { mp + 3 } else { mp - 9 }).unwrap_or(1);
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// One tick per category band, thinned to at most `max_ticks`.
fn category_ticks(lo: f64, hi: f64, max_ticks: usize, categories: &[String]) -> Vec<Tick> {
    let n = clamp_f64(hi - lo, 0.0, 1.0e9) as usize;
    let stride = n.div_ceil(max_ticks).max(1);
    (0..n)
        .step_by(stride)
        .take(max_ticks)
        .map(|i| {
            let value = lo + i as f64;
            let label = clamp_f64(value, 0.0, 1.0e9) as usize;
            let label = categories.get(label).cloned().unwrap_or_else(|| format!("{label}"));
            Tick { value, label }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ticks_are_bounded_for_tiny_spans_at_huge_magnitude() {
        let s = Scale::new(ScaleKind::Linear, (1e300, 1e300 * (1.0 + 1e-15)), (0.0, 100.0));
        let t = s.ticks(10, 16, &[]);
        assert!(t.len() <= 16 && t.len() >= 2);
    }

    #[test]
    fn linear_ticks_are_nice() {
        let t = linear_ticks(0.0, 97.0, 6, 32);
        let v: Vec<f64> = t.iter().map(|t| t.value).collect();
        assert_eq!(v, vec![0.0, 20.0, 40.0, 60.0, 80.0]);
        assert_eq!(t[1].label, "20");
        // 0..21 in three ticks: 21 / 2 = 10.5 rounds to a step of 10.
        let v: Vec<f64> = linear_ticks(0.0, 21.0, 3, 32).iter().map(|t| t.value).collect();
        assert_eq!(v, vec![0.0, 10.0, 20.0]);
    }

    #[test]
    fn log_ticks_decades() {
        let s = Scale::new(ScaleKind::Log, (1.0, 1e6), (0.0, 1.0));
        assert_eq!(s.ticks(6, 32, &[]).len(), 7);
        assert_eq!(s.map(-1.0), None);
        let wide = Scale::new(ScaleKind::Log, (1e-300, 1e300), (0.0, 1.0));
        assert!(wide.ticks(6, 8, &[]).len() <= 8);
    }

    #[test]
    fn time_labels() {
        assert_eq!(format_time(0.0, 86_400.0), "1970-01-01");
        assert_eq!(format_time(951_782_400.0, 86_400.0), "2000-02-29");
        assert_eq!(format_time(3_723.0, 1.0), "01:02:03");
    }

    #[test]
    fn negative_zero_label() {
        assert_eq!(format_number(-0.0, 1, 0.1), "0.0");
        assert_eq!(format_number(-1e-17, 1, 0.1), "0.0");
    }
}
