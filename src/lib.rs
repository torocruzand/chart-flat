//! # chart-flat
//!
//! Renderer-agnostic charts for Rust, built on
//! [svg-flat](https://docs.rs/svg-flat). A [`Chart`] is laid out into a
//! [`ChartLayout`] (scales, ticks, collision-free labels, legend, mark
//! geometry and a hit-test index) and emitted as an
//! [`svg_flat::VectorScene`]. From the scene you get RGBA8 or PNG through
//! svg-flat's CPU rasterizer, a GPU draw list, or an SVG string.
//!
//! ```
//! use chart_flat::{Axis, Chart, Series};
//!
//! let chart = Chart::new(480, 300)
//!     .title("Requests")
//!     .x_axis(Axis::new().title("hour"))
//!     .series(Series::area("api", vec![3.0, 5.0, 4.0, 8.0, 6.0]))
//!     // The NaN splits this line in two (see `Series::span_gaps`).
//!     .series(Series::line("web", vec![2.0, f64::NAN, 3.5, 4.0, 7.0]));
//!
//! let png = chart.to_png()?;
//! assert_eq!(&png[1..4], b"PNG");
//! let svg = chart.to_svg()?;
//! assert!(svg.starts_with("<svg"));
//! // Hover: the mark nearest to a pointer position.
//! let layout = chart.layout()?;
//! let p = layout.series[0].points[3];
//! assert_eq!(chart.hit_test(p.x, p.y).map(|h| h.index), Some(3));
//! # Ok::<(), chart_flat::ChartError>(())
//! ```
//!
//! Chart types: line and area (split at missing values), grouped and
//! stacked bars, scatter, translucent bubbles, pie and donut
//! ([`Series::pie`], [`Series::donut`], full circles by default, half
//! donuts and gauges with [`Series::circumference_deg`]), and chrome-free
//! sparklines ([`Chart::sparkline`]).
//!
//! Interaction, Chart.js style: [`Chart::hit_test`] finds the mark under
//! the pointer, [`Chart::hit_target`] also finds legend items,
//! [`Chart::toggled`] hides or shows the series behind one (see
//! [`Chart::hidden_series`]), [`Chart::hover_at`] emphasizes the hovered
//! marks (halo, lighter bar, slice growth, crosshair), and
//! [`Chart::tooltip_at`] draws a translucent tooltip card for them, in
//! nearest or index mode ([`TooltipMode`]), kept inside the canvas.
//!
//! Every chart type animates (see [`anim`]): entries from
//! [`Chart::entry_state`] (rise, marker growth, pie sweep, plus a
//! left-to-right reveal with [`ChartState::with_reveal`]) and data updates
//! and legend toggles from [`Chart::transition_from`], drawn per frame with
//! [`Chart::render_state_into`]. A host redrawing on every pointer move
//! can draw a frame as a cached base ([`Chart::render_base_into`]) and a
//! small hover overlay ([`Chart::render_overlay_into`], inside
//! [`Chart::overlay_bounds`]).
//!
//! ## Guarantees
//!
//! * `#![forbid(unsafe_code)]`, and one dependency: `svg-flat`.
//! * No panics on any data: `NaN`, infinities, empty series, mismatched
//!   lengths and extreme magnitudes are sanitized ([`data`]) or repaired
//!   ([`scale`]).
//! * CPU and memory bounded by [`ChartLimits`], with cooperative
//!   cancellation through [`Chart::cancel_flag`].
//! * Deterministic layout: the same chart gives the same scene on every
//!   platform.
//!
//! See `docs/ARCHITECTURE.md` in the repository for the pipeline.

#![forbid(unsafe_code)]
#![deny(missing_docs)]

pub mod anim;
pub mod data;
pub mod hbar;
pub mod hit;
pub mod hover;
pub mod layout;
mod num;
pub mod polar;
pub mod radial;
pub mod scale;
pub mod scene;
pub mod theme;
pub mod tooltip;

use std::borrow::Borrow;
use std::fmt;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, OnceLock};

pub use svg_flat;
use svg_flat::{
    GlyphOutliner, Pixmap, RasterOptions, Rasterizer, Rect, RenderLimits, SvgDocument, SvgError, VectorScene,
};

pub use anim::{AnimationState, ChartState, Easing, Hover};
pub use data::{AxisId, BarLabelMode, IntervalStyle, Mark, Series, SliceLabels};
pub use hit::{HitInfo, HitResult, HitTarget};
pub use layout::ChartLayout;
pub use scale::{Axis, AxisPosition, NumberFormat, ScaleKind, TimeUnit};
pub use theme::{HoverStyle, Theme, TooltipStyle};
pub use tooltip::{Tooltip, TooltipMode};

/// Errors from laying out or rendering a chart.
///
/// Data problems are never errors: they are sanitized (see [`data`]).
/// Errors report invalid canvas sizes, exceeded [`ChartLimits`],
/// cancellation, and failures from svg-flat.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ChartError {
    /// The canvas is empty or larger than
    /// [`ChartLimits::max_canvas_pixels`] (at most
    /// [`svg_flat::raster::MAX_PIXELS`]).
    InvalidSize {
        /// Requested width.
        width: u32,
        /// Requested height.
        height: u32,
    },
    /// A configured limit was exceeded.
    LimitExceeded {
        /// What was counted.
        what: &'static str,
        /// The limit.
        limit: usize,
    },
    /// The cancel flag was set.
    Cancelled,
    /// svg-flat reported an error (scene limits).
    Render(SvgError),
}

impl fmt::Display for ChartError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ChartError::InvalidSize { width, height } => write!(f, "invalid canvas size {width}x{height}"),
            ChartError::LimitExceeded { what, limit } => write!(f, "too many {what} (limit {limit})"),
            ChartError::Cancelled => f.write_str("cancelled"),
            ChartError::Render(e) => write!(f, "render error: {e}"),
        }
    }
}

impl std::error::Error for ChartError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            ChartError::Render(e) => Some(e),
            _ => None,
        }
    }
}

impl From<SvgError> for ChartError {
    fn from(e: SvgError) -> Self {
        match e {
            SvgError::Cancelled => ChartError::Cancelled,
            e => ChartError::Render(e),
        }
    }
}

/// Resource limits for one chart. Every input-driven loop and allocation
/// is bounded by one of these or by a documented module constant.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct ChartLimits {
    /// Most series in a chart.
    pub max_series: usize,
    /// Most input points read per series; the rest are ignored.
    pub max_points_per_series: usize,
    /// Line, area and scatter series are downsampled (LTTB) to this many
    /// points.
    pub max_render_points: usize,
    /// Most bars per bar series, and most categories.
    pub max_categories: usize,
    /// Most ticks per axis.
    pub max_ticks: usize,
    /// Labels are truncated to this many characters.
    pub max_label_chars: usize,
    /// Most annotations.
    pub max_annotations: usize,
    /// Most draw commands in a scene built by chart-flat.
    pub max_scene_commands: usize,
    /// Largest SVG string [`Chart::to_svg`] produces.
    pub max_svg_bytes: usize,
    /// Largest canvas, in pixels (`width × height`); larger canvases are
    /// [`ChartError::InvalidSize`]. Never more than
    /// [`svg_flat::raster::MAX_PIXELS`], whatever is set.
    pub max_canvas_pixels: u64,
}

impl Default for ChartLimits {
    fn default() -> Self {
        ChartLimits {
            max_series: 64,
            max_points_per_series: 10_000_000,
            max_render_points: 4096,
            max_categories: 10_000,
            max_ticks: 64,
            max_label_chars: 200,
            max_annotations: 256,
            max_scene_commands: 100_000,
            max_svg_bytes: 64 << 20,
            max_canvas_pixels: svg_flat::raster::MAX_PIXELS,
        }
    }
}

macro_rules! setters {
    ($ty:ident { $($field:ident : $fty:ty),* $(,)? }) => {
        impl $ty {
            $(
                #[doc = concat!("Sets `", stringify!($field), "` (builder style).")]
                #[must_use]
                pub fn $field(mut self, value: $fty) -> Self {
                    self.$field = value;
                    self
                }
            )*
        }
    };
}

setters!(ChartLimits {
    max_series: usize,
    max_points_per_series: usize,
    max_render_points: usize,
    max_categories: usize,
    max_ticks: usize,
    max_label_chars: usize,
    max_annotations: usize,
    max_scene_commands: usize,
    max_svg_bytes: usize,
    max_canvas_pixels: u64,
});

/// Horizontal alignment of the title or the legend rows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum Align {
    /// At the left edge (the default for the title and legend).
    #[default]
    Start,
    /// Centered.
    Center,
    /// At the right edge.
    End,
}

/// Where the legend is placed (Chart.js `legend.position`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum LegendPosition {
    /// Under the title (the default).
    #[default]
    Top,
    /// Under the plot and the x axis.
    Bottom,
    /// A column left of the plot.
    Left,
    /// A column right of the plot.
    Right,
}

/// When the legend is shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum LegendMode {
    /// Shown when there are two or more series, or when a series (or a
    /// pie slice the legend lists) is hidden, so its entry can be clicked
    /// to show it again. A pie whose slices are all named by their labels
    /// shows no legend until one of them is hidden.
    #[default]
    Auto,
    /// Always shown.
    Show,
    /// Never shown.
    Hide,
}

/// Which points get a highlight dot, on line, area and bar series.
/// Sparklines highlight the last point by default.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub struct Highlights {
    /// The lowest value (first one on ties).
    pub min: bool,
    /// The highest value (first one on ties).
    pub max: bool,
    /// The last point.
    pub last: bool,
}

impl Highlights {
    /// No highlights.
    pub const NONE: Highlights = Highlights {
        min: false,
        max: false,
        last: false,
    };
    /// The last point only.
    pub const LAST: Highlights = Highlights {
        min: false,
        max: false,
        last: true,
    };
    /// Minimum, maximum and last point.
    pub const ALL: Highlights = Highlights {
        min: true,
        max: true,
        last: true,
    };

    /// `true` when any highlight is enabled.
    #[must_use]
    pub fn any(self) -> bool {
        self.min || self.max || self.last
    }
}

/// A marker with optional text and icon at a data position.
#[derive(Clone, Debug)]
pub struct Annotation {
    /// Data x value.
    pub x: f64,
    /// Data y value.
    pub y: f64,
    /// Label text.
    pub text: Option<String>,
    /// Icon drawn at the point.
    pub icon: Option<Arc<SvgDocument>>,
}

impl Annotation {
    /// An annotation at `(x, y)` with a label.
    #[must_use]
    pub fn new(x: f64, y: f64, text: impl Into<String>) -> Self {
        Annotation {
            x,
            y,
            text: Some(text.into()),
            icon: None,
        }
    }

    /// Adds an icon.
    #[must_use]
    pub fn icon(mut self, icon: Arc<SvgDocument>) -> Self {
        self.icon = Some(icon);
        self
    }
}

/// The axis a [`ReferenceLine`] marks a value on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum ReferenceAxis {
    /// A horizontal line at a primary y value.
    #[default]
    Y,
    /// A horizontal line at a secondary y value (the primary axis when the
    /// chart has no secondary one).
    Y2,
    /// A vertical line at an x value (a category index on a categorical
    /// axis, a time on a time or time-series axis).
    X,
}

/// A reference (threshold) line across the plot: a target, a budget, an
/// SLA, an event. Its value is always inside the axis's domain, so the
/// line is never off the chart; it is drawn over the data with an
/// optional label at its end.
///
/// ```
/// use chart_flat::{Chart, ReferenceLine, Series};
///
/// let chart = Chart::new(400, 240)
///     .series(Series::line("latency", vec![120.0, 180.0, 150.0]))
///     .reference_line(ReferenceLine::horizontal(200.0, "SLA 200 ms"));
/// let layout = chart.layout().unwrap();
/// assert_eq!(layout.references.len(), 1);
/// assert!(layout.y_scale.domain().1 >= 200.0);
/// ```
#[derive(Clone, Debug, PartialEq)]
pub struct ReferenceLine {
    /// The axis the value is on.
    pub axis: ReferenceAxis,
    /// The data value.
    pub value: f64,
    /// Label text drawn at the line's end (none when empty).
    pub label: Option<String>,
    /// Line and label color (the theme's muted text color by default).
    pub color: Option<svg_flat::Color>,
    /// Dash pattern in pixels (`[4, 4]` by default; empty for solid).
    pub dash: Vec<f32>,
    /// Stroke width in pixels (0.5 to 8).
    pub width: f32,
}

impl ReferenceLine {
    /// A horizontal line at primary y value `y`, labelled `label` (no
    /// label when empty).
    #[must_use]
    pub fn horizontal(y: f64, label: impl Into<String>) -> Self {
        Self::on(ReferenceAxis::Y, y, label.into())
    }

    /// A vertical line at x value `x`, labelled `label` (no label when
    /// empty).
    #[must_use]
    pub fn vertical(x: f64, label: impl Into<String>) -> Self {
        Self::on(ReferenceAxis::X, x, label.into())
    }

    fn on(axis: ReferenceAxis, value: f64, label: String) -> Self {
        ReferenceLine {
            axis,
            value,
            label: (!label.is_empty()).then_some(label),
            color: None,
            dash: vec![4.0, 4.0],
            width: 1.5,
        }
    }

    /// Puts a horizontal line on the secondary y axis.
    #[must_use]
    pub fn secondary(mut self) -> Self {
        if self.axis == ReferenceAxis::Y {
            self.axis = ReferenceAxis::Y2;
        }
        self
    }

    /// Sets the line and label color.
    #[must_use]
    pub fn color(mut self, color: svg_flat::Color) -> Self {
        self.color = Some(color);
        self
    }

    /// Sets the dash pattern (empty for a solid line; invalid patterns
    /// draw solid).
    #[must_use]
    pub fn dash(mut self, dash: &[f32]) -> Self {
        self.dash = scale::sanitize_dash(dash);
        self
    }

    /// Sets the stroke width (clamped to 0.5 ..= 8 pixels).
    #[must_use]
    pub fn width(mut self, px: f32) -> Self {
        self.width = num::clamp_f32(px, 0.5, 8.0);
        self
    }
}

/// Most series the one-call constructors ([`Chart::line_chart`] and
/// friends) read; the layout accepts at most
/// [`ChartLimits::max_series`] of them.
pub const MAX_HELPER_SERIES: usize = 1024;

/// A shared text shaper (see [`svg_flat::GlyphOutliner`]).
pub type SharedOutliner = Arc<dyn GlyphOutliner + Send + Sync>;

/// A chart: data, axes, theme and limits. Build it with the builder
/// methods, then lay it out, render it or hit-test it.
///
/// The layout is computed once and cached; every builder method resets
/// the cache.
#[derive(Clone)]
pub struct Chart {
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) title: Option<String>,
    pub(crate) series: Vec<Series>,
    pub(crate) categories: Vec<String>,
    pub(crate) x_axis: Axis,
    pub(crate) y_axis: Axis,
    pub(crate) y2_axis: Axis,
    pub(crate) subtitle: Option<String>,
    pub(crate) title_align: Align,
    pub(crate) legend_position: LegendPosition,
    pub(crate) legend_align: Align,
    pub(crate) theme: Theme,
    pub(crate) limits: ChartLimits,
    pub(crate) stacked: bool,
    pub(crate) legend: LegendMode,
    pub(crate) annotations: Vec<Annotation>,
    pub(crate) references: Vec<ReferenceLine>,
    pub(crate) horizontal: bool,
    pub(crate) outliner: Option<SharedOutliner>,
    pub(crate) cancel: Option<Arc<AtomicBool>>,
    pub(crate) sparkline: bool,
    pub(crate) highlights: Highlights,
    pub(crate) direct_labels: bool,
    pub(crate) bar_labels: BarLabelMode,
    /// Hidden series indices, sorted and deduplicated.
    pub(crate) hidden: Vec<usize>,
    /// Hidden pie slice indices (in the caller's values), sorted and
    /// deduplicated.
    pub(crate) hidden_slices: Vec<usize>,
    /// Pointer position for the tooltip (not part of the cached layout).
    pub(crate) tooltip_at: Option<(f32, f32)>,
    /// Pointer position for the hover emphasis (not part of the layout).
    pub(crate) hover_at: Option<(f32, f32)>,
    /// Which marks a pointer selects.
    pub(crate) tooltip_mode: TooltipMode,
    /// The keyboard-focused mark, `(series, data index)` (not part of the
    /// layout).
    pub(crate) focus: Option<(usize, usize)>,
    cache: OnceLock<Result<Arc<ChartLayout>, ChartError>>,
    clean: OnceLock<Result<Arc<[data::CleanSeries]>, ChartError>>,
    /// Label widths, shared by the layout, animation frames and tooltips.
    pub(crate) widths: Arc<layout::WidthCache>,
}

impl fmt::Debug for Chart {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Chart")
            .field("width", &self.width)
            .field("height", &self.height)
            .field("title", &self.title)
            .field("series", &self.series)
            .field("x_axis", &self.x_axis)
            .field("y_axis", &self.y_axis)
            .field("stacked", &self.stacked)
            .field("legend", &self.legend)
            .field("sparkline", &self.sparkline)
            .field("highlights", &self.highlights)
            .field("hidden_series", &self.hidden)
            .field("hidden_slices", &self.hidden_slices)
            .field("tooltip_at", &self.tooltip_at)
            .field("hover_at", &self.hover_at)
            .field("tooltip_mode", &self.tooltip_mode)
            .field("focus", &self.focus)
            .field("limits", &self.limits)
            .field("glyph_outliner", &self.outliner.is_some())
            .finish_non_exhaustive()
    }
}

impl Chart {
    /// A line chart in one call: `series` is `(name, values)` pairs, one
    /// value per category.
    ///
    /// ```
    /// use chart_flat::Chart;
    ///
    /// let chart = Chart::line_chart(480, 280, ["Q1", "Q2", "Q3"], [("sales", [3.0, 5.0, 4.0])]);
    /// assert_eq!(chart.layout()?.series[0].points.len(), 3);
    /// # Ok::<(), chart_flat::ChartError>(())
    /// ```
    #[must_use]
    pub fn line_chart<C, S, N, V>(width: u32, height: u32, categories: C, series: S) -> Self
    where
        C: IntoIterator,
        C::Item: Into<String>,
        S: IntoIterator<Item = (N, V)>,
        N: Into<String>,
        V: IntoIterator,
        V::Item: Borrow<f64>,
    {
        Self::with_series(width, height, categories, series, Series::line)
    }

    /// A grouped bar chart in one call (see [`line_chart`](Self::line_chart)).
    #[must_use]
    pub fn bar_chart<C, S, N, V>(width: u32, height: u32, categories: C, series: S) -> Self
    where
        C: IntoIterator,
        C::Item: Into<String>,
        S: IntoIterator<Item = (N, V)>,
        N: Into<String>,
        V: IntoIterator,
        V::Item: Borrow<f64>,
    {
        Self::with_series(width, height, categories, series, Series::bar)
    }

    /// A horizontal bar chart in one call (see
    /// [`line_chart`](Self::line_chart) and [`horizontal`](Self::horizontal)).
    ///
    /// ```
    /// use chart_flat::Chart;
    ///
    /// let chart = Chart::horizontal_bar_chart(480, 280, ["Rust", "Go"], [("stars", [98.0, 120.0])]);
    /// assert!(chart.is_horizontal());
    /// ```
    #[must_use]
    pub fn horizontal_bar_chart<C, S, N, V>(width: u32, height: u32, categories: C, series: S) -> Self
    where
        C: IntoIterator,
        C::Item: Into<String>,
        S: IntoIterator<Item = (N, V)>,
        N: Into<String>,
        V: IntoIterator,
        V::Item: Borrow<f64>,
    {
        Self::with_series(width, height, categories, series, Series::bar).horizontal(true)
    }

    /// A radar chart in one call: one spoke per name in `spokes`, one
    /// polygon per `(name, values)` pair.
    #[must_use]
    pub fn radar_chart<C, S, N, V>(width: u32, height: u32, spokes: C, series: S) -> Self
    where
        C: IntoIterator,
        C::Item: Into<String>,
        S: IntoIterator<Item = (N, V)>,
        N: Into<String>,
        V: IntoIterator,
        V::Item: Borrow<f64>,
    {
        Self::with_series(width, height, spokes, series, Series::radar)
    }

    /// A pie chart in one call: one slice per label and value.
    ///
    /// ```
    /// use chart_flat::Chart;
    ///
    /// let chart = Chart::pie_chart(320, 240, ["Build", "Test"], [38.0, 24.0]);
    /// assert_eq!(chart.layout()?.pie.as_ref().unwrap().slices.len(), 2);
    /// # Ok::<(), chart_flat::ChartError>(())
    /// ```
    #[must_use]
    pub fn pie_chart<C, V>(width: u32, height: u32, labels: C, values: V) -> Self
    where
        C: IntoIterator,
        C::Item: Into<String>,
        V: IntoIterator,
        V::Item: Borrow<f64>,
    {
        Chart::new(width, height)
            .categories(labels)
            .series(Series::pie("", values))
    }

    /// A donut chart in one call (see [`pie_chart`](Self::pie_chart)).
    #[must_use]
    pub fn donut_chart<C, V>(width: u32, height: u32, labels: C, values: V) -> Self
    where
        C: IntoIterator,
        C::Item: Into<String>,
        V: IntoIterator,
        V::Item: Borrow<f64>,
    {
        Chart::new(width, height)
            .categories(labels)
            .series(Series::donut("", values))
    }

    /// A scatter chart in one call: `series` is `(name, points)` pairs,
    /// each point an `(x, y)` pair.
    ///
    /// ```
    /// use chart_flat::Chart;
    ///
    /// let chart = Chart::scatter_chart(400, 300, [("runs", [(1.0, 2.0), (2.0, 3.5)])]);
    /// assert_eq!(chart.layout()?.series[0].points.len(), 2);
    /// # Ok::<(), chart_flat::ChartError>(())
    /// ```
    #[must_use]
    pub fn scatter_chart<S, N, P>(width: u32, height: u32, series: S) -> Self
    where
        S: IntoIterator<Item = (N, P)>,
        N: Into<String>,
        P: IntoIterator<Item = (f64, f64)>,
    {
        series
            .into_iter()
            .take(MAX_HELPER_SERIES)
            .fold(Chart::new(width, height), |chart, (name, points)| {
                let (xs, ys): (Vec<f64>, Vec<f64>) = points.into_iter().take(data::MAX_INPUT_VALUES).unzip();
                chart.series(Series::scatter(name, ys).with_x(xs))
            })
    }

    /// A chart of `series` drawn by `make`, over `categories`.
    fn with_series<C, S, N, V>(width: u32, height: u32, categories: C, series: S, make: fn(String, V) -> Series) -> Self
    where
        C: IntoIterator,
        C::Item: Into<String>,
        S: IntoIterator<Item = (N, V)>,
        N: Into<String>,
        V: IntoIterator,
        V::Item: Borrow<f64>,
    {
        series.into_iter().take(MAX_HELPER_SERIES).fold(
            Chart::new(width, height).categories(categories),
            |chart, (name, values)| chart.series(make(name.into(), values)),
        )
    }

    /// An empty `width × height` chart with the light theme.
    #[must_use]
    pub fn new(width: u32, height: u32) -> Self {
        Chart {
            width,
            height,
            title: None,
            series: Vec::new(),
            categories: Vec::new(),
            x_axis: Axis::new(),
            y_axis: Axis::new(),
            y2_axis: Axis::new(),
            subtitle: None,
            title_align: Align::Start,
            legend_position: LegendPosition::Top,
            legend_align: Align::Start,
            theme: Theme::light(),
            limits: ChartLimits::default(),
            stacked: false,
            legend: LegendMode::Auto,
            annotations: Vec::new(),
            references: Vec::new(),
            horizontal: false,
            outliner: None,
            cancel: None,
            sparkline: false,
            highlights: Highlights::NONE,
            direct_labels: true,
            bar_labels: BarLabelMode::PeakOnly,
            hidden: Vec::new(),
            hidden_slices: Vec::new(),
            tooltip_at: None,
            hover_at: None,
            tooltip_mode: TooltipMode::Auto,
            focus: None,
            cache: OnceLock::new(),
            clean: OnceLock::new(),
            widths: Arc::default(),
        }
    }

    /// A chrome-free `width × height` sparkline for dashboards, tables and
    /// KPI cards: no title, axes, gridlines, tick labels, legend or
    /// background, a thin line, a plot inset just enough for the highlight
    /// dots, and the last point highlighted. Line, area and bar series
    /// work; set [`highlights`](Self::highlights) to change the dots.
    ///
    /// ```
    /// use chart_flat::{Chart, Highlights, Series};
    ///
    /// let spark = Chart::sparkline(120, 28)
    ///     .highlights(Highlights::ALL)
    ///     .series(Series::area("cpu", vec![3.0, 5.0, 4.0, 8.0, 6.0]));
    /// let layout = spark.layout()?;
    /// assert!(layout.labels.is_empty());
    /// assert_eq!(layout.highlights.len(), 3);
    /// # Ok::<(), chart_flat::ChartError>(())
    /// ```
    #[must_use]
    pub fn sparkline(width: u32, height: u32) -> Self {
        let mut chart = Chart::new(width, height);
        chart.sparkline = true;
        chart.legend = LegendMode::Hide;
        chart.highlights = Highlights::LAST;
        chart.y_axis = Axis::new().grid(false);
        chart
    }

    /// Sets which points get a highlight dot (line, area and bar series).
    #[must_use]
    pub fn highlights(mut self, highlights: Highlights) -> Self {
        self.highlights = highlights;
        self.touch()
    }

    /// Turns direct data labels on or off (on by default): the value at the
    /// end of each line or area when a chart has one to four of them, and
    /// the value at the tip of the tallest bar of a grouped bar chart.
    #[must_use]
    pub fn direct_labels(mut self, on: bool) -> Self {
        self.direct_labels = on;
        self.touch()
    }

    /// Which bars get their value as a direct label: only the tallest bar of
    /// a grouped chart ([`BarLabelMode::PeakOnly`], the default), every bar
    /// ([`BarLabelMode::All`]), or none. [`Series::bar_label_mode`]
    /// overrides it per series; [`direct_labels(false)`](Self::direct_labels)
    /// turns every direct label off.
    ///
    /// ```
    /// use chart_flat::{BarLabelMode, Chart, Series};
    ///
    /// let chart = Chart::new(360, 240)
    ///     .categories(["a", "b", "c"])
    ///     .series(Series::bar("s", vec![3.0, 5.0, 4.0]));
    /// let count = |c: &Chart| {
    ///     let l = c.layout().unwrap();
    ///     l.labels.iter().filter(|t| ["3", "4", "5"].contains(&t.text.as_str())).count()
    /// };
    /// // The tick labels are 0, 1, 2, …, 6: count only direct labels.
    /// let ticks = count(&chart.clone().bar_label_mode(BarLabelMode::None));
    /// assert_eq!(count(&chart) - ticks, 1);
    /// assert_eq!(count(&chart.bar_label_mode(BarLabelMode::All)) - ticks, 3);
    /// # Ok::<(), chart_flat::ChartError>(())
    /// ```
    #[must_use]
    pub fn bar_label_mode(mut self, mode: BarLabelMode) -> Self {
        self.bar_labels = mode;
        self.touch()
    }

    /// Hides series by index, Chart.js style: a hidden series stays in the
    /// legend (muted and struck through, so a click can bring it back) but
    /// is not drawn, cannot be hit, and takes no part in the axis domains,
    /// bar groups or stacks. Replaces the previous set; indices past the
    /// series are ignored, and at most
    /// [`ChartLimits::max_series`] indices are read.
    ///
    /// Animate a toggle with [`transition_from`](Self::transition_from):
    ///
    /// ```
    /// use chart_flat::{AnimationState, Chart, Easing, Series};
    ///
    /// let shown = Chart::new(320, 200)
    ///     .series(Series::bar("a", vec![3.0, 5.0]))
    ///     .series(Series::bar("b", vec![9.0, 8.0]));
    /// let hidden = shown.clone().hidden_series(&[1]);
    /// assert!(hidden.layout()?.series[1].bars.is_empty());
    /// // "b" fades and narrows out while the axis shrinks to fit "a".
    /// let anim = AnimationState::new(hidden.transition_from(&shown)?, hidden.state()?, 0.4, Easing::QuartOut);
    /// assert_eq!(anim.state().visibility, vec![1.0, 1.0]);
    /// assert_eq!(anim.target().visibility, vec![1.0, 0.0]);
    /// # Ok::<(), chart_flat::ChartError>(())
    /// ```
    #[must_use]
    pub fn hidden_series(mut self, indices: &[usize]) -> Self {
        self.hidden = bounded_set(indices, self.limits.max_series);
        self.touch()
    }

    /// Hides pie or donut slices by their index in the caller's values (the
    /// pie's legend toggles slices, as in Chart.js). Hidden slices stay in
    /// the legend, muted and struck through (with [`LegendMode::Auto`] the
    /// legend is shown for them, even when every slice is hidden); the
    /// others share the arc and their percentages are of the shown total. Replaces the previous
    /// set; at most [`ChartLimits::max_categories`] indices are read.
    #[must_use]
    pub fn hidden_slices(mut self, indices: &[usize]) -> Self {
        self.hidden_slices = bounded_set(indices, self.limits.max_categories);
        self.touch()
    }

    /// `true` when series `index` is hidden (see
    /// [`hidden_series`](Self::hidden_series)).
    #[must_use]
    pub fn is_series_hidden(&self, index: usize) -> bool {
        self.hidden.binary_search(&index).is_ok()
    }

    /// `true` when pie slice `index` is hidden (see
    /// [`hidden_slices`](Self::hidden_slices)).
    #[must_use]
    pub fn is_slice_hidden(&self, index: usize) -> bool {
        self.hidden_slices.binary_search(&index).is_ok()
    }

    /// The hidden series indices, sorted.
    #[must_use]
    pub fn hidden_series_list(&self) -> &[usize] {
        &self.hidden
    }

    /// The hidden pie slice indices, sorted.
    #[must_use]
    pub fn hidden_slices_list(&self) -> &[usize] {
        &self.hidden_slices
    }

    /// This chart with the series or slice behind a legend click shown if
    /// it was hidden and hidden if it was shown; any other target leaves
    /// the chart as it is. Pair it with
    /// [`transition_from`](Self::transition_from) to animate the toggle.
    ///
    /// ```
    /// use chart_flat::{Chart, Series};
    ///
    /// let chart = Chart::new(320, 200)
    ///     .series(Series::line("a", vec![1.0, 2.0]))
    ///     .series(Series::line("b", vec![2.0, 1.0]));
    /// let entry = &chart.layout()?.legend[1];
    /// let (x, y) = ((entry.bounds.x0 + entry.bounds.x1) / 2.0, (entry.bounds.y0 + entry.bounds.y1) / 2.0);
    /// let target = chart.hit_target(x, y).unwrap();
    /// let toggled = chart.toggled(&target);
    /// assert!(toggled.is_series_hidden(1));
    /// assert!(!toggled.toggled(&target).is_series_hidden(1));
    /// # Ok::<(), chart_flat::ChartError>(())
    /// ```
    #[must_use]
    pub fn toggled(&self, target: &HitTarget) -> Chart {
        let flip = |set: &[usize], i: usize| -> Vec<usize> {
            match set.binary_search(&i) {
                Ok(_) => set.iter().copied().filter(|&j| j != i).collect(),
                Err(_) => set.iter().copied().chain([i]).collect(),
            }
        };
        match *target {
            HitTarget::LegendItem { slice: Some(slice), .. } => {
                let set = flip(&self.hidden_slices, slice);
                self.clone().hidden_slices(&set)
            }
            HitTarget::LegendItem { series_index, .. } => {
                let set = flip(&self.hidden, series_index);
                self.clone().hidden_series(&set)
            }
            _ => self.clone(),
        }
    }

    /// Shows a tooltip for the mark under pointer position `at` (in canvas
    /// pixels), or none for `None` (the default): a rounded card with the
    /// mark's category or x value, a swatch in its series color, the series
    /// name and the value, styled by [`Theme::tooltip`] and kept inside the
    /// canvas (see [`tooltip`](mod@tooltip)). Every output draws it on top:
    /// [`render_into`](Self::render_into),
    /// [`render_state_into`](Self::render_state_into), PNG and SVG.
    ///
    /// Unlike the other builder methods this keeps the cached layout, so a
    /// host can call it on every pointer move.
    ///
    /// ```
    /// use chart_flat::{Chart, Series};
    ///
    /// let chart = Chart::new(320, 200)
    ///     .categories(["Mon", "Tue", "Wed"])
    ///     .series(Series::bar("visits", vec![3.0, 5.0, 4.0]));
    /// let bar = chart.layout()?.series[0].bars[1];
    /// let chart = chart.tooltip_at(Some(((bar.x0 + bar.x1) / 2.0, bar.y0 + 4.0)));
    /// let tip = chart.tooltip()?.unwrap();
    /// assert_eq!(tip.labels[0].text, "Tue");
    /// assert_eq!(tip.labels[1].text, "visits: 5");
    /// assert!(tip.card.x0 >= 0.0 && tip.card.x1 <= 320.0);
    /// # Ok::<(), chart_flat::ChartError>(())
    /// ```
    #[must_use]
    pub fn tooltip_at(mut self, at: Option<(f32, f32)>) -> Self {
        self.tooltip_at = at;
        self
    }

    /// Emphasizes the marks under pointer position `at`, or none for `None`
    /// (the default), Chart.js style: a hovered point grows from 4 to 6 px
    /// inside a translucent halo, a bubble gets the halo, a bar lightens
    /// (+8% OKLCH lightness), a pie or donut slice grows outward by 4 px,
    /// and a hovered line or area point gets a 1 px crosshair (see
    /// [`hover`](mod@hover), [`Theme::hover`], [`Theme::crosshair`]). The
    /// marks are selected with the [`tooltip_mode`](Self::tooltip_mode).
    ///
    /// Like [`tooltip_at`](Self::tooltip_at) this keeps the cached layout.
    /// Static outputs draw the emphasis at full strength; to animate it,
    /// [`AnimationState::retarget`] to the new pointer's
    /// [`state`](Self::state), which carries it in [`ChartState::hover`].
    ///
    /// ```
    /// use chart_flat::{AnimationState, Chart, Easing, Series};
    ///
    /// let chart = Chart::new(320, 200).series(Series::line("a", vec![1.0, 3.0, 2.0]));
    /// let p = chart.layout()?.series[0].points[1];
    /// let hovered = chart.clone().hover_at(Some((p.x, p.y)));
    /// let mut anim = AnimationState::new(chart.state()?, hovered.state()?, 0.2, Easing::Linear);
    /// anim.advance(0.1);
    /// let h = anim.state().hover[0];
    /// assert_eq!((h.series, h.index), (0, 1));
    /// assert!(h.amount > 0.0 && h.amount < 1.0);
    /// # Ok::<(), chart_flat::ChartError>(())
    /// ```
    #[must_use]
    pub fn hover_at(mut self, at: Option<(f32, f32)>) -> Self {
        self.hover_at = at;
        self
    }

    /// Sets both the [`hover_at`](Self::hover_at) and the
    /// [`tooltip_at`](Self::tooltip_at) pointer.
    #[must_use]
    pub fn pointer_at(self, at: Option<(f32, f32)>) -> Self {
        self.hover_at(at).tooltip_at(at)
    }

    /// Sets which marks a pointer selects for the tooltip and the hover
    /// emphasis ([`TooltipMode::Auto`] by default: index mode on line, area
    /// and bar charts, nearest elsewhere). Keeps the cached layout.
    ///
    /// ```
    /// use chart_flat::{Chart, Series, TooltipMode};
    ///
    /// let chart = Chart::new(320, 200)
    ///     .series(Series::line("api", vec![3.0, 6.0]))
    ///     .series(Series::line("web", vec![2.0, 7.0]));
    /// let p = chart.layout()?.series[0].points[1];
    /// let tip = chart.clone().tooltip_at(Some((p.x, p.y))).tooltip()?.unwrap();
    /// let rows: Vec<&str> = tip.labels[1..].iter().map(|l| l.text.as_str()).collect();
    /// assert_eq!(rows, ["api: 6", "web: 7"]);
    /// let nearest = chart.tooltip_mode(TooltipMode::Nearest).tooltip_at(Some((p.x, p.y)));
    /// assert_eq!(nearest.tooltip()?.unwrap().targets.len(), 1);
    /// # Ok::<(), chart_flat::ChartError>(())
    /// ```
    #[must_use]
    pub fn tooltip_mode(mut self, mode: TooltipMode) -> Self {
        self.tooltip_mode = mode;
        self
    }

    /// Focuses mark `(series, index)` (`index` in the caller's data, as in
    /// [`HitResult::index`]) for keyboard navigation, or nothing for
    /// `None` (the default). The mark is emphasized, and its tooltip
    /// shown, exactly as for a pointer over it ([`pointer_at`](Self::pointer_at)),
    /// including the other marks [index mode](TooltipMode::Index) selects:
    /// [`state`](Self::state) carries it in [`ChartState::hover`], so
    /// [`AnimationState::retarget`] animates focus moves like pointer
    /// moves. A [`Theme::focus`] color also draws a ring around it. Focus
    /// takes precedence over the pointer while it resolves.
    ///
    /// A mark that is not drawn and hittable (a hidden series or slice, an
    /// [unlabeled slice](Series::unlabeled_slices), an index past the data)
    /// is ignored, as if no mark were focused. Step through
    /// [`mark_order`](Self::mark_order) to move focus with the keyboard.
    /// Like [`hover_at`](Self::hover_at) this keeps the cached layout.
    ///
    /// ```
    /// use chart_flat::{Chart, Series};
    ///
    /// let chart = Chart::new(320, 200)
    ///     .categories(["a", "b", "c"])
    ///     .series(Series::bar("x", vec![3.0, 5.0, 4.0]));
    /// let order = chart.mark_order()?;
    /// let focused = chart.clone().focus_mark(Some(order[1]));
    /// let hover = &focused.state()?.hover;
    /// assert_eq!((hover[0].series, hover[0].index), (0, 1));
    /// assert!(focused.tooltip()?.is_some());
    /// # Ok::<(), chart_flat::ChartError>(())
    /// ```
    #[must_use]
    pub fn focus_mark(mut self, mark: Option<(usize, usize)>) -> Self {
        self.focus = mark;
        self
    }

    /// The focused mark set with [`focus_mark`](Self::focus_mark).
    #[must_use]
    pub fn focused_mark(&self) -> Option<(usize, usize)> {
        self.focus
    }

    /// The visible marks, `(series, data index)`, in reading order for
    /// keyboard navigation: series in order; within a series, pie, donut,
    /// radar and polar area marks in data order (their drawing order
    /// around the circle), other marks by data x (left to right, or top
    /// to bottom for horizontal bars), ties by data index. Hidden series
    /// and slices are left out, as are
    /// [unlabeled slices](Series::unlabeled_slices) and points dropped by
    /// sanitization or downsampling: exactly the marks [`hit_test`](Self::hit_test) can return.
    /// Deterministic; linear in the drawn marks plus one sort.
    ///
    /// ```
    /// use chart_flat::{Chart, Series};
    ///
    /// let chart = Chart::new(320, 200)
    ///     .series(Series::scatter("s", vec![1.0, 2.0, 3.0]).with_x(vec![9.0, 1.0, 5.0]))
    ///     .series(Series::scatter("t", vec![f64::NAN, 4.0]))
    ///     .hidden_series(&[]);
    /// assert_eq!(chart.mark_order()?, vec![(0, 1), (0, 2), (0, 0), (1, 1)]);
    /// # Ok::<(), chart_flat::ChartError>(())
    /// ```
    ///
    /// # Errors
    ///
    /// As for [`layout`](Self::layout).
    pub fn mark_order(&self) -> Result<Vec<(usize, usize)>, ChartError> {
        let layout = self.layout()?;
        let circular = |series: usize| {
            self.series
                .get(series)
                .is_some_and(|s| matches!(s.mark(), Mark::Pie | Mark::PolarArea | Mark::Radar))
        };
        let mut marks: Vec<(usize, f64, usize)> = layout
            .hit
            .items()
            .map(|i| (i.series, if circular(i.series) { 0.0 } else { i.x }, i.index))
            .collect();
        marks.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)).then(a.2.cmp(&b.2)));
        marks.dedup_by_key(|m| (m.0, m.2));
        Ok(marks.into_iter().map(|(s, _, i)| (s, i)).collect())
    }

    /// The focused mark as a hit on `layout`, when it is a drawn,
    /// hittable mark there.
    fn focus_hit(&self, layout: &ChartLayout) -> Option<HitResult> {
        let (series, index) = self.focus?;
        let item = layout.hit.items().find(|i| (i.series, i.index) == (series, index))?;
        Some(HitResult {
            series,
            index,
            x: item.x,
            y: item.y,
            anchor: item.anchor,
            distance: 0.0,
        })
    }

    /// The hover entries for the focused mark, else the
    /// [`hover_at`](Self::hover_at) pointer, over `layout`, at full
    /// strength.
    fn pointer_hover(&self, layout: &ChartLayout) -> Vec<Hover> {
        if let Some(hit) = self.focus_hit(layout) {
            return hover::entries(&hover::targets_around(self, layout, hit));
        }
        self.hover_at
            .map(|at| hover::entries(&hover::targets(self, layout, at)))
            .unwrap_or_default()
    }

    /// The tooltip card of the focused mark, else of the
    /// [`tooltip_at`](Self::tooltip_at) pointer, over `layout`.
    fn pointer_tooltip(&self, layout: &ChartLayout) -> Option<Tooltip> {
        match self.focus_hit(layout) {
            Some(hit) => tooltip::hit_tooltip(self, layout, hit),
            None => self.tooltip_at.and_then(|at| tooltip::tooltip(self, layout, at)),
        }
    }

    /// The focus ring for `layout`, when the theme draws one.
    fn focus_ring(&self, layout: &ChartLayout) -> Option<scene::FocusRing> {
        let color = layout.theme.focus?;
        let hit = self.focus_hit(layout)?;
        let item = layout
            .hit
            .items()
            .find(|i| (i.series, i.index) == (hit.series, hit.index))?;
        Some(scene::FocusRing { item: *item, color })
    }

    /// The tooltip card for the pointer set with
    /// [`tooltip_at`](Self::tooltip_at), for hosts that draw their own:
    /// `None` without a pointer, when no mark is under it, or when the card
    /// cannot fit the canvas.
    ///
    /// # Errors
    ///
    /// As for [`layout`](Self::layout).
    pub fn tooltip(&self) -> Result<Option<Tooltip>, ChartError> {
        let layout = self.layout()?;
        Ok(self.pointer_tooltip(&layout))
    }

    /// Resets the cached layout, sanitized data and label widths (called by
    /// every builder method).
    fn touch(mut self) -> Self {
        self.cache = OnceLock::new();
        self.clean = OnceLock::new();
        self.widths = Arc::default();
        self
    }

    /// The sanitized series (computed once, then cached), shared by the
    /// cached layout, every animation frame and [`state`](Self::state), so
    /// a frame never re-reads the caller's input.
    fn clean_series(&self) -> Result<Arc<[data::CleanSeries]>, ChartError> {
        self.clean
            .get_or_init(|| {
                if self.series.len() > self.limits.max_series {
                    return Err(ChartError::LimitExceeded {
                        what: "series",
                        limit: self.limits.max_series,
                    });
                }
                let cancel = self.cancel.as_deref();
                let mut clean = Vec::with_capacity(self.series.len());
                for s in &self.series {
                    clean.push(data::sanitize_with_cancel(s, &self.limits, cancel)?);
                }
                Ok(Arc::from(clean))
            })
            .clone()
    }

    /// Sets the canvas size.
    #[must_use]
    pub fn size(mut self, width: u32, height: u32) -> Self {
        self.width = width;
        self.height = height;
        self.touch()
    }

    /// Sets the title.
    #[must_use]
    pub fn title(mut self, title: impl Into<String>) -> Self {
        self.title = Some(title.into());
        self.touch()
    }

    /// Adds a series.
    #[must_use]
    pub fn series(mut self, series: Series) -> Self {
        self.series.push(series);
        self.touch()
    }

    /// Sets category labels for a categorical x axis (bar charts).
    #[must_use]
    pub fn categories<S: Into<String>>(mut self, categories: impl IntoIterator<Item = S>) -> Self {
        self.categories = categories
            .into_iter()
            .take(self.limits.max_categories)
            .map(Into::into)
            .collect();
        self.touch()
    }

    /// Sets the x axis.
    #[must_use]
    pub fn x_axis(mut self, axis: Axis) -> Self {
        self.x_axis = axis;
        self.touch()
    }

    /// Sets the y axis.
    #[must_use]
    pub fn y_axis(mut self, axis: Axis) -> Self {
        self.y_axis = axis;
        self.touch()
    }

    /// Sets the secondary y axis, drawn on the right for series measured on
    /// [`AxisId::Secondary`] (see [`Series::y_axis`]). Its gridlines are
    /// off unless [`Axis::grid`] turns them on.
    #[must_use]
    pub fn y2_axis(mut self, axis: Axis) -> Self {
        self.y2_axis = axis;
        self.touch()
    }

    /// Sets a subtitle, drawn under the title in the secondary ink.
    #[must_use]
    pub fn subtitle(mut self, subtitle: impl Into<String>) -> Self {
        self.subtitle = Some(subtitle.into());
        self.touch()
    }

    /// Aligns the title and subtitle (Chart.js `title.align`).
    #[must_use]
    pub fn title_align(mut self, align: Align) -> Self {
        self.title_align = align;
        self.touch()
    }

    /// Places the legend above, below, left or right of the plot.
    ///
    /// ```
    /// use chart_flat::{Chart, LegendPosition, Series};
    ///
    /// let chart = Chart::new(480, 300)
    ///     .legend_position(LegendPosition::Right)
    ///     .series(Series::line("a", vec![1.0, 2.0]))
    ///     .series(Series::line("b", vec![2.0, 1.0]));
    /// let l = chart.layout()?;
    /// assert!(l.legend.iter().all(|e| e.swatch.x0 > l.plot.x1));
    /// # Ok::<(), chart_flat::ChartError>(())
    /// ```
    #[must_use]
    pub fn legend_position(mut self, position: LegendPosition) -> Self {
        self.legend_position = position;
        self.touch()
    }

    /// Aligns the legend's rows (top and bottom legends) or its column
    /// (left and right legends, vertically).
    #[must_use]
    pub fn legend_align(mut self, align: Align) -> Self {
        self.legend_align = align;
        self.touch()
    }

    /// Sets the theme.
    #[must_use]
    pub fn theme(mut self, theme: Theme) -> Self {
        self.theme = theme;
        self.touch()
    }

    /// Sets the resource limits.
    #[must_use]
    pub fn limits(mut self, limits: ChartLimits) -> Self {
        self.limits = limits;
        self.touch()
    }

    /// Stacks bar series instead of grouping them.
    #[must_use]
    pub fn stacked(mut self, on: bool) -> Self {
        self.stacked = on;
        self.touch()
    }

    /// Lays bar series out horizontally: one row per category down the
    /// left, the value axis along the bottom (configured with
    /// [`y_axis`](Self::y_axis) in either orientation). Only bar series
    /// are drawn. See [`hbar`] for the layout rules.
    ///
    /// ```
    /// use chart_flat::{Chart, Series};
    ///
    /// let chart = Chart::new(360, 240)
    ///     .horizontal(true)
    ///     .categories(["North", "South"])
    ///     .series(Series::bar("2024", [12.0, 8.0]))
    ///     .series(Series::bar("2025", [15.0, 9.0]));
    /// let l = chart.layout()?;
    /// assert!(l.horizontal);
    /// assert!(l.series[1].bars[0].width() > l.series[0].bars[0].width());
    /// # Ok::<(), chart_flat::ChartError>(())
    /// ```
    #[must_use]
    pub fn horizontal(mut self, on: bool) -> Self {
        self.horizontal = on;
        self.touch()
    }

    /// `true` when the chart is laid out horizontally:
    /// [`horizontal`](Self::horizontal) is set or a series is a
    /// [`Series::horizontal_bar`].
    #[must_use]
    pub fn is_horizontal(&self) -> bool {
        self.horizontal || self.series.iter().any(Series::is_horizontal)
    }

    /// The canvas size in pixels.
    #[must_use]
    pub fn dimensions(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    /// The title, if any.
    #[must_use]
    pub fn title_text(&self) -> Option<&str> {
        self.title.as_deref()
    }

    /// The subtitle, if any.
    #[must_use]
    pub fn subtitle_text(&self) -> Option<&str> {
        self.subtitle.as_deref()
    }

    /// The category names.
    #[must_use]
    pub fn categories_list(&self) -> &[String] {
        &self.categories
    }

    /// The title alignment.
    #[must_use]
    pub fn title_alignment(&self) -> Align {
        self.title_align
    }

    /// The legend position.
    #[must_use]
    pub fn legend_position_setting(&self) -> LegendPosition {
        self.legend_position
    }

    /// The legend rows' alignment.
    #[must_use]
    pub fn legend_alignment(&self) -> Align {
        self.legend_align
    }

    /// The theme (as given, before sanitization).
    #[must_use]
    pub fn theme_setting(&self) -> &Theme {
        &self.theme
    }

    /// `true` when bar series are stacked.
    #[must_use]
    pub fn is_stacked(&self) -> bool {
        self.stacked
    }

    /// When the legend is shown.
    #[must_use]
    pub fn legend_mode(&self) -> LegendMode {
        self.legend
    }

    /// The annotations, in order.
    #[must_use]
    pub fn annotations_list(&self) -> &[Annotation] {
        &self.annotations
    }

    /// The reference lines, in order.
    #[must_use]
    pub fn reference_lines(&self) -> &[ReferenceLine] {
        &self.references
    }

    /// The host text shaper, if one was set.
    #[must_use]
    pub fn glyph_outliner_setting(&self) -> Option<&SharedOutliner> {
        self.outliner.as_ref()
    }

    /// The cancel flag, if one was set.
    #[must_use]
    pub fn cancel_flag_setting(&self) -> Option<&Arc<AtomicBool>> {
        self.cancel.as_ref()
    }

    /// `true` for a [`sparkline`](Self::sparkline) chart.
    #[must_use]
    pub fn is_sparkline(&self) -> bool {
        self.sparkline
    }

    /// The highlight dots.
    #[must_use]
    pub fn highlights_setting(&self) -> Highlights {
        self.highlights
    }

    /// `true` when direct labels are drawn.
    #[must_use]
    pub fn direct_labels_setting(&self) -> bool {
        self.direct_labels
    }

    /// The tooltip's pointer position, if any.
    #[must_use]
    pub fn tooltip_position(&self) -> Option<(f32, f32)> {
        self.tooltip_at
    }

    /// The hover emphasis's pointer position, if any.
    #[must_use]
    pub fn hover_position(&self) -> Option<(f32, f32)> {
        self.hover_at
    }

    /// Sets when the legend is shown.
    #[must_use]
    pub fn legend(mut self, mode: LegendMode) -> Self {
        self.legend = mode;
        self.touch()
    }

    /// Adds an annotation.
    #[must_use]
    pub fn annotation(mut self, annotation: Annotation) -> Self {
        self.annotations.push(annotation);
        self.touch()
    }

    /// Adds a reference (threshold) line. Reference lines and annotations
    /// together count against [`ChartLimits::max_annotations`].
    #[must_use]
    pub fn reference_line(mut self, line: ReferenceLine) -> Self {
        self.references.push(line);
        self.touch()
    }

    /// Sets the host text shaper used to measure and draw labels. Without
    /// one, labels are measured with a fixed estimate and not drawn.
    #[must_use]
    pub fn glyph_outliner(mut self, outliner: SharedOutliner) -> Self {
        self.outliner = Some(outliner);
        self.touch()
    }

    /// Sets a cooperative cancellation flag, polled during sanitization,
    /// layout, emission and rasterization.
    #[must_use]
    pub fn cancel_flag(mut self, flag: Arc<AtomicBool>) -> Self {
        self.cancel = Some(flag);
        self.touch()
    }

    /// The series, in order.
    #[must_use]
    pub fn series_list(&self) -> &[Series] {
        &self.series
    }

    /// This chart with every series passed through `f` (with its index),
    /// for live edits that keep the rest of the chart: new values, colors
    /// or options.
    ///
    /// ```
    /// use chart_flat::{Chart, Series};
    ///
    /// let chart = Chart::new(300, 200).series(Series::line("a", vec![1.0, 2.0]));
    /// let doubled = chart.map_series(|_, s| {
    ///     let ys: Vec<f64> = s.ys().iter().map(|v| v * 2.0).collect();
    ///     s.with_values(ys)
    /// });
    /// assert_eq!(doubled.series_list()[0].ys(), &[2.0, 4.0]);
    /// ```
    #[must_use]
    pub fn map_series(mut self, mut f: impl FnMut(usize, Series) -> Series) -> Self {
        let series = std::mem::take(&mut self.series);
        self.series = series.into_iter().enumerate().map(|(i, s)| f(i, s)).collect();
        self.touch()
    }

    /// The x axis's settings.
    #[must_use]
    pub fn x_axis_settings(&self) -> &Axis {
        &self.x_axis
    }

    /// The primary y axis's settings.
    #[must_use]
    pub fn y_axis_settings(&self) -> &Axis {
        &self.y_axis
    }

    /// The secondary y axis's settings.
    #[must_use]
    pub fn y2_axis_settings(&self) -> &Axis {
        &self.y2_axis
    }

    /// The bar label mode (see [`bar_label_mode`](Self::bar_label_mode)).
    #[must_use]
    pub fn bar_label_mode_setting(&self) -> BarLabelMode {
        self.bar_labels
    }

    /// The tooltip mode (see [`tooltip_mode`](Self::tooltip_mode)).
    #[must_use]
    pub fn tooltip_mode_setting(&self) -> TooltipMode {
        self.tooltip_mode
    }

    /// The limits.
    #[must_use]
    pub fn chart_limits(&self) -> ChartLimits {
        self.limits
    }

    /// The layout of the chart's data (computed once, then cached).
    ///
    /// # Errors
    ///
    /// [`ChartError::InvalidSize`], [`ChartError::LimitExceeded`] for too
    /// many series or annotations, or [`ChartError::Cancelled`].
    pub fn layout(&self) -> Result<Arc<ChartLayout>, ChartError> {
        self.cache
            .get_or_init(|| layout::compute(self, &self.clean_series()?, None, None).map(Arc::new))
            .clone()
    }

    /// The layout drawn with `state` values instead of the data (not cached).
    ///
    /// # Errors
    ///
    /// As for [`layout`](Self::layout).
    pub fn layout_with_state(&self, state: &ChartState) -> Result<ChartLayout, ChartError> {
        // The static layout is cached; a frame reuses what it can from it.
        let base = self.layout()?;
        layout::compute(self, &self.clean_series()?, Some(state), Some(&base))
    }

    /// A snapshot of the drawn chart, the target of a transition: every
    /// drawn point's y and x values (0 for hidden pie slices), marker scale
    /// 1 for scatter and bubble points, full opacity, visibility 0 for
    /// hidden series and 1 for the others, the axis domains and plot
    /// rectangle (not for pies), fully revealed.
    ///
    /// ```
    /// use chart_flat::{Chart, Series};
    ///
    /// let chart = Chart::new(300, 200).series(Series::line("a", vec![1.0, f64::NAN, 3.0]));
    /// let state = chart.state()?;
    /// // The NaN is not a drawn point.
    /// assert_eq!(state.values, vec![vec![1.0, 3.0]]);
    /// assert_eq!(state.xs, vec![vec![0.0, 2.0]]);
    /// # Ok::<(), chart_flat::ChartError>(())
    /// ```
    ///
    /// # Errors
    ///
    /// As for [`layout`](Self::layout).
    pub fn state(&self) -> Result<ChartState, ChartError> {
        let clean = self.clean_series()?;
        let layout = self.layout()?;
        let mut state = ChartState::default();
        for (i, (s, c)) in self.series.iter().zip(clean.iter()).enumerate() {
            let pie = matches!(s.mark(), Mark::Pie | Mark::PolarArea);
            state.values.push(
                c.points
                    .iter()
                    .map(|p| if pie && self.is_slice_hidden(p.index) { 0.0 } else { p.y })
                    .collect(),
            );
            state.xs.push(c.points.iter().map(|p| p.x).collect());
            let markers = matches!(s.mark(), Mark::Scatter | Mark::Bubble);
            state
                .marker_scale
                .push(if markers { vec![1.0; c.points.len()] } else { Vec::new() });
            state.opacity.push(1.0);
            state.visibility.push(if self.is_series_hidden(i) { 0.0 } else { 1.0 });
        }
        if layout.pie.is_none() {
            state.y_domain = animated_domain(&layout.y_scale);
            state.x_domain = animated_domain(&layout.x_scale);
            state.y2_domain = layout.y2_scale.as_ref().and_then(animated_domain);
            state.plot = Some(layout.plot);
        }
        state.hover = self.pointer_hover(&layout);
        Ok(state)
    }

    /// The start of the default entry animation, Chart.js style: line,
    /// area and bar values at the drawn baseline (zero, or the bottom of
    /// the y domain when zero is not in it, as on a log scale), scatter
    /// points and bubbles at radius 0, pie slices at 0 (a sweep from 12
    /// o'clock).
    ///
    /// ```
    /// use chart_flat::{AnimationState, Chart, Easing, Series};
    ///
    /// let chart = Chart::new(300, 200).series(Series::bar("b", vec![3.0, -2.0, 5.0]));
    /// let mut anim = AnimationState::new(chart.entry_state()?, chart.state()?, 0.4, Easing::QuartOut);
    /// assert_eq!(anim.state().values, vec![vec![0.0; 3]]);
    /// anim.advance(1.0);
    /// assert_eq!(anim.state(), &chart.state()?);
    /// # Ok::<(), chart_flat::ChartError>(())
    /// ```
    ///
    /// # Errors
    ///
    /// As for [`layout`](Self::layout).
    pub fn entry_state(&self) -> Result<ChartState, ChartError> {
        let layout = self.layout()?;
        let (lo, hi) = layout.y_scale.domain();
        let base = if layout.y_scale.kind() == ScaleKind::Log {
            lo
        } else {
            num::clamp_f64(0.0, lo, hi)
        };
        let mut state = self.state()?;
        for ((s, values), scales) in self.series.iter().zip(&mut state.values).zip(&mut state.marker_scale) {
            match s.mark() {
                Mark::Scatter | Mark::Bubble => scales.iter_mut().for_each(|m| *m = 0.0),
                Mark::Pie | Mark::PolarArea => values.iter_mut().for_each(|v| *v = 0.0),
                // A radar grows out of the center (the scale's minimum).
                Mark::Radar => values.iter_mut().for_each(|v| *v = lo),
                _ => values.iter_mut().for_each(|v| *v = base),
            }
        }
        Ok(state)
    }

    /// The start of a transition from `previous` to this chart: a snapshot
    /// in this chart's shape that draws `previous`, so
    /// `AnimationState::new(chart.transition_from(&old)?, chart.state()?, …)`
    /// morphs one dataset into the other without a jump, even when the
    /// series change length. Series are matched by index:
    ///
    /// * **Lines and areas** are resampled along x: each new point starts
    ///   on the previous curve at its own x (interpolated between the
    ///   previous points, so previous gaps are bridged; held flat past the
    ///   previous ends). Previous series with unsorted x are matched by
    ///   index.
    /// * **Bars** are matched by index; new bars grow from the baseline.
    /// * **Scatter points and bubbles** are matched by index and move from
    ///   their previous position; new points grow from radius 0.
    /// * **Pie slices** are matched by index and rescaled to the new total,
    ///   so the pie stays a full circle while slice weights morph; new
    ///   slices grow from 0.
    /// * A series that is new, empty before, or drawn with a different mark
    ///   starts from [`entry_state`](Self::entry_state).
    /// * **Visibility** starts at `previous`'s: a series hidden there and
    ///   shown here fades in, one shown there and hidden here fades out
    ///   (see [`hidden_series`](Self::hidden_series)); pie slices hidden in
    ///   either chart count as 0.
    /// * **Axis domains** start at `previous`'s when both charts use the
    ///   same linear, log or time scale on that axis, and the **plot
    ///   rectangle** at `previous`'s when the canvases match, so gridlines,
    ///   tick labels, margins and marks slide to the new layout together.
    ///
    /// Tick values are this chart's; gaps are this chart's from the first
    /// frame.
    ///
    /// ```
    /// use chart_flat::{AnimationState, Chart, Easing, Series};
    ///
    /// let old = Chart::new(300, 200).series(Series::line("a", vec![0.0, 10.0]));
    /// let new = Chart::new(300, 200).series(Series::line("a", vec![0.0, 4.0, 8.0, 2.0, 0.0]));
    /// let from = new.transition_from(&old)?;
    /// // The old line evaluated at the new x values 0..=4 (held past x = 1).
    /// assert_eq!(from.values, vec![vec![0.0, 10.0, 10.0, 10.0, 10.0]]);
    /// let anim = AnimationState::new(from, new.state()?, 0.4, Easing::CubicInOut);
    /// # let _ = anim;
    /// # Ok::<(), chart_flat::ChartError>(())
    /// ```
    ///
    /// # Errors
    ///
    /// As for [`layout`](Self::layout), for either chart.
    pub fn transition_from(&self, previous: &Chart) -> Result<ChartState, ChartError> {
        let entry = self.entry_state()?;
        let (prev, next) = (previous.clean_series()?, self.clean_series()?);
        let (pv, nv) = (series_view(previous, &prev), series_view(self, &next));
        let mut out = anim::morph_source(&views(&pv), &views(&nv), &entry);
        for (i, v) in out.visibility.iter_mut().enumerate() {
            if i < previous.series.len() {
                *v = if previous.is_series_hidden(i) { 0.0 } else { 1.0 };
            }
        }
        let (old, new) = (previous.layout()?, self.layout()?);
        if old.pie.is_none() && new.pie.is_none() {
            let same = |a: &scale::Scale, b: &scale::Scale| a.kind() == b.kind();
            if same(&old.y_scale, &new.y_scale) {
                out.y_domain = animated_domain(&old.y_scale).or(out.y_domain);
            }
            if same(&old.x_scale, &new.x_scale) {
                out.x_domain = animated_domain(&old.x_scale).or(out.x_domain);
            }
            if let (Some(a), Some(b)) = (&old.y2_scale, &new.y2_scale)
                && same(a, b)
            {
                out.y2_domain = animated_domain(a).or(out.y2_domain);
            }
            if (old.width, old.height) == (new.width, new.height) {
                out.plot = Some(old.plot);
            }
        }
        Ok(out)
    }

    /// The legend item or mark under pixel `(x, y)`: a legend entry when
    /// the point is inside its box (swatch and text, a full legend row
    /// tall, on every row of a wrapped legend), else the mark
    /// [`hit_test`](Self::hit_test) finds. `None` also when the chart
    /// cannot be laid out.
    #[must_use]
    pub fn hit_target(&self, x: f32, y: f32) -> Option<HitTarget> {
        self.layout().ok()?.hit_target(x, y)
    }

    /// The mark under or nearest to pixel `(x, y)`, within the theme's
    /// hit radius. `None` also when the chart cannot be laid out.
    #[must_use]
    pub fn hit_test(&self, x: f32, y: f32) -> Option<HitResult> {
        self.layout().ok()?.hit_test(x, y)
    }

    /// Describes the mark `hit` refers to: its series' name, its category
    /// (or pie slice, or radar / polar area spoke) name and its value.
    ///
    /// `hit` is resolved against this chart's current layout by series and
    /// point index, so it may come from [`hit_test`](Self::hit_test), a
    /// [`Tooltip`] or an earlier frame:
    /// indices are in the caller's data, so hidden pie slices before a
    /// slice do not shift it. `None` when the mark is not a visible,
    /// hittable mark here (a hidden series or slice, an
    /// [unlabeled slice](Series::unlabeled_slices), an index past the
    /// data) or when the chart cannot be laid out. The lookup is linear in
    /// the drawn marks.
    ///
    /// ```
    /// use chart_flat::{Chart, Series};
    ///
    /// let chart = Chart::new(320, 200)
    ///     .categories(["Mon", "Tue", "Wed"])
    ///     .series(Series::bar("visits", vec![3.0, 5.0, 4.0]));
    /// let bar = chart.layout()?.series[0].bars[1];
    /// let hit = chart.hit_test((bar.x0 + bar.x1) / 2.0, bar.y0 + 2.0).unwrap();
    /// let info = chart.describe(&hit).unwrap();
    /// assert_eq!((info.series_name, info.label, info.value), ("visits", Some("Tue"), 5.0));
    /// # Ok::<(), chart_flat::ChartError>(())
    /// ```
    #[must_use]
    pub fn describe(&self, hit: &HitResult) -> Option<HitInfo<'_>> {
        let layout = self.layout().ok()?;
        let item = layout
            .hit
            .items()
            .find(|i| (i.series, i.index) == (hit.series, hit.index))?;
        let series = self.series.get(item.series)?;
        let category = |slot: f64| {
            (slot >= 0.0 && slot < self.categories.len() as f64)
                .then(|| self.categories.get(slot.floor() as usize))
                .flatten()
                .map(String::as_str)
        };
        let label = match series.mark() {
            Mark::Scatter | Mark::Bubble => None,
            // Slices and spokes are named by their index in the data.
            Mark::Pie | Mark::PolarArea | Mark::Radar => category(item.index as f64),
            _ if layout.x_scale.kind() == ScaleKind::Categorical => category(item.x),
            _ => None,
        };
        Some(HitInfo {
            series_name: series.name(),
            label,
            value: item.y,
        })
    }

    /// Writes the chart into `scene`, replacing its contents and reusing
    /// its memory (the per-frame path for GPU and GUI hosts).
    ///
    /// # Errors
    ///
    /// As for [`layout`](Self::layout), plus [`ChartError::Render`] when the
    /// scene's own limits are exceeded.
    pub fn render_into(&self, scene: &mut VectorScene) -> Result<(), ChartError> {
        let layout = self.layout()?;
        let tip = self.pointer_tooltip(&layout);
        let hover = self.pointer_hover(&layout);
        let overlay = scene::Overlay {
            tooltip: tip.as_ref(),
            hover: &hover,
            focus: self.focus_ring(&layout),
        };
        scene::emit(&layout, scene, self.outliner_ref(), self.cancel.as_deref(), overlay)
    }

    /// Writes the chart drawn with `state` (an animation frame) into `scene`,
    /// with the state's [`hover`](ChartState::hover) emphasis. With a
    /// [`tooltip_at`](Self::tooltip_at) pointer the card follows the frame's
    /// most strongly hovered mark and fades with it (the pointer's mark
    /// when the state has no hover).
    ///
    /// # Errors
    ///
    /// As for [`render_into`](Self::render_into).
    pub fn render_state_into(&self, state: &ChartState, scene: &mut VectorScene) -> Result<(), ChartError> {
        let layout = self.layout_with_state(state)?;
        let tip = self.frame_tooltip(&layout, state);
        let overlay = scene::Overlay {
            tooltip: tip.as_ref(),
            hover: &state.hover,
            focus: self.focus_ring(&layout),
        };
        scene::emit(&layout, scene, self.outliner_ref(), self.cancel.as_deref(), overlay)
    }

    /// Writes the part of the frame drawn with `state` that does not depend
    /// on hover into `scene`: [`render_state_into`](Self::render_state_into)
    /// with no hover emphasis, focus ring or tooltip. A host that redraws
    /// on every pointer move can rasterize it once, keep it while the
    /// chart and the state's data, domains and visibility stay the same,
    /// and draw only [`render_overlay_into`](Self::render_overlay_into)'s
    /// overlay over it.
    ///
    /// ```
    /// use chart_flat::{Chart, Series};
    /// use chart_flat::svg_flat::{Pixmap, RasterOptions, Rasterizer, VectorScene};
    ///
    /// let chart = Chart::new(320, 200)
    ///     .categories(["a", "b", "c"])
    ///     .series(Series::bar("x", vec![3.0, 5.0, 4.0]));
    /// let state = chart.state()?;
    /// let (mut scene, mut raster) = (VectorScene::new(0, 0, Vec::new()), Rasterizer::new());
    /// let mut base = Pixmap::empty();
    /// chart.render_base_into(&state, &mut scene)?;
    /// raster.render_into(&scene, &mut base, &RasterOptions::default())?;
    ///
    /// // On a pointer move: only the overlay, over the cached base.
    /// let bar = chart.layout()?.series[0].bars[1];
    /// let hovered = chart.clone().hover_at(Some(((bar.x0 + bar.x1) / 2.0, bar.y0 + 2.0)));
    /// let state = hovered.state()?;
    /// let mut overlay = Pixmap::empty();
    /// hovered.render_overlay_into(&state, &mut scene)?;
    /// raster.render_into(&scene, &mut overlay, &RasterOptions::default())?;
    /// let dirty = hovered.overlay_bounds(&state)?.unwrap();
    /// assert!(dirty.width() < 320.0 && dirty.height() < 200.0);
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    ///
    /// # Errors
    ///
    /// As for [`render_into`](Self::render_into).
    pub fn render_base_into(&self, state: &ChartState, scene: &mut VectorScene) -> Result<(), ChartError> {
        let layout = self.layout_with_state(state)?;
        scene::emit(
            &layout,
            scene,
            self.outliner_ref(),
            self.cancel.as_deref(),
            scene::Overlay::default(),
        )
    }

    /// Writes only what hover adds to the frame drawn with `state` into
    /// `scene`, to draw over [`render_base_into`](Self::render_base_into)'s
    /// base: the marks emphasized in place (a lighter bar, a grown pie or
    /// polar area slice) redrawn with everything under and over them,
    /// clipped to pixel-aligned rectangles around them, then the
    /// crosshair, the halos of hovered points, the focus ring and the
    /// tooltip. The rest of the scene is transparent; it paints only
    /// inside [`overlay_bounds`](Self::overlay_bounds).
    ///
    /// Composited over the base (source-over), the overlay gives
    /// [`render_state_into`](Self::render_state_into)'s frame, up to
    /// rounding, when the theme's background is opaque. With a
    /// translucent or no background (a sparkline) the redrawn marks are
    /// blended over their base copy and look stronger: draw such charts
    /// whole.
    ///
    /// # Errors
    ///
    /// As for [`render_into`](Self::render_into).
    pub fn render_overlay_into(&self, state: &ChartState, scene: &mut VectorScene) -> Result<(), ChartError> {
        self.overlay_into(state, scene).map(|_| ())
    }

    /// The pixels [`render_overlay_into`](Self::render_overlay_into)'s
    /// overlay for `state` can paint: a rectangle with whole-pixel edges
    /// inside the canvas, grown by a pixel for anti-aliasing; `None` when
    /// the overlay paints nothing (nothing hovered, focused or showing a
    /// tooltip). To redraw a frame, repaint the union of this frame's and
    /// the previous frame's bounds. Costs one overlay emission, into a
    /// scene limited to [`ChartLimits::max_scene_commands`].
    ///
    /// # Errors
    ///
    /// As for [`render_into`](Self::render_into).
    pub fn overlay_bounds(&self, state: &ChartState) -> Result<Option<Rect>, ChartError> {
        let limits = RenderLimits::default().max_scene_commands(self.limits.max_scene_commands);
        let mut scene = VectorScene::new(self.width, self.height, Vec::new()).with_limits(limits);
        self.overlay_into(state, &mut scene)
    }

    /// Emits the overlay for `state` into `scene` and returns its bounds.
    fn overlay_into(&self, state: &ChartState, scene: &mut VectorScene) -> Result<Option<Rect>, ChartError> {
        let layout = self.layout_with_state(state)?;
        let tip = self.frame_tooltip(&layout, state);
        let overlay = scene::Overlay {
            tooltip: tip.as_ref(),
            hover: &state.hover,
            focus: self.focus_ring(&layout),
        };
        scene::emit_overlay(&layout, scene, self.outliner_ref(), self.cancel.as_deref(), overlay)
    }

    /// The tooltip of an animation frame drawn with `state` over its
    /// `layout`, when a mark is focused or a tooltip pointer is set.
    fn frame_tooltip(&self, layout: &ChartLayout, state: &ChartState) -> Option<Tooltip> {
        let focus = self.focus_hit(layout);
        if focus.is_none() && self.tooltip_at.is_none() {
            return None;
        }
        let fallback = focus.or_else(|| self.tooltip_at.and_then(|at| layout.hit_test(at.0, at.1)));
        tooltip::frame_tooltip(self, layout, fallback, &state.hover)
    }

    /// A new scene holding the chart, limited to
    /// [`ChartLimits::max_scene_commands`].
    ///
    /// # Errors
    ///
    /// As for [`render_into`](Self::render_into).
    pub fn to_scene(&self) -> Result<VectorScene, ChartError> {
        let limits = RenderLimits::default().max_scene_commands(self.limits.max_scene_commands);
        let mut scene = VectorScene::new(self.width, self.height, Vec::new()).with_limits(limits);
        self.render_into(&mut scene)?;
        Ok(scene)
    }

    /// Renders the chart into `target` with a reusable `rasterizer`.
    ///
    /// # Errors
    ///
    /// As for [`render_into`](Self::render_into), plus rasterizer errors.
    pub fn render_pixmap_into(
        &self,
        scene: &mut VectorScene,
        rasterizer: &mut Rasterizer,
        target: &mut Pixmap,
    ) -> Result<(), ChartError> {
        self.render_into(scene)?;
        let opts = RasterOptions::default()
            .limits(scene.limits())
            .cancel(self.cancel.as_deref());
        rasterizer.render_into(scene, target, &opts)?;
        Ok(())
    }

    /// Renders the frame drawn with `state` into `target` at a HiDPI
    /// `scale`: the chart is laid out at its logical size (so hit testing,
    /// pointer coordinates and theme sizes stay in logical pixels), its
    /// scene is drawn as by [`render_state_into`](Self::render_state_into)
    /// and rasterized with [`RasterOptions::scale`] into a
    /// `ceil(width × scale) × ceil(height × scale)` pixmap.
    ///
    /// Builds its scene (limited to [`ChartLimits::max_scene_commands`])
    /// and rasterizer on each call; a host drawing every frame can keep
    /// both and pass `RasterOptions::default().scale(scale)` to
    /// [`Rasterizer::render_into`] itself.
    ///
    /// ```
    /// use chart_flat::{Chart, Series};
    /// use chart_flat::svg_flat::Pixmap;
    ///
    /// let chart = Chart::new(320, 200).series(Series::line("l", vec![1.0, 3.0, 2.0]));
    /// let mut target = Pixmap::empty();
    /// chart.render_pixmap_scaled_into(&chart.state()?, 1.5, &mut target)?;
    /// assert_eq!((target.width(), target.height()), (480, 300));
    /// // Hit testing stays logical.
    /// assert!(chart.hit_test(0.0, 0.0).is_none());
    /// # Ok::<(), chart_flat::ChartError>(())
    /// ```
    ///
    /// # Errors
    ///
    /// As for [`render_state_into`](Self::render_state_into), plus
    /// [`ChartError::Render`] with [`SvgError::InvalidScale`] when `scale`
    /// is not finite and positive and with [`SvgError::InvalidSize`] when
    /// the scaled pixmap would exceed svg-flat's pixel limit.
    pub fn render_pixmap_scaled_into(
        &self,
        state: &ChartState,
        scale: f32,
        target: &mut Pixmap,
    ) -> Result<(), ChartError> {
        // Checked before any work, so a hostile scale costs nothing.
        if !(scale.is_finite() && scale > 0.0) {
            return Err(SvgError::InvalidScale.into());
        }
        let limits = RenderLimits::default().max_scene_commands(self.limits.max_scene_commands);
        let mut scene = VectorScene::new(self.width, self.height, Vec::new()).with_limits(limits);
        self.render_state_into(state, &mut scene)?;
        let opts = RasterOptions::default()
            .limits(scene.limits())
            .cancel(self.cancel.as_deref())
            .scale(scale);
        Rasterizer::new().render_into(&scene, target, &opts)?;
        Ok(())
    }

    /// Renders the chart to a straight-alpha RGBA8 pixmap.
    ///
    /// # Errors
    ///
    /// As for [`render_pixmap_into`](Self::render_pixmap_into).
    pub fn render_pixmap(&self) -> Result<Pixmap, ChartError> {
        let mut scene = self.to_scene()?;
        let mut target = Pixmap::empty();
        let mut rasterizer = Rasterizer::new();
        let opts = RasterOptions::default()
            .limits(scene.limits())
            .cancel(self.cancel.as_deref());
        rasterizer.render_into(&scene, &mut target, &opts)?;
        scene.clear();
        Ok(target)
    }

    /// Renders the chart to PNG bytes ([`Pixmap::encode_png`]).
    ///
    /// # Errors
    ///
    /// As for [`render_pixmap`](Self::render_pixmap).
    pub fn to_png(&self) -> Result<Vec<u8>, ChartError> {
        Ok(self.render_pixmap()?.encode_png())
    }

    /// Serializes the chart's scene as an SVG document.
    ///
    /// # Errors
    ///
    /// As for [`to_scene`](Self::to_scene), plus
    /// [`ChartError::LimitExceeded`] past [`ChartLimits::max_svg_bytes`].
    pub fn to_svg(&self) -> Result<String, ChartError> {
        scene::to_svg(&self.to_scene()?, self.limits.max_svg_bytes)
    }

    /// The outliner as a plain trait object.
    pub(crate) fn outliner_ref(&self) -> Option<&dyn GlyphOutliner> {
        fn upcast(o: &(dyn GlyphOutliner + Send + Sync)) -> &dyn GlyphOutliner {
            o
        }
        self.outliner.as_deref().map(upcast)
    }
}

/// The marks and drawn points of `chart`'s series, for the morph
/// alignment; hidden pie slices count as 0 (copied only when there are
/// any).
fn series_view<'a>(
    chart: &Chart,
    clean: &'a [data::CleanSeries],
) -> Vec<(Mark, std::borrow::Cow<'a, [data::DataPoint]>)> {
    chart
        .series
        .iter()
        .zip(clean)
        .map(|(s, c)| {
            let points = if matches!(s.mark(), Mark::Pie | Mark::PolarArea)
                && c.points.iter().any(|p| chart.is_slice_hidden(p.index))
            {
                std::borrow::Cow::Owned(
                    c.points
                        .iter()
                        .map(|p| data::DataPoint {
                            y: if chart.is_slice_hidden(p.index) { 0.0 } else { p.y },
                            ..*p
                        })
                        .collect(),
                )
            } else {
                std::borrow::Cow::Borrowed(c.points.as_slice())
            };
            (s.mark(), points)
        })
        .collect()
}

/// Borrowed morph views of [`series_view`]'s output.
fn views<'a>(v: &'a [(Mark, std::borrow::Cow<'_, [data::DataPoint]>)]) -> Vec<anim::SeriesData<'a>> {
    v.iter()
        .map(|(mark, points)| anim::SeriesData { mark: *mark, points })
        .collect()
}

/// The domain a [`ChartState`] carries for `scale`: linear, log and time
/// scales only (a categorical domain is not interpolated).
fn animated_domain(scale: &scale::Scale) -> Option<(f64, f64)> {
    (scale.kind() != ScaleKind::Categorical).then(|| scale.domain())
}

/// At most `max` indices of `indices` below `max`, sorted and deduplicated.
fn bounded_set(indices: &[usize], max: usize) -> Vec<usize> {
    let mut set: Vec<usize> = indices.iter().copied().filter(|&i| i < max).take(max).collect();
    set.sort_unstable();
    set.dedup();
    set
}
