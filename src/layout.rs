//! Stage 3: layout and collision solving.
//!
//! The layout pass turns a [`Chart`] into a [`ChartLayout`]: the plot
//! rectangle, scales, gridlines, every placed label, the legend, the pixel
//! geometry of every mark and the hit-test index. Invariants:
//!
//! * **Text is measured, not guessed, when a font is available.** With a
//!   host [`GlyphOutliner`], label widths are the ink bounds of the label
//!   laid out by svg-flat ([`TextRequest::layout`], the same layout as a
//!   `<text>` element, with no document built or parsed). Without one, a
//!   fixed per-character estimate ([`estimate_width`]) is used; it is
//!   deterministic, so layouts are identical on every host.
//! * **Line height is font-independent.** Label heights are
//!   `1.2 × font size` whatever the font, so margins depend only on widths.
//! * **Margins come from content.** The left margin fits the widest y tick
//!   label (and the y title), the bottom margin fits the x labels at their
//!   chosen rotation (and the x title), the top margin fits the title and
//!   legend. The layout is a single deterministic pass: y tick values
//!   depend only on the domain, so they are known before the plot height.
//! * **X labels never overlap.** Labels stay horizontal when the widest
//!   one keeps [`MIN_X_LABEL_CLEARANCE`] (16 px) to its neighbours and
//!   fills at most [`MAX_X_LABEL_FILL`] (72%) of the tick spacing, so
//!   dense dates tilt instead of crowding. Otherwise they
//!   rotate 45° when that separates them (rotated labels are parallel, so
//!   they are apart when `spacing × sin 45° ≥ line height + gap`).
//!   Otherwise every k-th label is kept, horizontal, k from
//!   [`THIN_STEPS`] (or larger when even every 24th label is too dense). Rotated labels too long for [`MAX_X_LABEL_SHARE`] of the
//!   canvas height are shortened with an ellipsis.
//! * **Direct labels.** A chart with one to [`MAX_DIRECT_LABELS`] line or
//!   area series labels each line's last value next to an end dot; a
//!   grouped bar chart labels the tallest bar at its tip
//!   ([`Chart::direct_labels`]).
//! * **Bounded.** Measurements are capped by the tick, series and
//!   annotation limits; each label is truncated to
//!   [`ChartLimits::max_label_chars`]; the stride search runs at most once
//!   per tick.
//! * **Gaps split lines.** A line or area series is split into runs at
//!   every missing value ([`SeriesGeometry::breaks`]), and at points a log
//!   scale cannot show, unless the series spans gaps.
//! * **Sparklines are chrome-free.** In [`Chart::sparkline`] mode no
//!   labels, gridlines or legend are placed, and the plot fills the canvas
//!   minus room for the highlight dots.
//! * **Pies are polar.** A chart with a pie series is laid out by the
//!   polar layout: see [`PieGeometry`].
//! * **Y labels never overlap.** On a plot too short for every y tick
//!   label, only every k-th label is kept (counted from zero), so labels
//!   are at least a line height plus [`MIN_Y_LABEL_GAP`] apart; their
//!   gridlines stay.
//! * **Short plots stay readable.** On a plot side under [`SHORT_PLOT`],
//!   the largest bubble is at most [`MAX_BUBBLE_SHARE`] of it (and its
//!   whole room at most a quarter), so its room never inflates the domain.
//! * **Bubbles fit.** Linear and time domains that the caller did not fix
//!   are widened so the largest bubble, its full border and
//!   [`BUBBLE_EDGE_GAP`] fit inside the plot on all four sides. At an end
//!   the caller fixed, the plot keeps that range exactly (the zero line at
//!   its edge) and [`ChartLayout::mark_area`], the marks' clip, reaches
//!   past it by as much, so a bubble at `(0, 100)` on a `0..=100` axis is
//!   drawn whole, under the tick labels and legend.
//! * **Hidden series keep their place.** A series hidden with
//!   [`Chart::hidden_series`] keeps its color and legend entry (muted,
//!   struck through, still a click target) but takes no part in the axis
//!   domains, bar groups, stacks, direct labels, highlights, marks or hit
//!   index; its geometry is empty, so [`ChartLayout::series`] stays in
//!   series order. While a [`ChartState::visibility`] animates it, it fades,
//!   its bars take a proportional slot and its stacked segments shrink.
//! * **Frames follow the state's frame.** An animation frame draws on the
//!   state's domains and plot rectangle when it carries valid ones (a
//!   transition between two charts); margins and tick values stay the
//!   target's, and ticks moved off the plot are left out.
//! * **Geometry is finite.** Every coordinate goes through the scales,
//!   which pin positions inside `±1e6` pixels.
//!
//! [`ChartLimits::max_label_chars`]: crate::ChartLimits::max_label_chars

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use svg_flat::{Color, GlyphOutliner, Point, Rect, SvgDocument, TextAnchor, TextRequest};

use crate::anim::{ChartState, MAX_MARKER_SCALE};
use crate::data::{self, AxisId, BarLabelMode, CleanSeries, Mark, SanitizeReport, Series};
use crate::hit::{HitIndex, HitItem, HitResult, HitShape, HitTarget};
use crate::num::{clamp_f32, clamp_f64};
use crate::scale::{Axis, AxisPosition, NumberFormat, Scale, ScaleKind, Tick, nice_domain};
use crate::theme::Theme;
use crate::{Chart, ChartError, Highlights, LegendMode};

/// Ratio of line height to font size.
pub const LINE_HEIGHT: f32 = 1.2;

/// Ratio of ascent to font size used to place baselines.
pub const ASCENT: f32 = 0.8;

/// Largest share of the canvas height the x labels may take.
pub const MAX_X_LABEL_SHARE: f32 = 0.35;

/// Maximum rows of legend entries; entries beyond them are not shown.
pub const MAX_LEGEND_ROWS: usize = 3;

/// Side of a legend swatch or icon, in pixels.
pub const SWATCH: f32 = 10.0;

/// Gap between a legend swatch and its text, in pixels.
pub const LEGEND_SWATCH_GAP: f32 = 6.0;

/// Gap between legend items, in pixels.
pub const LEGEND_ITEM_GAP: f32 = 16.0;

/// Strides tried, in order, when x labels must be thinned.
pub const THIN_STEPS: [usize; 8] = [1, 2, 3, 4, 6, 8, 12, 24];

/// Most line or area series that get a direct end-value label.
pub const MAX_DIRECT_LABELS: usize = 4;

/// Scatter series with more points than this draw their surface rings in
/// one batch under all points instead of one ring per point.
pub const MAX_RINGED_MARKERS: usize = 1024;

/// Opacity of a hidden series' legend entry (swatch, text and strike
/// line), relative to a shown one.
pub const HIDDEN_LEGEND_OPACITY: f32 = 0.45;

/// Gap between an end dot and its value label, in pixels.
const END_LABEL_GAP: f32 = 6.0;

/// Scatter series with more points than this draw circles instead of
/// their icon (each icon is a document build per frame).
pub const MAX_ICON_MARKERS: usize = 256;

/// Text anchor of a label.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Anchor {
    /// The label starts at its position.
    Start,
    /// The label is centered on its position.
    Middle,
    /// The label ends at its position.
    End,
}

impl Anchor {
    /// The SVG `text-anchor` keyword.
    #[must_use]
    pub fn keyword(self) -> &'static str {
        match self {
            Anchor::Start => "start",
            Anchor::Middle => "middle",
            Anchor::End => "end",
        }
    }
}

/// A label placed by the layout.
#[derive(Clone, Debug, PartialEq)]
pub struct PlacedLabel {
    /// Text (already truncated).
    pub text: String,
    /// Anchor point x (on the baseline).
    pub x: f32,
    /// Anchor point y (the baseline).
    pub y: f32,
    /// Font size in pixels.
    pub size: f32,
    /// Font weight (100..=900).
    pub weight: u16,
    /// Rotation in degrees around the anchor (negative is counter-clockwise).
    pub rotation: f32,
    /// Text anchor.
    pub anchor: Anchor,
    /// Fill color.
    pub color: Color,
    /// Measured width in pixels.
    pub width: f32,
    /// Axis-aligned bounds of the (rotated) label box.
    pub bounds: Rect,
}

/// The shape of a legend swatch, from the series' mark.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum SwatchShape {
    /// A rounded square (bars and pie slices).
    Square,
    /// A short line (line and area series).
    Line,
    /// A dot (scatter and bubble series).
    Dot,
}

impl SwatchShape {
    /// The swatch shape for `mark`.
    #[must_use]
    pub fn for_mark(mark: Mark) -> Self {
        match mark {
            Mark::Line | Mark::Area => SwatchShape::Line,
            Mark::Scatter | Mark::Bubble => SwatchShape::Dot,
            Mark::Bar | Mark::Pie | Mark::PolarArea => SwatchShape::Square,
            Mark::Radar => SwatchShape::Line,
        }
    }
}

/// A legend entry.
#[derive(Clone, Debug)]
pub struct LegendEntry {
    /// Series index.
    pub series: usize,
    /// For a pie, the slice's index in the caller's values.
    pub slice: Option<usize>,
    /// Swatch (or icon) box.
    pub swatch: Rect,
    /// Shape drawn in the swatch box.
    pub shape: SwatchShape,
    /// Swatch color.
    pub color: Color,
    /// Icon drawn instead of the swatch.
    pub icon: Option<Arc<SvgDocument>>,
    /// Index of the entry's label in [`ChartLayout::labels`].
    pub label: usize,
    /// `true` when the series (or pie slice) is hidden: the entry is drawn
    /// muted with its text struck through.
    pub hidden: bool,
    /// The entry's clickable box: swatch and text, one legend row tall
    /// (see [`ChartLayout::hit_target`]).
    pub bounds: Rect,
}

/// Pixel geometry of one series.
#[derive(Clone, Debug)]
pub struct SeriesGeometry {
    /// Series index.
    pub series: usize,
    /// Mark.
    pub mark: Mark,
    /// Color (palette entry or override).
    pub color: Color,
    /// Opacity from the drawn state (`0..=1`).
    pub opacity: f32,
    /// Point positions (line, area, scatter and bubble).
    pub points: Vec<Point>,
    /// The drawn value of each point, or of each bar.
    pub values: Vec<f64>,
    /// Indices into [`points`](Self::points) where a new run of a line or
    /// area starts (sorted, never 0); see [`segments`](Self::segments).
    pub breaks: Vec<usize>,
    /// Marker radii in pixels, one per point (scatter and bubble series),
    /// with the drawn state's marker scale applied; 0 for a marker that is
    /// not drawn.
    pub radii: Vec<f32>,
    /// Bar rectangles.
    pub bars: Vec<Rect>,
    /// `true` for bars that extend below the baseline (rounded at the bottom).
    pub bar_negative: Vec<bool>,
    /// `true` for bars whose data end is rounded: every grouped bar, and
    /// only the outer segment of each stack.
    pub bar_round: Vec<bool>,
    /// Baseline y in pixels (area fill and bars start here).
    pub baseline: f32,
    /// Icon drawn at each point (scatter series with few enough points).
    pub icon: Option<Arc<SvgDocument>>,
    /// The drawn interval of each point (line, area, scatter) or bar, from
    /// its low end to its high end in pixels, aligned with
    /// [`points`](Self::points) or [`bars`](Self::bars); `None` where the
    /// point has none. Empty for a series without intervals.
    pub intervals: Vec<Option<(Point, Point)>>,
    /// How the intervals are drawn.
    pub interval_style: crate::IntervalStyle,
}

impl SeriesGeometry {
    /// The contiguous runs of [`points`](Self::points), split at
    /// [`breaks`](Self::breaks). A series without breaks is one run.
    ///
    /// ```
    /// use chart_flat::{Chart, Series};
    ///
    /// let chart = Chart::new(300, 200).series(Series::line("a", vec![1.0, 2.0, f64::NAN, 3.0]));
    /// let layout = chart.layout()?;
    /// let runs: Vec<usize> = layout.series[0].segments().map(<[_]>::len).collect();
    /// assert_eq!(runs, vec![2, 1]);
    /// # Ok::<(), chart_flat::ChartError>(())
    /// ```
    pub fn segments(&self) -> impl Iterator<Item = &[Point]> + '_ {
        let n = self.points.len();
        let starts = std::iter::once(0).chain(self.breaks.iter().copied().filter(move |&b| b > 0 && b < n));
        let ends = self
            .breaks
            .iter()
            .copied()
            .filter(move |&b| b > 0 && b < n)
            .chain(std::iter::once(n));
        starts
            .zip(ends)
            .filter_map(|(a, b)| self.points.get(a..b))
            .filter(|run| !run.is_empty())
    }
}

/// Which point a highlight dot marks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum HighlightKind {
    /// The lowest value.
    Min,
    /// The highest value.
    Max,
    /// The last point.
    Last,
}

/// A highlight dot (see [`Highlights`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HighlightDot {
    /// Series index.
    pub series: usize,
    /// What the dot marks.
    pub kind: HighlightKind,
    /// Center in pixels.
    pub center: Point,
    /// Radius in pixels.
    pub radius: f32,
    /// Width of the surface-colored ring around it, in pixels.
    pub ring: f32,
    /// Fill color.
    pub color: Color,
}

/// A pie or donut slice.
#[derive(Clone, Debug, PartialEq)]
pub struct SliceGeometry {
    /// Index of the value in the caller's vector.
    pub index: usize,
    /// The data value.
    pub value: f64,
    /// Share of the total (`0..=1`), from the data.
    pub fraction: f64,
    /// Start angle in radians, clockwise from 3 o'clock (12 o'clock is
    /// `-π/2`), before the pad gap is cut out.
    pub start: f32,
    /// End angle in radians (`start <= end`).
    pub end: f32,
    /// Fill color.
    pub color: Color,
    /// Index of the slice's percentage label inside the slice in
    /// [`ChartLayout::labels`].
    pub label: Option<usize>,
    /// Index of the slice's label outside the pie (its category, with the
    /// percentage when that did not fit inside).
    pub outside_label: Option<usize>,
    /// Leader line (slice edge, elbow, label end) for a label placed
    /// outside the pie.
    pub leader: Option<[Point; 3]>,
}

/// The polar layout of a pie or donut chart.
#[derive(Clone, Debug, PartialEq)]
pub struct PieGeometry {
    /// Index of the pie series.
    pub series: usize,
    /// Center in pixels.
    pub center: Point,
    /// Outer radius in pixels.
    pub outer: f32,
    /// Inner radius in pixels (0 for a pie).
    pub inner: f32,
    /// Half the width of the gap between slices, in pixels.
    pub pad: f32,
    /// Requested corner radius in pixels (reduced per slice to fit).
    pub corner_radius: f32,
    /// Opacity from the drawn state.
    pub opacity: f32,
    /// Slices in drawing order.
    pub slices: Vec<SliceGeometry>,
    /// Indices of the donut's center title and subtitle labels.
    pub center_labels: [Option<usize>; 2],
}

/// A placed annotation.
#[derive(Clone, Debug)]
pub struct AnnotationGeometry {
    /// The annotated point in pixels.
    pub anchor: Point,
    /// Icon drawn centered on the anchor.
    pub icon: Option<Arc<SvgDocument>>,
    /// Index of its label in [`ChartLayout::labels`], if any.
    pub label: Option<usize>,
}

/// A placed reference line (see [`crate::ReferenceLine`]).
#[derive(Clone, Debug, PartialEq)]
pub struct ReferenceGeometry {
    /// Start of the line, on the plot's edge.
    pub from: Point,
    /// End of the line, on the opposite edge.
    pub to: Point,
    /// Stroke color.
    pub color: Color,
    /// Stroke width in pixels.
    pub width: f32,
    /// Dash pattern (empty for solid).
    pub dash: Vec<f32>,
    /// Index of its label in [`ChartLayout::labels`], if any.
    pub label: Option<usize>,
}

/// The result of laying out a chart.
#[derive(Clone, Debug)]
pub struct ChartLayout {
    /// Canvas width in pixels.
    pub width: u32,
    /// Canvas height in pixels.
    pub height: u32,
    /// The plot area: the scales' range, where gridlines and the axis line
    /// end.
    pub plot: Rect,
    /// The rectangle marks are clipped to: the plot grown by the hover room
    /// (a point on the plot's edge keeps its marker, halo and line caps),
    /// and by the bubble room at a fixed bubble axis end (see the module
    /// docs); the plot itself for sparklines and pies.
    pub mark_area: Rect,
    /// X scale.
    pub x_scale: Scale,
    /// Y scale (the primary y axis).
    pub y_scale: Scale,
    /// The secondary y axis's scale, when a series is measured on it.
    pub y2_scale: Option<Scale>,
    /// Gridline segments, snapped to the pixel grid.
    pub grid: Vec<(Point, Point)>,
    /// The axis line: at zero when the y domain spans it, else along the
    /// bottom of the plot.
    pub baseline: (Point, Point),
    /// Every label: title, axis titles, tick labels, legend, annotations.
    pub labels: Vec<PlacedLabel>,
    /// Rotation chosen for the x tick labels, in degrees (0, -45 or -90).
    pub x_label_rotation: f32,
    /// Every `x_label_stride`-th x tick is labeled.
    pub x_label_stride: usize,
    /// Legend entries.
    pub legend: Vec<LegendEntry>,
    /// Series geometry, in series order.
    pub series: Vec<SeriesGeometry>,
    /// Annotations.
    pub annotations: Vec<AnnotationGeometry>,
    /// Reference lines, in the order they were added.
    pub references: Vec<ReferenceGeometry>,
    /// Highlight and end dots.
    pub highlights: Vec<HighlightDot>,
    /// Bubbles in drawing order, largest first (ties by series, then
    /// point): `(index into series, index into its points)`.
    pub bubble_order: Vec<(usize, usize)>,
    /// The pie or donut, for a chart with a pie series (axes, grid and the
    /// other series are then empty).
    pub pie: Option<PieGeometry>,
    /// The radial grid and polar area slices, for a radar or polar area
    /// chart (cartesian axes and grid are then empty).
    pub radial: Option<crate::radial::RadialGeometry>,
    /// `true` for a [`Chart::sparkline`] layout.
    pub sparkline: bool,
    /// `true` for a horizontal bar layout ([`Chart::horizontal`]): bars
    /// run along x from the value axis's zero, one row per category;
    /// [`y_scale`](Self::y_scale) is then the value scale mapped across
    /// the plot's width and [`x_scale`](Self::x_scale) the category scale
    /// mapped down its height.
    pub horizontal: bool,
    /// What sanitization removed from each series.
    pub reports: Vec<SanitizeReport>,
    /// The theme the layout was computed with (sanitized).
    pub theme: Theme,
    pub(crate) hit: HitIndex,
    /// For a pie: whether the legend is shown and which sides have room
    /// for outside labels, from the data (frames reuse it).
    pub(crate) pie_frame: Option<(bool, [bool; 2])>,
    /// Number of header labels (title and legend) at the start of
    /// [`labels`](Self::labels): drawn above the plot's labels.
    pub(crate) header_labels: usize,
    /// Dash patterns of runs of [`grid`](Self::grid) (one run per axis).
    pub(crate) grid_dash: Vec<(std::ops::Range<usize>, Vec<f32>)>,
    /// Tick marks and axis borders.
    pub(crate) decor: Vec<DecorStroke>,
    /// The primary and secondary y axes' number formats (for tooltips).
    pub(crate) y_formats: [NumberFormat; 2],
    /// The primary and secondary y axes' tick steps (tooltip precision).
    pub(crate) y_steps: [f64; 2],
    /// The x axis's crosshair setting ([`Axis::crosshair`](crate::Axis::crosshair)).
    pub(crate) crosshair: Option<bool>,
    /// Indices of direct data labels (end values and bar values) in
    /// [`labels`](Self::labels); a tooltip avoids covering them.
    pub data_labels: Vec<usize>,
}

impl ChartLayout {
    /// The mark under or nearest to `(x, y)` within the theme's hit radius.
    #[must_use]
    pub fn hit_test(&self, x: f32, y: f32) -> Option<HitResult> {
        self.hit.query(x, y, self.theme.hit_radius)
    }

    /// The legend entry or mark under `(x, y)` (see
    /// [`Chart::hit_target`]).
    #[must_use]
    pub fn hit_target(&self, x: f32, y: f32) -> Option<HitTarget> {
        if !(x.is_finite() && y.is_finite()) {
            return None;
        }
        let inside = |r: &Rect| x >= r.x0 && x <= r.x1 && y >= r.y0 && y <= r.y1;
        if let Some(e) = self.legend.iter().find(|e| inside(&e.bounds)) {
            return Some(HitTarget::LegendItem {
                series_index: e.series,
                slice: e.slice,
            });
        }
        self.hit_test(x, y).map(HitTarget::Mark)
    }

    /// The spatial index used by [`hit_test`](Self::hit_test).
    #[must_use]
    pub fn hit_index(&self) -> &HitIndex {
        &self.hit
    }
}

/// Estimated advance of `text` at `size` pixels, from fixed per-character
/// widths. Deterministic and font-independent.
///
/// ```
/// use chart_flat::layout::estimate_width;
///
/// assert!(estimate_width("WWW", 10.0) > estimate_width("iii", 10.0));
/// assert_eq!(estimate_width("", 10.0), 0.0);
/// ```
#[must_use]
pub fn estimate_width(text: &str, size: f32) -> f32 {
    let em: f32 = text
        .chars()
        .map(|c| match c {
            'i' | 'l' | 'j' | '.' | ',' | ':' | ';' | '\'' | '|' | '!' | ' ' => 0.28,
            'f' | 't' | 'r' | '(' | ')' | '[' | ']' | '-' => 0.36,
            '0'..='9' => 0.56,
            'm' | 'w' | 'M' | 'W' | '@' | '%' => 0.86,
            'A'..='Z' => 0.66,
            _ => 0.52,
        })
        .sum();
    em * size
}

/// Measured label widths by `(text, size bits, weight)`: shared by a
/// chart's layout, its animation frames and its tooltips, and reset by
/// every builder method (the outliner or font may have changed).
pub(crate) type WidthCache = Mutex<HashMap<(String, u32, u16), f32>>;

/// Measures label widths, through the host outliner when there is one.
pub(crate) struct TextEngine<'a> {
    outliner: Option<&'a dyn GlyphOutliner>,
    family: &'a str,
    cache: &'a WidthCache,
}

/// Most widths a chart remembers.
pub const MAX_CACHED_WIDTHS: usize = 4096;

impl<'a> TextEngine<'a> {
    pub(crate) fn new(outliner: Option<&'a dyn GlyphOutliner>, family: &'a str, cache: &'a WidthCache) -> Self {
        TextEngine {
            outliner,
            family,
            cache,
        }
    }

    /// Width of `text` at `size` and `weight`.
    pub(crate) fn width(&mut self, text: &str, size: f32, weight: u16) -> f32 {
        let Some(outliner) = self.outliner else {
            return estimate_width(text, size);
        };
        let key = (text.to_owned(), size.to_bits(), weight);
        // A poisoned lock only costs the cache, never the measurement.
        if let Some(&w) = self.cache.lock().ok().as_ref().and_then(|c| c.get(&key)) {
            return w;
        }
        let w = measure_with(outliner, self.family, text, size, weight).unwrap_or_else(|| estimate_width(text, size));
        if let Ok(mut cache) = self.cache.lock()
            && cache.len() < MAX_CACHED_WIDTHS
        {
            cache.insert(key, w);
        }
        w
    }
}

/// Ink extent (from the origin to the right edge) of `text` laid out by
/// svg-flat through `outliner`; `None` when nothing was drawn.
fn measure_with(outliner: &dyn GlyphOutliner, family: &str, text: &str, size: f32, weight: u16) -> Option<f32> {
    if text.trim().is_empty() {
        return Some(estimate_width(text, size));
    }
    let line = TextRequest::new(text, family, size)
        .weight(weight)
        .layout(outliner, TextAnchor::Start)
        .ok()?;
    let right = line.path.bounds()?.x1;
    right.is_finite().then_some(right.max(0.0))
}

impl Anchor {
    /// The matching svg-flat anchor.
    pub(crate) fn text_anchor(self) -> TextAnchor {
        match self {
            Anchor::Start => TextAnchor::Start,
            Anchor::Middle => TextAnchor::Middle,
            Anchor::End => TextAnchor::End,
        }
    }
}

/// The first `max` characters of `s`.
pub(crate) fn truncate_chars(s: &str, max: usize) -> String {
    s.chars().take(max).collect()
}

/// Lays out `chart`, drawing `state` instead of the data values when given.
/// `base` is the chart's own (static) layout, when known: an animation
/// frame reuses what does not depend on the drawn values from it.
pub(crate) fn compute(
    chart: &Chart,
    clean: &[CleanSeries],
    state: Option<&ChartState>,
    base: Option<&ChartLayout>,
) -> Result<ChartLayout, ChartError> {
    let (width, height) = (chart.width, chart.height);
    let pixels = u64::from(width) * u64::from(height);
    let max_pixels = chart.limits.max_canvas_pixels.min(svg_flat::raster::MAX_PIXELS);
    if pixels == 0 || pixels > max_pixels {
        return Err(ChartError::InvalidSize { width, height });
    }
    let limits = &chart.limits;
    if chart.series.len() > limits.max_series {
        return Err(ChartError::LimitExceeded {
            what: "series",
            limit: limits.max_series,
        });
    }
    if chart.annotations.len().saturating_add(chart.references.len()) > limits.max_annotations {
        return Err(ChartError::LimitExceeded {
            what: "annotations",
            limit: limits.max_annotations,
        });
    }
    let mut theme = chart.theme.sanitized();
    let reports = clean.iter().map(|c| c.report).collect();
    let (w, h) = (width as f32, height as f32);
    let outliner = chart.outliner_ref();
    let family = theme.font_family.clone();
    let mut text = TextEngine::new(outliner, &family, &chart.widths);
    let max_chars = limits.max_label_chars;
    let max_ticks = limits.max_ticks.max(2);
    if let Some(pie) = chart.series.iter().position(|s| s.mark() == Mark::Pie) {
        let frame = base.and_then(|b| b.pie_frame);
        return crate::polar::layout_pie(chart, pie, clean, reports, state, frame, theme, &mut text);
    }
    if chart
        .series
        .iter()
        .any(|s| matches!(s.mark(), Mark::Radar | Mark::PolarArea))
    {
        return crate::radial::layout_radial(chart, clean, reports, state, theme, &mut text);
    }
    if chart.is_horizontal() && !chart.sparkline {
        return crate::hbar::layout_horizontal(chart, clean, reports, state, theme, &mut text);
    }
    let spark = chart.sparkline;
    let colors = series_colors(chart, &theme);
    // Hidden series keep their colors and legend entries, nothing else.
    let shown: Vec<bool> = (0..chart.series.len()).map(|i| !chart.is_series_hidden(i)).collect();

    // Scales: kinds and domains (ranges are set once margins are known).
    let has_bars = chart.series.iter().any(|s| s.mark() == Mark::Bar);
    let x_kind = match chart.x_axis.scale_kind() {
        ScaleKind::Linear if has_bars => ScaleKind::Categorical,
        k => k,
    };
    let categories: Vec<String> = chart
        .categories
        .iter()
        .take(limits.max_categories)
        .map(|c| truncate_chars(c, max_chars))
        .collect();
    let x_domain = x_domain(chart, clean, &shown, x_kind, categories.len());
    let y_kind = chart.y_axis.scale_kind();

    // Title, subtitle and legend.
    let mut labels = Vec::new();
    let mut legend = Vec::new();
    let insets = if spark {
        Insets {
            top: theme.padding,
            bottom: theme.padding,
            left: theme.padding,
            right: theme.padding,
            legend_top: false,
        }
    } else {
        let items = chart
            .series
            .iter()
            .zip(&colors)
            .enumerate()
            .map(|(i, (s, &color))| LegendItem {
                series: i,
                slice: None,
                name: s.name(),
                color,
                shape: SwatchShape::for_mark(s.mark()),
                icon: s.icon_document().cloned(),
                hidden: !shown.get(i).copied().unwrap_or(true),
            })
            .collect();
        chrome(chart, &theme, &mut text, &mut labels, &mut legend, items, w, h)
    };
    let header_labels = labels.len();
    // Room for the top tick label when no legend separates it from the
    // title.
    let mut top = if !spark && !insets.legend_top && (chart.title.is_some() || chart.subtitle.is_some()) {
        insets.top + theme.label_gap
    } else {
        insets.top
    };

    // The y axes: the primary always, the secondary when a series is
    // measured on it. Each has its own series, domain, ticks and side.
    let on_axis = |i: usize, a: AxisId| chart.series.get(i).is_some_and(|s| s.y_axis_id() == a);
    let shown_on = |a: AxisId| -> Vec<bool> {
        (0..chart.series.len())
            .map(|i| shown.get(i).copied().unwrap_or(true) && on_axis(i, a))
            .collect()
    };
    let has_y2 = !spark && (0..chart.series.len()).any(|i| on_axis(i, AxisId::Secondary));
    let y1_right = chart.y_axis.axis_position() == AxisPosition::Right;
    let y2_right = !y1_right;
    let y2_kind = chart.y2_axis.scale_kind();
    let x_top = !spark && chart.x_axis.axis_position() == AxisPosition::Top;
    let gap_of = |a: &Axis| a.tick_padding_setting().unwrap_or(theme.label_gap);
    let marks_of = |a: &Axis| {
        if spark {
            0.0
        } else {
            a.tick_mark_style().map_or(0.0, |m| m.0)
        }
    };

    // Y ticks: values depend only on the domain.
    let est_plot_h = (h - top - insets.bottom - 3.0 * theme.tick_size * LINE_HEIGHT).max(1.0);
    let y_hint = clamp_f32(est_plot_h / 26.0, 2.0, chart.y_axis.tick_hint().max(2) as f32) as usize;
    let stacks = |a: AxisId| {
        (chart.stacked && has_bars).then(|| stack_extents(chart, clean, &shown_on(a), limits.max_categories))
    };
    let y1_shown = shown_on(AxisId::Primary);
    // Without a secondary axis, its reference lines go on the primary one.
    let y1_lines: &[crate::ReferenceAxis] = if has_y2 {
        &[crate::ReferenceAxis::Y]
    } else {
        &[crate::ReferenceAxis::Y, crate::ReferenceAxis::Y2]
    };
    let (y_domain, y_step_nice) = axis_domain(
        chart,
        y1_lines,
        &chart.y_axis,
        clean,
        &y1_shown,
        stacks(AxisId::Primary).as_ref(),
        y_kind,
        y_hint,
    );
    let y_tick_labels = if spark {
        Vec::new()
    } else {
        axis_ticks(
            &chart.y_axis,
            y_kind,
            y_domain,
            y_step_nice,
            y_hint,
            max_ticks,
            max_chars,
            theme.tick_size,
            &mut text,
        )
    };
    let (y2_domain, y2_step_nice, y2_tick_labels) = if has_y2 {
        let hint = clamp_f32(est_plot_h / 26.0, 2.0, chart.y2_axis.tick_hint().max(2) as f32) as usize;
        let shown2 = shown_on(AxisId::Secondary);
        let (d, step) = axis_domain(
            chart,
            &[crate::ReferenceAxis::Y2],
            &chart.y2_axis,
            clean,
            &shown2,
            stacks(AxisId::Secondary).as_ref(),
            y2_kind,
            hint,
        );
        let t = axis_ticks(
            &chart.y2_axis,
            y2_kind,
            d,
            step,
            hint,
            max_ticks,
            max_chars,
            theme.tick_size,
            &mut text,
        );
        (d, step, t)
    } else {
        ((0.0, 1.0), None, Vec::new())
    };
    let y2_step = tick_step(&y2_tick_labels, y2_domain);
    let label_w = |t: &[(f64, String, f32)]| t.iter().map(|t| t.2).fold(0.0, f32::max);
    let (y_label_w, y2_label_w) = (label_w(&y_tick_labels), label_w(&y2_tick_labels));
    let title_room = |a: &Axis| {
        if a.title_text().is_some() && !spark {
            theme.label_size * LINE_HEIGHT + theme.label_gap
        } else {
            0.0
        }
    };
    let axis_room = |a: &Axis, lw: f32| title_room(a) + lw + gap_of(a) + marks_of(a);
    let y1_room = if spark {
        0.0
    } else {
        axis_room(&chart.y_axis, y_label_w)
    };
    let y2_room = if has_y2 {
        axis_room(&chart.y2_axis, y2_label_w)
    } else {
        0.0
    };
    let (left_axes, right_axes) = match (y1_right, has_y2) {
        (false, true) => (y1_room, y2_room),
        (true, true) => (y2_room, y1_room),
        (false, false) => (y1_room, 0.0),
        (true, false) => (0.0, y1_room),
    };
    let mut left = insets.left + left_axes;
    let x_title_h = title_room(&chart.x_axis);
    let x_gap = gap_of(&chart.x_axis);
    let x_marks = marks_of(&chart.x_axis);

    // Time series: points spaced evenly in time order (ranks), labelled
    // with their times.
    let ps = chart.x_axis.time_unit_setting().per_second();
    let ranks: Option<Vec<f64>> = (chart.x_axis.is_timeseries() && x_kind == ScaleKind::Time).then(|| {
        let mut t: Vec<f64> = clean
            .iter()
            .zip(&shown)
            .filter(|(_, on)| **on)
            .flat_map(|(c, _)| c.points.iter().map(|p| p.x))
            .collect();
        t.sort_by(f64::total_cmp);
        t.dedup();
        t
    });
    let (x_kind, x_domain) = match &ranks {
        Some(r) => (ScaleKind::Linear, (0.0, (r.len().max(2) - 1) as f64)),
        None => (x_kind, x_domain),
    };

    // X ticks and the rotation solver.
    let x_probe_range = (
        f64::from(left),
        f64::from((w - insets.right - right_axes).max(left + 1.0)),
    );
    let x_scale_probe = Scale::new(x_kind, x_domain, x_probe_range);
    let x_ticks = if spark {
        Vec::new()
    } else if let Some(r) = &ranks {
        timeseries_ticks(r, chart.x_axis.tick_hint(), max_ticks, ps)
    } else if x_kind == ScaleKind::Time {
        crate::scale::time_ticks(x_domain.0, x_domain.1, chart.x_axis.tick_hint(), max_ticks, ps)
    } else {
        let mut t = x_scale_probe.ticks(chart.x_axis.tick_hint(), max_ticks, &categories);
        relabel(&mut t, &chart.x_axis.number_format(), x_kind);
        t
    };
    let tick_h = theme.tick_size * LINE_HEIGHT;
    let max_extent = (h * MAX_X_LABEL_SHARE).max(tick_h);
    let mut x_labels: Vec<(f64, String, f32)> = x_ticks
        .into_iter()
        .map(|Tick { value, label }| {
            let s = truncate_chars(&label, max_chars);
            let tw = multiline_width(&mut text, &s, theme.tick_size);
            (value, s, tw)
        })
        .collect();
    let x_lines = x_labels.iter().map(|t| line_count(&t.1)).max().unwrap_or(1);
    let positions: Vec<f32> = x_labels.iter().filter_map(|t| x_scale_probe.map(t.0)).collect();
    let spacing = min_spacing(&positions).unwrap_or(w);
    let max_w = x_labels.iter().map(|t| t.2).fold(0.0, f32::max);
    let (rotation, stride) = solve_rotation_within(
        spacing,
        max_w,
        tick_h * x_lines as f32,
        x_gap,
        x_labels.len(),
        chart.x_axis.rotation_limits(),
    );
    // Rotated labels are one line; shorten those that would exceed the
    // margin cap.
    let sin = (rotation.abs().to_radians()).sin();
    if sin > 0.0 {
        let allowed = (max_extent / sin - tick_h).max(theme.tick_size);
        for (_, s, tw) in &mut x_labels {
            if s.contains('\n') {
                *s = s.replace('\n', " ");
                *tw = text.width(s, theme.tick_size, 400);
            }
            if *tw > allowed {
                let keep = to_chars(s, allowed / *tw);
                *s = format!("{}…", truncate_chars(s, keep));
                *tw = text.width(s, theme.tick_size, 400);
            }
        }
    }
    let max_w = x_labels.iter().map(|t| t.2).fold(0.0, f32::max);
    // Rotated labels hang left of their tick: keep the first on the canvas.
    if sin > 0.0
        && let (Some(first), Some(&pos)) = (x_labels.first(), positions.first())
    {
        let hang = first.2 * rotation.to_radians().cos().abs() + tick_h * sin / 2.0;
        left = left.max(insets.left + hang - (pos - x_probe_range.0 as f32));
    }
    let x_extent = if sin > 0.0 {
        (max_w * sin + tick_h * rotation.to_radians().cos().abs()).min(max_extent)
    } else {
        tick_h * x_lines as f32
    };
    let overhang = if rotation == 0.0 {
        x_labels.last().map_or(0.0, |t| t.2 / 2.0)
    } else {
        0.0
    };
    // Direct end-value labels need room right of the plot.
    let y_step = tick_step(&y_tick_labels, y_domain);
    let formats = [chart.y_axis.number_format(), chart.y2_axis.number_format()];
    let end_texts = end_label_texts(chart, clean, &shown, state, spark, y_step, &formats, &theme, &mut text);
    // The room comes from the data and the domain's ends, never from an
    // animation frame's values, so the plot (and every x position) stays
    // put while the labels count up.
    let end_w = if end_texts.iter().any(Option::is_some) {
        let data_w = end_label_texts(chart, clean, &shown, None, spark, y_step, &formats, &theme, &mut text)
            .iter()
            .flatten()
            .map(|e| e.2)
            .fold(0.0, f32::max);
        [y_domain.0, y_domain.1]
            .iter()
            .map(|&v| text.width(&value_label(&formats[0], v, y_step), theme.data_label_size, 600))
            .fold(data_w, f32::max)
    } else {
        0.0
    };
    let end_room = if end_w > 0.0 {
        theme.end_dot_radius + END_LABEL_GAP + end_w + theme.padding / 2.0
    } else {
        0.0
    };
    // With an axis on the right, it sits past the end labels and keeps the
    // outer padding; without one, the end labels and the last x label's
    // overhang may use the padding.
    let right = if right_axes > 0.0 {
        insets.right + right_axes + if end_w > 0.0 { end_room } else { 0.0 }
    } else {
        insets.right - theme.padding + theme.padding.max(overhang).max(end_room)
    };
    let x_room = x_extent + x_gap + x_marks + x_title_h;
    if x_top {
        top += x_room;
    }
    let bottom = insets.bottom + if x_top { 0.0 } else { x_room };
    let plot = if spark {
        // Room for the highlight dots and the line's round caps.
        let inset = (theme.highlight_radius + theme.highlight_ring)
            .max(theme.sparkline_line_width)
            .ceil();
        let inset = inset.min((w / 4.0).floor()).min((h / 4.0).floor());
        Rect {
            x0: inset,
            y0: inset,
            x1: (w - inset).max(inset + 1.0),
            y1: (h - inset).max(inset + 1.0),
        }
    } else {
        Rect {
            x0: left,
            y0: top,
            x1: (w - right).max(left + 1.0),
            y1: (h - bottom).max(top + 1.0),
        }
    };
    // Bubbles at a fixed axis end overflow the plot there: keep at least
    // the bubble room between that plot edge and the canvas edge (below
    // the header at the top).
    // On a short (or narrow) plot the largest bubble shrinks to
    // `MAX_BUBBLE_SHARE` of its height (width), so the room it needs never
    // crushes the data or inflates the domain (`-200 ..= 300` for data in
    // `5 ..= 80` on a 28 px plot).
    if chart.series.iter().any(|s| s.mark() == Mark::Bubble) && plot.height().min(plot.width()) < SHORT_PLOT {
        // Also short enough that the whole bubble room (border and gap
        // included) stays within a quarter of the side.
        let side = plot.height().min(plot.width());
        let room_cap = side * 0.25 - theme.bubble_border_width - BUBBLE_EDGE_GAP;
        let cap = (side * MAX_BUBBLE_SHARE).min(room_cap).max(1.0);
        theme.bubble_max_radius = theme.bubble_max_radius.min(cap);
        theme.bubble_min_radius = theme.bubble_min_radius.min(theme.bubble_max_radius);
    }
    let plot = if chart.series.iter().any(|s| s.mark() == Mark::Bubble) && !spark {
        let room = bubble_room(&theme);
        let (fx, fy) = (chart.x_axis.fixed_bounds(), chart.y_axis.fixed_bounds());
        let grow = |fixed: bool, edge: f32, len: f32| if fixed { edge.max(edge_room(room, len)) } else { edge };
        let (pw, ph) = (plot.width(), plot.height());
        let x0 = grow(fx.0.is_some() && x_kind != ScaleKind::Categorical, plot.x0, pw);
        let x1 = w - grow(fx.1.is_some() && x_kind != ScaleKind::Categorical, w - plot.x1, pw);
        let y1 = h - grow(fy.0.is_some(), h - plot.y1, ph);
        // At the top the room goes below the title and legend, so a bubble
        // at the fixed maximum never reaches the header.
        let y0 = if fy.1.is_some() {
            plot.y0 + edge_room(room, ph)
        } else {
            plot.y0
        };
        if x1 - x0 >= 1.0 && y1 - y0 >= 1.0 {
            Rect { x0, y0, x1, y1 }
        } else {
            plot
        }
    } else {
        plot
    };
    // An animation frame may carry its own plot rectangle (a transition
    // between two layouts; already adjusted for bubbles); it must lie
    // inside the canvas.
    let plot = state
        .and_then(|st| st.plot)
        .filter(|&r| crate::anim::valid_rect(r) && r.x0 >= 0.0 && r.y0 >= 0.0 && r.x1 <= w && r.y1 <= h)
        .unwrap_or(plot);
    // Bubbles: widen linear domains so the largest bubble fits the plot.
    let (x_domain, y_domain) = if chart.series.iter().any(|s| s.mark() == Mark::Bubble) {
        // Half the border is drawn outside the bubble: it must fit too.
        let r = bubble_room(&theme);
        (
            pad_domain(x_kind, x_domain, r, plot.width(), chart.x_axis.fixed_bounds()),
            pad_domain(y_kind, y_domain, r, plot.height(), chart.y_axis.fixed_bounds()),
        )
    } else {
        (x_domain, y_domain)
    };
    // An animation frame may carry its own domains (a transition between
    // axis ranges): the marks, gridlines and tick labels follow them, the
    // margins and tick values stay the target's.
    let animated = |d: Option<(f64, f64)>, kind: ScaleKind| {
        d.filter(|&d| kind != ScaleKind::Categorical && crate::anim::valid_domain(d))
    };
    let x_domain = state.and_then(|st| animated(st.x_domain, x_kind)).unwrap_or(x_domain);
    let y_domain = state.and_then(|st| animated(st.y_domain, y_kind)).unwrap_or(y_domain);
    // Bubbles at an end the caller fixed cannot widen the domain there:
    // the plot keeps the caller's range exactly (the zero line at its
    // edge) and the marks' clip reaches past it by the bubble room, into
    // the margin under the tick labels and legend (drawn over the marks).
    let (xi, yi) = if chart.series.iter().any(|s| s.mark() == Mark::Bubble) {
        let r = bubble_room(&theme);
        (
            fixed_inset(x_kind, chart.x_axis.fixed_bounds(), r, plot.width()),
            fixed_inset(y_kind, chart.y_axis.fixed_bounds(), r, plot.height()),
        )
    } else {
        ((0.0, 0.0), (0.0, 0.0))
    };
    let x_scale = Scale::new(x_kind, x_domain, (f64::from(plot.x0), f64::from(plot.x1)));
    let y_scale = Scale::new(y_kind, y_domain, (f64::from(plot.y1), f64::from(plot.y0)));
    // Points on the plot's edge keep their whole marker, hover halo and
    // line caps: the marks' clip reaches past the plot by the hover room
    // on every side (and by the bubble room at fixed bubble axis ends).
    let halo = if spark { 0.0 } else { hover_room(&theme) };
    let area = Rect {
        x0: (plot.x0 - xi.0.max(halo)).max(0.0),
        y0: (plot.y0 - yi.1.max(halo)).max(0.0),
        x1: (plot.x1 + xi.1.max(halo)).min(w),
        y1: (plot.y1 + yi.0.max(halo)).min(h),
    };
    // While an animated y domain reaches past the target's ticks, the
    // target's step continues outside them, so no part of the plot loses
    // its gridlines mid-transition (labelled where the margin fits them).
    let y_tick_labels = match (y_step_nice, state.and_then(|st| animated(st.y_domain, y_kind))) {
        (Some(step), Some(_)) if y_kind == ScaleKind::Linear && !spark => extend_ticks(
            y_tick_labels,
            y_scale.domain(),
            step,
            max_ticks,
            y_label_w,
            theme.tick_size,
            &mut text,
        ),
        _ => y_tick_labels,
    };

    // A reversed axis runs its range backwards.
    let x_scale = if chart.x_axis.is_reversed() {
        Scale::new(x_kind, x_scale.domain(), (f64::from(plot.x1), f64::from(plot.x0)))
    } else {
        x_scale
    };
    let y_range = if chart.y_axis.is_reversed() {
        (f64::from(plot.y0), f64::from(plot.y1))
    } else {
        (f64::from(plot.y1), f64::from(plot.y0))
    };
    let y_scale = Scale::new(y_kind, y_scale.domain(), y_range);
    let y2_scale = has_y2.then(|| {
        let d = state
            .and_then(|st| animated(st.y2_domain, y2_kind))
            .unwrap_or(y2_domain);
        let r = if chart.y2_axis.is_reversed() {
            (f64::from(plot.y0), f64::from(plot.y1))
        } else {
            (f64::from(plot.y1), f64::from(plot.y0))
        };
        Scale::new(y2_kind, d, r)
    });
    let _ = y2_step_nice;

    // Gridlines, tick labels, tick marks and axis borders.
    let mut grid = Vec::new();
    let mut grid_dash = Vec::new();
    let mut decor = Vec::new();
    let snap = |v: f32| (v - 0.5).round() + 0.5;
    // Ticks an animated domain moves off the plot are left out.
    let on_plot_y = |py: f32| py >= plot.y0 - 0.5 && py <= plot.y1 + 0.5;
    let on_plot_x = |px: f32| px >= plot.x0 - 0.5 && px <= plot.x1 + 0.5;
    for (axis, scale, ticks, right_side, grid_default) in [
        (&chart.y_axis, Some(&y_scale), y_tick_labels, y1_right, true),
        (&chart.y2_axis, y2_scale.as_ref(), y2_tick_labels, y2_right, false),
    ] {
        let Some(scale) = scale else { continue };
        let (gap, marks) = (gap_of(axis), marks_of(axis));
        let edge = if right_side { plot.x1 } else { plot.x0 };
        // A right-side axis sits past the direct end labels.
        let label_edge = if right_side && end_w > 0.0 {
            edge + end_room
        } else {
            edge
        };
        let dir = if right_side { 1.0 } else { -1.0 };
        let grid_from = grid.len();
        let mut tick_segs = Vec::new();
        // On a plot too short for every tick label, only every
        // `stride`-th label is kept, counted from zero when it is a tick,
        // so neighbours are at least a label height plus
        // `MIN_Y_LABEL_GAP` apart; a label still closer than its height
        // to the last one kept is left out. Gridlines stay.
        let placed: Vec<(f64, String, f32, f32)> = ticks
            .into_iter()
            .filter_map(|(value, s, tw)| {
                scale
                    .map(value)
                    .filter(|&py| on_plot_y(py))
                    .map(|py| (value, s, tw, py))
            })
            .collect();
        let max_lines = placed.iter().map(|t| line_count(&t.1)).max().unwrap_or(1) as f32;
        let spacing = placed
            .windows(2)
            .filter_map(|w| match w {
                [a, b] => Some((a.3 - b.3).abs()),
                _ => None,
            })
            .fold(f32::INFINITY, f32::min);
        let need = tick_h * max_lines + MIN_Y_LABEL_GAP;
        let stride = if spacing.is_finite() && spacing > 0.0 && spacing < need {
            crate::num::to_count((need / spacing).ceil(), placed.len()).max(1)
        } else {
            1
        };
        let origin = placed.iter().position(|t| t.0 == 0.0).unwrap_or(0) % stride;
        let mut last_y_label: Option<(f32, f32)> = None;
        for (k, (_, s, tw, py)) in placed.into_iter().enumerate() {
            let s = if k % stride == origin { s } else { String::new() };
            if axis.grid_setting().unwrap_or(grid_default) {
                let y = snap(py);
                grid.push((Point::new(plot.x0, y), Point::new(plot.x1, y)));
            }
            if marks > 0.0 {
                let y = snap(py);
                tick_segs.push((Point::new(edge, y), Point::new(edge + dir * marks, y)));
            }
            let lines = line_count(&s) as f32;
            let half = tick_h * lines / 2.0;
            if s.is_empty() || last_y_label.is_some_and(|(last, lh)| (last - py).abs() < lh.max(half)) {
                continue;
            }
            last_y_label = Some((py, half));
            let x = label_edge + dir * (marks + gap);
            let anchor = if right_side { Anchor::Start } else { Anchor::End };
            let first = py + theme.tick_size * 0.35 - (lines - 1.0) * tick_h / 2.0;
            push_lines(
                &mut labels,
                &mut text,
                &s,
                x,
                first,
                tick_h,
                theme.tick_size,
                tw,
                anchor,
                theme.text_muted,
            );
        }
        if grid.len() > grid_from {
            grid_dash.push((grid_from..grid.len(), axis.grid_dash_pattern().to_vec()));
        }
        axis_decor(&mut decor, axis, tick_segs, &theme);
        if let Some(b) = axis.border_style().filter(|b| b.width > 0.0) {
            let x = snap(edge);
            decor.push(DecorStroke {
                segments: vec![(Point::new(x, plot.y0), Point::new(x, plot.y1))],
                color: b.color.unwrap_or(theme.axis),
                width: b.width,
                dash: b.dash.clone(),
            });
        }
        if let Some(t) = axis.title_text().filter(|_| !spark) {
            let t = truncate_chars(t, max_chars);
            let tw = text.width(&t, theme.label_size, 500);
            let (x, rot) = if right_side {
                (w - insets.right - theme.label_size * ASCENT, 90.0)
            } else {
                (insets.left + theme.label_size * ASCENT, -90.0)
            };
            labels.push(label(
                t,
                x,
                (plot.y0 + plot.y1) / 2.0,
                theme.label_size,
                500,
                tw,
                Anchor::Middle,
                rot,
                theme.text_muted,
            ));
        }
    }
    let x_grid_from = grid.len();
    let mut x_tick_segs = Vec::new();
    let x_edge = if x_top { plot.y0 } else { plot.y1 };
    let x_dir = if x_top { -1.0 } else { 1.0 };
    for (k, (value, s, tw)) in x_labels.into_iter().enumerate() {
        let Some(px) = x_scale.map(value).filter(|&px| on_plot_x(px)) else {
            continue;
        };
        if chart.x_axis.grid_setting().unwrap_or(false) && x_kind != ScaleKind::Categorical {
            let x = snap(px);
            grid.push((Point::new(x, plot.y0), Point::new(x, plot.y1)));
        }
        if k % stride != 0 {
            continue;
        }
        if x_marks > 0.0 {
            let x = snap(px);
            x_tick_segs.push((Point::new(x, x_edge), Point::new(x, x_edge + x_dir * x_marks)));
        }
        let y0 = x_edge + x_dir * (x_marks + x_gap);
        if rotation == 0.0 {
            let lines = line_count(&s) as f32;
            let first = if x_top {
                y0 - theme.tick_size * (LINE_HEIGHT - ASCENT) - (lines - 1.0) * tick_h
            } else {
                y0 + theme.tick_size * ASCENT
            };
            push_lines(
                &mut labels,
                &mut text,
                &s,
                px,
                first,
                tick_h,
                theme.tick_size,
                tw,
                Anchor::Middle,
                theme.text_muted,
            );
        } else {
            // Rotated labels hang away from the plot from their tick.
            let (anchor, rot) = if x_top {
                (Anchor::Start, rotation)
            } else {
                (Anchor::End, rotation)
            };
            labels.push(label(
                s,
                px,
                y0 + if x_top {
                    -theme.tick_size * 0.35
                } else {
                    theme.tick_size * 0.35
                },
                theme.tick_size,
                400,
                tw,
                anchor,
                rot,
                theme.text_muted,
            ));
        }
    }
    if grid.len() > x_grid_from {
        grid_dash.push((x_grid_from..grid.len(), chart.x_axis.grid_dash_pattern().to_vec()));
    }
    axis_decor(&mut decor, &chart.x_axis, x_tick_segs, &theme);
    if let Some(b) = chart.x_axis.border_style().filter(|b| b.width > 0.0 && !spark) {
        let y = snap(x_edge);
        decor.push(DecorStroke {
            segments: vec![(Point::new(plot.x0, y), Point::new(plot.x1, y))],
            color: b.color.unwrap_or(theme.axis),
            width: b.width,
            dash: b.dash.clone(),
        });
    }
    if let Some(t) = chart.x_axis.title_text().filter(|_| !spark) {
        let t = truncate_chars(t, max_chars);
        let tw = text.width(&t, theme.label_size, 500);
        let y = if x_top {
            plot.y0 - x_marks - x_gap - x_extent - theme.label_gap - theme.label_size * (LINE_HEIGHT - ASCENT)
        } else {
            plot.y1 + x_marks + x_gap + x_extent + theme.label_gap + theme.label_size * ASCENT
        };
        labels.push(label(
            t,
            (plot.x0 + plot.x1) / 2.0,
            y,
            theme.label_size,
            500,
            tw,
            Anchor::Middle,
            0.0,
            theme.text_muted,
        ));
    }
    let (dlo, dhi) = y_scale.domain();
    let zero_y = if y_kind == ScaleKind::Log || dlo > 0.0 || dhi < 0.0 {
        None
    } else {
        y_scale.map(0.0)
    };
    let floor_y = if chart.y_axis.is_reversed() { plot.y0 } else { plot.y1 };
    let base_y = snap(zero_y.unwrap_or(floor_y));
    let baseline = (Point::new(plot.x0, base_y), Point::new(plot.x1, base_y));

    // Marks.
    let scales = Scales {
        x: &x_scale,
        y: &y_scale,
        y2: y2_scale.as_ref(),
        ranks: ranks.as_deref(),
    };
    let (series, items) = mark_geometry(chart, clean, &shown, state, &theme, &colors, scales, plot)?;
    let hit = HitIndex::build(area, items);
    let mut highlights = highlight_dots(chart.highlights, &series, &shown, &theme);
    let first_data_label = labels.len();
    end_labels(&series, end_texts, plot, &theme, &mut labels, &mut highlights);
    if chart.direct_labels && !spark {
        bar_labels(chart, &series, &shown, y_step, &formats, &theme, &mut text, &mut labels);
    }
    let data_labels: Vec<usize> = (first_data_label..labels.len()).collect();
    let bubble_order = bubble_order(&series);

    // Annotations (at their time's rank on a time-series axis).
    let x_pos = |x: f64| ranks.as_deref().map_or(x, |r| rank_of(r, x));
    let mut annotations = Vec::new();
    for a in &chart.annotations {
        let (Some(px), Some(py)) = (x_scale.map(x_pos(a.x)), y_scale.map(a.y)) else {
            continue;
        };
        let label_idx = a.text.as_ref().map(|t| {
            let t = truncate_chars(t, max_chars);
            let tw = text.width(&t, theme.tick_size, 500);
            labels.push(label(
                t,
                px + 8.0,
                py - 8.0,
                theme.tick_size,
                500,
                tw,
                Anchor::Start,
                0.0,
                theme.text,
            ));
            labels.len() - 1
        });
        annotations.push(AnnotationGeometry {
            anchor: Point::new(px, py),
            icon: a.icon.clone(),
            label: label_idx,
        });
    }
    let references = if spark {
        Vec::new()
    } else {
        reference_lines(
            chart,
            &theme,
            plot,
            (&x_scale, &y_scale, y2_scale.as_ref()),
            &x_pos,
            max_chars,
            &mut text,
            &mut labels,
            false,
        )
    };

    Ok(ChartLayout {
        width,
        height,
        plot,
        mark_area: area,
        x_scale,
        y_scale,
        grid,
        baseline,
        labels,
        x_label_rotation: rotation,
        x_label_stride: stride,
        legend,
        series,
        annotations,
        references,
        highlights,
        bubble_order,
        pie: None,
        radial: None,
        sparkline: spark,
        horizontal: false,
        reports,
        theme,
        hit,
        pie_frame: None,
        header_labels,
        y2_scale,
        grid_dash,
        decor,
        y_formats: formats,
        y_steps: [y_step, y2_step],
        crosshair: chart.x_axis.crosshair_setting(),
        data_labels,
    })
}

/// Insets from the canvas edges left by the title and the legend (each
/// including the theme's padding): the plot area starts inside them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Insets {
    pub(crate) top: f32,
    pub(crate) bottom: f32,
    pub(crate) left: f32,
    pub(crate) right: f32,
    /// A legend sits under the title.
    pub(crate) legend_top: bool,
}

/// Places the title, the subtitle and (when the chart's legend mode shows
/// it for `items`) the legend; returns the insets they leave.
#[expect(clippy::too_many_arguments, reason = "a private helper of the layouts")]
pub(crate) fn chrome(
    chart: &Chart,
    theme: &Theme,
    text: &mut TextEngine<'_>,
    labels: &mut Vec<PlacedLabel>,
    legend: &mut Vec<LegendEntry>,
    items: Vec<LegendItem<'_>>,
    w: f32,
    h: f32,
) -> Insets {
    let top = title_label(chart, theme, text, labels, w);
    let p = theme.padding;
    let mut insets = Insets {
        top,
        bottom: p,
        left: p,
        right: p,
        legend_top: false,
    };
    let Some(block) = legend_flow(chart, theme, text, items, w, h - top - p) else {
        return insets;
    };
    let gap = theme.label_gap;
    let offset = |align: crate::Align, room: f32, size: f32| match align {
        crate::Align::Start => 0.0,
        crate::Align::Center => ((room - size) / 2.0).max(0.0),
        crate::Align::End => (room - size).max(0.0),
    };
    let (x0, y0, rows) = match chart.legend_position {
        crate::LegendPosition::Top => {
            insets.top += block.height + gap;
            insets.legend_top = true;
            (p, top, true)
        }
        crate::LegendPosition::Bottom => {
            insets.bottom += block.height + gap;
            (p, h - p - block.height, true)
        }
        crate::LegendPosition::Left => {
            insets.left += block.width + gap;
            let dy = offset(chart.legend_align, h - top - p, block.height);
            (p, top + dy, false)
        }
        crate::LegendPosition::Right => {
            insets.right += block.width + gap;
            let dy = offset(chart.legend_align, h - top - p, block.height);
            (w - p - block.width, top + dy, false)
        }
    };
    for e in block.entries {
        // Rows are aligned as a whole (top and bottom legends).
        let dx = if rows {
            let row_w = block.row_widths.get(e.row).copied().unwrap_or(0.0);
            offset(chart.legend_align, w - 2.0 * p, row_w)
        } else {
            0.0
        };
        let (x, y) = (x0 + dx + e.x, y0 + e.y);
        let cy = y + block.row_h / 2.0;
        labels.push(label(
            e.name,
            x + e.swatch_w + LEGEND_SWATCH_GAP,
            cy + theme.label_size * 0.35,
            theme.label_size,
            400,
            e.text_w,
            Anchor::Start,
            0.0,
            e.ink,
        ));
        legend.push(LegendEntry {
            series: e.item.series,
            slice: e.item.slice,
            swatch: Rect::from_xywh(x, cy - SWATCH / 2.0, e.swatch_w, SWATCH),
            shape: e.item.shape,
            color: e.item.color,
            icon: e.item.icon,
            label: labels.len() - 1,
            hidden: e.item.hidden,
            bounds: Rect {
                x0: x,
                y0: y,
                x1: x + e.swatch_w + LEGEND_SWATCH_GAP + e.text_w,
                y1: y + block.row_h,
            },
        });
    }
    insets
}

/// Places the title (and subtitle) at the chart's title alignment, if
/// any; returns the top of the space below them.
fn title_label(chart: &Chart, theme: &Theme, text: &mut TextEngine<'_>, labels: &mut Vec<PlacedLabel>, w: f32) -> f32 {
    let mut top = theme.padding;
    let (x, anchor) = match chart.title_align {
        crate::Align::Start => (theme.padding, Anchor::Start),
        crate::Align::Center => (w / 2.0, Anchor::Middle),
        crate::Align::End => (w - theme.padding, Anchor::End),
    };
    let max = chart.limits.max_label_chars;
    if let Some(title) = &chart.title {
        let t = truncate_chars(title, max);
        let tw = text.width(&t, theme.title_size, 600);
        labels.push(label(
            t,
            x,
            top + theme.title_row / 2.0 + theme.title_size * 0.35,
            theme.title_size,
            600,
            tw,
            anchor,
            0.0,
            theme.text,
        ));
        top += theme.title_row.max(theme.title_size * LINE_HEIGHT);
    }
    if let Some(sub) = &chart.subtitle {
        let t = truncate_chars(sub, max);
        let tw = text.width(&t, theme.label_size, 400);
        let lh = theme.label_size * LINE_HEIGHT;
        labels.push(label(
            t,
            x,
            top + lh * 0.5 + theme.label_size * 0.35,
            theme.label_size,
            400,
            tw,
            anchor,
            0.0,
            theme.text_muted,
        ));
        top += lh + 2.0;
    }
    top
}

/// The drawn color of every series: its override, else its palette slot.
/// Scatter and bubble series count only among themselves and fall back to
/// the secondary ink past [`Theme::point_palette_slots`].
pub(crate) fn series_colors(chart: &Chart, theme: &Theme) -> Vec<Color> {
    let mut points = 0usize;
    chart
        .series
        .iter()
        .enumerate()
        .map(|(i, s)| {
            let slot = if matches!(s.mark(), Mark::Scatter | Mark::Bubble) {
                points += 1;
                theme.point_series_color(points - 1)
            } else {
                theme.series_color(i)
            };
            s.color_override().unwrap_or(slot)
        })
        .collect()
}

/// The step between the first two ticks, or a fifth of the domain.
pub(crate) fn tick_step(ticks: &[(f64, String, f32)], domain: (f64, f64)) -> f64 {
    ticks
        .windows(2)
        .find_map(|w| match w {
            [a, b] => Some((b.0 - a.0).abs()),
            _ => None,
        })
        .unwrap_or_else(|| (domain.1 - domain.0).abs() / 5.0)
}

/// A data value formatted for a direct label: the precision of a tenth of
/// the tick step, trailing zeros dropped.
pub(crate) fn value_text(v: f64, step: f64) -> String {
    crate::scale::trim_zeros(crate::scale::format_number(
        v,
        crate::scale::decimals_for(step / 10.0),
        step / 10.0,
    ))
}

/// End-value label texts, one slot per series: `(drawn last value, text,
/// width)` for line and area series when the chart has one to
/// [`MAX_DIRECT_LABELS`] of them.
#[expect(clippy::too_many_arguments, reason = "a private stage of the layout")]
fn end_label_texts(
    chart: &Chart,
    clean: &[CleanSeries],
    shown: &[bool],
    state: Option<&ChartState>,
    spark: bool,
    step: f64,
    formats: &[NumberFormat; 2],
    theme: &Theme,
    text: &mut TextEngine<'_>,
) -> Vec<Option<(f64, String, f32)>> {
    let visible = |i: usize| shown.get(i).copied().unwrap_or(true);
    let lines = (chart.series.iter().enumerate())
        .filter(|&(i, s)| s.mark().is_line() && visible(i))
        .count();
    let on = chart.direct_labels && !spark && (1..=MAX_DIRECT_LABELS).contains(&lines);
    chart
        .series
        .iter()
        .zip(clean)
        .enumerate()
        .map(|(i, (s, c))| {
            if !on || !s.mark().is_line() || !visible(i) {
                return None;
            }
            let j = c.points.len().checked_sub(1)?;
            let data = c.points.get(j)?.y;
            let v = state
                .and_then(|st| st.values.get(i))
                .filter(|v| v.len() == c.points.len())
                .and_then(|v| v.get(j))
                .copied()
                .filter(|v| v.is_finite())
                .unwrap_or(data);
            let [primary, secondary] = formats;
            let format = if s.y_axis_id() == AxisId::Secondary {
                secondary
            } else {
                primary
            };
            let t = value_label(format, v, step);
            let w = text.width(&t, theme.data_label_size, 600);
            Some((v, t, w))
        })
        .collect()
}

/// Places end dots and end-value labels, spread so they never overlap.
fn end_labels(
    series: &[SeriesGeometry],
    texts: Vec<Option<(f64, String, f32)>>,
    plot: Rect,
    theme: &Theme,
    labels: &mut Vec<PlacedLabel>,
    dots: &mut Vec<HighlightDot>,
) {
    let mut wanted = Vec::new();
    for (g, t) in series.iter().zip(texts) {
        let Some((v, t, w)) = t else { continue };
        // The last point must be the labeled one (a log scale may drop it).
        let (Some(&p), Some(&last)) = (g.points.last(), g.values.last()) else {
            continue;
        };
        if last.to_bits() != v.to_bits() {
            continue;
        }
        // Marks are clipped to the plot; keep the dot with them while an
        // animation overshoots.
        let p = Point::new(p.x, clamp_f32(p.y, plot.y0, plot.y1));
        dots.push(HighlightDot {
            series: g.series,
            kind: HighlightKind::Last,
            center: p,
            radius: theme.end_dot_radius,
            ring: theme.marker_ring,
            color: g.color.with_opacity(g.opacity),
        });
        wanted.push((p, t, w, g.opacity));
    }
    let lh = theme.data_label_size * LINE_HEIGHT;
    let ys: Vec<f32> = wanted.iter().map(|w| w.0.y).collect();
    let placed = crate::polar::spread(&ys, lh, plot.y0, plot.y1);
    for ((p, t, w, opacity), y) in wanted.into_iter().zip(placed) {
        let Some(y) = y else { continue };
        labels.push(label(
            t,
            p.x + theme.end_dot_radius + END_LABEL_GAP,
            y + theme.data_label_size * 0.35,
            theme.data_label_size,
            600,
            w,
            Anchor::Start,
            0.0,
            theme.text.with_opacity(opacity),
        ));
    }
}

/// Direct bar labels in each series' [`BarLabelMode`]: the tallest
/// positive bar among the shown primary-axis series in `PeakOnly` mode
/// (grouped charts only), and every bar of series in `All` mode (at the tip
/// of a grouped bar, centered in a stacked segment tall enough), in the
/// series' axis format. A label overlapping one already placed is left out.
#[expect(clippy::too_many_arguments, reason = "a private stage of the layout")]
fn bar_labels(
    chart: &Chart,
    series: &[SeriesGeometry],
    shown: &[bool],
    step: f64,
    formats: &[NumberFormat; 2],
    theme: &Theme,
    text: &mut TextEngine<'_>,
    labels: &mut Vec<PlacedLabel>,
) {
    let mode_of = |i: usize| {
        chart
            .series
            .get(i)
            .and_then(Series::bar_label_mode_override)
            .unwrap_or(chart.bar_labels)
    };
    let format_of = |i: usize| {
        let [f1, f2] = formats;
        if chart.series.get(i).is_some_and(|s| s.y_axis_id() == AxisId::Secondary) {
            f2
        } else {
            f1
        }
    };
    let size = theme.data_label_size;
    let mut placed: Vec<Rect> = Vec::new();
    let mut push = |labels: &mut Vec<PlacedLabel>, t: String, x: f32, y: f32, w: f32, ink: Color| {
        let l = label(t, x, y, size, 600, w, Anchor::Middle, 0.0, ink);
        let b = l.bounds;
        let clash = placed
            .iter()
            .any(|p| b.x0 < p.x1 && p.x0 < b.x1 && b.y0 < p.y1 && p.y0 < b.y1);
        if !clash {
            placed.push(b);
            labels.push(l);
        }
    };
    let bars = || {
        series
            .iter()
            .filter(|g| g.mark == Mark::Bar && shown.get(g.series).copied().unwrap_or(true) && g.opacity > 0.0)
    };
    // How far a bar reaches past its tip: to the end of its error bar.
    let reach = |g: &SeriesGeometry, k: usize, r: &Rect, neg: bool| {
        let iv = g.intervals.get(k).copied().flatten();
        let (lo, hi) = iv.map_or((r.y1, r.y0), |(a, b)| (a.y.max(b.y), a.y.min(b.y)));
        if neg { r.y1.max(lo) } else { r.y0.min(hi) }
    };
    // Every bar of the series in `All` mode.
    for g in bars().filter(|g| mode_of(g.series) == BarLabelMode::All) {
        let format = format_of(g.series);
        for (k, ((r, &v), &neg)) in g.bars.iter().zip(&g.values).zip(&g.bar_negative).enumerate() {
            let t = value_label(format, v, step);
            let w = text.width(&t, size, 600);
            let cx = (r.x0 + r.x1) / 2.0;
            if chart.stacked {
                // Inside the segment, in a color that reads on the fill.
                if r.height() >= size * LINE_HEIGHT && r.width() >= w + 4.0 {
                    let y = (r.y0 + r.y1) / 2.0 + size * 0.35;
                    let ink = crate::polar::on_color(g.color, theme).with_opacity(g.opacity);
                    push(labels, t, cx, y, w, ink);
                }
            } else {
                let edge = reach(g, k, r, neg);
                let y = if neg { edge + size * ASCENT + 3.0 } else { edge - 4.0 };
                push(labels, t, cx, y, w, theme.text.with_opacity(g.opacity));
            }
        }
    }
    // The tallest bar among the primary-axis series in `PeakOnly` mode.
    if chart.stacked {
        return;
    }
    let mut best: Option<(f64, Rect, f32, f32)> = None;
    for g in bars().filter(|g| {
        mode_of(g.series) == BarLabelMode::PeakOnly
            && chart
                .series
                .get(g.series)
                .is_some_and(|s| s.y_axis_id() == AxisId::Primary)
    }) {
        for (k, ((r, &v), &neg)) in g.bars.iter().zip(&g.values).zip(&g.bar_negative).enumerate() {
            if !neg && v > 0.0 && best.is_none_or(|(b, _, _, _)| v > b) {
                best = Some((v, *r, g.opacity, reach(g, k, r, false)));
            }
        }
    }
    if let Some((v, r, opacity, edge)) = best {
        let t = value_label(&formats[0], v, step);
        let w = text.width(&t, size, 600);
        push(
            labels,
            t,
            (r.x0 + r.x1) / 2.0,
            edge - 4.0,
            w,
            theme.text.with_opacity(opacity),
        );
    }
}

/// Bubbles in drawing order: largest first, ties by series then point.
fn bubble_order(series: &[SeriesGeometry]) -> Vec<(usize, usize)> {
    let mut order: Vec<(usize, usize, f32)> = series
        .iter()
        .enumerate()
        .filter(|(_, g)| g.mark == Mark::Bubble)
        .flat_map(|(gi, g)| g.radii.iter().enumerate().map(move |(pi, &r)| (gi, pi, r)))
        .collect();
    order.sort_by(|a, b| b.2.total_cmp(&a.2).then(a.0.cmp(&b.0)).then(a.1.cmp(&b.1)));
    order.into_iter().map(|(gi, pi, _)| (gi, pi)).collect()
}

/// Highlight dots for line, area and bar series.
fn highlight_dots(h: Highlights, series: &[SeriesGeometry], shown: &[bool], theme: &Theme) -> Vec<HighlightDot> {
    let mut out = Vec::new();
    if !h.any() {
        return out;
    }
    for g in series.iter().filter(|g| shown.get(g.series).copied().unwrap_or(true)) {
        let tops: Vec<Point> = match g.mark {
            Mark::Line | Mark::Area => g.points.clone(),
            Mark::Bar => g
                .bars
                .iter()
                .zip(&g.bar_negative)
                .map(|(r, &neg)| Point::new((r.x0 + r.x1) / 2.0, if neg { r.y1 } else { r.y0 }))
                .collect(),
            _ => continue,
        };
        let Some(&last) = tops.last() else { continue };
        // Pixel y grows downwards: the highest value has the smallest y.
        let pick = |better: fn(f32, f32) -> bool| {
            tops.iter()
                .copied()
                .fold(None, |acc: Option<Point>, p| match acc {
                    Some(a) if !better(p.y, a.y) => Some(a),
                    _ => Some(p),
                })
                .unwrap_or(last)
        };
        let mut dot = |kind, center, color| {
            out.push(HighlightDot {
                series: g.series,
                kind,
                center,
                radius: theme.highlight_radius,
                ring: theme.highlight_ring,
                color,
            });
        };
        if h.min {
            dot(HighlightKind::Min, pick(|a, b| a > b), theme.highlight_min);
        }
        if h.max {
            dot(HighlightKind::Max, pick(|a, b| a < b), theme.highlight_max);
        }
        if h.last {
            dot(HighlightKind::Last, last, g.color);
        }
    }
    out
}

/// Number of characters to keep for a `ratio` of `s`'s width (at least 1).
fn to_chars(s: &str, ratio: f32) -> usize {
    let n = s.chars().count();
    crate::num::to_count(n as f32 * ratio, n).saturating_sub(1).max(1)
}

/// Builds a placed label with its rotated bounds.
#[expect(
    clippy::too_many_arguments,
    reason = "a private constructor; a struct literal would be longer"
)]
pub(crate) fn label(
    text: String,
    x: f32,
    y: f32,
    size: f32,
    weight: u16,
    width: f32,
    anchor: Anchor,
    rotation: f32,
    color: Color,
) -> PlacedLabel {
    let start = match anchor {
        Anchor::Start => 0.0,
        Anchor::Middle => -width / 2.0,
        Anchor::End => -width,
    };
    // Unrotated box relative to the anchor, then rotated about it.
    let (bx0, bx1, by0, by1) = (start, start + width, -size * ASCENT, size * (LINE_HEIGHT - ASCENT));
    let (s, c) = rotation.to_radians().sin_cos();
    let corners =
        [(bx0, by0), (bx1, by0), (bx0, by1), (bx1, by1)].map(|(px, py)| (x + px * c - py * s, y + px * s + py * c));
    let [(fx, fy), ..] = corners;
    let mut bounds = Rect::from_xywh(fx, fy, 0.0, 0.0);
    for (px, py) in corners {
        bounds.include(Point::new(px, py));
    }
    PlacedLabel {
        text,
        x,
        y,
        size,
        weight,
        rotation,
        anchor,
        color,
        width,
        bounds,
    }
}

/// Smallest gap between consecutive sorted positions.
fn min_spacing(positions: &[f32]) -> Option<f32> {
    positions
        .windows(2)
        .filter_map(|w| match w {
            [a, b] => Some((b - a).abs()),
            _ => None,
        })
        .fold(None, |acc: Option<f32>, d| Some(acc.map_or(d, |a| a.min(d))))
}

/// Chooses the x label rotation (0 or -45 degrees) and stride: horizontal
/// when the widest label keeps [`MIN_X_LABEL_CLEARANCE`] to its neighbours
/// and fills at most [`MAX_X_LABEL_FILL`] of the tick `spacing`, else 45° when
/// rotated labels are `line_h + gap` apart, else horizontal at the first
/// stride of [`THIN_STEPS`] that fits, else at the smallest stride that
/// fits.
///
/// ```
/// use chart_flat::layout::solve_rotation;
///
/// assert_eq!(solve_rotation(62.0, 40.0, 13.2, 8.0, 8), (0.0, 1));
/// assert_eq!(solve_rotation(62.0, 86.0, 13.2, 8.0, 8), (-45.0, 1));
/// assert_eq!(solve_rotation(10.5, 31.0, 13.2, 8.0, 48), (0.0, 6));
/// // Dates almost touching: tilted.
/// assert_eq!(solve_rotation(70.0, 60.0, 13.2, 8.0, 12), (-45.0, 1));
/// ```
#[must_use]
pub fn solve_rotation(spacing: f32, max_width: f32, line_h: f32, gap: f32, count: usize) -> (f32, usize) {
    if count <= 1 || !spacing.is_finite() || spacing <= 0.0 {
        return (0.0, 1);
    }
    let sin45 = std::f32::consts::FRAC_1_SQRT_2;
    let flat = |k: usize| fits_flat(max_width, spacing * k as f32);
    let tilted = |k: usize| line_h + gap <= spacing * k as f32 * sin45;
    if flat(1) {
        return (0.0, 1);
    }
    if tilted(1) {
        return (-45.0, 1);
    }
    if let Some(k) = THIN_STEPS
        .into_iter()
        .skip(1)
        .take_while(|&k| k < count)
        .find(|&k| flat(k))
    {
        return (0.0, k);
    }
    let need = crate::num::to_count(
        ((max_width / MAX_X_LABEL_FILL).max(max_width + MIN_X_LABEL_CLEARANCE) / spacing).ceil(),
        count,
    );
    (0.0, need.clamp(1, count))
}

/// Clear space horizontal x labels keep between neighbours, in pixels.
pub const MIN_X_LABEL_CLEARANCE: f32 = 16.0;

/// Largest share of the tick spacing a horizontal x label may fill.
pub const MAX_X_LABEL_FILL: f32 = 0.72;

/// `true` when horizontal labels at most `width` wide, `spacing` apart,
/// keep [`MIN_X_LABEL_CLEARANCE`] between them and fill at most
/// [`MAX_X_LABEL_FILL`] of the spacing.
fn fits_flat(width: f32, spacing: f32) -> bool {
    width + MIN_X_LABEL_CLEARANCE <= spacing && width <= MAX_X_LABEL_FILL * spacing
}

/// X domain for the scale kind.
fn x_domain(chart: &Chart, clean: &[CleanSeries], shown: &[bool], kind: ScaleKind, n_categories: usize) -> (f64, f64) {
    let visible = || clean.iter().zip(shown).filter(|(_, on)| **on).map(|(c, _)| c);
    if kind == ScaleKind::Categorical {
        let n = visible()
            .filter_map(CleanSeries::x_extent)
            .map(|(_, hi)| clamp_f64(hi, 0.0, chart.limits.max_categories as f64) as usize + 1)
            .max()
            .unwrap_or(0)
            .max(n_categories)
            .clamp(1, chart.limits.max_categories.max(1));
        return (0.0, (n - 1) as f64);
    }
    let ext = union(visible().filter_map(CleanSeries::x_extent));
    let (mut lo, mut hi) = ext.unwrap_or((0.0, 1.0));
    // Vertical reference lines stay on the chart.
    for r in &chart.references {
        if r.axis == crate::ReferenceAxis::X && r.value.is_finite() && (kind != ScaleKind::Log || r.value > 0.0) {
            lo = lo.min(r.value);
            hi = hi.max(r.value);
        }
    }
    let (fmin, fmax) = chart.x_axis.fixed_bounds();
    (fmin.unwrap_or(lo), fmax.unwrap_or(hi))
}

/// Places the chart's reference lines across `plot`, with their labels:
/// a horizontal line's at its right end (above it, or below near the
/// top), a vertical line's beside its top. Lines whose value maps off the
/// plot (an animated domain on its way) are left out.
#[expect(clippy::too_many_arguments, reason = "a private stage of the layout")]
pub(crate) fn reference_lines(
    chart: &Chart,
    theme: &Theme,
    plot: Rect,
    (x_scale, y_scale, y2_scale): (&Scale, &Scale, Option<&Scale>),
    x_pos: &dyn Fn(f64) -> f64,
    max_chars: usize,
    text: &mut TextEngine<'_>,
    labels: &mut Vec<PlacedLabel>,
    bars_horizontal: bool,
) -> Vec<ReferenceGeometry> {
    let size = theme.tick_size;
    let mut out = Vec::with_capacity(chart.references.len());
    for r in &chart.references {
        let color = r.color.unwrap_or(theme.text_muted);
        // A value line (y or y2) runs across the plot, or down it on a
        // horizontal bar chart, whose value axis is horizontal.
        let value_line = r.axis != crate::ReferenceAxis::X;
        let horizontal = value_line != bars_horizontal;
        let pos = if value_line {
            let scale = if r.axis == crate::ReferenceAxis::Y2 {
                y2_scale.unwrap_or(y_scale)
            } else {
                y_scale
            };
            scale.map(r.value)
        } else {
            x_scale.map(x_pos(r.value))
        };
        let pos = pos.filter(|&p| {
            if horizontal {
                p >= plot.y0 - 0.5 && p <= plot.y1 + 0.5
            } else {
                p >= plot.x0 - 0.5 && p <= plot.x1 + 0.5
            }
        });
        let Some(p) = pos else { continue };
        let (from, to) = if horizontal {
            (Point::new(plot.x0, p), Point::new(plot.x1, p))
        } else {
            (Point::new(p, plot.y0), Point::new(p, plot.y1))
        };
        // Candidate spots in order of preference; the first clear of the
        // labels already placed wins, and a label with none is left out
        // (the line stays).
        let label = r.label.as_ref().and_then(|t| {
            let t = truncate_chars(t, max_chars);
            let tw = text.width(&t, size, 500);
            let lh = size * LINE_HEIGHT;
            let candidates: Vec<(f32, f32, Anchor)> = if horizontal {
                let (above, below) = (p - 4.0, p + size * ASCENT + 4.0);
                vec![
                    (plot.x1 - 4.0, above, Anchor::End),
                    (plot.x1 - 4.0, below, Anchor::End),
                    (plot.x0 + 4.0, above, Anchor::Start),
                    (plot.x0 + 4.0, below, Anchor::Start),
                ]
            } else {
                // Right of the line, then left, a line lower each round.
                (0..4u8)
                    .flat_map(|k| {
                        let y = plot.y0 + size * ASCENT + 2.0 + f32::from(k) * lh;
                        [(p + 4.0, y, Anchor::Start), (p - 4.0, y, Anchor::End)]
                    })
                    .collect()
            };
            candidates
                .into_iter()
                .map(|(x, y, anchor)| label(t.clone(), x, y, size, 500, tw, anchor, 0.0, color))
                .find(|l| {
                    l.bounds.x0 >= plot.x0 - 0.5
                        && l.bounds.x1 <= plot.x1 + 0.5
                        && l.bounds.y0 >= plot.y0 - 0.5
                        && l.bounds.y1 <= plot.y1 + 0.5
                        && labels.iter().all(|o| !rects_overlap(&l.bounds, &o.bounds))
                })
                .map(|l| {
                    labels.push(l);
                    labels.len() - 1
                })
        });
        out.push(ReferenceGeometry {
            from,
            to,
            color,
            width: r.width,
            dash: r.dash.clone(),
            label,
        });
    }
    out
}

/// `true` when `a` and `b` share area.
fn rects_overlap(a: &Rect, b: &Rect) -> bool {
    a.x0 < b.x1 && b.x0 < a.x1 && a.y0 < b.y1 && b.y0 < a.y1
}

/// Y domain of the shown series: data extents (or stacked sums), zero for
/// bars and areas, reference lines, fixed bounds, and nice rounding for
/// linear scales (with the step it rounded to).
#[expect(clippy::too_many_arguments, reason = "a private stage of the layout")]
pub(crate) fn axis_domain(
    chart: &Chart,
    which: &[crate::ReferenceAxis],
    axis: &Axis,
    clean: &[CleanSeries],
    shown: &[bool],
    stacks: Option<&(f64, f64)>,
    kind: ScaleKind,
    hint: usize,
) -> ((f64, f64), Option<f64>) {
    let visible = |i: usize| shown.get(i).copied().unwrap_or(false);
    let mut ext = union(
        clean
            .iter()
            .enumerate()
            .filter(|&(i, _)| visible(i))
            .filter_map(|(_, c)| c.y_extent()),
    );
    if let Some(&(lo, hi)) = stacks {
        ext = union(ext.into_iter().chain([(lo, hi)]));
    }
    let (mut lo, mut hi) = ext.unwrap_or((0.0, 1.0));
    // Suggested bounds widen the domain; data past them still counts.
    let (smin, smax) = axis.suggested_bounds();
    if let Some(v) = smin {
        lo = lo.min(v);
    }
    if let Some(v) = smax {
        hi = hi.max(v);
    }
    // Reference lines stay on the chart.
    for r in chart.references.iter().filter(|r| which.contains(&r.axis)) {
        if r.value.is_finite() && (kind != ScaleKind::Log || r.value > 0.0) {
            lo = lo.min(r.value);
            hi = hi.max(r.value);
        }
    }
    let zero_marks: &[Mark] = if chart.sparkline {
        &[Mark::Bar]
    } else {
        &[Mark::Bar, Mark::Area]
    };
    let wants_zero = axis.includes_zero()
        || (chart.series.iter().enumerate()).any(|(i, s)| visible(i) && zero_marks.contains(&s.mark()));
    if wants_zero && kind != ScaleKind::Log {
        lo = lo.min(0.0);
        hi = hi.max(0.0);
    }
    // Grace: headroom past the data, as a share of its span.
    let grace = axis.grace_fraction();
    if grace > 0.0 && kind != ScaleKind::Log {
        let span = (hi - lo).abs();
        let span = if span > 0.0 { span } else { hi.abs().max(1.0) };
        let pad = clamp_f64(span * grace, 0.0, crate::scale::MAX_DOMAIN);
        hi = clamp_f64(hi + pad, -crate::scale::MAX_DOMAIN, crate::scale::MAX_DOMAIN);
        if lo < 0.0 && !wants_zero {
            lo = clamp_f64(lo - pad, -crate::scale::MAX_DOMAIN, crate::scale::MAX_DOMAIN);
        }
    }
    let (fmin, fmax) = axis.fixed_bounds();
    if kind == ScaleKind::Linear && fmin.is_none() && fmax.is_none() && !chart.sparkline {
        let probe = Scale::new(kind, (lo, hi), (0.0, 1.0));
        let (dlo, dhi) = probe.domain();
        let (nlo, nhi, step) = nice_domain(dlo, dhi, hint);
        return ((nlo, nhi), Some(step));
    }
    ((fmin.unwrap_or(lo), fmax.unwrap_or(hi)), None)
}

/// The tick values and labels of a y axis over `domain` (in its number
/// format, multiline labels kept), with each label's width.
#[expect(clippy::too_many_arguments, reason = "a private stage of the layout")]
pub(crate) fn axis_ticks(
    axis: &Axis,
    kind: ScaleKind,
    domain: (f64, f64),
    nice_step: Option<f64>,
    hint: usize,
    max_ticks: usize,
    max_chars: usize,
    size: f32,
    text: &mut TextEngine<'_>,
) -> Vec<(f64, String, f32)> {
    let probe = Scale::new(kind, domain, (0.0, 1.0));
    let mut ticks = match nice_step {
        // The nice domain's own step, so the top and bottom get ticks.
        Some(step) => crate::scale::ticks_at_step(probe.domain().0, probe.domain().1, step, max_ticks),
        None if kind == ScaleKind::Time => crate::scale::time_ticks(
            probe.domain().0,
            probe.domain().1,
            hint,
            max_ticks,
            axis.time_unit_setting().per_second(),
        ),
        None => probe.ticks(hint, max_ticks, &[]),
    };
    relabel(&mut ticks, &axis.number_format(), kind);
    ticks
        .into_iter()
        .map(|t| {
            let s = truncate_chars(&t.label, max_chars);
            let tw = multiline_width(text, &s, size);
            (t.value, s, tw)
        })
        .collect()
}

/// The ticks of a radial scale over `domain` (see [`axis_ticks`]).
#[expect(clippy::too_many_arguments, reason = "a private stage of the layout")]
pub(crate) fn radial_ticks(
    axis: &Axis,
    domain: (f64, f64),
    nice_step: Option<f64>,
    hint: usize,
    max_ticks: usize,
    max_chars: usize,
    size: f32,
    text: &mut TextEngine<'_>,
) -> Vec<(f64, String, f32)> {
    axis_ticks(
        axis,
        ScaleKind::Linear,
        domain,
        nice_step,
        hint,
        max_ticks,
        max_chars,
        size,
        text,
    )
}

/// Rewrites linear and log tick labels in `format` (plain labels are kept
/// as the tick generator made them).
fn relabel(ticks: &mut [Tick], format: &NumberFormat, kind: ScaleKind) {
    if *format == NumberFormat::Plain || !matches!(kind, ScaleKind::Linear | ScaleKind::Log) {
        return;
    }
    let step = ticks
        .windows(2)
        .find_map(|w| match w {
            [a, b] => Some((b.value - a.value).abs()),
            _ => None,
        })
        .unwrap_or(1.0);
    for t in ticks {
        let step = if kind == ScaleKind::Log { t.value.abs() } else { step };
        t.label = format.format(t.value, step);
    }
}

/// Clear space kept between two y tick labels, in pixels.
pub const MIN_Y_LABEL_GAP: f32 = 4.0;

/// Narrowest bar, in pixels (unless the theme's maximum is narrower).
pub const MIN_BAR_WIDTH: f32 = 1.0;

/// Most lines of a multiline tick label; further lines are dropped.
pub const MAX_LABEL_LINES: usize = 4;

/// Lines of a tick label (split at `\n`, at most [`MAX_LABEL_LINES`]).
fn label_lines(s: &str) -> impl Iterator<Item = &str> {
    s.split('\n').take(MAX_LABEL_LINES)
}

/// Number of lines of a tick label (at least 1).
fn line_count(s: &str) -> usize {
    label_lines(s).count().max(1)
}

/// Width of the widest line of a tick label.
fn multiline_width(text: &mut TextEngine<'_>, s: &str, size: f32) -> f32 {
    label_lines(s).map(|l| text.width(l, size, 400)).fold(0.0, f32::max)
}

/// Pushes one label per line of `s`, the first baseline at `y`, then one
/// line height apart.
#[expect(clippy::too_many_arguments, reason = "a private helper of the layout")]
fn push_lines(
    labels: &mut Vec<PlacedLabel>,
    text: &mut TextEngine<'_>,
    s: &str,
    x: f32,
    y: f32,
    line_h: f32,
    size: f32,
    width: f32,
    anchor: Anchor,
    color: Color,
) {
    if !s.contains('\n') {
        labels.push(label(s.to_owned(), x, y, size, 400, width, anchor, 0.0, color));
        return;
    }
    for (k, line) in label_lines(s).enumerate() {
        let w = text.width(line, size, 400);
        labels.push(label(
            line.to_owned(),
            x,
            y + k as f32 * line_h,
            size,
            400,
            w,
            anchor,
            0.0,
            color,
        ));
    }
}

/// About `hint` ticks over the ranks of a time-series axis (`times`
/// sorted and deduplicated), labelled with their times at the resolution
/// of the typical gap.
fn timeseries_ticks(times: &[f64], hint: usize, max_ticks: usize, per_second: f64) -> Vec<Tick> {
    let n = times.len();
    if n == 0 {
        return Vec::new();
    }
    let ps = if per_second.is_finite() && per_second > 0.0 {
        per_second
    } else {
        1.0
    };
    let span = (times.last().copied().unwrap_or(0.0) - times.first().copied().unwrap_or(0.0)) / ps;
    let count = hint.clamp(2, max_ticks.max(2));
    let stride = n.div_ceil(count).max(1);
    let step = span / count as f64;
    (0..n)
        .step_by(stride)
        .take(max_ticks)
        .filter_map(|k| {
            let t = times.get(k)?;
            Some(Tick {
                value: k as f64,
                label: crate::scale::format_time(t / ps, step),
            })
        })
        .collect()
}

/// The rank of `x` among `times` (sorted): its index, interpolated
/// between neighbours, held at the ends.
fn rank_of(times: &[f64], x: f64) -> f64 {
    let k = times.partition_point(|&t| t < x);
    match (k.checked_sub(1).and_then(|a| times.get(a)), times.get(k)) {
        (Some(&a), Some(&b)) if b > a => (k - 1) as f64 + clamp_f64((x - a) / (b - a), 0.0, 1.0),
        (Some(_), Some(_)) => k as f64,
        (Some(_), None) => (times.len() - 1) as f64,
        (None, _) => 0.0,
    }
}

/// A stroked decoration of an axis: tick marks or the axis border.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct DecorStroke {
    pub(crate) segments: Vec<(Point, Point)>,
    pub(crate) color: Color,
    pub(crate) width: f32,
    pub(crate) dash: Vec<f32>,
}

/// Adds `axis`'s tick marks at `segments` to `decor`.
fn axis_decor(decor: &mut Vec<DecorStroke>, axis: &Axis, segments: Vec<(Point, Point)>, theme: &Theme) {
    if let (Some((_, width)), false) = (axis.tick_mark_style(), segments.is_empty())
        && width > 0.0
    {
        decor.push(DecorStroke {
            segments,
            color: axis.border_style().and_then(|b| b.color).unwrap_or(theme.axis),
            width,
            dash: Vec::new(),
        });
    }
}

/// A value in `format` for a direct label: the plain format at a tenth of
/// the tick step, trailing zeros dropped; other formats as they print.
pub(crate) fn value_label(format: &NumberFormat, v: f64, step: f64) -> String {
    match format {
        NumberFormat::Plain => value_text(v, step),
        NumberFormat::Percent => {
            let s = NumberFormat::Percent.format(v, step / 10.0);
            format!("{}%", crate::scale::trim_zeros(s.trim_end_matches('%').to_owned()))
        }
        f => f.format(v, step / 10.0),
    }
}

/// The scales a series can be drawn on: x, the primary and secondary y,
/// and the ranks of a time-series x axis.
#[derive(Clone, Copy)]
struct Scales<'a> {
    x: &'a Scale,
    y: &'a Scale,
    y2: Option<&'a Scale>,
    ranks: Option<&'a [f64]>,
}

/// Chooses the x label rotation and stride within `(min, max)` degrees:
/// horizontal when the labels fit and `min` is 0; else the smallest angle
/// from 45° clamped to the limits at which rotated labels are apart; else
/// a stride of [`THIN_STEPS`] (or larger) at that angle (horizontal when
/// `max` is 0).
///
/// ```
/// use chart_flat::layout::solve_rotation_within;
///
/// assert_eq!(solve_rotation_within(62.0, 86.0, 13.2, 8.0, 8, (0.0, 45.0)), (-45.0, 1));
/// // Never rotated: thinned instead.
/// assert_eq!(solve_rotation_within(62.0, 86.0, 13.2, 8.0, 8, (0.0, 0.0)), (0.0, 2));
/// // Always at least 60°.
/// assert_eq!(solve_rotation_within(200.0, 40.0, 13.2, 8.0, 8, (60.0, 90.0)), (-60.0, 1));
/// ```
#[must_use]
pub fn solve_rotation_within(
    spacing: f32,
    max_width: f32,
    line_h: f32,
    gap: f32,
    count: usize,
    (min, max): (f32, f32),
) -> (f32, usize) {
    let (min, max) = (clamp_f32(min, 0.0, 90.0), clamp_f32(max, 0.0, 90.0));
    if min <= 0.0 && max >= 45.0 {
        return solve_rotation(spacing, max_width, line_h, gap, count);
    }
    if count <= 1 || !spacing.is_finite() || spacing <= 0.0 {
        return (-min, 1);
    }
    let flat = |k: usize| fits_flat(max_width, spacing * k as f32);
    let angle = clamp_f32(45.0, min, max.max(min));
    let sin = angle.to_radians().sin();
    let tilted = |k: usize| line_h + gap <= spacing * k as f32 * sin;
    if min <= 0.0 && flat(1) {
        return (0.0, 1);
    }
    let fits = |k: usize| if angle > 0.0 { tilted(k) } else { flat(k) };
    let rot = if angle > 0.0 { -angle } else { 0.0 };
    if let Some(k) = THIN_STEPS
        .into_iter()
        .take_while(|&k| k < count.max(2))
        .find(|&k| fits(k))
    {
        return (rot, k);
    }
    let need = if angle > 0.0 {
        (line_h + gap) / (spacing * sin)
    } else {
        (max_width / MAX_X_LABEL_FILL).max(max_width + MIN_X_LABEL_CLEARANCE) / spacing
    };
    (rot, crate::num::to_count(need.ceil(), count).clamp(1, count))
}

/// Widens a linear or time `domain` so that `r` pixels fit at both ends of
/// a `len`-pixel range; ends the caller `fixed` stay put. Other scale kinds
/// are returned unchanged.
fn pad_domain(kind: ScaleKind, domain: (f64, f64), r: f32, len: f32, fixed: (Option<f64>, Option<f64>)) -> (f64, f64) {
    let r = edge_room(r, len);
    if !matches!(kind, ScaleKind::Linear | ScaleKind::Time) || r <= 0.0 {
        return domain;
    }
    let (lo, hi) = Scale::new(kind, domain, (0.0, 1.0)).domain();
    let pad = (hi - lo) * f64::from(r) / f64::from(len - 2.0 * r);
    let limit = crate::scale::MAX_DOMAIN;
    let lo = if fixed.0.is_some() { lo } else { lo - pad };
    let hi = if fixed.1.is_some() { hi } else { hi + pad };
    (clamp_f64(lo, -limit, limit), clamp_f64(hi, -limit, limit))
}

/// A plot side shorter than this (in pixels) caps the bubble radius.
pub const SHORT_PLOT: f32 = 140.0;

/// Largest bubble radius as a share of a short plot's shorter side.
pub const MAX_BUBBLE_SHARE: f32 = 0.22;

/// Gap kept between the largest bubble's border and the plot edge, in
/// pixels.
pub const BUBBLE_EDGE_GAP: f32 = 2.0;

/// Room a bubble chart keeps at each plot edge: the largest radius, the
/// full border width and [`BUBBLE_EDGE_GAP`].
fn bubble_room(theme: &Theme) -> f32 {
    theme.bubble_max_radius + theme.bubble_border_width + BUBBLE_EDGE_GAP
}

/// Room past the plot the marks' clip keeps for a hovered point: its grown
/// radius, its halo and 2 px.
pub(crate) fn hover_room(theme: &Theme) -> f32 {
    let h = theme.hover;
    theme.point_radius.max(theme.end_dot_radius) + h.point_grow + h.halo + 2.0
}

/// `r`, capped at 40% of a `len`-pixel range so both ends fit on a short
/// plot (0 for an empty or non-finite range).
fn edge_room(r: f32, len: f32) -> f32 {
    if len.is_finite() && len > 0.0 && r.is_finite() {
        clamp_f32(r, 0.0, len * 0.4)
    } else {
        0.0
    }
}

/// `ticks` (ascending target ticks) continued at `step` over the parts of
/// `domain` they do not reach, at most `max_ticks` in all; continued
/// labels wider than `max_w` (the margin) are blanked, their gridlines
/// kept.
fn extend_ticks(
    ticks: Vec<(f64, String, f32)>,
    domain: (f64, f64),
    step: f64,
    max_ticks: usize,
    max_w: f32,
    size: f32,
    text: &mut TextEngine<'_>,
) -> Vec<(f64, String, f32)> {
    let (Some(first), Some(last)) = (ticks.first().map(|t| t.0), ticks.last().map(|t| t.0)) else {
        return ticks;
    };
    let room = max_ticks.saturating_sub(ticks.len());
    let extra: Vec<(f64, String, f32)> = crate::scale::ticks_at_step(domain.0, domain.1, step, max_ticks)
        .into_iter()
        .filter(|t| t.value < first - step * 1e-6 || t.value > last + step * 1e-6)
        .take(room)
        .map(|t| {
            let w = text.width(&t.label, size, 400);
            if w <= max_w {
                (t.value, t.label, w)
            } else {
                (t.value, String::new(), 0.0)
            }
        })
        .collect();
    let mut all: Vec<(f64, String, f32)> = ticks.into_iter().chain(extra).collect();
    all.sort_by(|a, b| a.0.total_cmp(&b.0));
    all
}

/// Pixels the marks' clip reaches past each end of a linear or time scale
/// the caller fixed, so bubbles there are not cut (`r`, capped by
/// [`edge_room`]).
fn fixed_inset(kind: ScaleKind, fixed: (Option<f64>, Option<f64>), r: f32, len: f32) -> (f32, f32) {
    let r = edge_room(r, len);
    if !matches!(kind, ScaleKind::Linear | ScaleKind::Time) || r <= 0.0 {
        return (0.0, 0.0);
    }
    (
        if fixed.0.is_some() { r } else { 0.0 },
        if fixed.1.is_some() { r } else { 0.0 },
    )
}

/// Union of extents.
fn union(it: impl Iterator<Item = (f64, f64)>) -> Option<(f64, f64)> {
    it.fold(None, |acc, (lo, hi)| match acc {
        None => Some((lo, hi)),
        Some((a, b)) => Some((a.min(lo), b.max(hi))),
    })
}

/// Lowest negative and highest positive stacked sums of the shown series
/// over all categories.
pub(crate) fn stack_extents(chart: &Chart, clean: &[CleanSeries], shown: &[bool], max_categories: usize) -> (f64, f64) {
    let mut pos = vec![0.0f64; max_categories.min(1 << 20)];
    let mut neg = pos.clone();
    for ((s, c), &on) in chart.series.iter().zip(clean).zip(shown) {
        if s.mark() != Mark::Bar || !on {
            continue;
        }
        for p in &c.points {
            let slot = category_slot(p.x, pos.len());
            if let Some(slot) = slot {
                let acc = if p.y >= 0.0 {
                    pos.get_mut(slot)
                } else {
                    neg.get_mut(slot)
                };
                if let Some(a) = acc {
                    *a = clamp_f64(*a + p.y, -crate::scale::MAX_DOMAIN, crate::scale::MAX_DOMAIN);
                }
            }
        }
    }
    let hi = pos.iter().copied().fold(0.0, f64::max);
    let lo = neg.iter().copied().fold(0.0, f64::min);
    (lo, hi)
}

/// The category index of `x`, if it is inside `0..n`.
pub(crate) fn category_slot(x: f64, n: usize) -> Option<usize> {
    (x >= 0.0 && x < n as f64).then(|| x.floor() as usize)
}

/// One legend entry before placement.
pub(crate) struct LegendItem<'a> {
    pub(crate) series: usize,
    pub(crate) slice: Option<usize>,
    pub(crate) name: &'a str,
    pub(crate) color: Color,
    pub(crate) shape: SwatchShape,
    pub(crate) icon: Option<Arc<SvgDocument>>,
    pub(crate) hidden: bool,
}

/// One legend entry, measured and placed relative to its block.
struct FlowEntry<'a> {
    item: LegendItem<'a>,
    name: String,
    ink: Color,
    swatch_w: f32,
    text_w: f32,
    x: f32,
    y: f32,
    row: usize,
}

/// A legend measured and flowed: rows across `max_w` (top and bottom
/// legends) or one column (left and right legends, at most `max_h` tall).
struct FlowBlock<'a> {
    entries: Vec<FlowEntry<'a>>,
    row_widths: Vec<f32>,
    width: f32,
    height: f32,
    row_h: f32,
}

/// The legend for `items` when the chart's legend mode shows it, flowed
/// for its position: rows of at most [`MAX_LEGEND_ROWS`] across a top or
/// bottom legend, one column (as many entries as fit `max_h`, at most a
/// third of the canvas wide) for a left or right one.
fn legend_flow<'a>(
    chart: &Chart,
    theme: &Theme,
    text: &mut TextEngine<'_>,
    items: Vec<LegendItem<'a>>,
    w: f32,
    max_h: f32,
) -> Option<FlowBlock<'a>> {
    let show = match chart.legend {
        // A hidden entry is the only way to show its series (or slice)
        // again, so it is never dropped.
        LegendMode::Auto => items.len() > 1 || items.iter().any(|i| i.hidden),
        LegendMode::Show => !items.is_empty(),
        LegendMode::Hide => false,
    };
    if !show {
        return None;
    }
    let row_h = theme.legend_row.max(theme.label_size * LINE_HEIGHT);
    let column = matches!(
        chart.legend_position,
        crate::LegendPosition::Left | crate::LegendPosition::Right
    );
    let max_rows = if column {
        crate::num::to_count(max_h / row_h, items.len()).max(1)
    } else {
        MAX_LEGEND_ROWS
    };
    let x_end = (w - 2.0 * theme.padding).max(1.0);
    let col_max = (w / 3.0).max(40.0);
    let (mut x, mut row) = (0.0f32, 0usize);
    let mut entries = Vec::new();
    let mut row_widths = vec![0.0f32];
    for item in items {
        let name = truncate_chars(item.name, chart.limits.max_label_chars);
        let sw = if item.shape == SwatchShape::Line && item.icon.is_none() {
            12.0
        } else {
            SWATCH
        };
        let mut tw = text.width(&name, theme.label_size, 400);
        if column {
            tw = tw.min(col_max - sw - LEGEND_SWATCH_GAP);
        }
        let entry_w = sw + LEGEND_SWATCH_GAP + tw;
        if column {
            if !entries.is_empty() {
                row += 1;
            }
        } else if x > 0.0 && x + entry_w > x_end {
            row += 1;
            x = 0.0;
        }
        if row >= max_rows {
            break;
        }
        if row_widths.len() <= row {
            row_widths.push(0.0);
        }
        let (ex, ey) = if column {
            (0.0, row as f32 * row_h)
        } else {
            (x, row as f32 * row_h)
        };
        if let Some(rw) = row_widths.get_mut(row) {
            *rw = if column { rw.max(entry_w) } else { ex + entry_w };
        }
        let ink = if item.hidden {
            theme.text_muted.with_opacity(HIDDEN_LEGEND_OPACITY)
        } else {
            theme.text_muted
        };
        entries.push(FlowEntry {
            item,
            name,
            ink,
            swatch_w: sw,
            text_w: tw,
            x: ex,
            y: ey,
            row,
        });
        x += entry_w + LEGEND_ITEM_GAP;
    }
    if entries.is_empty() {
        return None;
    }
    let rows = row + 1;
    Some(FlowBlock {
        width: row_widths.iter().copied().fold(0.0, f32::max),
        height: rows as f32 * row_h,
        entries,
        row_widths,
        row_h,
    })
}

/// Pixel geometry and hit items for every series. A series' presence (its
/// [`ChartState::visibility`], else 1 when shown and 0 when hidden) fades
/// it, narrows its bars within their group and shrinks its stacked
/// segments; a series at presence 0 gets empty geometry. Only shown series
/// can be hit.
#[expect(clippy::too_many_arguments, reason = "a private stage of the layout")]
#[expect(clippy::too_many_lines, reason = "one pass over the series")]
fn mark_geometry(
    chart: &Chart,
    clean: &[CleanSeries],
    shown: &[bool],
    state: Option<&ChartState>,
    theme: &Theme,
    colors: &[Color],
    sc: Scales<'_>,
    plot: Rect,
) -> Result<(Vec<SeriesGeometry>, Vec<HitItem>), ChartError> {
    let x_scale = sc.x;
    // A time-series x axis places points by rank.
    let x_pos = |x: f64| sc.ranks.map_or(x, |r| rank_of(r, x));
    let cancel = chart.cancel.as_deref();
    let visible = |i: usize| shown.get(i).copied().unwrap_or(true);
    let presence = |i: usize| {
        state
            .and_then(|st| st.visibility.get(i))
            .copied()
            .filter(|v| v.is_finite())
            .map_or(if visible(i) { 1.0 } else { 0.0 }, |v| clamp_f32(v, 0.0, 1.0))
    };
    // Each y axis has its own baseline (zero, or the domain's bottom).
    let base_of = |y: &Scale| {
        let (dlo, dhi) = y.domain();
        let v = if y.kind() == ScaleKind::Log {
            dlo
        } else {
            clamp_f64(0.0, dlo, dhi)
        };
        (v, y.map(v).unwrap_or(plot.y1))
    };
    let bases = [base_of(sc.y), base_of(sc.y2.unwrap_or(sc.y))];
    let bar_series: Vec<usize> = chart
        .series
        .iter()
        .enumerate()
        .filter(|(_, s)| s.mark() == Mark::Bar)
        .map(|(i, _)| i)
        .collect();
    let n_cat = clamp_f64(x_scale.domain().1 - x_scale.domain().0, 1.0, 1.0e9) as usize;
    let stack_slots = if chart.stacked { n_cat.min(1 << 20) } else { 0 };
    // Stacks per y axis: positive and negative accumulators, and the
    // outer segment of each stack so far ((geometry, bar) per slot).
    let mut pos_acc = [vec![0.0f64; stack_slots], vec![0.0f64; stack_slots]];
    let mut neg_acc = pos_acc.clone();
    let mut pos_top: [Vec<Option<(usize, usize)>>; 2] = [vec![None; stack_slots], vec![None; stack_slots]];
    let mut neg_top = pos_top.clone();
    // Bar widths: at most `bar_max_width`, `bar_gap` apart, centered in
    // the band; leftover band space stays empty. Grouped bars take a slot
    // in proportion to their series' presence, so a series being hidden
    // narrows out of its group while the others close the gap.
    let weights: Vec<f32> = bar_series.iter().map(|&i| presence(i)).collect();
    let shown_bars = if chart.stacked {
        1.0
    } else {
        weights.iter().sum::<f32>()
    };
    let slots = shown_bars.max(1.0);
    let avail = x_scale.band_width() * (1.0 - theme.bar_group_gap);
    let per = avail / slots;
    let gap = theme.bar_gap.min(per * 0.5);
    // Never thinner than `MIN_BAR_WIDTH` (hundreds of bars on a small
    // chart): neighbours may touch, but no bar fades into anti-aliasing.
    let bar_w = ((avail - gap * (slots - 1.0)) / slots)
        .max(MIN_BAR_WIDTH)
        .min(theme.bar_max_width)
        .max(0.0);
    let last_w = if chart.stacked {
        1.0
    } else {
        weights.iter().rev().copied().find(|&w| w > 0.0).unwrap_or(0.0)
    };
    let group_w = (shown_bars * (bar_w + gap) - gap * last_w).max(0.0);
    // Largest bubble size over all bubble series: drawn at the max radius.
    let max_size = chart
        .series
        .iter()
        .zip(clean)
        .filter(|(s, _)| s.mark() == Mark::Bubble)
        .flat_map(|(s, c)| {
            let sizes = s.sizes().unwrap_or(&[]);
            c.points.iter().filter_map(move |p| sizes.get(p.index).copied())
        })
        .fold(0.0f64, f64::max);
    let reveal = Reveal::new(state, plot);
    let mut out = Vec::with_capacity(clean.len());
    let mut items = Vec::new();
    for (i, (s, c)) in chart.series.iter().zip(clean).enumerate() {
        if data::is_cancelled(cancel) {
            return Err(ChartError::Cancelled);
        }
        let n_points = c.points.len();
        let override_values = state.and_then(|st| st.values.get(i)).filter(|v| v.len() == n_points);
        let override_xs = state.and_then(|st| st.xs.get(i)).filter(|v| v.len() == n_points);
        let scales = state
            .and_then(|st| st.marker_scale.get(i))
            .filter(|v| v.len() == c.points.len());
        let presence = presence(i);
        let opacity = state
            .and_then(|st| st.opacity.get(i))
            .copied()
            .map_or(1.0, |o| clamp_f32(o, 0.0, 1.0))
            * presence;
        let hittable = visible(i);
        // The series' y axis: the secondary one when it exists.
        let ax = usize::from(s.y_axis_id() == AxisId::Secondary && sc.y2.is_some());
        let y_scale = if ax == 1 { sc.y2.unwrap_or(sc.y) } else { sc.y };
        let reversed = if ax == 1 {
            chart.y2_axis.is_reversed()
        } else {
            chart.y_axis.is_reversed()
        };
        let (base_value, baseline) = bases.get(ax).copied().unwrap_or(bases[0]);
        let value = |j: usize, y: f64| {
            override_values
                .and_then(|v| v.get(j))
                .copied()
                .filter(|v| v.is_finite())
                .unwrap_or(y)
        };
        let x_value = |j: usize, x: f64| {
            override_xs
                .and_then(|v| v.get(j))
                .copied()
                .filter(|v| v.is_finite())
                .unwrap_or(x)
        };
        let marker_scale = |j: usize| {
            scales
                .and_then(|v| v.get(j))
                .copied()
                .map_or(1.0, |m| clamp_f32(m, 0.0, MAX_MARKER_SCALE))
        };
        let mut g = SeriesGeometry {
            series: i,
            mark: s.mark(),
            color: colors.get(i).copied().unwrap_or_else(|| theme.series_color(i)),
            opacity,
            points: Vec::new(),
            values: Vec::new(),
            breaks: Vec::new(),
            radii: Vec::new(),
            bars: Vec::new(),
            bar_negative: Vec::new(),
            bar_round: Vec::new(),
            baseline,
            icon: None,
            intervals: Vec::new(),
            interval_style: s.interval_style(),
        };
        if presence <= 0.0 {
            // Hidden: kept in series order, with nothing to draw.
            out.push(g);
            continue;
        }
        if s.mark() == Mark::Bar {
            let k = bar_series.iter().position(|&b| b == i).unwrap_or(0);
            let (offset, width) = if chart.stacked {
                (0.0, bar_w)
            } else {
                let before: f32 = weights.iter().take(k).sum();
                (before, bar_w * presence)
            };
            for (j, p) in c.points.iter().enumerate() {
                let Some(cx) = x_scale.map(x_pos(p.x.floor())) else {
                    continue;
                };
                if !reveal.shows(cx) {
                    continue;
                }
                let v = value(j, p.y);
                let slot = category_slot(p.x, stack_slots);
                let (from, to) = match slot {
                    Some(slot_i) => {
                        let acc = if v >= 0.0 {
                            pos_acc.get_mut(ax).and_then(|a| a.get_mut(slot_i))
                        } else {
                            neg_acc.get_mut(ax).and_then(|a| a.get_mut(slot_i))
                        };
                        match acc {
                            Some(a) => {
                                // A fading series' segment shrinks with it.
                                let from = *a;
                                *a += v * f64::from(presence);
                                (from, *a)
                            }
                            None => (base_value, v),
                        }
                    }
                    None => (base_value, v),
                };
                let (Some(y_from), Some(y_to)) = (y_scale.map(from), y_scale.map(to)) else {
                    continue;
                };
                let x0 = cx - group_w / 2.0 + offset * (bar_w + gap);
                // Which end is the bar's tip in pixels (a reversed axis
                // grows positive bars downwards).
                let data_negative = to < from;
                let negative = data_negative != reversed;
                // A bar held at `MIN_BAR_WIDTH` in a narrower band stays
                // inside the x range.
                let (r0, r1) = x_scale.range();
                let (lo_x, hi_x) = (r0.min(r1) as f32, r0.max(r1) as f32);
                let x1 = (x0 + width).min(hi_x);
                let x0 = x0.max(lo_x).min(x1);
                let mut rect = Rect {
                    x0,
                    y0: y_from.min(y_to),
                    x1,
                    y1: y_from.max(y_to),
                };
                // A stacked segment leaves a surface gap to the one below.
                if slot.is_some() && from != base_value {
                    if negative {
                        rect.y0 = (rect.y0 + theme.bar_gap).min(rect.y1);
                    } else {
                        rect.y1 = (rect.y1 - theme.bar_gap).max(rect.y0);
                    }
                }
                if hittable {
                    items.push(HitItem {
                        series: i,
                        index: p.index,
                        x: p.x,
                        y: p.y,
                        anchor: Point::new((rect.x0 + rect.x1) / 2.0, y_to),
                        rect,
                        shape: HitShape::Rect,
                    });
                }
                // A segment of zero height (a bar growing from 0, or a value
                // morphing through 0) is invisible: it must not take the
                // rounded cap from the visible segment below it.
                if let Some(slot_i) = slot.filter(|_| to != from) {
                    let tops = if data_negative { &mut neg_top } else { &mut pos_top };
                    if let Some(t) = tops.get_mut(ax).and_then(|t| t.get_mut(slot_i)) {
                        *t = Some((out.len(), g.bars.len()));
                    }
                }
                if !c.intervals.is_empty() {
                    // The interval rides the drawn tip (a stack's top, an
                    // animated value), its offsets from the data kept.
                    let cx = (rect.x0 + rect.x1) / 2.0;
                    g.intervals
                        .push(interval_at(c.intervals.get(j), to - p.y, y_scale, |py| {
                            Point::new(cx, py)
                        }));
                }
                g.bars.push(rect);
                g.values.push(v);
                g.bar_negative.push(negative);
                g.bar_round.push(slot.is_none());
            }
        } else {
            let point_r = theme.point_radius.max(theme.line_width);
            let sizes = s.sizes().unwrap_or(&[]);
            let splits = s.mark().is_line() && !s.spans_gaps();
            let markers = matches!(s.mark(), Mark::Scatter | Mark::Bubble);
            let mut next_break = c.breaks.iter().copied().peekable();
            let mut need_break = false;
            for (j, p) in c.points.iter().enumerate() {
                while next_break.next_if(|&b| b <= j).is_some() {
                    need_break = true;
                }
                let v = value(j, p.y);
                let x = x_value(j, p.x);
                let (Some(px), Some(py)) = (x_scale.map(x_pos(x)), y_scale.map(v)) else {
                    // A point the scale cannot show (log of a value <= 0).
                    need_break = true;
                    continue;
                };
                if markers && !reveal.shows(px) {
                    continue;
                }
                if splits && need_break && !g.points.is_empty() {
                    g.breaks.push(g.points.len());
                }
                need_break = false;
                if !c.intervals.is_empty() {
                    g.intervals
                        .push(interval_at(c.intervals.get(j), v - p.y, y_scale, |py| {
                            Point::new(px, py)
                        }));
                }
                g.points.push(Point::new(px, py));
                g.values.push(v);
                let scale = if markers { marker_scale(j) } else { 1.0 };
                let (r, shape) = match s.mark() {
                    Mark::Bubble => {
                        let size = sizes.get(p.index).copied().unwrap_or(0.0);
                        let r = bubble_radius(size, max_size, theme) * scale;
                        g.radii.push(r);
                        let center = Point::new(px, py);
                        (r, HitShape::Circle { center, radius: r })
                    }
                    Mark::Scatter => {
                        g.radii.push(theme.point_radius * scale);
                        (point_r * scale, HitShape::Rect)
                    }
                    _ => (point_r, HitShape::Rect),
                };
                // Invisible marks (scale 0, not yet revealed, or hidden)
                // cannot be hit.
                if r <= 0.0 || !reveal.shows(px) || !hittable {
                    continue;
                }
                items.push(HitItem {
                    series: i,
                    index: p.index,
                    x: p.x,
                    y: p.y,
                    anchor: Point::new(px, py),
                    rect: Rect::from_xywh(px - r, py - r, 2.0 * r, 2.0 * r),
                    shape,
                });
            }
            if s.mark().is_line() && reveal.cutting() {
                reveal_cut(&mut g, &reveal);
            }
            if s.mark() == Mark::Scatter && g.points.len() <= MAX_ICON_MARKERS {
                g.icon = s.icon_document().cloned();
            }
        }
        out.push(g);
    }
    // Round only the outer end of each stack.
    for (gi, bi) in pos_top.into_iter().chain(neg_top).flatten().flatten() {
        if let Some(r) = out.get_mut(gi).and_then(|g| g.bar_round.get_mut(bi)) {
            *r = true;
        }
    }
    Ok((out, items))
}

/// The pixel interval of a point whose data interval is `iv`, shifted by
/// `shift` (the drawn value minus the data value) and mapped by `scale`
/// into points by `at` (`None` when either end is off the scale).
pub(crate) fn interval_at(
    iv: Option<&Option<(f64, f64)>>,
    shift: f64,
    scale: &Scale,
    at: impl Fn(f32) -> Point,
) -> Option<(Point, Point)> {
    let &(lo, hi) = iv?.as_ref()?;
    let (a, b) = (scale.map(lo + shift)?, scale.map(hi + shift)?);
    Some((at(a), at(b)))
}

/// The left-to-right cut of [`ChartState::reveal`].
struct Reveal {
    /// The revealed share, `0..=1`.
    share: f32,
    /// Pixel x of the cut.
    edge: f32,
}

impl Reveal {
    /// The cut for `state` over `plot` (none without a state).
    fn new(state: Option<&ChartState>, plot: Rect) -> Self {
        let share = state.map_or(1.0, |s| {
            if s.reveal.is_finite() {
                clamp_f32(s.reveal, 0.0, 1.0)
            } else {
                1.0
            }
        });
        Reveal {
            share,
            edge: plot.x0 + share * plot.width(),
        }
    }

    /// `true` when part of the plot is hidden.
    fn cutting(&self) -> bool {
        self.share < 1.0
    }

    /// `true` when pixel column `x` is revealed (nothing is at share 0).
    fn shows(&self, x: f32) -> bool {
        !self.cutting() || (self.share > 0.0 && x <= self.edge)
    }
}

/// Cuts a line or area at the reveal edge: what lies left of the cut is
/// kept, and every run that crosses the cut ends (or starts) on an
/// interpolated point exactly on it, so the line draws itself from left to
/// right. Works for unsorted x too (each crossing is cut). Linear in the
/// points.
fn reveal_cut(g: &mut SeriesGeometry, reveal: &Reveal) {
    let points = std::mem::take(&mut g.points);
    let values = std::mem::take(&mut g.values);
    let breaks = std::mem::take(&mut g.breaks);
    let intervals = std::mem::take(&mut g.intervals);
    let carry = !intervals.is_empty();
    let mut next_break = breaks.into_iter().peekable();
    // The previous input point of the current run, and whether the last
    // kept point continues that run.
    let mut prev: Option<(Point, f64, bool)> = None;
    let mut open = false;
    for (j, (p, v)) in points.into_iter().zip(values).enumerate() {
        if next_break.next_if(|&b| b <= j).is_some() {
            prev = None;
            open = false;
        }
        let inside = reveal.shows(p.x);
        if let Some((q, qv, q_in)) = prev
            && q_in != inside
            && reveal.share > 0.0
        {
            // One end on each side of the cut, so `p.x != q.x`.
            let t = clamp_f32((reveal.edge - q.x) / (p.x - q.x), 0.0, 1.0);
            let cut = Point::new(reveal.edge, q.y + (p.y - q.y) * t);
            if !q_in && !g.points.is_empty() {
                g.breaks.push(g.points.len());
            }
            g.points.push(cut);
            g.values.push(qv * (1.0 - f64::from(t)) + v * f64::from(t));
            if carry {
                g.intervals.push(None);
            }
            open = !q_in;
        }
        if inside {
            if !open && !g.points.is_empty() {
                g.breaks.push(g.points.len());
            }
            g.points.push(p);
            g.values.push(v);
            if carry {
                g.intervals.push(intervals.get(j).copied().flatten());
            }
            open = true;
        }
        prev = Some((p, v, inside));
    }
}

/// Radius of a bubble of `size` when the largest size is `max_size`:
/// `r_max · √(size / max_size)`, so area is proportional to size, clamped
/// to the theme's `bubble_min_radius ..= bubble_max_radius`.
///
/// ```
/// use chart_flat::{Theme, layout::bubble_radius};
///
/// let t = Theme::light();
/// assert_eq!(bubble_radius(100.0, 100.0, &t), 28.0);
/// assert_eq!(bubble_radius(25.0, 100.0, &t), 14.0);
/// assert_eq!(bubble_radius(0.0, 100.0, &t), 4.0);
/// ```
#[must_use]
pub fn bubble_radius(size: f64, max_size: f64, theme: &Theme) -> f32 {
    let (lo, hi) = (
        theme.bubble_min_radius,
        theme.bubble_max_radius.max(theme.bubble_min_radius),
    );
    let t = if max_size > 0.0 && max_size.is_finite() {
        clamp_f64(size / max_size, 0.0, 1.0) as f32
    } else {
        0.0
    };
    clamp_f32(hi * t.sqrt(), lo, hi)
}

/// Formats a finite coordinate compactly (non-finite gives `0`).
pub(crate) fn num(v: f32) -> String {
    if !v.is_finite() {
        return "0".to_owned();
    }
    let s = format!("{v:.3}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" || s.is_empty() {
        "0".to_owned()
    } else {
        s.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rotation_solver_prefers_horizontal() {
        assert_eq!(solve_rotation(100.0, 40.0, 13.0, 8.0, 10), (0.0, 1));
        assert_eq!(solve_rotation(30.0, 80.0, 13.0, 8.0, 10), (-45.0, 1));
        // Too dense to rotate: thinned, horizontal where that fits.
        assert_eq!(solve_rotation(20.0, 30.0, 13.0, 8.0, 10), (0.0, 3));
        assert_eq!(solve_rotation(20.0, 80.0, 13.0, 8.0, 10), (0.0, 6));
        // Past the last step: the smallest stride that fits.
        // 80 / 0.72 = 111.1 px per label.
        assert_eq!(solve_rotation(1.0, 80.0, 13.0, 8.0, 500), (0.0, 112));
        assert_eq!(solve_rotation(0.5, 80.0, 13.0, 8.0, 5000), (0.0, 223));
        assert_eq!(solve_rotation(f32::NAN, 80.0, 13.0, 8.0, 10), (0.0, 1));
    }

    #[test]
    fn num_formatting() {
        assert_eq!(num(1.5), "1.5");
        assert_eq!(num(-0.0001), "0");
        assert_eq!(num(f32::NAN), "0");
        assert_eq!(num(3.0), "3");
    }
}
