//! Stage 3: layout and collision solving.
//!
//! The layout pass turns a [`Chart`] into a [`ChartLayout`]: the plot
//! rectangle, scales, gridlines, every placed label, the legend, the pixel
//! geometry of every mark and the hit-test index. Invariants:
//!
//! * **Text is measured, not guessed, when a font is available.** With a
//!   host [`GlyphOutliner`], label widths come from flattening the label
//!   through svg-flat (`<text>` in a small document, rendered with
//!   [`RenderOptions::glyph_outliner`]) and taking the ink bounds. Without
//!   one, a fixed per-character estimate ([`estimate_width`]) is used; it
//!   is deterministic, so layouts are identical on every host.
//! * **Line height is font-independent.** Label heights are
//!   `1.2 × font size` whatever the font, so margins depend only on widths.
//! * **Margins come from content.** The left margin fits the widest y tick
//!   label (and the y title), the bottom margin fits the x labels at their
//!   chosen rotation (and the x title), the top margin fits the title and
//!   legend. The layout is a single deterministic pass: y tick values
//!   depend only on the domain, so they are known before the plot height.
//! * **X labels never overlap.** For each stride (every label, every
//!   second label, …) the solver tries 0°, then 45°, then 90°, and keeps
//!   the first that fits: at 0° the widest label plus a gap must fit the
//!   tick spacing; rotated labels are parallel, so they are apart when
//!   `spacing × stride × sin θ ≥ line height + gap`. Labels too long for
//!   the bottom margin cap (35% of the canvas height) are shortened with
//!   an ellipsis.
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
//! * **Geometry is finite.** Every coordinate goes through the scales,
//!   which pin positions inside `±1e6` pixels.
//!
//! [`ChartLimits::max_label_chars`]: crate::ChartLimits::max_label_chars

use std::collections::HashMap;
use std::fmt::Write as _;
use std::sync::Arc;

use svg_flat::{Color, GlyphOutliner, Point, Rect, RenderOptions, SvgDocument};

use crate::anim::ChartState;
use crate::data::{self, CleanSeries, Mark, SanitizeReport};
use crate::hit::{HitIndex, HitItem, HitResult, HitShape};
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

/// A legend entry.
#[derive(Clone, Debug)]
pub struct LegendEntry {
    /// Series index.
    pub series: usize,
    /// For a pie, the slice's index in the caller's values.
    pub slice: Option<usize>,
    /// Swatch (or icon) box.
    pub swatch: Rect,
    /// Swatch color.
    pub color: Color,
    /// Icon drawn instead of the swatch.
    pub icon: Option<Arc<SvgDocument>>,
    /// Index of the entry's label in [`ChartLayout::labels`].
    pub label: usize,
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
    /// Indices into [`points`](Self::points) where a new run of a line or
    /// area starts (sorted, never 0); see [`segments`](Self::segments).
    pub breaks: Vec<usize>,
    /// Bubble radii in pixels, one per point (bubble series only).
    pub radii: Vec<f32>,
    /// Bar rectangles.
    pub bars: Vec<Rect>,
    /// `true` for bars that extend below the baseline (rounded at the bottom).
    pub bar_negative: Vec<bool>,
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
    /// Index of the slice's percentage label in [`ChartLayout::labels`].
    pub label: Option<usize>,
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
    /// The plot area.
    pub plot: Rect,
    /// X scale.
    pub x_scale: Scale,
    /// Y scale.
    pub y_scale: Scale,
    /// Gridline segments, snapped to the pixel grid.
    pub grid: Vec<(Point, Point)>,
    /// The x axis baseline.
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
    /// Highlight dots.
    pub highlights: Vec<HighlightDot>,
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
    pub(crate) label_doc: Option<Arc<SvgDocument>>,
}

impl ChartLayout {
    /// The mark under or nearest to `(x, y)` within the theme's hit radius.
    #[must_use]
    pub fn hit_test(&self, x: f32, y: f32) -> Option<HitResult> {
        self.hit.query(x, y, self.theme.hit_radius)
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

/// Measures label widths, through the host outliner when there is one.
pub(crate) struct TextEngine<'a> {
    outliner: Option<&'a dyn GlyphOutliner>,
    family: &'a str,
    cache: HashMap<(String, u32, u16), f32>,
}

/// Most widths a [`TextEngine`] remembers.
const MAX_CACHED_WIDTHS: usize = 4096;

impl<'a> TextEngine<'a> {
    pub(crate) fn new(outliner: Option<&'a dyn GlyphOutliner>, family: &'a str) -> Self {
        TextEngine {
            outliner,
            family,
            cache: HashMap::new(),
        }
    }

    /// Width of `text` at `size` and `weight`.
    pub(crate) fn width(&mut self, text: &str, size: f32, weight: u16) -> f32 {
        let Some(outliner) = self.outliner else {
            return estimate_width(text, size);
        };
        let key = (text.to_owned(), size.to_bits(), weight);
        if let Some(&w) = self.cache.get(&key) {
            return w;
        }
        let w = measure_with(outliner, self.family, text, size, weight).unwrap_or_else(|| estimate_width(text, size));
        if self.cache.len() < MAX_CACHED_WIDTHS {
            self.cache.insert(key, w);
        }
        w
    }
}

/// Ink extent (from the origin to the right edge) of `text` drawn by
/// svg-flat through `outliner`; `None` when nothing was drawn.
fn measure_with(outliner: &dyn GlyphOutliner, family: &str, text: &str, size: f32, weight: u16) -> Option<f32> {
    if text.trim().is_empty() {
        return Some(estimate_width(text, size));
    }
    let w = (estimate_width(text, size) * 3.0 + size * 2.0).min(16_384.0).ceil();
    let h = (size * 3.0).min(4096.0).ceil();
    let mut svg = String::with_capacity(text.len() + 256);
    let _ = write!(
        svg,
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}"><text x="0" y="{size}" font-family="{}" font-size="{size}" font-weight="{weight}">"#,
        escape(family)
    );
    svg.push_str(&escape(text));
    svg.push_str("</text></svg>");
    let doc = SvgDocument::parse(&svg).ok()?;
    let opts = RenderOptions::default().glyph_outliner(Some(outliner));
    let scene = doc.flatten_with_options(w as u32, h as u32, Color::BLACK, &opts);
    let right = scene
        .commands()
        .iter()
        .filter_map(svg_flat::SceneCommand::device_bounds)
        .map(|r| r.x1)
        .fold(None, |acc: Option<f32>, x| Some(acc.map_or(x, |a| a.max(x))))?;
    right.is_finite().then_some(right.max(0.0))
}

/// XML-escapes `s` and replaces characters XML 1.0 does not allow.
pub(crate) fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c if (c < ' ' && c != '\t') || c == '\u{FFFE}' || c == '\u{FFFF}' => out.push(' '),
            c => out.push(c),
        }
    }
    out
}

/// The first `max` characters of `s`.
pub(crate) fn truncate_chars(s: &str, max: usize) -> String {
    s.chars().take(max).collect()
}

/// Lays out `chart`, drawing `state` instead of the data values when given.
pub(crate) fn compute(chart: &Chart, state: Option<&ChartState>) -> Result<ChartLayout, ChartError> {
    let (width, height) = (chart.width, chart.height);
    let pixels = u64::from(width) * u64::from(height);
    if pixels == 0 || pixels > svg_flat::raster::MAX_PIXELS {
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
    let cancel = chart.cancel.as_deref();
    let theme = chart.theme.sanitized();
    let mut clean = Vec::with_capacity(chart.series.len());
    for s in &chart.series {
        clean.push(data::sanitize_with_cancel(s, limits, cancel)?);
    }
    let reports = clean.iter().map(|c| c.report).collect();
    let (w, h) = (width as f32, height as f32);
    let outliner = chart.outliner_ref();
    let family = theme.font_family.clone();
    let mut text = TextEngine::new(outliner, &family);
    let max_chars = limits.max_label_chars;
    let max_ticks = limits.max_ticks.max(2);
    if let Some(pie) = chart.series.iter().position(|s| s.mark() == Mark::Pie) {
        return crate::polar::layout_pie(chart, pie, &clean, reports, state, theme, &mut text);
    }
    let spark = chart.sparkline;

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
    let x_domain = x_domain(chart, &clean, x_kind, categories.len());
    let stacks = if chart.stacked && has_bars {
        Some(stack_extents(chart, &clean, limits.max_categories))
    } else {
        None
    };
    let y_kind = chart.y_axis.scale_kind();
    let y_domain = y_domain(chart, &clean, stacks.as_ref(), y_kind);

    // Title and legend (top margin).
    let mut labels = Vec::new();
    let mut legend = Vec::new();
    let top = if spark {
        theme.padding
    } else {
        let top = title_label(chart, &theme, &mut text, &mut labels);
        let items = chart
            .series
            .iter()
            .enumerate()
            .map(|(i, s)| LegendItem {
                series: i,
                slice: None,
                name: s.name(),
                color: s.color_override().unwrap_or_else(|| theme.series_color(i)),
                icon: s.icon_document().cloned(),
            })
            .collect();
        legend_block(chart, &theme, &mut text, &mut labels, &mut legend, items, top, w)
    };

    // Y ticks: values depend only on the domain.
    let est_plot_h = (h - top - theme.padding - 3.0 * theme.tick_size * LINE_HEIGHT).max(1.0);
    let y_hint = clamp_f32(est_plot_h / 30.0, 2.0, chart.y_axis.tick_hint().max(2) as f32) as usize;
    let y_probe = Scale::new(y_kind, y_domain, (0.0, 1.0));
    let y_ticks = if spark {
        Vec::new()
    } else {
        y_probe.ticks(y_hint, max_ticks, &[])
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
    let left = theme.padding + y_title_w + y_label_w + theme.label_gap;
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
    let right = theme.padding.max(overhang);
    let bottom = theme.padding + x_extent + theme.label_gap + x_title_h;
    let plot = if spark {
        // Room for the highlight dots and the line's round caps.
        let inset = (theme.highlight_radius + 1.0).max(theme.sparkline_line_width).ceil();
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
    // Bubbles: widen linear domains so the largest bubble fits the plot.
    let (x_domain, y_domain) = if chart.series.iter().any(|s| s.mark() == Mark::Bubble) {
        let r = theme.bubble_max_radius;
        (
            pad_domain(x_kind, x_domain, r, plot.width()),
            pad_domain(y_kind, y_domain, r, plot.height()),
        )
    } else {
        (x_domain, y_domain)
    };
    let x_scale = Scale::new(x_kind, x_domain, (f64::from(plot.x0), f64::from(plot.x1)));
    let y_scale = Scale::new(y_kind, y_domain, (f64::from(plot.y1), f64::from(plot.y0)));

    // Gridlines and tick labels.
    let mut grid = Vec::new();
    let snap = |v: f32| (v - 0.5).round() + 0.5;
    for (value, s, tw) in y_tick_labels {
        let Some(py) = y_scale.map(value) else { continue };
        if chart.y_axis.has_grid() {
            let y = snap(py);
            grid.push((Point::new(plot.x0, y), Point::new(plot.x1, y)));
        }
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
        let Some(px) = x_scale.map(value) else { continue };
        if chart.x_axis.has_grid() && x_kind != ScaleKind::Categorical {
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
    let base_y = snap(plot.y1);
    let baseline = (Point::new(plot.x0, base_y), Point::new(plot.x1, base_y));

    // Marks.
    let (series, items) = mark_geometry(chart, &clean, state, &theme, &x_scale, &y_scale, plot)?;
    let hit = HitIndex::build(plot, items);
    let highlights = highlight_dots(chart.highlights, &series, &theme);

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

    let label_doc = label_doc(outliner, &labels, width, height, &theme)?;
    Ok(ChartLayout {
        width,
        height,
        plot,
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
        pie: None,
        sparkline: spark,
        reports,
        theme,
        hit,
        label_doc,
    })
}

/// The shared label document, when there is an outliner to draw it.
pub(crate) fn label_doc(
    outliner: Option<&dyn GlyphOutliner>,
    labels: &[PlacedLabel],
    width: u32,
    height: u32,
    theme: &Theme,
) -> Result<Option<Arc<SvgDocument>>, ChartError> {
    Ok(match outliner {
        Some(_) if !labels.is_empty() => Some(Arc::new(label_document(labels, width, height, &theme.font_family)?)),
        _ => None,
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
            top + theme.title_size * ASCENT,
            theme.title_size,
            600,
            tw,
            Anchor::Start,
            0.0,
            theme.text,
        ));
        top += theme.title_size * LINE_HEIGHT + theme.label_gap;
    }
    top
}

/// Highlight dots for line, area and bar series.
fn highlight_dots(h: Highlights, series: &[SeriesGeometry], theme: &Theme) -> Vec<HighlightDot> {
    let mut out = Vec::new();
    if !h.any() {
        return out;
    }
    for g in series {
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

/// Chooses the x label rotation and stride (see the module docs).
#[must_use]
pub fn solve_rotation(spacing: f32, max_width: f32, line_h: f32, gap: f32, count: usize) -> (f32, usize) {
    if count <= 1 || !spacing.is_finite() || spacing <= 0.0 {
        return (0.0, 1);
    }
    let sin45 = std::f32::consts::FRAC_1_SQRT_2;
    for stride in 1..=count {
        let room = spacing * stride as f32;
        if max_width + gap <= room {
            return (0.0, stride);
        }
        if line_h + gap <= room * sin45 {
            return (-45.0, stride);
        }
        if line_h + gap <= room {
            return (-90.0, stride);
        }
    }
    (-90.0, count)
}

/// X domain for the scale kind.
fn x_domain(chart: &Chart, clean: &[CleanSeries], kind: ScaleKind, n_categories: usize) -> (f64, f64) {
    if kind == ScaleKind::Categorical {
        let n = clean
            .iter()
            .filter_map(CleanSeries::x_extent)
            .map(|(_, hi)| clamp_f64(hi, 0.0, chart.limits.max_categories as f64) as usize + 1)
            .max()
            .unwrap_or(0)
            .max(n_categories)
            .clamp(1, chart.limits.max_categories.max(1));
        return (0.0, (n - 1) as f64);
    }
    let ext = union(clean.iter().filter_map(CleanSeries::x_extent));
    let (lo, hi) = ext.unwrap_or((0.0, 1.0));
    let (fmin, fmax) = chart.x_axis.fixed_bounds();
    (fmin.unwrap_or(lo), fmax.unwrap_or(hi))
}

/// Y domain: data extents (or stacked sums), zero for bars and areas,
/// fixed bounds, and nice rounding for linear scales.
fn y_domain(chart: &Chart, clean: &[CleanSeries], stacks: Option<&(f64, f64)>, kind: ScaleKind) -> (f64, f64) {
    let mut ext = union(clean.iter().filter_map(CleanSeries::y_extent));
    if let Some(&(lo, hi)) = stacks {
        ext = union(ext.into_iter().chain([(lo, hi)]));
    }
    let (mut lo, mut hi) = ext.unwrap_or((0.0, 1.0));
    let zero_marks: &[Mark] = if chart.sparkline {
        &[Mark::Bar]
    } else {
        &[Mark::Bar, Mark::Area]
    };
    let wants_zero = chart.y_axis.includes_zero() || chart.series.iter().any(|s| zero_marks.contains(&s.mark()));
    if wants_zero && kind != ScaleKind::Log {
        lo = lo.min(0.0);
        hi = hi.max(0.0);
    }
    let (fmin, fmax) = chart.y_axis.fixed_bounds();
    if kind == ScaleKind::Linear && fmin.is_none() && fmax.is_none() && !chart.sparkline {
        let probe = Scale::new(kind, (lo, hi), (0.0, 1.0));
        let (dlo, dhi) = probe.domain();
        let (nlo, nhi, _) = nice_domain(dlo, dhi, chart.y_axis.tick_hint());
        return (nlo, nhi);
    }
    (fmin.unwrap_or(lo), fmax.unwrap_or(hi))
}

/// Widens a linear or time `domain` so that `r` pixels fit at both ends of
/// a `len`-pixel range. Other scale kinds are returned unchanged.
fn pad_domain(kind: ScaleKind, domain: (f64, f64), r: f32, len: f32) -> (f64, f64) {
    if !matches!(kind, ScaleKind::Linear | ScaleKind::Time) || len.is_nan() || len <= 4.0 * r {
        return domain;
    }
    let (lo, hi) = Scale::new(kind, domain, (0.0, 1.0)).domain();
    let pad = (hi - lo) * f64::from(r) / f64::from(len - 2.0 * r);
    let limit = crate::scale::MAX_DOMAIN;
    (clamp_f64(lo - pad, -limit, limit), clamp_f64(hi + pad, -limit, limit))
}

/// Union of extents.
fn union(it: impl Iterator<Item = (f64, f64)>) -> Option<(f64, f64)> {
    it.fold(None, |acc, (lo, hi)| match acc {
        None => Some((lo, hi)),
        Some((a, b)) => Some((a.min(lo), b.max(hi))),
    })
}

/// Lowest negative and highest positive stacked sums over all categories.
fn stack_extents(chart: &Chart, clean: &[CleanSeries], max_categories: usize) -> (f64, f64) {
    let mut pos = vec![0.0f64; max_categories.min(1 << 20)];
    let mut neg = pos.clone();
    for (s, c) in chart.series.iter().zip(clean) {
        if s.mark() != Mark::Bar {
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
    pub(crate) icon: Option<Arc<SvgDocument>>,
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
    let row_h = theme.label_size * LINE_HEIGHT;
    let (x_start, x_end) = (theme.padding, (w - theme.padding).max(theme.padding + 1.0));
    let (mut x, mut row) = (x_start, 0usize);
    for item in items {
        let name = truncate_chars(item.name, chart.limits.max_label_chars);
        let tw = text.width(&name, theme.label_size, 400);
        let entry_w = SWATCH + 6.0 + tw + 16.0;
        if x > x_start && x + entry_w > x_end {
            row += 1;
            x = x_start;
        }
        if row >= MAX_LEGEND_ROWS {
            break;
        }
        let cy = top + row as f32 * row_h + row_h / 2.0;
        labels.push(label(
            name,
            x + SWATCH + 6.0,
            cy + theme.label_size * 0.35,
            theme.label_size,
            400,
            tw,
            Anchor::Start,
            0.0,
            theme.text,
        ));
        legend.push(LegendEntry {
            series: item.series,
            slice: item.slice,
            swatch: Rect::from_xywh(x, cy - SWATCH / 2.0, SWATCH, SWATCH),
            color: item.color,
            icon: item.icon,
            label: labels.len() - 1,
        });
        x += entry_w;
    }
    let rows = if legend.is_empty() {
        0
    } else {
        (row + 1).min(MAX_LEGEND_ROWS)
    };
    top + rows as f32 * row_h + if rows > 0 { theme.label_gap * 2.0 } else { 0.0 }
}

/// Pixel geometry and hit items for every series.
fn mark_geometry(
    chart: &Chart,
    clean: &[CleanSeries],
    state: Option<&ChartState>,
    theme: &Theme,
    x_scale: &Scale,
    y_scale: &Scale,
    plot: Rect,
) -> Result<(Vec<SeriesGeometry>, Vec<HitItem>), ChartError> {
    let cancel = chart.cancel.as_deref();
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
    let mut pos_acc = if chart.stacked { vec![0.0f64; n_cat] } else { Vec::new() };
    let mut neg_acc = pos_acc.clone();
    let band = x_scale.band_width();
    let group = band * (1.0 - theme.bar_group_gap);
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
    let mut out = Vec::with_capacity(clean.len());
    let mut items = Vec::new();
    for (i, (s, c)) in chart.series.iter().zip(clean).enumerate() {
        if data::is_cancelled(cancel) {
            return Err(ChartError::Cancelled);
        }
        let override_values = state
            .and_then(|st| st.values.get(i))
            .filter(|v| v.len() == c.points.len());
        let opacity = state
            .and_then(|st| st.opacity.get(i))
            .copied()
            .map_or(1.0, |o| clamp_f32(o, 0.0, 1.0));
        let value = |j: usize, y: f64| {
            override_values
                .and_then(|v| v.get(j))
                .copied()
                .filter(|v| v.is_finite())
                .unwrap_or(y)
        };
        let mut g = SeriesGeometry {
            series: i,
            mark: s.mark(),
            color: s.color_override().unwrap_or_else(|| theme.series_color(i)),
            opacity,
            points: Vec::new(),
            breaks: Vec::new(),
            radii: Vec::new(),
            bars: Vec::new(),
            bar_negative: Vec::new(),
            baseline,
            icon: None,
        };
        if s.mark() == Mark::Bar {
            let k = bar_series.iter().position(|&b| b == i).unwrap_or(0);
            let slots = if chart.stacked { 1 } else { bar_series.len().max(1) };
            let slot = group / slots as f32;
            let bar_w = slot * (1.0 - theme.bar_gap);
            let offset = if chart.stacked { 0 } else { k };
            for (j, p) in c.points.iter().enumerate() {
                let Some(cx) = x_scale.map(p.x.floor()) else { continue };
                let v = value(j, p.y);
                let (from, to) = match category_slot(p.x, n_cat).filter(|_| chart.stacked) {
                    Some(slot_i) => {
                        let acc = if v >= 0.0 {
                            pos_acc.get_mut(slot_i)
                        } else {
                            neg_acc.get_mut(slot_i)
                        };
                        match acc {
                            Some(a) => {
                                let from = *a;
                                *a += v;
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
                let x0 = cx - group / 2.0 + offset as f32 * slot + (slot - bar_w) / 2.0;
                let rect = Rect {
                    x0,
                    y0: y_from.min(y_to),
                    x1: x0 + bar_w,
                    y1: y_from.max(y_to),
                };
                items.push(HitItem {
                    series: i,
                    index: p.index,
                    x: p.x,
                    y: p.y,
                    anchor: Point::new(cx, y_to),
                    rect,
                    shape: HitShape::Rect,
                });
                g.bars.push(rect);
                g.bar_negative.push(to < from);
            }
        } else {
            let point_r = theme.point_radius.max(theme.line_width);
            let sizes = s.sizes().unwrap_or(&[]);
            let splits = s.mark().is_line() && !s.spans_gaps();
            let mut next_break = c.breaks.iter().copied().peekable();
            let mut need_break = false;
            for (j, p) in c.points.iter().enumerate() {
                while next_break.next_if(|&b| b <= j).is_some() {
                    need_break = true;
                }
                let (Some(px), Some(py)) = (x_scale.map(p.x), y_scale.map(value(j, p.y))) else {
                    // A point the scale cannot show (log of a value <= 0).
                    need_break = true;
                    continue;
                };
                if splits && need_break && !g.points.is_empty() {
                    g.breaks.push(g.points.len());
                }
                need_break = false;
                g.points.push(Point::new(px, py));
                let (r, shape) = if s.mark() == Mark::Bubble {
                    let size = sizes.get(p.index).copied().unwrap_or(0.0);
                    let r = bubble_radius(size, max_size, theme);
                    g.radii.push(r);
                    let center = Point::new(px, py);
                    (r, HitShape::Circle { center, radius: r })
                } else {
                    (point_r, HitShape::Rect)
                };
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
            if s.mark() == Mark::Scatter && g.points.len() <= MAX_ICON_MARKERS {
                g.icon = s.icon_document().cloned();
            }
        }
        out.push(g);
    }
    Ok((out, items))
}

/// Radius of a bubble of `size` when the largest size is `max_size`: the
/// circle's area grows linearly from the minimum to the maximum radius.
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
    (lo * lo + (hi * hi - lo * lo) * t).sqrt()
}

/// One SVG document holding every label, drawn through the host outliner.
fn label_document(labels: &[PlacedLabel], width: u32, height: u32, family: &str) -> Result<SvgDocument, ChartError> {
    let mut svg = String::with_capacity(256 + labels.len() * 128);
    let _ = write!(
        svg,
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{height}" viewBox="0 0 {width} {height}" font-family="{}">"#,
        escape(family)
    );
    for l in labels {
        let c = l.color;
        let _ = write!(
            svg,
            r#"<text x="{}" y="{}" font-size="{}" font-weight="{}" text-anchor="{}" fill="rgb({},{},{})" fill-opacity="{}""#,
            num(l.x),
            num(l.y),
            num(l.size),
            l.weight,
            l.anchor.keyword(),
            c.r,
            c.g,
            c.b,
            num(f32::from(c.a) / 255.0)
        );
        if l.rotation != 0.0 {
            let _ = write!(
                svg,
                r#" transform="rotate({} {} {})""#,
                num(l.rotation),
                num(l.x),
                num(l.y)
            );
        }
        svg.push('>');
        svg.push_str(&escape(&l.text));
        svg.push_str("</text>");
    }
    svg.push_str("</svg>");
    Ok(SvgDocument::parse(&svg)?)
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
        assert_eq!(solve_rotation(100.0, 40.0, 13.0, 6.0, 10), (0.0, 1));
        assert_eq!(solve_rotation(30.0, 80.0, 13.0, 6.0, 10), (-45.0, 1));
        assert_eq!(solve_rotation(20.0, 80.0, 13.0, 6.0, 10), (-90.0, 1));
        assert_eq!(solve_rotation(5.0, 80.0, 13.0, 6.0, 10), (-90.0, 4));
        assert_eq!(solve_rotation(f32::NAN, 80.0, 13.0, 6.0, 10), (0.0, 1));
    }

    #[test]
    fn escape_handles_markup_and_controls() {
        assert_eq!(escape("<a&\u{1}>"), "&lt;a&amp; &gt;");
    }

    #[test]
    fn num_formatting() {
        assert_eq!(num(1.5), "1.5");
        assert_eq!(num(-0.0001), "0");
        assert_eq!(num(f32::NAN), "0");
        assert_eq!(num(3.0), "3");
    }
}
