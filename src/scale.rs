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

use std::sync::Arc;

use crate::num::{clamp_f64, floor_log10, pow10, to_px};

/// Largest absolute domain bound. Data beyond it is still drawn, pinned
/// to the plot edge.
pub const MAX_DOMAIN: f64 = 1.0e300;

/// Smallest lower bound of a log scale.
pub const MIN_LOG: f64 = 1.0e-300;

/// Smallest linear span relative to the domain's magnitude: narrower
/// domains (`1e15 ..= 1e15 + 1`) are widened around their value.
pub const MIN_RELATIVE_SPAN: f64 = 1.0e-14;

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

/// A caller's value formatter (see [`NumberFormat::Custom`]).
pub type ValueFormatter = Arc<dyn Fn(f64) -> String + Send + Sync>;

/// Most characters kept from a [`NumberFormat::Custom`] result (the layout
/// then shortens labels to [`ChartLimits::max_label_chars`](crate::ChartLimits::max_label_chars)).
pub const MAX_CUSTOM_CHARS: usize = 200;

/// How tick labels (and tooltip values on the y axes) print numbers.
#[derive(Clone, Default)]
#[non_exhaustive]
pub enum NumberFormat {
    /// Decimals as the tick step needs (`1250`, `0.25`).
    #[default]
    Plain,
    /// Thousands, millions, billions and trillions shortened (`1.2k`,
    /// `3.4M`, `5B`, `2T`).
    Compact,
    /// The value times 100 with a `%` sign (`0.25` → `25%`).
    Percent,
    /// A currency symbol before a compact amount (`$1.2k`, `€30`); the
    /// minus sign goes before the symbol.
    Currency(char),
    /// Exactly this many decimals (at most [`MAX_DECIMALS`]), whatever the
    /// tick step: `Fixed(2)` prints `3.10`.
    Fixed(u8),
    /// The caller's function of the value (the tick step is not passed).
    /// Its result is cut to [`MAX_CUSTOM_CHARS`] characters and stripped
    /// of control characters other than `\n` (a line break in a tick
    /// label), so a hostile formatter cannot break the layout; a panic in
    /// it prints an empty label where unwinding is available. Formats
    /// compare equal when they share the same `Arc`.
    ///
    /// ```
    /// use std::sync::Arc;
    /// use chart_flat::NumberFormat;
    ///
    /// let ms = NumberFormat::Custom(Arc::new(|v| format!("{v:.0} ms")));
    /// assert_eq!(ms.format(120.4, 1.0), "120 ms");
    /// let hostile = NumberFormat::Custom(Arc::new(|_| "\u{7}x".repeat(1000)));
    /// assert_eq!(hostile.format(1.0, 1.0).chars().count(), 200);
    /// ```
    Custom(ValueFormatter),
}

impl std::fmt::Debug for NumberFormat {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            NumberFormat::Plain => f.write_str("Plain"),
            NumberFormat::Compact => f.write_str("Compact"),
            NumberFormat::Percent => f.write_str("Percent"),
            NumberFormat::Currency(c) => f.debug_tuple("Currency").field(c).finish(),
            NumberFormat::Fixed(d) => f.debug_tuple("Fixed").field(d).finish(),
            NumberFormat::Custom(_) => f.write_str("Custom(..)"),
        }
    }
}

impl PartialEq for NumberFormat {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (NumberFormat::Plain, NumberFormat::Plain)
            | (NumberFormat::Compact, NumberFormat::Compact)
            | (NumberFormat::Percent, NumberFormat::Percent) => true,
            (NumberFormat::Currency(a), NumberFormat::Currency(b)) => a == b,
            (NumberFormat::Fixed(a), NumberFormat::Fixed(b)) => a == b,
            (NumberFormat::Custom(a), NumberFormat::Custom(b)) => std::ptr::addr_eq(Arc::as_ptr(a), Arc::as_ptr(b)),
            _ => false,
        }
    }
}

impl Eq for NumberFormat {}

impl std::hash::Hash for NumberFormat {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        std::mem::discriminant(self).hash(state);
        match self {
            NumberFormat::Currency(c) => c.hash(state),
            NumberFormat::Fixed(d) => d.hash(state),
            NumberFormat::Custom(f) => Arc::as_ptr(f).cast::<()>().addr().hash(state),
            _ => {}
        }
    }
}

/// A custom formatter's result made safe for the layout: at most
/// [`MAX_CUSTOM_CHARS`] characters, control characters other than `\n`
/// dropped.
fn sanitize_custom(s: &str) -> String {
    s.chars()
        .filter(|&c| c == '\n' || !c.is_control())
        .take(MAX_CUSTOM_CHARS)
        .collect()
}

/// Most decimals any label prints: enough to tell apart every tick a
/// repaired domain can produce (f64 keeps about 16 significant digits).
pub const MAX_DECIMALS: usize = 15;

impl NumberFormat {
    /// `v` printed with this format, at the precision a tick `step` needs.
    ///
    /// ```
    /// use chart_flat::scale::NumberFormat;
    ///
    /// assert_eq!(NumberFormat::Compact.format(1_250.0, 250.0), "1.25k");
    /// assert_eq!(NumberFormat::Compact.format(3_000_000.0, 1e6), "3M");
    /// assert_eq!(NumberFormat::Percent.format(0.25, 0.05), "25%");
    /// assert_eq!(NumberFormat::Currency('$').format(-1_500.0, 500.0), "-$1.5k");
    /// assert_eq!(NumberFormat::Plain.format(2.5, 0.5), "2.5");
    /// assert_eq!(NumberFormat::Fixed(2).format(3.1, 1.0), "3.10");
    /// // Narrow steps keep their precision instead of collapsing to "1k".
    /// assert_eq!(NumberFormat::Compact.format(1_000.002, 0.001), "1000.002");
    /// ```
    #[must_use]
    pub fn format(&self, v: f64, step: f64) -> String {
        if !v.is_finite() {
            return String::new();
        }
        let step = if step.is_finite() && step > 0.0 {
            step
        } else {
            v.abs().max(1.0)
        };
        match self {
            NumberFormat::Plain => format_number(v, decimals_for(step), step),
            NumberFormat::Percent => {
                let (v, step) = (v * 100.0, step * 100.0);
                format!("{}%", format_number(v, step_decimals(step), step))
            }
            NumberFormat::Compact => compact(v, step),
            NumberFormat::Fixed(d) => format_number(v, usize::from(*d).min(MAX_DECIMALS), 0.0),
            NumberFormat::Custom(f) => {
                // A formatter that panics prints an empty label (the input
                // only holds the value, so nothing is left half-updated).
                let out = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(v))).unwrap_or_default();
                sanitize_custom(&out)
            }
            NumberFormat::Currency(c) => {
                let body = compact(v.abs(), step);
                if v < 0.0 && body != "0" {
                    format!("-{c}{body}")
                } else {
                    format!("{c}{body}")
                }
            }
        }
    }
}

/// Decimals that print every multiple of `step` exactly (at most
/// [`MAX_DECIMALS`]): 1 for 2.5, 2 for 0.25, 0 for 5.
fn step_decimals(step: f64) -> usize {
    let base = decimals_for(step);
    (base..=MAX_DECIMALS)
        .find(|&d| {
            let scaled = step * pow10(i32::try_from(d).unwrap_or(0));
            (scaled - scaled.round()).abs() <= scaled.abs() * 1e-9 + 1e-9
        })
        .unwrap_or(MAX_DECIMALS)
}

/// `v` with a k / M / B / T suffix, trailing zeros dropped. A step finer
/// than three decimals of the unit prints the full number instead, so
/// ticks never collapse to the same text (`1k`, `1k`).
fn compact(v: f64, step: f64) -> String {
    const UNITS: [(f64, &str); 4] = [(1e12, "T"), (1e9, "B"), (1e6, "M"), (1e3, "k")];
    let (div, suffix) = UNITS.iter().copied().find(|&(d, _)| v.abs() >= d).unwrap_or((1.0, ""));
    let (v, step, suffix, cap) = if decimals_for(step / div) > 3 {
        (v, step, "", MAX_DECIMALS)
    } else {
        (v / div, step / div, suffix, 3)
    };
    let s = trim_zeros(format_number(v, step_decimals(step).min(cap), step));
    format!("{s}{suffix}")
}

/// `s` without trailing fractional zeros (`1.50` → `1.5`, `2.0` → `2`,
/// `1.20e5` → `1.2e5`).
pub(crate) fn trim_zeros(s: String) -> String {
    let (mantissa, exp) = s.split_once('e').map_or((s.as_str(), None), |(m, e)| (m, Some(e)));
    if !mantissa.contains('.') {
        return s;
    }
    let m = mantissa.trim_end_matches('0').trim_end_matches('.');
    match exp {
        Some(e) => format!("{m}e{e}"),
        None => m.to_owned(),
    }
}

/// Where an axis is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum AxisPosition {
    /// The usual side: bottom for the x axis, left for the y axis (right
    /// for the secondary y axis).
    #[default]
    Auto,
    /// Above the plot (x axis).
    Top,
    /// Below the plot (x axis).
    Bottom,
    /// Left of the plot (y axes).
    Left,
    /// Right of the plot (y axes).
    Right,
}

/// The unit of the values on a time axis.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum TimeUnit {
    /// Seconds since the Unix epoch.
    #[default]
    Seconds,
    /// Milliseconds since the Unix epoch (JavaScript's `Date.now()`).
    Milliseconds,
}

impl TimeUnit {
    /// Data units per second.
    #[must_use]
    pub fn per_second(self) -> f64 {
        match self {
            TimeUnit::Seconds => 1.0,
            TimeUnit::Milliseconds => 1000.0,
        }
    }
}

/// The axis line along the plot edge (Chart.js `border`).
#[derive(Clone, Debug, PartialEq)]
pub struct AxisBorder {
    /// Width in pixels (0 for none).
    pub width: f32,
    /// Color; `None` for the theme's axis color.
    pub color: Option<svg_flat::Color>,
    /// Dash pattern in pixels (empty for solid).
    pub dash: Vec<f32>,
}

/// Most entries read from a dash pattern.
pub const MAX_DASH: usize = 8;

/// A dash pattern with every entry finite and in `0..=1000` px, at most
/// [`MAX_DASH`] entries; empty (solid) when nothing usable is left or the
/// entries add up to under [`MIN_DASH_PERIOD`] (a tiny period would cut a
/// line into millions of dashes).
pub(crate) fn sanitize_dash(dash: &[f32]) -> Vec<f32> {
    let d: Vec<f32> = dash
        .iter()
        .take(MAX_DASH)
        .map(|&v| {
            if v.is_finite() {
                clamp_f64(f64::from(v), 0.0, 1000.0) as f32
            } else {
                0.0
            }
        })
        .collect();
    if d.iter().sum::<f32>() < MIN_DASH_PERIOD {
        Vec::new()
    } else {
        d
    }
}

/// Shortest dash period (dash plus gap lengths) kept, in pixels.
pub const MIN_DASH_PERIOD: f32 = 2.0;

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
    reverse: bool,
    suggested: (Option<f64>, Option<f64>),
    grace: f64,
    format: NumberFormat,
    position: AxisPosition,
    time_unit: TimeUnit,
    timeseries: bool,
    grid_dash: Vec<f32>,
    border: Option<AxisBorder>,
    ticks_drawn: bool,
    tick_length: f32,
    tick_width: f32,
    tick_padding: Option<f32>,
    rotation: (f32, f32),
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
            reverse: false,
            suggested: (None, None),
            grace: 0.0,
            format: NumberFormat::Plain,
            position: AxisPosition::Auto,
            time_unit: TimeUnit::Seconds,
            timeseries: false,
            grid_dash: Vec::new(),
            border: None,
            ticks_drawn: false,
            tick_length: 6.0,
            tick_width: 1.0,
            tick_padding: None,
            rotation: (0.0, 45.0),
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

    /// A time axis: x values are seconds since the Unix epoch, ticks fall
    /// on whole seconds, minutes, hours, days, calendar months or years
    /// (UTC), picked from the span. Use [`time_unit`](Self::time_unit) for
    /// milliseconds.
    #[must_use]
    pub fn time() -> Self {
        Axis::new().kind(ScaleKind::Time)
    }

    /// A time-series axis (Chart.js `timeseries`): x values are timestamps
    /// like [`time`](Self::time), but the points are spaced evenly in data
    /// order, so gaps in time (weekends, outages) take no room; tick labels
    /// show the points' times.
    #[must_use]
    pub fn timeseries() -> Self {
        let mut a = Axis::time();
        a.timeseries = true;
        a
    }

    /// The unit of time values (seconds by default).
    #[must_use]
    pub fn time_unit(mut self, unit: TimeUnit) -> Self {
        self.time_unit = unit;
        self
    }

    /// Runs the axis backwards: the y axis from top to bottom, the x axis
    /// from right to left.
    #[must_use]
    pub fn reverse(mut self, on: bool) -> Self {
        self.reverse = on;
        self
    }

    /// Chart.js's `beginAtZero`: the same as
    /// [`include_zero`](Self::include_zero).
    #[must_use]
    pub fn begin_at_zero(self, on: bool) -> Self {
        self.include_zero(on)
    }

    /// A minimum the domain reaches at least, while data below it still
    /// widens the domain (unlike [`min`](Self::min)). Non-finite values are
    /// ignored.
    #[must_use]
    pub fn suggested_min(mut self, v: f64) -> Self {
        self.suggested.0 = v.is_finite().then_some(v);
        self
    }

    /// A maximum the domain reaches at least (see
    /// [`suggested_min`](Self::suggested_min)).
    #[must_use]
    pub fn suggested_max(mut self, v: f64) -> Self {
        self.suggested.1 = v.is_finite().then_some(v);
        self
    }

    /// Headroom added past the data, as a fraction of its span (Chart.js
    /// `grace`; `0.05` is 5%): above the highest value, and below the
    /// lowest unless zero is forced into the domain or the lowest value is
    /// zero or more. Clamped to `0..=10`; NaN is 0. Fixed bounds are kept.
    #[must_use]
    pub fn grace(mut self, fraction: f64) -> Self {
        self.grace = if fraction.is_finite() {
            clamp_f64(fraction, 0.0, 10.0)
        } else {
            0.0
        };
        self
    }

    /// How tick labels print numbers (and, on y axes, tooltip values).
    #[must_use]
    pub fn format(mut self, format: NumberFormat) -> Self {
        self.format = format;
        self
    }

    /// Where the axis is drawn: [`AxisPosition::Top`] or `Bottom` for the
    /// x axis, `Left` or `Right` for y axes (others mean the default).
    #[must_use]
    pub fn position(mut self, position: AxisPosition) -> Self {
        self.position = position;
        self
    }

    /// Dashes the axis's gridlines: alternating dash and gap lengths in
    /// pixels (at most [`MAX_DASH`] entries; non-finite or negative entries
    /// are 0; empty, or a period under [`MIN_DASH_PERIOD`], is solid).
    #[must_use]
    pub fn grid_dash(mut self, dash: &[f32]) -> Self {
        self.grid_dash = sanitize_dash(dash);
        self
    }

    /// Draws the axis line along the plot edge (Chart.js `border`): `width`
    /// pixels (clamped to `0..=16`, non-finite is 0), in `color` (the
    /// theme's axis color for `None`), dashed by `dash`.
    #[must_use]
    pub fn border(mut self, width: f32, color: Option<svg_flat::Color>, dash: &[f32]) -> Self {
        let width = if width.is_finite() {
            clamp_f64(f64::from(width), 0.0, 16.0) as f32
        } else {
            0.0
        };
        self.border = Some(AxisBorder {
            width,
            color,
            dash: sanitize_dash(dash),
        });
        self
    }

    /// Draws tick marks outside the plot at every tick: `length` and
    /// `width` in pixels (clamped to `0..=32` and `0..=8`; non-finite
    /// values keep the defaults of 6 and 1).
    #[must_use]
    pub fn tick_marks(mut self, length: f32, width: f32) -> Self {
        self.ticks_drawn = true;
        if length.is_finite() {
            self.tick_length = clamp_f64(f64::from(length), 0.0, 32.0) as f32;
        }
        if width.is_finite() {
            self.tick_width = clamp_f64(f64::from(width), 0.0, 8.0) as f32;
        }
        self
    }

    /// The gap between the tick labels and the plot (or the tick marks),
    /// in pixels (clamped to `0..=256`; non-finite means the theme's label
    /// gap).
    #[must_use]
    pub fn tick_padding(mut self, px: f32) -> Self {
        self.tick_padding = px.is_finite().then(|| clamp_f64(f64::from(px), 0.0, 256.0) as f32);
        self
    }

    /// Limits the x labels' rotation to `min..=max` degrees (0 to 90; by
    /// default 0 to 45). Labels rotate only as far as they must to stay
    /// apart, and never less than `min`; with `max` 0 they never rotate and
    /// are thinned instead. Non-finite values keep the defaults.
    #[must_use]
    pub fn rotation(mut self, min: f32, max: f32) -> Self {
        let deg = |v: f32, d: f32| {
            if v.is_finite() {
                clamp_f64(f64::from(v), 0.0, 90.0) as f32
            } else {
                d
            }
        };
        let (lo, hi) = (deg(min, 0.0), deg(max, 45.0));
        self.rotation = (lo.min(hi), hi.max(lo));
        self
    }

    /// Whether the axis runs backwards.
    #[must_use]
    pub fn is_reversed(&self) -> bool {
        self.reverse
    }

    /// The suggested bounds.
    #[must_use]
    pub fn suggested_bounds(&self) -> (Option<f64>, Option<f64>) {
        self.suggested
    }

    /// The grace fraction.
    #[must_use]
    pub fn grace_fraction(&self) -> f64 {
        self.grace
    }

    /// The number format.
    #[must_use]
    pub fn number_format(&self) -> NumberFormat {
        self.format.clone()
    }

    /// The position setting.
    #[must_use]
    pub fn axis_position(&self) -> AxisPosition {
        self.position
    }

    /// The unit of time values.
    #[must_use]
    pub fn time_unit_setting(&self) -> TimeUnit {
        self.time_unit
    }

    /// Whether this is a time-series axis.
    #[must_use]
    pub fn is_timeseries(&self) -> bool {
        self.timeseries && self.kind == ScaleKind::Time
    }

    /// The gridline dash pattern (empty for solid).
    #[must_use]
    pub fn grid_dash_pattern(&self) -> &[f32] {
        &self.grid_dash
    }

    /// The axis border, if any.
    #[must_use]
    pub fn border_style(&self) -> Option<&AxisBorder> {
        self.border.as_ref()
    }

    /// The tick marks (`length`, `width`), if drawn.
    #[must_use]
    pub fn tick_mark_style(&self) -> Option<(f32, f32)> {
        self.ticks_drawn.then_some((self.tick_length, self.tick_width))
    }

    /// The tick padding override.
    #[must_use]
    pub fn tick_padding_setting(&self) -> Option<f32> {
        self.tick_padding
    }

    /// The rotation limits in degrees.
    #[must_use]
    pub fn rotation_limits(&self) -> (f32, f32) {
        self.rotation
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
            ScaleKind::Log => log_ticks(self.d0, self.d1, hint, max_ticks),
            ScaleKind::Time => time_ticks(self.d0, self.d1, hint, max_ticks, 1.0),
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
            // Spans down to ~45 ulp of the magnitude stay as they are (the
            // labels have the digits to tell them apart).
            if span <= hi.abs().max(lo.abs()) * MIN_RELATIVE_SPAN || span == 0.0 {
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

/// Most times [`nice_domain`] refines a coarse step.
const MAX_STEP_REFINES: usize = 6;

/// The nice domain covering `lo..=hi` with about `hint` steps (finer
/// when the rounded domain would exceed 1.5 times the span):
/// `(nice_lo, nice_hi, step)`.
#[must_use]
pub fn nice_domain(lo: f64, hi: f64, hint: usize) -> (f64, f64, f64) {
    // The step comes from the raw span: rounding the span up first (as in
    // Heckbert's original) can double the step on small charts.
    let span = (hi / 2.0 - lo / 2.0) * 2.0;
    let mut step = nice_number(span / (hint.max(2) - 1) as f64, true);
    // A coarse step on few ticks can more than double the domain
    // (`-40 ..= 230` → `-200 ..= 400`): finer nice steps keep the rounded
    // domain within 1.5 times the data's span.
    for _ in 0..MAX_STEP_REFINES {
        let (nlo, nhi) = ((lo / step).floor() * step, (hi / step).ceil() * step);
        let finer = nice_number(step * 0.45, true);
        if !(span > 0.0 && nhi - nlo > span * 1.5 && finer < step) {
            break;
        }
        step = finer;
    }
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
    // One notation for the whole axis: scientific when the largest end
    // needs it, so `9e14` and `1e15` never mix plain and scientific.
    // The mantissa digits come from the largest end too, so every label
    // has the same precision (`8.0e14`, `1.0e15`).
    let top = lo.abs().max(hi.abs());
    let sci = needs_scientific(top);
    let label = |v: f64, step: f64| {
        if sci {
            scientific_digits(v, mantissa_digits(top, step))
        } else {
            format_number(v, decimals, step)
        }
    };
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
            label: label(v, step),
        });
    }
    if out.len() < 2 {
        out.clear();
        for v in [lo, hi] {
            out.push(Tick {
                value: v,
                label: label(v, (hi - lo).abs()),
            });
        }
    }
    out
}

/// `true` for magnitudes printed in scientific notation: at least `1e15`,
/// or nonzero and below `1e-9`.
fn needs_scientific(abs: f64) -> bool {
    abs >= 1.0e15 || (abs > 0.0 && abs < 1.0e-9)
}

/// `v` in scientific notation with the mantissa digits that tell apart
/// multiples of `step` (`1.00010e-10` next to `1.00012e-10`), at most
/// [`MAX_DECIMALS`]; zero prints `0`.
fn scientific(v: f64, step: f64) -> String {
    if !v.is_finite() {
        return String::new();
    }
    if v == 0.0 || (step.is_finite() && step > 0.0 && v.abs() < step * 1e-9) {
        return "0".to_owned();
    }
    scientific_digits(v, mantissa_digits(v.abs(), step))
}

/// Mantissa digits that tell apart multiples of `step` near `abs` (2 for
/// an unusable step, at most [`MAX_DECIMALS`]).
fn mantissa_digits(abs: f64, step: f64) -> usize {
    if !(step.is_finite() && step > 0.0 && abs.is_finite() && abs > 0.0) {
        return 2;
    }
    let d = floor_log10(abs).saturating_sub(floor_log10(step)).clamp(0, 15);
    usize::try_from(d).unwrap_or(2).min(MAX_DECIMALS)
}

/// `v` in scientific notation with `digits` mantissa decimals; zero (and
/// anything printing as zero) is `0`.
fn scientific_digits(v: f64, digits: usize) -> String {
    if !v.is_finite() {
        return String::new();
    }
    if v == 0.0 {
        return "0".to_owned();
    }
    format!("{v:.digits$e}")
}

/// Decimal places needed to tell ticks `step` apart (at most
/// [`MAX_DECIMALS`]).
pub(crate) fn decimals_for(step: f64) -> usize {
    if !step.is_finite() || step <= 0.0 || step >= 1.0 {
        return 0;
    }
    // The decimal place of the step's leading digit.
    let d = -floor_log10(step);
    usize::try_from(d).unwrap_or(0).min(MAX_DECIMALS)
}

/// Formats a tick value: fixed decimals (at most [`MAX_DECIMALS`]) for
/// ordinary magnitudes, scientific notation for very large or very small
/// ones, with as many mantissa digits as `step` needs. Never prints `-0`.
///
/// ```
/// use chart_flat::scale::format_number;
///
/// assert_eq!(format_number(1.5e-10, 0, 1e-11), "1.5e-10");
/// assert_eq!(format_number(-0.0001, 2, 0.01), "0.00");
/// ```
#[must_use]
pub fn format_number(v: f64, decimals: usize, step: f64) -> String {
    let decimals = decimals.min(MAX_DECIMALS);
    if !v.is_finite() {
        return String::new();
    }
    let v = if v == 0.0 || (step.is_finite() && v.abs() < step.abs() * 1e-9) {
        0.0
    } else {
        v
    };
    if v != 0.0 && needs_scientific(v.abs()) {
        return scientific(v, step);
    }
    let s = format!("{v:.decimals$}");
    if s.starts_with('-') && s.trim_start_matches(['-', '0', '.']).is_empty() {
        s.trim_start_matches('-').to_owned()
    } else {
        s
    }
}

/// Log ticks: powers of ten thinned to at most `max_ticks`; with fewer
/// than three powers in the domain, the 2× and 5× multiples too; with
/// none (`1.01 ..= 1.02`), nice linear ticks (about `hint`).
fn log_ticks(lo: f64, hi: f64, hint: usize, max_ticks: usize) -> Vec<Tick> {
    let e1 = floor_log10(hi);
    let e0 = {
        let f = floor_log10(lo);
        if pow10(f) < lo { f + 1 } else { f }
    };
    if e1 < e0 {
        return linear_ticks(lo, hi, hint, max_ticks);
    }
    let log_label = |m: u8, e: i32, v: f64| {
        if (-3..=6).contains(&e) {
            format_number(v, usize::try_from(-e).unwrap_or(0), v)
        } else {
            format!("{m}e{e}")
        }
    };
    if e1 - e0 < 2 {
        let (lo_t, hi_t) = (lo * (1.0 - 1e-9), hi * (1.0 + 1e-9));
        let mut out = Vec::with_capacity(9);
        for e in (e0 - 1)..=e1 {
            for m in [1u8, 2, 5] {
                let v = f64::from(m) * pow10(e);
                if v >= lo_t && v <= hi_t && out.len() < max_ticks {
                    out.push(Tick {
                        value: v,
                        label: log_label(m, e, v),
                    });
                }
            }
        }
        return out;
    }
    let decades = usize::try_from(e1 - e0).unwrap_or(0) + 1;
    let stride = decades.div_ceil(max_ticks).max(1);
    (e0..=e1)
        .step_by(stride)
        .take(max_ticks)
        .map(|e| {
            let v = pow10(e);
            Tick {
                value: v,
                label: log_label(1, e, v),
            }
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

/// Time ticks on calendar-friendly steps (UTC) for a domain in data units
/// of `1 / per_second` seconds: whole seconds, minutes, hours, days or
/// weeks, then calendar months (1, 2, 3 or 6) and years, picked so about
/// `hint` ticks fall in the domain (at most `max_ticks`).
///
/// ```
/// use chart_flat::scale::time_ticks;
///
/// // Three months in milliseconds: ticks on the first of each month.
/// let jan = 1_704_067_200_000.0; // 2024-01-01
/// let ticks = time_ticks(jan, jan + 90.0 * 86_400_000.0, 3, 16, 1000.0);
/// let labels: Vec<&str> = ticks.iter().map(|t| t.label.as_str()).collect();
/// assert_eq!(labels, ["2024-01", "2024-02", "2024-03"]);
/// ```
#[must_use]
pub fn time_ticks(lo: f64, hi: f64, hint: usize, max_ticks: usize, per_second: f64) -> Vec<Tick> {
    let ps = if per_second.is_finite() && per_second > 0.0 {
        per_second
    } else {
        1.0
    };
    let (lo_s, hi_s) = (lo / ps, hi / ps);
    let span = hi_s - lo_s;
    if !(span.is_finite() && span > 0.0) {
        return Vec::new();
    }
    let wanted = span / hint.max(1) as f64;
    let mut out = Vec::new();
    if wanted > 2_000_000.0 {
        // Calendar months, then years.
        let months = match wanted / 2_629_746.0 {
            m if m <= 1.5 => 1,
            m if m <= 2.5 => 2,
            m if m <= 4.5 => 3,
            m if m <= 9.0 => 6,
            m => (nice_number(m / 12.0, false).max(1.0) * 12.0).min(1.2e6) as i64,
        };
        let start = clamp_f64(lo_s.floor(), -1.0e15, 1.0e15) as i64;
        let (y, m, _) = civil_from_days(start.div_euclid(86_400));
        // Months since year 0, rounded up to the step.
        let mut k = (y * 12 + i64::from(m) - 1).div_euclid(months) * months;
        for _ in 0..max_ticks.saturating_mul(2) {
            let (yy, mm) = (k.div_euclid(12), u32::try_from(k.rem_euclid(12) + 1).unwrap_or(1));
            let secs = days_from_civil(yy, mm, 1) as f64 * 86_400.0;
            k = k.saturating_add(months);
            if secs < lo_s {
                continue;
            }
            if secs > hi_s || out.len() >= max_ticks {
                break;
            }
            let label = if months % 12 == 0 {
                format!("{yy}")
            } else {
                format!("{yy}-{mm:02}")
            };
            out.push(Tick {
                value: secs * ps,
                label,
            });
        }
        return out;
    }
    let step = TIME_STEPS.iter().copied().find(|&s| s >= wanted).unwrap_or(604_800.0);
    let first = (lo_s / step).ceil();
    let mut prev = f64::NAN;
    for k in 0..max_ticks {
        let v = (first + k as f64) * step;
        if !v.is_finite() || v > hi_s || v == prev {
            break;
        }
        prev = v;
        out.push(Tick {
            value: v * ps,
            label: format_time(v, step),
        });
    }
    out
}

/// Days since 1970-01-01 of a proleptic Gregorian date (Howard Hinnant's
/// algorithm); the inverse of `civil_from_days`. Inputs are bounded by the
/// caller.
fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let m = i64::from(m);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + i64::from(d) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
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
        for (y, m, d) in [(1970, 1, 1), (2000, 2, 29), (2024, 12, 31), (1969, 7, 20), (-44, 3, 15)] {
            assert_eq!(civil_from_days(days_from_civil(y, m, d)), (y, m, d));
        }
    }

    #[test]
    fn negative_zero_label() {
        assert_eq!(format_number(-0.0, 1, 0.1), "0.0");
        assert_eq!(format_number(-1e-17, 1, 0.1), "0.0");
    }
}
