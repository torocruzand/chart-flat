//! Stage 1: data ingestion and sanitization.
//!
//! Every value that reaches a scale, a layout or the scene passes through
//! [`sanitize`] first. The module owns these invariants:
//!
//! * **Only finite pairs survive.** A point whose x or y is `NaN` or
//!   infinite is dropped and counted in [`SanitizeReport::non_finite`].
//!   Nothing downstream ever sees a non-finite data value.
//! * **Mismatched lengths never panic.** When explicit x values are given,
//!   the series is truncated to the shorter of the two vectors and the
//!   difference is counted in [`SanitizeReport::length_mismatch`].
//! * **Input work is bounded.** At most
//!   [`ChartLimits::max_points_per_series`] input pairs are read; the rest
//!   are counted in [`SanitizeReport::over_limit`] and ignored.
//! * **Render work is bounded.** Line, area and scatter series longer than
//!   [`ChartLimits::max_render_points`] are reduced with
//!   Largest-Triangle-Three-Buckets ([`lttb`]), which keeps the visual
//!   extremes of the curve. Bar series are capped at
//!   [`ChartLimits::max_categories`] instead, since every bar is drawn.
//! * **Original indices are kept.** Each [`DataPoint`] remembers the index
//!   it had in the caller's vectors, so hit-test results refer to the
//!   caller's data even after filtering and downsampling.
//! * **Gaps are remembered.** Dropping a non-finite value from a line or
//!   area series leaves a gap: [`CleanSeries::breaks`] records where each
//!   contiguous run starts, so the layout splits the polyline there instead
//!   of bridging the missing data (unless the series opts in with
//!   [`Series::span_gaps`]). Breaks survive downsampling.
//! * **Bubble sizes and pie values are checked too.** A bubble whose size
//!   is non-finite or negative is dropped like a non-finite value; a pie
//!   slice whose value is zero or negative is dropped and counted in
//!   [`SanitizeReport::non_positive`].
//! * **Empty is valid.** An empty or fully non-finite series sanitizes to
//!   zero points; the chart then draws axes and no marks.
//!
//! All work here is linear in the number of points read, and polls the
//! chart's cancel flag every [`CANCEL_POLL_POINTS`] points.

use std::borrow::Borrow;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use svg_flat::{Color, SvgDocument};

use crate::{ChartError, ChartLimits};

/// How often (in points) long loops check the cancel flag.
pub const CANCEL_POLL_POINTS: usize = 1 << 16;

/// The visual mark a series is drawn with.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum Mark {
    /// A polyline through the points.
    #[default]
    Line,
    /// A line with a gradient-filled area down to the baseline.
    Area,
    /// One bar per point (grouped with other bar series, or stacked when
    /// [`Chart::stacked`](crate::Chart::stacked) is set).
    Bar,
    /// One circle (or icon) per point.
    Scatter,
    /// One circle per point, with its area proportional to a per-point size
    /// ([`Series::bubble`]).
    Bubble,
    /// One slice per value, drawn as a pie or donut ([`Series::pie`],
    /// [`Series::donut`]). A chart with a pie series draws only that
    /// series, without axes.
    Pie,
    /// One closed polygon per series over a radial value scale, one spoke
    /// per category ([`Series::radar`]). A chart with a radar series draws
    /// its radar series on a radial grid, without cartesian axes.
    Radar,
    /// One slice per value with equal angles and a radius proportional to
    /// the value on a radial scale ([`Series::polar_area`]). A chart with a
    /// polar area series draws only that series, on a radial grid.
    PolarArea,
}

impl Mark {
    /// `true` for marks drawn as a polyline (line and area).
    #[must_use]
    pub fn is_line(self) -> bool {
        matches!(self, Mark::Line | Mark::Area)
    }

    /// `true` for marks that are capped at
    /// [`ChartLimits::max_categories`] and never downsampled.
    #[must_use]
    pub fn is_categorical(self) -> bool {
        matches!(self, Mark::Bar | Mark::Pie | Mark::Radar | Mark::PolarArea)
    }
}

/// Default start angle of a pie or donut in degrees: 12 o'clock (see
/// [`Series::rotation_deg`]).
pub const DEFAULT_ROTATION: f64 = -90.0;

/// A full turn in degrees, the default arc of a pie or donut (see
/// [`Series::circumference_deg`]).
pub const FULL_CIRCLE: f64 = 360.0;

/// An angle in degrees clamped to `-360..=360`; a non-finite angle is
/// `default`.
fn clamp_degrees(degrees: f64, default: f64) -> f64 {
    if degrees.is_finite() {
        crate::num::clamp_f64(degrees, -FULL_CIRCLE, FULL_CIRCLE)
    } else {
        default
    }
}

/// Which y axis a series is measured on (see [`Series::y_axis`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum AxisId {
    /// The primary y axis ([`Chart::y_axis`](crate::Chart::y_axis), left by
    /// default).
    #[default]
    Primary,
    /// The secondary y axis ([`Chart::y2_axis`](crate::Chart::y2_axis),
    /// right by default).
    Secondary,
}

/// Which bars get their value as a direct label (see
/// [`Chart::bar_label_mode`](crate::Chart::bar_label_mode) and
/// [`Series::bar_label_mode`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum BarLabelMode {
    /// Only the tallest positive bar of a grouped chart, at its tip (the
    /// design manual's default).
    #[default]
    PeakOnly,
    /// Every bar: at the tip of a grouped bar (above positive values,
    /// below negative ones), centered inside a stacked segment tall enough
    /// for it. A label that would overlap one already placed is left out.
    All,
    /// No bar labels.
    None,
}

/// Most values a series constructor reads from its input; the rest are
/// dropped. Sanitization reads at most
/// [`ChartLimits::max_points_per_series`] of them, so a limit above this
/// one has no effect on series built by the constructors.
pub const MAX_INPUT_VALUES: usize = 1 << 24;

/// Collects at most [`MAX_INPUT_VALUES`] values from `values` (a slice, a
/// `Vec`, an array or any iterator of `f64` or `&f64`).
fn collect_values(values: impl IntoIterator<Item = impl Borrow<f64>>) -> Vec<f64> {
    values.into_iter().take(MAX_INPUT_VALUES).map(|v| *v.borrow()).collect()
}

/// How a series' value intervals are drawn (see [`Series::error_bars`] and
/// [`Series::confidence_band`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum IntervalStyle {
    /// A whisker from low to high with a cap at each end, per point or
    /// bar.
    #[default]
    ErrorBars,
    /// A translucent band between the lows and the highs, under the line
    /// (line and area series; other marks draw error bars).
    Band,
}

/// How a pie or donut labels its slices (see [`Series::slice_labels`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum SliceLabels {
    /// The default: on a pie, the percentage inside a slice where it fits
    /// and the name outside on a leader line (with the percentage when it
    /// did not fit inside); on a donut, name and percentage outside. With
    /// a legend, only slices whose percentage does not fit inside get an
    /// outside label.
    #[default]
    Auto,
    /// Only the percentage, inside each slice where it fits (in the ring
    /// of a donut). No outside labels, so no margin is kept for them; a
    /// slice whose percentage does not fit is named by the legend
    /// ([`LegendMode::Auto`](crate::LegendMode::Auto) shows it then).
    Inside,
    /// Name and percentage outside every slice on a leader line, never
    /// inside.
    Outside,
    /// No slice labels, and no margin kept for them: the ring fills the
    /// plot. [`LegendMode::Auto`](crate::LegendMode::Auto) shows no
    /// legend unless a slice is hidden; use
    /// [`LegendMode::Show`](crate::LegendMode::Show) to name the slices.
    None,
}

/// Inner radius ratio of [`Series::donut`].
pub const DONUT_INNER_RADIUS: f32 = 0.60;

/// One data series: values, the mark that draws them and optional styling.
///
/// Values are stored as given. Nothing is validated at construction time:
/// sanitization happens when the chart is laid out, so building a series
/// from hostile data is always cheap and never fails.
#[derive(Clone, Debug, PartialEq)]
pub struct Series {
    name: String,
    mark: Mark,
    xs: Option<Vec<f64>>,
    ys: Vec<f64>,
    color: Option<Color>,
    icon: Option<IconRef>,
    span_gaps: bool,
    sizes: Option<Vec<f64>>,
    inner_radius: f32,
    pad_angle: Option<f32>,
    corner_radius: Option<f32>,
    rotation: f64,
    circumference: f64,
    y_axis: AxisId,
    bar_labels: Option<BarLabelMode>,
    center_title: Option<String>,
    center_subtitle: Option<String>,
    lows: Option<Vec<f64>>,
    highs: Option<Vec<f64>>,
    interval_style: IntervalStyle,
    horizontal: bool,
    slice_labels: SliceLabels,
    /// Unlabeled slice indices, sorted and deduplicated.
    unlabeled: Vec<usize>,
    slice_colors: Vec<Option<Color>>,
}

/// A shared icon compared by identity (an `SvgDocument` has no structural
/// equality).
#[derive(Clone, Debug)]
struct IconRef(Arc<SvgDocument>);

impl PartialEq for IconRef {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Series {
    /// A series of `ys` drawn with `mark`; x values are the indices
    /// `0, 1, 2, …` (or category slots for bar charts).
    #[must_use]
    pub fn new(name: impl Into<String>, mark: Mark, ys: impl IntoIterator<Item = impl Borrow<f64>>) -> Self {
        Series {
            name: name.into(),
            mark,
            xs: None,
            ys: collect_values(ys),
            color: None,
            icon: None,
            span_gaps: false,
            sizes: None,
            inner_radius: 0.0,
            pad_angle: None,
            corner_radius: None,
            rotation: DEFAULT_ROTATION,
            circumference: FULL_CIRCLE,
            y_axis: AxisId::Primary,
            bar_labels: None,
            center_title: None,
            center_subtitle: None,
            lows: None,
            highs: None,
            interval_style: IntervalStyle::ErrorBars,
            horizontal: false,
            slice_labels: SliceLabels::Auto,
            unlabeled: Vec::new(),
            slice_colors: Vec::new(),
        }
    }

    /// A line series.
    #[must_use]
    pub fn line(name: impl Into<String>, ys: impl IntoIterator<Item = impl Borrow<f64>>) -> Self {
        Self::new(name, Mark::Line, ys)
    }

    /// An area series (a line with a gradient fill down to the baseline).
    #[must_use]
    pub fn area(name: impl Into<String>, ys: impl IntoIterator<Item = impl Borrow<f64>>) -> Self {
        Self::new(name, Mark::Area, ys)
    }

    /// A bar series.
    #[must_use]
    pub fn bar(name: impl Into<String>, ys: impl IntoIterator<Item = impl Borrow<f64>>) -> Self {
        Self::new(name, Mark::Bar, ys)
    }

    /// A horizontal bar series: bars grow from zero to the right (negative
    /// values to the left), one row per category. A chart with a
    /// horizontal bar series is laid out horizontally (as with
    /// [`Chart::horizontal`](crate::Chart::horizontal)).
    ///
    /// ```
    /// use chart_flat::{Chart, Series};
    ///
    /// let chart = Chart::new(360, 240)
    ///     .categories(["Rust", "Go", "Zig"])
    ///     .series(Series::horizontal_bar("stars", [98.0, 120.0, 34.0]));
    /// let l = chart.layout()?;
    /// let bars = &l.series[0].bars;
    /// assert!(bars[1].width() > bars[0].width());
    /// assert!(bars[0].y1 <= bars[1].y0, "rows top to bottom");
    /// # Ok::<(), chart_flat::ChartError>(())
    /// ```
    #[must_use]
    pub fn horizontal_bar(name: impl Into<String>, ys: impl IntoIterator<Item = impl Borrow<f64>>) -> Self {
        let mut s = Self::new(name, Mark::Bar, ys);
        s.horizontal = true;
        s
    }

    /// A scatter series.
    #[must_use]
    pub fn scatter(name: impl Into<String>, ys: impl IntoIterator<Item = impl Borrow<f64>>) -> Self {
        Self::new(name, Mark::Scatter, ys)
    }

    /// A bubble series: a scatter series whose circles have an area
    /// proportional to `sizes` (one per point). Radii are scaled between
    /// [`Theme::bubble_min_radius`](crate::Theme::bubble_min_radius) and
    /// [`Theme::bubble_max_radius`](crate::Theme::bubble_max_radius), with
    /// the largest size over all bubble series of the chart drawn at the
    /// maximum. Points with a non-finite or negative size are dropped.
    #[must_use]
    pub fn bubble(
        name: impl Into<String>,
        ys: impl IntoIterator<Item = impl Borrow<f64>>,
        sizes: impl IntoIterator<Item = impl Borrow<f64>>,
    ) -> Self {
        let mut s = Self::new(name, Mark::Bubble, ys);
        s.sizes = Some(collect_values(sizes));
        s
    }

    /// A pie series: one slice per value, in order, clockwise from 12
    /// o'clock. Slice names come from
    /// [`Chart::categories`](crate::Chart::categories). Values that are
    /// zero, negative or non-finite are dropped.
    #[must_use]
    pub fn pie(name: impl Into<String>, values: impl IntoIterator<Item = impl Borrow<f64>>) -> Self {
        Self::new(name, Mark::Pie, values)
    }

    /// A radar series: one value per category (named by
    /// [`Chart::categories`](crate::Chart::categories)), drawn as a closed,
    /// translucently filled polygon over a radial value scale with one
    /// spoke per category. Several radar series share the scale; the
    /// scale's options come from [`Chart::y_axis`](crate::Chart::y_axis)
    /// (bounds, suggested bounds, grace, format, ticks, grid). Non-finite
    /// values are dropped (their spoke gets no vertex).
    ///
    /// ```
    /// use chart_flat::{Chart, Series};
    ///
    /// let chart = Chart::new(360, 300)
    ///     .categories(["Speed", "Power", "Range", "Comfort", "Price"])
    ///     .series(Series::radar("model a", vec![65.0, 59.0, 90.0, 81.0, 56.0]))
    ///     .series(Series::radar("model b", vec![28.0, 48.0, 40.0, 19.0, 96.0]));
    /// let radial = chart.layout()?.radial.clone().unwrap();
    /// assert_eq!(radial.spokes.len(), 5);
    /// # Ok::<(), chart_flat::ChartError>(())
    /// ```
    #[must_use]
    pub fn radar(name: impl Into<String>, values: impl IntoIterator<Item = impl Borrow<f64>>) -> Self {
        Self::new(name, Mark::Radar, values)
    }

    /// A polar area series: one slice per value, all slices with the same
    /// angle, each slice's radius proportional to its value on a radial
    /// scale starting at zero (Chart.js `polarArea`). Slice names come from
    /// [`Chart::categories`](crate::Chart::categories); values that are
    /// zero, negative or non-finite are dropped.
    ///
    /// ```
    /// use chart_flat::{Chart, Series};
    ///
    /// let chart = Chart::new(360, 300)
    ///     .categories(["North", "East", "South", "West"])
    ///     .series(Series::polar_area("wind", vec![11.0, 16.0, 7.0, 3.0]));
    /// let radial = chart.layout()?.radial.clone().unwrap();
    /// let r: Vec<f32> = radial.slices.iter().map(|s| s.outer).collect();
    /// assert!(r[1] > r[0] && r[0] > r[2] && r[2] > r[3]);
    /// # Ok::<(), chart_flat::ChartError>(())
    /// ```
    #[must_use]
    pub fn polar_area(name: impl Into<String>, values: impl IntoIterator<Item = impl Borrow<f64>>) -> Self {
        Self::new(name, Mark::PolarArea, values)
    }

    /// A donut series: a pie with an inner radius of
    /// [`DONUT_INNER_RADIUS`] of the outer radius.
    #[must_use]
    pub fn donut(name: impl Into<String>, values: impl IntoIterator<Item = impl Borrow<f64>>) -> Self {
        Self::pie(name, values).inner_radius(DONUT_INNER_RADIUS)
    }

    /// Bridges missing (non-finite) values in a line or area series with a
    /// straight segment. By default (`false`) the line and area are split
    /// into separate runs at each gap.
    #[must_use]
    pub fn span_gaps(mut self, on: bool) -> Self {
        self.span_gaps = on;
        self
    }

    /// Inner radius of a pie series as a ratio of the outer radius: `0`
    /// for a pie, [`DONUT_INNER_RADIUS`] for a donut. Clamped to `0..=0.95`; NaN is 0.
    #[must_use]
    pub fn inner_radius(mut self, ratio: f32) -> Self {
        self.inner_radius = crate::num::clamp_f32(ratio, 0.0, 0.95);
        self
    }

    /// Gap between pie slices, as an angle in degrees measured at the
    /// outer radius (the gap keeps that width all the way in), clamped to
    /// `0..=30`; a non-finite angle means no gap. Defaults to a straight
    /// [`Theme::slice_gap`](crate::Theme::slice_gap) of 2 px.
    #[must_use]
    pub fn pad_angle(mut self, degrees: f32) -> Self {
        self.pad_angle = Some(degrees);
        self
    }

    /// Corner radius of pie slices in pixels (negative or non-finite means
    /// none; reduced per slice to what fits). Defaults to
    /// [`Theme::slice_corner_radius`](crate::Theme::slice_corner_radius).
    #[must_use]
    pub fn corner_radius(mut self, px: f32) -> Self {
        self.corner_radius = Some(px);
        self
    }

    /// Measures the series on the primary or the secondary y axis, for
    /// dual-unit charts (revenue in dollars on the left, margin in percent
    /// on the right). The secondary axis is drawn on the right with its own
    /// domain, ticks, title and format ([`Chart::y2_axis`]); bars on both
    /// axes share their groups, and each axis stacks its own bars.
    ///
    /// ```
    /// use chart_flat::{AxisId, Chart, Series};
    ///
    /// let chart = Chart::new(480, 300)
    ///     .categories(["Q1", "Q2", "Q3"])
    ///     .series(Series::bar("revenue", vec![120.0, 180.0, 150.0]))
    ///     .series(Series::line("margin %", vec![12.0, 18.0, 15.0]).y_axis(AxisId::Secondary));
    /// let layout = chart.layout()?;
    /// let y2 = layout.y2_scale.unwrap();
    /// assert!(y2.domain().1 < 30.0 && layout.y_scale.domain().1 >= 180.0);
    /// # Ok::<(), chart_flat::ChartError>(())
    /// ```
    ///
    /// [`Chart::y2_axis`]: crate::Chart::y2_axis
    #[must_use]
    pub fn y_axis(mut self, axis: AxisId) -> Self {
        self.y_axis = axis;
        self
    }

    /// Overrides the chart's [`BarLabelMode`] for this
    /// bar series (see [`Chart::bar_label_mode`](crate::Chart::bar_label_mode)).
    #[must_use]
    pub fn bar_label_mode(mut self, mode: BarLabelMode) -> Self {
        self.bar_labels = Some(mode);
        self
    }

    /// The series' bar label mode override, if any.
    #[must_use]
    pub fn bar_label_mode_override(&self) -> Option<BarLabelMode> {
        self.bar_labels
    }

    /// The y axis the series is measured on.
    #[must_use]
    pub fn y_axis_id(&self) -> AxisId {
        self.y_axis
    }

    /// Start angle of a pie or donut in degrees, measured clockwise from 3
    /// o'clock on screen: `-90` (the default) starts at 12 o'clock, `0` at
    /// 3 o'clock. Clamped to `-360..=360`; a non-finite angle means the
    /// default.
    ///
    /// Chart.js counts its `rotation` from 12 o'clock instead, so its
    /// `rotation: 0` is `rotation_deg(-90.0)` here.
    #[must_use]
    pub fn rotation_deg(mut self, degrees: f64) -> Self {
        self.rotation = clamp_degrees(degrees, DEFAULT_ROTATION);
        self
    }

    /// The arc a pie or donut spans in degrees, like Chart.js's
    /// `circumference`: `360` (the default) is a full circle, `180` a half
    /// donut: from the default 12 o'clock start it covers the right half,
    /// and with [`rotation_deg(-180.0)`](Self::rotation_deg) it arches over
    /// the top from 9 o'clock to 3 o'clock, a gauge. Slices share the arc in proportion
    /// to their values; a negative arc runs counter-clockwise. Clamped to
    /// `-360..=360`; a non-finite angle means a full circle, and `0` draws
    /// no slices. The pie is sized and centered so the arc fills the plot.
    ///
    /// ```
    /// use chart_flat::{Chart, Series};
    ///
    /// // A half donut over the top: from 9 o'clock to 3 o'clock.
    /// let gauge = Chart::new(320, 200).series(
    ///     Series::donut("used", vec![70.0, 30.0]).rotation_deg(-180.0).circumference_deg(180.0),
    /// );
    /// let pie = gauge.layout()?.pie.clone().unwrap();
    /// let sweep: f32 = pie.slices.iter().map(|s| s.end - s.start).sum();
    /// assert!((sweep - std::f32::consts::PI).abs() < 1e-4);
    /// # Ok::<(), chart_flat::ChartError>(())
    /// ```
    #[must_use]
    pub fn circumference_deg(mut self, degrees: f64) -> Self {
        self.circumference = clamp_degrees(degrees, FULL_CIRCLE);
        self
    }

    /// A callout drawn in the hole of a donut: `title` in the theme's
    /// center title size (24 px, weight 600, primary ink) and an optional
    /// `subtitle` below it (12 px, secondary ink); pass `""` for none. Left
    /// out when it does not fit the hole.
    ///
    /// ```
    /// use chart_flat::{Chart, Series};
    ///
    /// let chart = Chart::new(320, 240)
    ///     .categories(["Build", "Test", "Docs"])
    ///     .series(Series::donut("hours", vec![38.0, 24.0, 6.0]).center_text("68", "hours"));
    /// assert!(chart.layout()?.labels.iter().any(|l| l.text == "68"));
    /// # Ok::<(), chart_flat::ChartError>(())
    /// ```
    #[must_use]
    pub fn center_text(mut self, title: impl Into<String>, subtitle: impl Into<String>) -> Self {
        let (t, s) = (title.into(), subtitle.into());
        self.center_title = (!t.is_empty()).then_some(t);
        self.center_subtitle = (!s.is_empty()).then_some(s);
        self
    }

    /// Replaces the y values (bubble sizes, x values and every option are
    /// kept), for live updates of an existing series.
    #[must_use]
    pub fn with_values(mut self, ys: impl IntoIterator<Item = impl Borrow<f64>>) -> Self {
        self.ys = collect_values(ys);
        self
    }

    /// Sets explicit x values. If the lengths of `xs` and the y values
    /// differ, the longer one is truncated during sanitization.
    #[must_use]
    pub fn with_x(mut self, xs: impl IntoIterator<Item = impl Borrow<f64>>) -> Self {
        self.xs = Some(collect_values(xs));
        self
    }

    /// Error bars from `lows` to `highs` (absolute values, one pair per
    /// point; a pair with a non-finite end draws none, and a reversed pair
    /// is swapped). Line, area, bar and scatter series draw them; the
    /// intervals count in the axis domain.
    ///
    /// ```
    /// use chart_flat::{Chart, Series};
    ///
    /// let chart = Chart::new(360, 240)
    ///     .series(Series::bar("p50", [4.0, 6.0]).error_bars([3.0, 5.0], [5.5, 9.0]));
    /// let l = chart.layout()?;
    /// assert_eq!(l.series[0].intervals.len(), 2);
    /// assert!(l.y_scale.domain().1 >= 9.0);
    /// # Ok::<(), chart_flat::ChartError>(())
    /// ```
    #[must_use]
    pub fn error_bars(
        mut self,
        lows: impl IntoIterator<Item = impl Borrow<f64>>,
        highs: impl IntoIterator<Item = impl Borrow<f64>>,
    ) -> Self {
        self.lows = Some(collect_values(lows));
        self.highs = Some(collect_values(highs));
        self.interval_style = IntervalStyle::ErrorBars;
        self
    }

    /// Symmetric error bars: `value ± margin` per point (a non-finite or
    /// negative margin draws none).
    #[must_use]
    pub fn error_margins(self, margins: impl IntoIterator<Item = impl Borrow<f64>>) -> Self {
        let margins = collect_values(margins);
        let (lows, highs): (Vec<f64>, Vec<f64>) = self
            .ys
            .iter()
            .zip(margins.iter().chain(std::iter::repeat(&f64::NAN)))
            .map(|(&y, &m)| if m >= 0.0 { (y - m, y + m) } else { (f64::NAN, f64::NAN) })
            .unzip();
        self.error_bars(lows, highs)
    }

    /// A confidence band from `lows` to `highs` (`p10 ..= p90` around a
    /// median line, say): a translucent fill under a line or area series
    /// (other marks draw error bars). Missing pairs split the band like
    /// gaps split the line.
    #[must_use]
    pub fn confidence_band(
        self,
        lows: impl IntoIterator<Item = impl Borrow<f64>>,
        highs: impl IntoIterator<Item = impl Borrow<f64>>,
    ) -> Self {
        let mut s = self.error_bars(lows, highs);
        s.interval_style = IntervalStyle::Band;
        s
    }

    /// The interval lows and highs, when set.
    #[must_use]
    pub fn intervals(&self) -> Option<(&[f64], &[f64])> {
        self.lows.as_deref().zip(self.highs.as_deref())
    }

    /// How the intervals are drawn.
    #[must_use]
    pub fn interval_style(&self) -> IntervalStyle {
        self.interval_style
    }

    /// `true` for a [`horizontal_bar`](Self::horizontal_bar) series.
    #[must_use]
    pub fn is_horizontal(&self) -> bool {
        self.horizontal
    }

    /// Overrides the palette color for this series.
    #[must_use]
    pub fn color(mut self, color: Color) -> Self {
        self.color = Some(color);
        self
    }

    /// An SVG icon shown in the legend and, for scatter series, as the
    /// point marker. The document is drawn through
    /// [`VectorScene::push_document`](svg_flat::VectorScene::push_document).
    #[must_use]
    pub fn icon(mut self, icon: Arc<SvgDocument>) -> Self {
        self.icon = Some(IconRef(icon));
        self
    }

    /// The series name (shown in the legend).
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The mark the series is drawn with.
    #[must_use]
    pub fn mark(&self) -> Mark {
        self.mark
    }

    /// The raw y values, as given.
    #[must_use]
    pub fn ys(&self) -> &[f64] {
        &self.ys
    }

    /// The raw x values, if explicit ones were given.
    #[must_use]
    pub fn xs(&self) -> Option<&[f64]> {
        self.xs.as_deref()
    }

    /// The color override, if any.
    #[must_use]
    pub fn color_override(&self) -> Option<Color> {
        self.color
    }

    /// The icon, if any.
    #[must_use]
    pub fn icon_document(&self) -> Option<&Arc<SvgDocument>> {
        self.icon.as_ref().map(|i| &i.0)
    }

    /// `true` when missing values are bridged (see [`span_gaps`](Self::span_gaps)).
    #[must_use]
    pub fn spans_gaps(&self) -> bool {
        self.span_gaps
    }

    /// The raw bubble sizes, if this is a bubble series.
    #[must_use]
    pub fn sizes(&self) -> Option<&[f64]> {
        self.sizes.as_deref()
    }

    /// The pie inner radius ratio (0 for a pie).
    #[must_use]
    pub fn inner_radius_ratio(&self) -> f32 {
        self.inner_radius
    }

    /// The pie pad angle override in degrees, if any.
    #[must_use]
    pub fn pad_angle_override(&self) -> Option<f32> {
        self.pad_angle
    }

    /// The pie corner radius override in pixels, if any.
    #[must_use]
    pub fn corner_radius_override(&self) -> Option<f32> {
        self.corner_radius
    }

    /// The pie start angle in degrees (see [`rotation_deg`](Self::rotation_deg)).
    #[must_use]
    pub fn rotation_degrees(&self) -> f64 {
        self.rotation
    }

    /// The pie arc in degrees (see [`circumference_deg`](Self::circumference_deg)).
    #[must_use]
    pub fn circumference_degrees(&self) -> f64 {
        self.circumference
    }

    /// The donut center title and subtitle (see [`center_text`](Self::center_text)).
    #[must_use]
    pub fn center_labels(&self) -> (Option<&str>, Option<&str>) {
        (self.center_title.as_deref(), self.center_subtitle.as_deref())
    }

    /// How a pie or donut labels its slices ([`SliceLabels::Auto`] by
    /// default). Independent of [`Chart::direct_labels`](crate::Chart::direct_labels),
    /// which applies to cartesian charts. With [`SliceLabels::None`] (and
    /// [`SliceLabels::Inside`]) no margin is kept for outside labels, so
    /// the ring grows to fill the plot: with
    /// [`unlabeled_slices`](Self::unlabeled_slices) this draws a gauge.
    ///
    /// ```
    /// use chart_flat::{Chart, Series, SliceLabels};
    ///
    /// let gauge = |labels| {
    ///     Chart::new(320, 200).categories(["used", "free"]).series(
    ///         Series::donut("disk", vec![72.0, 28.0])
    ///             .rotation_deg(-180.0)
    ///             .circumference_deg(180.0)
    ///             .unlabeled_slices(&[1])
    ///             .slice_labels(labels),
    ///     )
    /// };
    /// let labeled = gauge(SliceLabels::Auto).layout()?.pie.clone().unwrap();
    /// let bare = gauge(SliceLabels::None).layout()?.pie.clone().unwrap();
    /// assert!(bare.outer > labeled.outer);
    /// assert!(bare.slices.iter().all(|s| s.label.is_none() && s.outside_label.is_none()));
    /// # Ok::<(), chart_flat::ChartError>(())
    /// ```
    #[must_use]
    pub fn slice_labels(mut self, labels: SliceLabels) -> Self {
        self.slice_labels = labels;
        self
    }

    /// The slice label mode (see [`slice_labels`](Self::slice_labels)).
    #[must_use]
    pub fn slice_labels_mode(&self) -> SliceLabels {
        self.slice_labels
    }

    /// Pie or donut slices, by index in the values, that are drawn in the
    /// ring but never labelled, listed in the legend, hovered, hit-tested,
    /// described or focused: the empty part of a gauge or a progress ring.
    /// They keep their share of the arc (other slices' percentages are of
    /// the whole total) and are drawn in [`Theme::grid`](crate::Theme::grid)
    /// unless [`slice_colors`](Self::slice_colors) overrides it. Replaces
    /// the previous set (sorted once here; the layout looks each drawn
    /// slice up by binary search).
    #[must_use]
    pub fn unlabeled_slices(mut self, indices: &[usize]) -> Self {
        self.unlabeled = indices.to_vec();
        self.unlabeled.sort_unstable();
        self.unlabeled.dedup();
        self
    }

    /// Whether slice `index` is unlabeled (see
    /// [`unlabeled_slices`](Self::unlabeled_slices)).
    #[must_use]
    pub fn is_slice_unlabeled(&self, index: usize) -> bool {
        self.unlabeled.binary_search(&index).is_ok()
    }

    /// The unlabeled slice indices, sorted.
    #[must_use]
    pub fn unlabeled_slice_list(&self) -> &[usize] {
        &self.unlabeled
    }

    /// Per-slice colors of a pie or donut, by index in the values: `Some`
    /// replaces the palette color (or the grid color of an
    /// [unlabeled](Self::unlabeled_slices) slice) in the ring, the legend
    /// and the tooltip; `None` and slices past the end keep the default.
    /// Replaces the previous overrides.
    ///
    /// ```
    /// use chart_flat::{Chart, Series};
    /// use chart_flat::svg_flat::Color;
    ///
    /// let red = Color::rgb(220, 40, 40);
    /// let chart = Chart::new(320, 200).series(Series::pie("p", vec![2.0, 1.0]).slice_colors(&[None, Some(red)]));
    /// let pie = chart.layout()?.pie.clone().unwrap();
    /// assert_eq!(pie.slices[1].color, red);
    /// assert_eq!(pie.slices[0].color, chart.theme_setting().series_color(0));
    /// # Ok::<(), chart_flat::ChartError>(())
    /// ```
    #[must_use]
    pub fn slice_colors(mut self, colors: &[Option<Color>]) -> Self {
        self.slice_colors = colors.to_vec();
        self
    }

    /// The color override of slice `index`, if any (see
    /// [`slice_colors`](Self::slice_colors)).
    #[must_use]
    pub fn slice_color(&self, index: usize) -> Option<Color> {
        self.slice_colors.get(index).copied().flatten()
    }
}

/// A sanitized data point.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DataPoint {
    /// Finite x value (the index for series without explicit x values).
    pub x: f64,
    /// Finite y value.
    pub y: f64,
    /// Index of the point in the caller's vectors.
    pub index: usize,
}

/// What sanitization removed from a series.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct SanitizeReport {
    /// Pairs dropped because x or y was `NaN` or infinite.
    pub non_finite: usize,
    /// Values ignored because the x and y vectors had different lengths.
    pub length_mismatch: usize,
    /// Pairs ignored because the series exceeded
    /// [`ChartLimits::max_points_per_series`] (or, for bars,
    /// [`ChartLimits::max_categories`]).
    pub over_limit: usize,
    /// Pie values dropped because they were zero or negative.
    pub non_positive: usize,
    /// Number of finite points before LTTB downsampling, when it ran.
    pub downsampled_from: Option<usize>,
}

/// A series after sanitization.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct CleanSeries {
    /// Finite points in input order.
    pub points: Vec<DataPoint>,
    /// Indices into [`points`](Self::points) where a new contiguous run
    /// starts because missing values were dropped before it (sorted, never
    /// 0). Empty for marks other than line and area, and for series that
    /// [span gaps](Series::span_gaps).
    pub breaks: Vec<usize>,
    /// What was removed.
    pub report: SanitizeReport,
    /// The `(low, high)` interval of each point, aligned with
    /// [`points`](Self::points) (`None` where a bound is missing), for
    /// line, area, bar and scatter series with
    /// [intervals](Series::error_bars); empty otherwise.
    pub intervals: Vec<Option<(f64, f64)>>,
}

impl CleanSeries {
    /// The smallest and largest finite y values, or `None` when empty.
    #[must_use]
    pub fn y_extent(&self) -> Option<(f64, f64)> {
        let bounds = self.intervals.iter().flatten().flat_map(|&(lo, hi)| [lo, hi]);
        extent(self.points.iter().map(|p| p.y).chain(bounds))
    }

    /// The smallest and largest finite x values, or `None` when empty.
    #[must_use]
    pub fn x_extent(&self) -> Option<(f64, f64)> {
        extent(self.points.iter().map(|p| p.x))
    }
}

/// Min and max of an iterator of finite values.
fn extent(values: impl Iterator<Item = f64>) -> Option<(f64, f64)> {
    values.fold(None, |acc, v| match acc {
        None => Some((v, v)),
        Some((lo, hi)) => Some((lo.min(v), hi.max(v))),
    })
}

/// Sanitizes `series` under `limits` (see the module docs for the rules).
///
/// ```
/// use chart_flat::{ChartLimits, Series, data::sanitize};
///
/// let s = Series::line("t", vec![1.0, f64::NAN, 3.0, f64::INFINITY]);
/// let clean = sanitize(&s, &ChartLimits::default());
/// assert_eq!(clean.points.len(), 2);
/// assert_eq!(clean.report.non_finite, 2);
/// ```
#[must_use]
pub fn sanitize(series: &Series, limits: &ChartLimits) -> CleanSeries {
    // Without a cancel flag this cannot fail.
    sanitize_with_cancel(series, limits, None).unwrap_or_default()
}

/// [`sanitize`] with cooperative cancellation.
pub(crate) fn sanitize_with_cancel(
    series: &Series,
    limits: &ChartLimits,
    cancel: Option<&AtomicBool>,
) -> Result<CleanSeries, ChartError> {
    let mut report = SanitizeReport::default();
    let ys = series.ys.as_slice();
    let xs = series.xs.as_deref();
    let sizes = if series.mark == Mark::Bubble {
        Some(series.sizes.as_deref().unwrap_or(&[]))
    } else {
        None
    };
    let lens = [Some(ys.len()), xs.map(<[f64]>::len), sizes.map(<[f64]>::len)];
    let n = lens.iter().flatten().copied().min().unwrap_or(0);
    let longest = lens.iter().flatten().copied().max().unwrap_or(0);
    report.length_mismatch = longest - n;
    let cap = if series.mark.is_categorical() {
        limits.max_categories.min(limits.max_points_per_series)
    } else {
        limits.max_points_per_series
    };
    let read = n.min(cap);
    report.over_limit = n - read;
    let track_gaps = series.mark.is_line() && !series.span_gaps;

    let mut points = Vec::with_capacity(read.min(limits.max_render_points.saturating_mul(4)));
    // Original indices of the first point after each run of dropped values.
    let mut gap_starts = Vec::new();
    let mut pending_gap = false;
    for (i, &y) in ys.iter().take(read).enumerate() {
        if i % CANCEL_POLL_POINTS == 0 && is_cancelled(cancel) {
            return Err(ChartError::Cancelled);
        }
        let x = match xs {
            Some(xs) => xs.get(i).copied().unwrap_or(f64::NAN),
            None => i as f64,
        };
        let size_ok = sizes.is_none_or(|s| s.get(i).is_some_and(|v| v.is_finite() && *v >= 0.0));
        if !(x.is_finite() && y.is_finite() && size_ok) {
            report.non_finite += 1;
            pending_gap = !points.is_empty();
            continue;
        }
        if matches!(series.mark, Mark::Pie | Mark::PolarArea) && y <= 0.0 {
            report.non_positive += 1;
            continue;
        }
        if pending_gap && track_gaps {
            gap_starts.push(i);
        }
        pending_gap = false;
        points.push(DataPoint { x, y, index: i });
    }

    let target = limits.max_render_points.max(3);
    if !series.mark.is_categorical() && points.len() > target {
        report.downsampled_from = Some(points.len());
        points = lttb(&points, target);
    }
    let breaks = breaks_at(&points, &gap_starts);
    let with_intervals = matches!(series.mark, Mark::Line | Mark::Area | Mark::Bar | Mark::Scatter);
    let intervals = match series.intervals() {
        Some((lows, highs)) if with_intervals => points
            .iter()
            .map(|p| match (lows.get(p.index), highs.get(p.index)) {
                (Some(&a), Some(&b)) if a.is_finite() && b.is_finite() => Some((a.min(b), a.max(b))),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    };
    Ok(CleanSeries {
        points,
        breaks,
        report,
        intervals,
    })
}

/// Indices into `points` where a new run starts: a point starts a run when
/// one of `gap_starts` (sorted original indices) lies after the previous
/// point and at or before it. Linear in both inputs.
fn breaks_at(points: &[DataPoint], gap_starts: &[usize]) -> Vec<usize> {
    let mut breaks = Vec::new();
    if gap_starts.is_empty() {
        return breaks;
    }
    let mut g = 0;
    for (k, w) in points.windows(2).enumerate() {
        let [prev, p] = w else { continue };
        while gap_starts.get(g).is_some_and(|&s| s <= prev.index) {
            g += 1;
        }
        if gap_starts.get(g).is_some_and(|&s| s <= p.index) {
            breaks.push(k + 1);
        }
    }
    breaks
}

/// `true` when the flag is set.
pub(crate) fn is_cancelled(cancel: Option<&AtomicBool>) -> bool {
    cancel.is_some_and(|c| c.load(Ordering::Relaxed))
}

/// Largest-Triangle-Three-Buckets downsampling (Steinarsson, 2013).
///
/// Returns at most `threshold` points: the first and last points, and in
/// each of `threshold - 2` equal buckets the point forming the largest
/// triangle with the previous kept point and the next bucket's average.
/// Runs in linear time. Inputs with `threshold < 3` or no more points
/// than `threshold` are returned unchanged.
///
/// ```
/// use chart_flat::data::{DataPoint, lttb};
///
/// let pts: Vec<DataPoint> = (0..1000)
///     .map(|i| DataPoint { x: i as f64, y: (i as f64 * 0.1).sin(), index: i })
///     .collect();
/// let kept = lttb(&pts, 100);
/// assert_eq!(kept.len(), 100);
/// assert_eq!(kept[0].index, 0);
/// assert_eq!(kept[99].index, 999);
/// ```
#[must_use]
pub fn lttb(points: &[DataPoint], threshold: usize) -> Vec<DataPoint> {
    let n = points.len();
    if threshold < 3 || n <= threshold {
        return points.to_vec();
    }
    let (Some(&first), Some(&last)) = (points.first(), points.last()) else {
        return Vec::new();
    };
    let mut out = Vec::with_capacity(threshold);
    out.push(first);
    let buckets = threshold - 2;
    // Interior points 1..n-1 split into `buckets` ranges.
    let interior = n - 2;
    let bounds = |b: usize| 1 + b * interior / buckets;
    let mut prev = first;
    for b in 0..buckets {
        let (start, end) = (bounds(b), bounds(b + 1));
        // Average of the next bucket (the last point for the final bucket).
        let next = if b + 1 < buckets {
            points.get(end..bounds(b + 2)).unwrap_or(&[])
        } else {
            std::slice::from_ref(&last)
        };
        let (ax, ay) = average(next).unwrap_or((last.x, last.y));
        let mut best: Option<(f64, DataPoint)> = None;
        for &p in points.get(start..end).unwrap_or(&[]) {
            // Twice the triangle area; the factor does not change the argmax.
            let area = ((prev.x - ax) * (p.y - prev.y) - (prev.x - p.x) * (ay - prev.y)).abs();
            if best.is_none_or(|(a, _)| area > a) {
                best = Some((area, p));
            }
        }
        if let Some((_, p)) = best {
            out.push(p);
            prev = p;
        }
    }
    out.push(last);
    out
}

/// Mean of a slice of points, computed with halves so finite inputs
/// cannot overflow.
fn average(points: &[DataPoint]) -> Option<(f64, f64)> {
    if points.is_empty() {
        return None;
    }
    let k = points.len() as f64;
    let (sx, sy) = points
        .iter()
        .fold((0.0, 0.0), |(sx, sy), p| (sx + p.x / k, sy + p.y / k));
    Some((sx, sy))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn runs(ys: Vec<f64>) -> (Vec<usize>, Vec<usize>) {
        let c = sanitize(&Series::line("g", ys), &ChartLimits::default());
        (c.points.iter().map(|p| p.index).collect(), c.breaks)
    }

    #[test]
    fn gaps_split_runs() {
        let nan = f64::NAN;
        // Single interior gap.
        assert_eq!(runs(vec![1.0, nan, 3.0]), (vec![0, 2], vec![1]));
        // Leading and trailing gaps do not create breaks.
        assert_eq!(runs(vec![nan, nan, 1.0, 2.0, nan]), (vec![2, 3], vec![]));
        // Consecutive missing values make one break.
        assert_eq!(
            runs(vec![1.0, 2.0, nan, f64::INFINITY, nan, 3.0, nan, 4.0]),
            (vec![0, 1, 5, 7], vec![2, 3])
        );
        // Spanning gaps, and non-line marks, record no breaks.
        let s = Series::line("g", vec![1.0, nan, 3.0]).span_gaps(true);
        assert!(sanitize(&s, &ChartLimits::default()).breaks.is_empty());
        let s = Series::scatter("g", vec![1.0, nan, 3.0]);
        assert!(sanitize(&s, &ChartLimits::default()).breaks.is_empty());
    }

    #[test]
    fn gaps_survive_downsampling() {
        let mut ys: Vec<f64> = (0..10_000).map(|i| f64::from(i % 97)).collect();
        ys[5_000] = f64::NAN;
        let limits = ChartLimits::default().max_render_points(100);
        let c = sanitize(&Series::area("g", ys), &limits);
        assert_eq!(c.points.len(), 100);
        assert_eq!(c.breaks.len(), 1);
        let b = c.breaks[0];
        assert!(c.points[b - 1].index < 5_000 && c.points[b].index > 5_000);
    }

    #[test]
    fn bubble_sizes_and_pie_values_are_checked() {
        let s = Series::bubble("b", vec![1.0, 2.0, 3.0, 4.0], vec![1.0, f64::NAN, -1.0]);
        let c = sanitize(&s, &ChartLimits::default());
        assert_eq!(c.points.iter().map(|p| p.index).collect::<Vec<_>>(), vec![0]);
        assert_eq!((c.report.non_finite, c.report.length_mismatch), (2, 1));
        let p = sanitize(&Series::pie("p", vec![3.0, 0.0, -2.0, 1.0]), &ChartLimits::default());
        assert_eq!(p.points.len(), 2);
        assert_eq!(p.report.non_positive, 2);
    }

    #[test]
    fn mismatched_lengths_truncate() {
        let s = Series::line("a", vec![1.0, 2.0, 3.0]).with_x(vec![0.0, 1.0]);
        let c = sanitize(&s, &ChartLimits::default());
        assert_eq!(c.points.len(), 2);
        assert_eq!(c.report.length_mismatch, 1);
    }

    #[test]
    fn lttb_keeps_extremes() {
        let mut pts: Vec<DataPoint> = (0..500)
            .map(|i| DataPoint {
                x: i as f64,
                y: 0.0,
                index: i,
            })
            .collect();
        pts[250].y = 100.0;
        let kept = lttb(&pts, 20);
        assert!(kept.iter().any(|p| p.index == 250));
    }

    #[test]
    fn extreme_values_average_without_overflow() {
        let pts = [
            DataPoint {
                x: f64::MAX,
                y: f64::MAX,
                index: 0,
            },
            DataPoint {
                x: f64::MAX,
                y: f64::MAX,
                index: 1,
            },
        ];
        let (x, y) = average(&pts).unwrap();
        assert!(x.is_finite() && y.is_finite());
    }
}
