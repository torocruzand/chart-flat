//! Radial layout: radar and polar area charts on a radial linear scale.
//!
//! A chart with a [`Mark::Radar`] or
//! [`Mark::PolarArea`] series is laid out here
//! (pies take precedence, see [`polar`](crate::polar)). Invariants:
//!
//! * **One radial scale.** Values map to a distance from the center
//!   through a linear scale whose domain comes from the shown radial
//!   series and the y axis's options
//!   ([`Chart::y_axis`](crate::Chart::y_axis): bounds, suggested bounds,
//!   grace, zero, format, tick hint, grid); polar areas always include
//!   zero. Its ticks are the grid's rings, labelled just inside each ring
//!   beside the start spoke.
//!   [`ChartLayout::y_scale`] is that scale (range `0..=radius`), so an
//!   animated [`ChartState::y_domain`] moves the rings and the marks
//!   together.
//! * **Spokes per category.** A radar has one spoke per category (the
//!   longest series or [`Chart::categories`](crate::Chart::categories),
//!   at most `ChartLimits::max_categories`), clockwise from the first radar
//!   series' [`Series::rotation_deg`](crate::Series::rotation_deg) (12
//!   o'clock by default), named outside the rings; its rings are polygons.
//!   A polar area's slices share the circle equally, from the same start
//!   angle, on circular rings.
//! * **The frame comes from the data.** Radius, center and label room do
//!   not depend on an animation frame's values, so nothing moves but the
//!   marks.
//! * **Bounded.** Every loop is linear in the categories and drawn points
//!   (capped by `ChartLimits::max_categories`) and the ticks (capped by
//!   `ChartLimits::max_ticks`).

use std::f32::consts::{FRAC_PI_2, TAU};

use svg_flat::{Color, Point, Rect};

use crate::anim::ChartState;
use crate::data::{CleanSeries, Mark, SanitizeReport};
use crate::hit::{HitIndex, HitItem, HitShape};
use crate::layout::{
    ASCENT, Anchor, ChartLayout, LINE_HEIGHT, LegendItem, SeriesGeometry, SwatchShape, TextEngine, chrome, label,
    series_colors, truncate_chars,
};
use crate::num::clamp_f32;
use crate::scale::{Scale, ScaleKind};
use crate::theme::Theme;
use crate::{Chart, ChartError};

/// Gap between the outer ring and a spoke's label, in pixels.
pub const POINT_LABEL_GAP: f32 = 10.0;

/// Smallest radius of a radial chart, in pixels.
pub const MIN_RADIUS: f32 = 8.0;

/// A polar area slice.
#[derive(Clone, Debug, PartialEq)]
pub struct RadialSlice {
    /// Index of the value in the caller's vector.
    pub index: usize,
    /// The data value.
    pub value: f64,
    /// Start angle in radians, clockwise from 3 o'clock.
    pub start: f32,
    /// End angle in radians (`start <= end`).
    pub end: f32,
    /// Outer radius in pixels (from the drawn value).
    pub outer: f32,
    /// Fill color.
    pub color: Color,
}

/// The radial layout of a radar or polar area chart.
#[derive(Clone, Debug, PartialEq)]
pub struct RadialGeometry {
    /// Center in pixels.
    pub center: Point,
    /// Radius of the outer ring in pixels.
    pub radius: f32,
    /// Radii of the grid rings (the scale's ticks), in pixels.
    pub rings: Vec<f32>,
    /// Spoke angles in radians (radar charts; empty for polar areas).
    pub spokes: Vec<f32>,
    /// `true` when the rings are polygons through the spokes (radar),
    /// `false` for circles (polar area).
    pub polygon_rings: bool,
    /// Polar area slices (empty for radar charts).
    pub slices: Vec<RadialSlice>,
    /// Index of the polar area series, if any.
    pub polar_series: Option<usize>,
    /// Opacity of the polar area series from the drawn state.
    pub opacity: f32,
}

/// Lays out the radial series of `chart` (a polar area series when there
/// is one, else every radar series).
#[expect(clippy::too_many_lines, reason = "one pass: frame, scale, marks, labels")]
pub(crate) fn layout_radial(
    chart: &Chart,
    clean: &[CleanSeries],
    reports: Vec<SanitizeReport>,
    state: Option<&ChartState>,
    theme: Theme,
    text: &mut TextEngine<'_>,
) -> Result<ChartLayout, ChartError> {
    let (width, height) = (chart.width, chart.height);
    let (w, h) = (width as f32, height as f32);
    let limits = &chart.limits;
    let max_chars = limits.max_label_chars;
    let polar = chart.series.iter().position(|s| s.mark() == Mark::PolarArea);
    let radial = |i: usize| match polar {
        Some(p) => i == p,
        None => chart.series.get(i).is_some_and(|s| s.mark() == Mark::Radar),
    };
    let colors = series_colors(chart, &theme);
    let empty = CleanSeries::default();
    let category = |k: usize| -> String {
        chart
            .categories
            .get(k)
            .map_or_else(|| (k + 1).to_string(), |s| truncate_chars(s, max_chars))
    };
    let slice_hidden = |p: usize, k: usize| chart.is_series_hidden(p) || chart.is_slice_hidden(k);

    // Title, subtitle and legend: one entry per radar series, or per polar
    // area slice.
    let mut labels = Vec::new();
    let mut legend = Vec::new();
    let names: Vec<String> = match polar {
        Some(p) => clean
            .get(p)
            .unwrap_or(&empty)
            .points
            .iter()
            .map(|q| category(q.index))
            .collect(),
        None => Vec::new(),
    };
    let items: Vec<LegendItem<'_>> = match polar {
        Some(p) => clean
            .get(p)
            .unwrap_or(&empty)
            .points
            .iter()
            .zip(&names)
            .map(|(q, name)| LegendItem {
                series: p,
                slice: Some(q.index),
                name,
                color: theme.series_color(q.index),
                shape: SwatchShape::Square,
                icon: None,
                hidden: slice_hidden(p, q.index),
            })
            .collect(),
        None => chart
            .series
            .iter()
            .enumerate()
            .filter(|&(i, _)| radial(i))
            .map(|(i, s)| LegendItem {
                series: i,
                slice: None,
                name: s.name(),
                color: colors.get(i).copied().unwrap_or_else(|| theme.series_color(i)),
                shape: SwatchShape::Line,
                icon: s.icon_document().cloned(),
                hidden: chart.is_series_hidden(i),
            })
            .collect(),
    };
    let insets = chrome(chart, &theme, text, &mut labels, &mut legend, items, w, h);
    let header_labels = labels.len();
    let plot = Rect {
        x0: insets.left,
        y0: insets.top,
        x1: (w - insets.right).max(insets.left + 1.0),
        y1: (h - insets.bottom).max(insets.top + 1.0),
    };

    // The radial scale's domain from the shown radial series (hidden
    // slices count as 0).
    let shown: Vec<bool> = (0..chart.series.len())
        .map(|i| radial(i) && !chart.is_series_hidden(i))
        .collect();
    let mut ext: Option<(f64, f64)> = None;
    for (i, c) in clean.iter().enumerate() {
        if !shown.get(i).copied().unwrap_or(false) {
            continue;
        }
        for q in &c.points {
            let v = if polar.is_some() && slice_hidden(i, q.index) {
                0.0
            } else {
                q.y
            };
            ext = Some(ext.map_or((v, v), |(a, b)| (a.min(v), b.max(v))));
        }
    }
    let axis = &chart.y_axis;
    let (mut lo, mut hi) = ext.unwrap_or((0.0, 1.0));
    if let (Some(v), _) = axis.suggested_bounds() {
        lo = lo.min(v);
    }
    if let (_, Some(v)) = axis.suggested_bounds() {
        hi = hi.max(v);
    }
    if polar.is_some() || axis.includes_zero() {
        lo = lo.min(0.0);
    }
    let grace = axis.grace_fraction();
    if grace > 0.0 {
        hi += (hi - lo).abs().max(1.0) * grace;
    }
    let (fmin, fmax) = axis.fixed_bounds();
    let hint = axis.tick_hint().clamp(2, 6);
    let (domain, step) = if fmin.is_none() && fmax.is_none() {
        let (dlo, dhi) = Scale::new(ScaleKind::Linear, (lo, hi), (0.0, 1.0)).domain();
        let (nlo, nhi, step) = crate::scale::nice_domain(dlo, dhi, hint);
        ((nlo, nhi), Some(step))
    } else {
        ((fmin.unwrap_or(lo), fmax.unwrap_or(hi)), None)
    };
    let ticks = crate::layout::radial_ticks(
        axis,
        domain,
        step,
        hint,
        limits.max_ticks.max(2),
        max_chars,
        theme.tick_size,
        text,
    );

    // Spokes (radar) or slices (polar area), from the first radial
    // series' start angle.
    let start = chart
        .series
        .iter()
        .enumerate()
        .find(|&(i, _)| radial(i))
        .map_or(-FRAC_PI_2, |(_, s)| {
            let a = (s.rotation_degrees() as f32).to_radians();
            if a.is_finite() { a } else { -FRAC_PI_2 }
        });
    let n_spokes = match polar {
        Some(p) => clean.get(p).map_or(0, |c| c.points.len()),
        None => clean
            .iter()
            .enumerate()
            .filter(|&(i, _)| radial(i))
            .filter_map(|(_, c)| c.points.iter().map(|q| q.index + 1).max())
            .max()
            .unwrap_or(0)
            .max(chart.categories.len()),
    }
    .min(limits.max_categories);
    let step_angle = if n_spokes > 0 { TAU / n_spokes as f32 } else { TAU };
    let angle = |k: usize| start + k as f32 * step_angle;

    // The radius leaves room for the spokes' names (radar).
    let lh = theme.label_size * LINE_HEIGHT;
    let spoke_names: Vec<(String, f32)> = if polar.is_none() {
        (0..n_spokes)
            .map(|k| {
                let s = category(k);
                let tw = text.width(&s, theme.label_size, 400);
                (s, tw)
            })
            .collect()
    } else {
        Vec::new()
    };
    let name_w = spoke_names.iter().map(|n| n.1).fold(0.0, f32::max);
    let room_x = if spoke_names.is_empty() {
        2.0
    } else {
        name_w + POINT_LABEL_GAP + 4.0
    };
    let room_y = if spoke_names.is_empty() {
        2.0
    } else {
        lh + POINT_LABEL_GAP
    };
    let radius = ((plot.width() / 2.0 - room_x).min(plot.height() / 2.0 - room_y)).max(MIN_RADIUS);
    let center = Point::new((plot.x0 + plot.x1) / 2.0, (plot.y0 + plot.y1) / 2.0);
    // An animation frame may carry its own domain (a legend toggle).
    let domain = state
        .and_then(|st| st.y_domain)
        .filter(|&d| crate::anim::valid_domain(d))
        .unwrap_or(domain);
    let scale = Scale::new(ScaleKind::Linear, domain, (0.0, f64::from(radius)));
    let dist = |v: f64| scale.map(v).map_or(0.0, |r| clamp_f32(r, 0.0, radius * 2.0));
    let at = |r: f32, a: f32| Point::new(center.x + r * a.cos(), center.y + r * a.sin());

    // Rings, labelled along the start spoke.
    let mut rings = Vec::new();
    // Ring labels closer than a label height to the last kept one are left
    // out (their rings stay).
    let mut last_label: Option<f32> = None;
    let tick_h = theme.tick_size * LINE_HEIGHT;
    for (value, s, tw) in ticks {
        let r = dist(value);
        if r <= 0.5 || r > radius + 0.5 {
            continue;
        }
        rings.push(r);
        if s.is_empty() || last_label.is_some_and(|l| (r - l).abs() < tick_h) {
            continue;
        }
        last_label = Some(r);
        // Just inside the ring, beside the start spoke: clear of the
        // spoke names outside the outer ring.
        let p = at(r - theme.tick_size * 0.8, start);
        labels.push(label(
            s,
            p.x + 4.0,
            p.y + theme.tick_size * 0.35,
            theme.tick_size,
            400,
            tw,
            Anchor::Start,
            0.0,
            theme.text_muted,
        ));
    }
    if rings.last().is_none_or(|&r| r < radius - 0.5) {
        rings.push(radius);
    }

    // Spoke names outside the outer ring, every `stride`-th one when
    // their boxes would overlap (many spokes on a small chart).
    let placed: Vec<(String, f32, Point, f32, Anchor, Rect)> = spoke_names
        .into_iter()
        .enumerate()
        .map(|(k, (s, tw))| {
            let a = angle(k);
            let (sin, cos) = a.sin_cos();
            let p = at(radius + POINT_LABEL_GAP, a);
            let (anchor, x0) = if cos > 0.3 {
                (Anchor::Start, p.x)
            } else if cos < -0.3 {
                (Anchor::End, p.x - tw)
            } else {
                (Anchor::Middle, p.x - tw / 2.0)
            };
            let y = p.y + theme.label_size * 0.35 + sin * theme.label_size * 0.45;
            let bounds = Rect::from_xywh(x0, y - theme.label_size * ASCENT, tw, theme.label_size * LINE_HEIGHT);
            (s, tw, p, y, anchor, bounds)
        })
        .collect();
    let stride = spoke_stride(&placed.iter().map(|l| l.5).collect::<Vec<_>>());
    for (k, (s, tw, p, y, anchor, _)) in placed.into_iter().enumerate() {
        if k % stride != 0 {
            continue;
        }
        labels.push(label(
            s,
            p.x,
            y,
            theme.label_size,
            400,
            tw,
            anchor,
            0.0,
            theme.text_muted,
        ));
    }

    // Marks.
    let presence = |i: usize| {
        state
            .and_then(|st| st.visibility.get(i))
            .copied()
            .filter(|v| v.is_finite())
            .map_or(if chart.is_series_hidden(i) { 0.0 } else { 1.0 }, |v| {
                clamp_f32(v, 0.0, 1.0)
            })
    };
    let opacity_of = |i: usize| {
        state
            .and_then(|st| st.opacity.get(i))
            .copied()
            .map_or(1.0, |o| clamp_f32(o, 0.0, 1.0))
            * presence(i)
    };
    let mut series = Vec::with_capacity(chart.series.len());
    let mut items = Vec::new();
    let mut slices = Vec::new();
    let point_r = theme.point_radius.max(theme.line_width);
    for (i, s) in chart.series.iter().enumerate() {
        if crate::data::is_cancelled(chart.cancel.as_deref()) {
            return Err(ChartError::Cancelled);
        }
        let c = clean.get(i).unwrap_or(&empty);
        let drawn = state
            .and_then(|st| st.values.get(i))
            .filter(|v| v.len() == c.points.len());
        let value = |j: usize, y: f64| {
            drawn
                .and_then(|d| d.get(j))
                .copied()
                .filter(|v| v.is_finite())
                .unwrap_or(y)
        };
        let mut g = SeriesGeometry {
            series: i,
            mark: s.mark(),
            color: colors.get(i).copied().unwrap_or_else(|| theme.series_color(i)),
            opacity: opacity_of(i),
            points: Vec::new(),
            values: Vec::new(),
            breaks: Vec::new(),
            radii: Vec::new(),
            bars: Vec::new(),
            bar_negative: Vec::new(),
            bar_round: Vec::new(),
            baseline: center.y,
            icon: None,
            intervals: Vec::new(),
            interval_style: crate::IntervalStyle::ErrorBars,
        };
        if radial(i) && Some(i) == polar {
            for (j, q) in c.points.iter().enumerate().take(n_spokes) {
                let data = if slice_hidden(i, q.index) { 0.0 } else { q.y };
                let v = value(j, data).max(0.0);
                let outer = dist(v);
                let (a0, a1) = (angle(j), angle(j + 1));
                slices.push(RadialSlice {
                    index: q.index,
                    value: q.y,
                    start: a0,
                    end: a1,
                    outer,
                    color: theme.series_color(q.index),
                });
                if outer > 0.0 && !slice_hidden(i, q.index) {
                    items.push(HitItem {
                        series: i,
                        index: q.index,
                        x: q.index as f64,
                        y: q.y,
                        anchor: at(outer * 0.62, (a0 + a1) / 2.0),
                        rect: crate::polar::sector_bounds(center, 0.0, outer, a0, a1),
                        shape: HitShape::Sector {
                            center,
                            inner: 0.0,
                            outer,
                            start: a0,
                            end: a1,
                        },
                    });
                }
            }
        } else if radial(i) && g.opacity > 0.0 {
            for (j, q) in c.points.iter().enumerate() {
                if q.index >= n_spokes {
                    continue;
                }
                let v = value(j, q.y);
                let p = at(dist(v), angle(q.index));
                g.points.push(p);
                g.values.push(v);
                if !chart.is_series_hidden(i) {
                    items.push(HitItem {
                        series: i,
                        index: q.index,
                        x: q.index as f64,
                        y: q.y,
                        anchor: p,
                        rect: Rect::from_xywh(p.x - point_r, p.y - point_r, 2.0 * point_r, 2.0 * point_r),
                        shape: HitShape::Rect,
                    });
                }
            }
        }
        series.push(g);
    }
    let opacity = polar.map_or(1.0, opacity_of);
    let canvas = Rect::from_xywh(0.0, 0.0, w, h);
    let hit = HitIndex::build(canvas, items);
    let spokes = if polar.is_some() {
        Vec::new()
    } else {
        (0..n_spokes).map(angle).collect()
    };
    let x_scale = Scale::new(
        ScaleKind::Categorical,
        (0.0, n_spokes.saturating_sub(1) as f64),
        (f64::from(plot.x0), f64::from(plot.x1)),
    );
    let base = Point::new(center.x, center.y);
    let _ = ASCENT;
    Ok(ChartLayout {
        width,
        height,
        plot,
        mark_area: canvas,
        x_scale,
        y_scale: scale,
        y2_scale: None,
        grid: Vec::new(),
        baseline: (base, base),
        labels,
        x_label_rotation: 0.0,
        x_label_stride: 1,
        legend,
        series,
        annotations: Vec::new(),
        references: Vec::new(),
        highlights: Vec::new(),
        bubble_order: Vec::new(),
        pie: None,
        radial: Some(RadialGeometry {
            center,
            radius,
            rings,
            spokes,
            polygon_rings: polar.is_none(),
            slices,
            polar_series: polar,
            opacity,
        }),
        sparkline: false,
        horizontal: false,
        reports,
        theme,
        hit,
        pie_frame: None,
        header_labels,
        grid_dash: Vec::new(),
        decor: Vec::new(),
        y_formats: [axis.number_format(), crate::NumberFormat::Plain],
        y_steps: [0.0; 2],
        crosshair: Some(false),
        data_labels: Vec::new(),
    })
}

/// Gap kept between two spoke names, in pixels.
const SPOKE_LABEL_GAP: f32 = 2.0;

/// The smallest stride at which every kept spoke name (indices `0`,
/// `stride`, `2 * stride`, …) clears its neighbours, the last one wrapping
/// around to the first. Pairwise checks of neighbours only: `n / stride`
/// boxes per stride, `O(n log n)` in all.
pub(crate) fn spoke_stride(boxes: &[Rect]) -> usize {
    let n = boxes.len();
    let clear = |a: &Rect, b: &Rect| {
        a.x1 + SPOKE_LABEL_GAP <= b.x0
            || b.x1 + SPOKE_LABEL_GAP <= a.x0
            || a.y1 + SPOKE_LABEL_GAP <= b.y0
            || b.y1 + SPOKE_LABEL_GAP <= a.y0
    };
    (1..n.max(1))
        .find(|&stride| {
            let kept: Vec<&Rect> = boxes.iter().step_by(stride).collect();
            let pairs = kept.windows(2).all(|w| match w {
                [a, b] => clear(a, b),
                _ => true,
            });
            let wrap = match (kept.first(), kept.last()) {
                (Some(a), Some(b)) if kept.len() > 2 => clear(a, b),
                _ => true,
            };
            pairs && wrap
        })
        .unwrap_or(n.max(1))
}
