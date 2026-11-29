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
//! stacked bars, scatter, bubble, pie and donut ([`Series::pie`],
//! [`Series::donut`]), and chrome-free sparklines ([`Chart::sparkline`]).
//!
//! Every chart type animates (see [`anim`]): entries from
//! [`Chart::entry_state`] (rise, marker growth, pie sweep, plus a
//! left-to-right reveal with [`ChartState::with_reveal`]) and data updates
//! from [`Chart::transition_from`], drawn per frame with
//! [`Chart::render_state_into`].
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
pub mod hit;
pub mod layout;
mod num;
pub mod polar;
pub mod scale;
pub mod scene;
pub mod theme;

use std::fmt;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, OnceLock};

pub use svg_flat;
use svg_flat::{GlyphOutliner, Pixmap, RasterOptions, Rasterizer, RenderLimits, SvgDocument, SvgError, VectorScene};

pub use anim::{AnimationState, ChartState, Easing};
pub use data::{Mark, Series};
pub use hit::HitResult;
pub use layout::ChartLayout;
pub use scale::{Axis, ScaleKind};
pub use theme::Theme;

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

/// When the legend is shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum LegendMode {
    /// Shown when there are two or more series.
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
    pub(crate) theme: Theme,
    pub(crate) limits: ChartLimits,
    pub(crate) stacked: bool,
    pub(crate) legend: LegendMode,
    pub(crate) annotations: Vec<Annotation>,
    pub(crate) outliner: Option<SharedOutliner>,
    pub(crate) cancel: Option<Arc<AtomicBool>>,
    pub(crate) sparkline: bool,
    pub(crate) highlights: Highlights,
    pub(crate) direct_labels: bool,
    cache: OnceLock<Result<Arc<ChartLayout>, ChartError>>,
    clean: OnceLock<Result<Arc<[data::CleanSeries]>, ChartError>>,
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
            .field("limits", &self.limits)
            .field("glyph_outliner", &self.outliner.is_some())
            .finish_non_exhaustive()
    }
}

impl Chart {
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
            theme: Theme::light(),
            limits: ChartLimits::default(),
            stacked: false,
            legend: LegendMode::Auto,
            annotations: Vec::new(),
            outliner: None,
            cancel: None,
            sparkline: false,
            highlights: Highlights::NONE,
            direct_labels: true,
            cache: OnceLock::new(),
            clean: OnceLock::new(),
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

    /// Resets the cached layout and sanitized data (called by every
    /// builder method).
    fn touch(mut self) -> Self {
        self.cache = OnceLock::new();
        self.clean = OnceLock::new();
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
            .get_or_init(|| layout::compute(self, &self.clean_series()?, None).map(Arc::new))
            .clone()
    }

    /// The layout drawn with `state` values instead of the data (not cached).
    ///
    /// # Errors
    ///
    /// As for [`layout`](Self::layout).
    pub fn layout_with_state(&self, state: &ChartState) -> Result<ChartLayout, ChartError> {
        layout::compute(self, &self.clean_series()?, Some(state))
    }

    /// A snapshot of the drawn chart, the target of a transition: every
    /// drawn point's y and x values, marker scale 1 for scatter and bubble
    /// points, full opacity, fully revealed.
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
        let mut state = ChartState::default();
        for (s, c) in self.series.iter().zip(clean.iter()) {
            state.values.push(c.points.iter().map(|p| p.y).collect());
            state.xs.push(c.points.iter().map(|p| p.x).collect());
            let markers = matches!(s.mark(), Mark::Scatter | Mark::Bubble);
            state
                .marker_scale
                .push(if markers { vec![1.0; c.points.len()] } else { Vec::new() });
            state.opacity.push(1.0);
        }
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
                Mark::Pie => values.iter_mut().for_each(|v| *v = 0.0),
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
    ///
    /// The scales are this chart's; gaps are this chart's from the first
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
        Ok(anim::morph_source(&pv, &nv, &entry))
    }

    /// The mark under or nearest to pixel `(x, y)`, within the theme's
    /// hit radius. `None` also when the chart cannot be laid out.
    #[must_use]
    pub fn hit_test(&self, x: f32, y: f32) -> Option<HitResult> {
        self.layout().ok()?.hit_test(x, y)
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
        scene::emit(&layout, scene, self.outliner_ref(), self.cancel.as_deref())
    }

    /// Writes the chart drawn with `state` (an animation frame) into `scene`.
    ///
    /// # Errors
    ///
    /// As for [`render_into`](Self::render_into).
    pub fn render_state_into(&self, state: &ChartState, scene: &mut VectorScene) -> Result<(), ChartError> {
        let layout = self.layout_with_state(state)?;
        scene::emit(&layout, scene, self.outliner_ref(), self.cancel.as_deref())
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

/// The marks and drawn points of `chart`'s series, for the morph alignment.
fn series_view<'a>(chart: &Chart, clean: &'a [data::CleanSeries]) -> Vec<anim::SeriesData<'a>> {
    chart
        .series
        .iter()
        .zip(clean)
        .map(|(s, c)| anim::SeriesData {
            mark: s.mark(),
            points: &c.points,
        })
        .collect()
}
