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
//!   one plus the 8 px label gap fits the tick spacing. Otherwise they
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
//!   label, a label closer than a line height to the previous one is left
//!   out; its gridline stays.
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
use crate::data::{self, CleanSeries, Mark, SanitizeReport};
use crate::hit::{HitIndex, HitItem, HitResult, HitShape, HitTarget};
use crate::num::{clamp_f32, clamp_f64};
use crate::scale::{Scale, ScaleKind, Tick, nice_domain};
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
            Mark::Bar | Mark::Pie => SwatchShape::Square,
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
    /// Y scale.
    pub y_scale: Scale,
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
    /// Highlight and end dots.
    pub highlights: Vec<HighlightDot>,
    /// Bubbles in drawing order, largest first (ties by series, then
    /// point): `(index into series, index into its points)`.
    pub bubble_order: Vec<(usize, usize)>,
    /// The pie or donut, for a chart with a pie series (axes, grid and the
    /// other series are then empty).
    pub pie: Option<PieGeometry>,
    /// `true` for a [`Chart::sparkline`] layout.
    pub sparkline: bool,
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
    /// The x axis's crosshair setting ([`Axis::crosshair`](crate::Axis::crosshair)).
    pub(crate) crosshair: Option<bool>,
    /// Indices of direct data labels (end values, the peak bar's value) in
    /// [`labels`](Self::labels), which a tooltip avoids covering.
    pub(crate) data_labels: Vec<usize>,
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
    if chart.annotations.len() > limits.max_annotations {
        return Err(ChartError::LimitExceeded {
            what: "annotations",
            limit: limits.max_annotations,
        });
    }
    let theme = chart.theme.sanitized();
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
    let stacks = if chart.stacked && has_bars {
        Some(stack_extents(chart, clean, &shown, limits.max_categories))
    } else {
        None
    };
    let y_kind = chart.y_axis.scale_kind();

    // Title and legend (top margin).
    let mut labels = Vec::new();
    let mut legend = Vec::new();
    let mut header_labels = 0;
    let top = if spark {
        theme.padding
    } else {
        let top = title_label(chart, &theme, &mut text, &mut labels);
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
        let below = legend_block(chart, &theme, &mut text, &mut labels, &mut legend, items, top, w);
        header_labels = labels.len();
        // Room for the top tick label when no legend separates it from
        // the title.
        if legend.is_empty() && chart.title.is_some() {
            below + theme.label_gap
        } else {
            below
        }
    };

    // Y ticks: values depend only on the domain.
    let est_plot_h = (h - top - theme.padding - 3.0 * theme.tick_size * LINE_HEIGHT).max(1.0);
    let y_hint = clamp_f32(est_plot_h / 26.0, 2.0, chart.y_axis.tick_hint().max(2) as f32) as usize;
    let (y_domain, y_step_nice) = y_domain(chart, clean, &shown, stacks.as_ref(), y_kind, y_hint);
    let y_probe = Scale::new(y_kind, y_domain, (0.0, 1.0));
    let y_ticks = match y_step_nice {
        _ if spark => Vec::new(),
        // The nice domain's own step, so the top and bottom get ticks.
        Some(step) => crate::scale::ticks_at_step(y_probe.domain().0, y_probe.domain().1, step, max_ticks),
        None => y_probe.ticks(y_hint, max_ticks, &[]),
    };
    let y_tick_labels: Vec<(f64, String, f32)> = y_ticks
        .into_iter()
        .map(|t| {
            let s = truncate_chars(&t.label, max_chars);
            let tw = text.width(&s, theme.tick_size, 400);
            (t.value, s, tw)
        })
        .collect();
    let y_label_w = y_tick_labels.iter().map(|t| t.2).fold(0.0, f32::max);
    let y_title_w = if chart.y_axis.title_text().is_some() && !spark {
        theme.label_size * LINE_HEIGHT + theme.label_gap
    } else {
        0.0
    };
    let mut left = theme.padding + y_title_w + y_label_w + theme.label_gap;
    let x_title_h = if chart.x_axis.title_text().is_some() && !spark {
        theme.label_size * LINE_HEIGHT + theme.label_gap
    } else {
        0.0
    };

    // X ticks and the rotation solver.
    let x_probe_range = (f64::from(left), f64::from((w - theme.padding).max(left + 1.0)));
    let x_scale_probe = Scale::new(x_kind, x_domain, x_probe_range);
    let x_ticks = if spark {
        Vec::new()
    } else {
        x_scale_probe.ticks(chart.x_axis.tick_hint(), max_ticks, &categories)
    };
    let tick_h = theme.tick_size * LINE_HEIGHT;
    let max_extent = (h * MAX_X_LABEL_SHARE).max(tick_h);
    let mut x_labels: Vec<(f64, String, f32)> = x_ticks
        .into_iter()
        .map(|Tick { value, label }| {
            let s = truncate_chars(&label, max_chars);
            let tw = text.width(&s, theme.tick_size, 400);
            (value, s, tw)
        })
        .collect();
    let positions: Vec<f32> = x_labels.iter().filter_map(|t| x_scale_probe.map(t.0)).collect();
    let spacing = min_spacing(&positions).unwrap_or(w);
    let max_w = x_labels.iter().map(|t| t.2).fold(0.0, f32::max);
    let (rotation, stride) = solve_rotation(spacing, max_w, tick_h, theme.label_gap, x_labels.len());
    // Shorten labels that would exceed the margin cap when rotated.
    let sin = (rotation.abs().to_radians()).sin();
    if sin > 0.0 {
        let allowed = (max_extent / sin - tick_h).max(theme.tick_size);
        for (_, s, tw) in &mut x_labels {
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
        left = left.max(theme.padding + hang - (pos - x_probe_range.0 as f32));
    }
    let x_extent = if sin > 0.0 {
        (max_w * sin + tick_h * rotation.to_radians().cos().abs()).min(max_extent)
    } else {
        tick_h
    };
    let overhang = if rotation == 0.0 {
        x_labels.last().map_or(0.0, |t| t.2 / 2.0)
    } else {
        0.0
    };
    // Direct end-value labels need room right of the plot.
    let y_step = y_tick_labels
        .windows(2)
        .find_map(|w| match w {
            [a, b] => Some((b.0 - a.0).abs()),
            _ => None,
        })
        .unwrap_or_else(|| (y_domain.1 - y_domain.0).abs() / 5.0);
    let end_texts = end_label_texts(chart, clean, &shown, state, spark, y_step, &theme, &mut text);
    // The room comes from the data and the domain's ends, never from an
    // animation frame's values, so the plot (and every x position) stays
    // put while the labels count up.
    let end_w = if end_texts.iter().any(Option::is_some) {
        let data_w = end_label_texts(chart, clean, &shown, None, spark, y_step, &theme, &mut text)
            .iter()
            .flatten()
            .map(|e| e.2)
            .fold(0.0, f32::max);
        [y_domain.0, y_domain.1]
            .iter()
            .map(|&v| text.width(&value_text(v, y_step), theme.data_label_size, 600))
            .fold(data_w, f32::max)
    } else {
        0.0
    };
    let end_room = if end_w > 0.0 {
        theme.end_dot_radius + END_LABEL_GAP + end_w + theme.padding / 2.0
    } else {
        0.0
    };
    let right = theme.padding.max(overhang).max(end_room);
    let bottom = theme.padding + x_extent + theme.label_gap + x_title_h;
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

    // Gridlines and tick labels.
    let mut grid = Vec::new();
    let snap = |v: f32| (v - 0.5).round() + 0.5;
    // On a plot too short for every tick label, labels closer than a line
    // height to the last one kept are left out (their gridlines stay).
    let mut last_y_label: Option<f32> = None;
    // Ticks an animated domain moves off the plot are left out.
    let on_plot_y = |py: f32| py >= plot.y0 - 0.5 && py <= plot.y1 + 0.5;
    let on_plot_x = |px: f32| px >= plot.x0 - 0.5 && px <= plot.x1 + 0.5;
    for (value, s, tw) in y_tick_labels {
        let Some(py) = y_scale.map(value).filter(|&py| on_plot_y(py)) else {
            continue;
        };
        if chart.y_axis.grid_setting().unwrap_or(true) {
            let y = snap(py);
            grid.push((Point::new(plot.x0, y), Point::new(plot.x1, y)));
        }
        if s.is_empty() || last_y_label.is_some_and(|last| (last - py).abs() < tick_h) {
            continue;
        }
        last_y_label = Some(py);
        labels.push(label(
            s,
            plot.x0 - theme.label_gap,
            py + theme.tick_size * 0.35,
            theme.tick_size,
            400,
            tw,
            Anchor::End,
            0.0,
            theme.text_muted,
        ));
    }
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
        let y0 = plot.y1 + theme.label_gap;
        let l = if rotation == 0.0 {
            label(
                s,
                px,
                y0 + theme.tick_size * ASCENT,
                theme.tick_size,
                400,
                tw,
                Anchor::Middle,
                0.0,
                theme.text_muted,
            )
        } else {
            label(
                s,
                px,
                y0 + theme.tick_size * 0.35,
                theme.tick_size,
                400,
                tw,
                Anchor::End,
                rotation,
                theme.text_muted,
            )
        };
        labels.push(l);
    }
    if let Some(t) = chart.x_axis.title_text().filter(|_| !spark) {
        let t = truncate_chars(t, max_chars);
        let tw = text.width(&t, theme.label_size, 500);
        let y = plot.y1 + theme.label_gap + x_extent + theme.label_gap + theme.label_size * ASCENT;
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
    if let Some(t) = chart.y_axis.title_text().filter(|_| !spark) {
        let t = truncate_chars(t, max_chars);
        let tw = text.width(&t, theme.label_size, 500);
        let x = theme.padding + theme.label_size * ASCENT;
        labels.push(label(
            t,
            x,
            (plot.y0 + plot.y1) / 2.0,
            theme.label_size,
            500,
            tw,
            Anchor::Middle,
            -90.0,
            theme.text_muted,
        ));
    }
    let (dlo, dhi) = y_scale.domain();
    let zero_y = if y_kind == ScaleKind::Log || dlo > 0.0 || dhi < 0.0 {
        None
    } else {
        y_scale.map(0.0)
    };
    let base_y = snap(zero_y.unwrap_or(plot.y1));
    let baseline = (Point::new(plot.x0, base_y), Point::new(plot.x1, base_y));

    // Marks.
    let scales = (&x_scale, &y_scale);
    let (series, items) = mark_geometry(chart, clean, &shown, state, &theme, &colors, scales, plot)?;
    let hit = HitIndex::build(area, items);
    let mut highlights = highlight_dots(chart.highlights, &series, &shown, &theme);
    let first_data_label = labels.len();
    end_labels(&series, end_texts, plot, &theme, &mut labels, &mut highlights);
    if chart.direct_labels && !chart.stacked && !spark {
        peak_bar_label(&series, &shown, y_step, &theme, &mut text, &mut labels);
    }
    let data_labels: Vec<usize> = (first_data_label..labels.len()).collect();
    let bubble_order = bubble_order(&series);

    // Annotations.
    let mut annotations = Vec::new();
    for a in &chart.annotations {
        let (Some(px), Some(py)) = (x_scale.map(a.x), y_scale.map(a.y)) else {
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
        highlights,
        bubble_order,
        pie: None,
        sparkline: spark,
        reports,
        theme,
        hit,
        pie_frame: None,
        header_labels,
        crosshair: chart.x_axis.crosshair_setting(),
        data_labels,
    })
}

/// Places the title, if any; returns the top of the space below it.
pub(crate) fn title_label(
    chart: &Chart,
    theme: &Theme,
    text: &mut TextEngine<'_>,
    labels: &mut Vec<PlacedLabel>,
) -> f32 {
    let mut top = theme.padding;
    if let Some(title) = &chart.title {
        let t = truncate_chars(title, chart.limits.max_label_chars);
        let tw = text.width(&t, theme.title_size, 600);
        labels.push(label(
            t,
            theme.padding,
            top + theme.title_row / 2.0 + theme.title_size * 0.35,
            theme.title_size,
            600,
            tw,
            Anchor::Start,
            0.0,
            theme.text,
        ));
        top += theme.title_row.max(theme.title_size * LINE_HEIGHT);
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

/// A data value formatted for a direct label: the precision of a tenth of
/// the tick step, trailing zeros dropped.
pub(crate) fn value_text(v: f64, step: f64) -> String {
    let s = crate::scale::format_number(v, crate::scale::decimals_for(step / 10.0).min(6), step);
    if s.contains('.') && !s.contains('e') {
        s.trim_end_matches('0').trim_end_matches('.').to_owned()
    } else {
        s
    }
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
            let t = value_text(v, step);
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

/// Labels the tallest positive bar of a grouped bar chart at its tip.
fn peak_bar_label(
    series: &[SeriesGeometry],
    shown: &[bool],
    step: f64,
    theme: &Theme,
    text: &mut TextEngine<'_>,
    labels: &mut Vec<PlacedLabel>,
) {
    let mut best: Option<(f64, Rect, f32)> = None;
    for g in series
        .iter()
        .filter(|g| g.mark == Mark::Bar && shown.get(g.series).copied().unwrap_or(true))
    {
        for ((r, &v), &neg) in g.bars.iter().zip(&g.values).zip(&g.bar_negative) {
            if !neg && v > 0.0 && best.is_none_or(|(b, _, _)| v > b) {
                best = Some((v, *r, g.opacity));
            }
        }
    }
    let Some((v, r, opacity)) = best else { return };
    let t = value_text(v, step);
    let w = text.width(&t, theme.data_label_size, 600);
    labels.push(label(
        t,
        (r.x0 + r.x1) / 2.0,
        r.y0 - 4.0,
        theme.data_label_size,
        600,
        w,
        Anchor::Middle,
        0.0,
        theme.text.with_opacity(opacity),
    ));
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
/// when the widest label plus `gap` fits the tick `spacing`, else 45° when
/// rotated labels are `line_h + gap` apart, else horizontal at the first
/// stride of [`THIN_STEPS`] that fits, else at the smallest stride that
/// fits.
///
/// ```
/// use chart_flat::layout::solve_rotation;
///
/// assert_eq!(solve_rotation(62.0, 40.0, 13.2, 8.0, 8), (0.0, 1));
/// assert_eq!(solve_rotation(62.0, 86.0, 13.2, 8.0, 8), (-45.0, 1));
/// assert_eq!(solve_rotation(10.5, 31.0, 13.2, 8.0, 48), (0.0, 4));
/// ```
#[must_use]
pub fn solve_rotation(spacing: f32, max_width: f32, line_h: f32, gap: f32, count: usize) -> (f32, usize) {
    if count <= 1 || !spacing.is_finite() || spacing <= 0.0 {
        return (0.0, 1);
    }
    let sin45 = std::f32::consts::FRAC_1_SQRT_2;
    let flat = |k: usize| max_width + gap <= spacing * k as f32;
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
    let need = crate::num::to_count(((max_width + gap) / spacing).ceil(), count);
    (0.0, need.clamp(1, count))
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
    let (lo, hi) = ext.unwrap_or((0.0, 1.0));
    let (fmin, fmax) = chart.x_axis.fixed_bounds();
    (fmin.unwrap_or(lo), fmax.unwrap_or(hi))
}

/// Y domain of the shown series: data extents (or stacked sums), zero for
/// bars and areas, fixed bounds, and nice rounding for linear scales (with
/// the step it rounded to).
fn y_domain(
    chart: &Chart,
    clean: &[CleanSeries],
    shown: &[bool],
    stacks: Option<&(f64, f64)>,
    kind: ScaleKind,
    hint: usize,
) -> ((f64, f64), Option<f64>) {
    let visible = |i: usize| shown.get(i).copied().unwrap_or(true);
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
    let zero_marks: &[Mark] = if chart.sparkline {
        &[Mark::Bar]
    } else {
        &[Mark::Bar, Mark::Area]
    };
    let wants_zero = chart.y_axis.includes_zero()
        || (chart.series.iter().enumerate()).any(|(i, s)| visible(i) && zero_marks.contains(&s.mark()));
    if wants_zero && kind != ScaleKind::Log {
        lo = lo.min(0.0);
        hi = hi.max(0.0);
    }
    let (fmin, fmax) = chart.y_axis.fixed_bounds();
    if kind == ScaleKind::Linear && fmin.is_none() && fmax.is_none() && !chart.sparkline {
        let probe = Scale::new(kind, (lo, hi), (0.0, 1.0));
        let (dlo, dhi) = probe.domain();
        let (nlo, nhi, step) = nice_domain(dlo, dhi, hint);
        return ((nlo, nhi), Some(step));
    }
    ((fmin.unwrap_or(lo), fmax.unwrap_or(hi)), None)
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
fn stack_extents(chart: &Chart, clean: &[CleanSeries], shown: &[bool], max_categories: usize) -> (f64, f64) {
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
fn category_slot(x: f64, n: usize) -> Option<usize> {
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

/// Places the legend below `top` when the chart's legend mode shows it
/// for `items`; returns the new top.
#[expect(clippy::too_many_arguments, reason = "a private helper of the layouts")]
pub(crate) fn legend_block(
    chart: &Chart,
    theme: &Theme,
    text: &mut TextEngine<'_>,
    labels: &mut Vec<PlacedLabel>,
    legend: &mut Vec<LegendEntry>,
    items: Vec<LegendItem<'_>>,
    top: f32,
    w: f32,
) -> f32 {
    let show = match chart.legend {
        LegendMode::Auto => items.len() > 1,
        LegendMode::Show => !items.is_empty(),
        LegendMode::Hide => false,
    };
    if !show {
        return top;
    }
    let row_h = theme.legend_row.max(theme.label_size * LINE_HEIGHT);
    let (x_start, x_end) = (theme.padding, (w - theme.padding).max(theme.padding + 1.0));
    let (mut x, mut row) = (x_start, 0usize);
    for item in items {
        let name = truncate_chars(item.name, chart.limits.max_label_chars);
        let tw = text.width(&name, theme.label_size, 400);
        let sw = if item.shape == SwatchShape::Line && item.icon.is_none() {
            12.0
        } else {
            SWATCH
        };
        let entry_w = sw + LEGEND_SWATCH_GAP + tw + LEGEND_ITEM_GAP;
        if x > x_start && x + entry_w - LEGEND_ITEM_GAP > x_end {
            row += 1;
            x = x_start;
        }
        if row >= MAX_LEGEND_ROWS {
            break;
        }
        let cy = top + row as f32 * row_h + row_h / 2.0;
        let ink = if item.hidden {
            theme.text_muted.with_opacity(HIDDEN_LEGEND_OPACITY)
        } else {
            theme.text_muted
        };
        labels.push(label(
            name,
            x + sw + LEGEND_SWATCH_GAP,
            cy + theme.label_size * 0.35,
            theme.label_size,
            400,
            tw,
            Anchor::Start,
            0.0,
            ink,
        ));
        legend.push(LegendEntry {
            series: item.series,
            slice: item.slice,
            swatch: Rect::from_xywh(x, cy - SWATCH / 2.0, sw, SWATCH),
            shape: item.shape,
            color: item.color,
            icon: item.icon,
            label: labels.len() - 1,
            hidden: item.hidden,
            bounds: Rect {
                x0: x,
                y0: cy - row_h / 2.0,
                x1: x + sw + LEGEND_SWATCH_GAP + tw,
                y1: cy + row_h / 2.0,
            },
        });
        x += entry_w;
    }
    let rows = if legend.is_empty() {
        0
    } else {
        (row + 1).min(MAX_LEGEND_ROWS)
    };
    top + rows as f32 * row_h + if rows > 0 { theme.label_gap } else { 0.0 }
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
    (x_scale, y_scale): (&Scale, &Scale),
    plot: Rect,
) -> Result<(Vec<SeriesGeometry>, Vec<HitItem>), ChartError> {
    let cancel = chart.cancel.as_deref();
    let visible = |i: usize| shown.get(i).copied().unwrap_or(true);
    let presence = |i: usize| {
        state
            .and_then(|st| st.visibility.get(i))
            .copied()
            .filter(|v| v.is_finite())
            .map_or(if visible(i) { 1.0 } else { 0.0 }, |v| clamp_f32(v, 0.0, 1.0))
    };
    let (dlo, dhi) = y_scale.domain();
    let base_value = if y_scale.kind() == ScaleKind::Log {
        dlo
    } else {
        clamp_f64(0.0, dlo, dhi)
    };
    let baseline = y_scale.map(base_value).unwrap_or(plot.y1);
    let bar_series: Vec<usize> = chart
        .series
        .iter()
        .enumerate()
        .filter(|(_, s)| s.mark() == Mark::Bar)
        .map(|(i, _)| i)
        .collect();
    let n_cat = clamp_f64(x_scale.domain().1 - x_scale.domain().0, 1.0, 1.0e9) as usize;
    let stack_slots = if chart.stacked { n_cat.min(1 << 20) } else { 0 };
    let mut pos_acc = vec![0.0f64; stack_slots];
    let mut neg_acc = pos_acc.clone();
    // The outer segment of each stack so far: (geometry, bar) per slot.
    let mut pos_top: Vec<Option<(usize, usize)>> = vec![None; stack_slots];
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
    let bar_w = ((avail - gap * (slots - 1.0)) / slots)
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
                let Some(cx) = x_scale.map(p.x.floor()) else { continue };
                if !reveal.shows(cx) {
                    continue;
                }
                let v = value(j, p.y);
                let slot = category_slot(p.x, stack_slots);
                let (from, to) = match slot {
                    Some(slot_i) => {
                        let acc = if v >= 0.0 {
                            pos_acc.get_mut(slot_i)
                        } else {
                            neg_acc.get_mut(slot_i)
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
                let negative = to < from;
                let mut rect = Rect {
                    x0,
                    y0: y_from.min(y_to),
                    x1: x0 + width,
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
                    let tops = if negative { &mut neg_top } else { &mut pos_top };
                    if let Some(t) = tops.get_mut(slot_i) {
                        *t = Some((out.len(), g.bars.len()));
                    }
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
                let (Some(px), Some(py)) = (x_scale.map(x), y_scale.map(v)) else {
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
    for (gi, bi) in pos_top.into_iter().chain(neg_top).flatten() {
        if let Some(r) = out.get_mut(gi).and_then(|g| g.bar_round.get_mut(bi)) {
            *r = true;
        }
    }
    Ok((out, items))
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
            open = !q_in;
        }
        if inside {
            if !open && !g.points.is_empty() {
                g.breaks.push(g.points.len());
            }
            g.points.push(p);
            g.values.push(v);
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
        assert_eq!(solve_rotation(20.0, 30.0, 13.0, 8.0, 10), (0.0, 2));
        assert_eq!(solve_rotation(20.0, 80.0, 13.0, 8.0, 10), (0.0, 6));
        // Past the last step: the smallest stride that fits.
        assert_eq!(solve_rotation(1.0, 80.0, 13.0, 8.0, 500), (0.0, 88));
        assert_eq!(solve_rotation(0.5, 80.0, 13.0, 8.0, 5000), (0.0, 176));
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
