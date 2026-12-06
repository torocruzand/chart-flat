//! Tooltips: the card drawn over the hovered mark, Chart.js style.
//!
//! A host passes the pointer position with
//! [`Chart::tooltip_at`](crate::Chart::tooltip_at). The marks it selects
//! (see [`TooltipMode`]) get one compact, translucent card: a title (the
//! category, x value or slice name) and one row per mark (a swatch in the
//! series color, the series name and the value). The card is drawn last,
//! over everything else, by every output: [`VectorScene`], PNG and SVG.
//! Invariants:
//!
//! * **The card never leaves the canvas.** Candidate places around the
//!   hovered mark (on a pie or donut first just outside the ring on the
//!   slice's side; then right or left of it, above or below, then
//!   centered) are clamped [`EDGE_MARGIN`] inside the canvas; the first
//!   that covers none of the mark, the ring, a donut's center callout, the
//!   crosshair, the title and legend rows, direct value labels, slice
//!   labels and tick labels wins, else the one covering the least
//!   (weighted in that order).
//! * **Frames follow the hover.** During an animation frame the card
//!   belongs to the most strongly hovered mark of the frame's
//!   [`ChartState::hover`](crate::ChartState::hover) and fades with it. When the canvas is too
//!   small, the padding shrinks (down to [`MIN_PADDING`]), rows that do not
//!   fit are dropped (the hovered one is kept), text is shortened with an
//!   ellipsis, and when even that cannot fit, no card is drawn.
//! * **Bounded text.** Names and categories are truncated to
//!   [`ChartLimits::max_label_chars`](crate::ChartLimits::max_label_chars);
//!   shortening runs at most [`MAX_FIT_ROUNDS`] measurements per line; at
//!   most one row per series.
//! * **Text needs a host font.** Without a
//!   [`GlyphOutliner`](svg_flat::GlyphOutliner) the card and swatches are
//!   drawn and sized with the layout's width estimate, but the text is
//!   not, the rule every label follows.
//! * **Cheap per pointer move.** Setting the pointer keeps the chart's
//!   cached layout: a card costs one hit-test query, a pass over the hit
//!   items in index mode, and a few measurements.
//!
//! [`VectorScene`]: svg_flat::VectorScene

use svg_flat::{Color, Point, Rect};

use crate::hit::HitResult;
use crate::layout::{ASCENT, Anchor, ChartLayout, LINE_HEIGHT, PlacedLabel, TextEngine, label, truncate_chars};
use crate::scale::{ScaleKind, format_time};
use crate::{Chart, layout};

/// Smallest padding a card shrinks to on a small canvas, in pixels.
pub const MIN_PADDING: f32 = 4.0;

/// Smallest distance between the card and the canvas edges, in pixels.
pub const EDGE_MARGIN: f32 = 2.0;

/// Most measurements spent shortening one line of text.
pub const MAX_FIT_ROUNDS: usize = 8;

/// Gap between a swatch and its text, in pixels.
const SWATCH_GAP: f32 = 6.0;

/// Which marks a pointer selects, for the tooltip and the hover emphasis
/// (see [`Chart::tooltip_mode`](crate::Chart::tooltip_mode)).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum TooltipMode {
    /// Index mode when every shown series is a line, area or bar series,
    /// nearest mode otherwise (scatter, bubble, pie and mixed charts).
    #[default]
    Auto,
    /// The mark nearest to the pointer (Chart.js `mode: 'nearest'`).
    Nearest,
    /// The nearest mark and the point at the same x (or category) of every
    /// other shown line, area and bar series, in one card (Chart.js
    /// `mode: 'index'`).
    Index,
}

/// The tooltip card over the hovered marks (see
/// [`Chart::tooltip`](crate::Chart::tooltip)).
#[derive(Clone, Debug, PartialEq)]
pub struct Tooltip {
    /// The mark nearest to the pointer.
    pub target: HitResult,
    /// Every mark with a row, in row order (the nearest one included).
    pub targets: Vec<HitResult>,
    /// The card, inside the canvas.
    pub card: Rect,
    /// One series color swatch per row: its box and color.
    pub swatches: Vec<(Rect, Color)>,
    /// The title (when there is one), then one label per row (their
    /// colors already carry [`opacity`](Self::opacity)).
    pub labels: Vec<PlacedLabel>,
    /// Opacity of the whole card: 1, or the hover emphasis of the mark it
    /// follows during an animation frame.
    pub opacity: f32,
}

/// The card for the marks under `at` in `layout`, or `None` when nothing
/// is hit or the card cannot fit the canvas.
pub(crate) fn tooltip(chart: &Chart, layout: &ChartLayout, at: (f32, f32)) -> Option<Tooltip> {
    let hit = layout.hit_test(at.0, at.1)?;
    card(chart, layout, hit, 1.0)
}

/// The card for the mark `hit` (a focused mark), at full strength.
pub(crate) fn hit_tooltip(chart: &Chart, layout: &ChartLayout, hit: HitResult) -> Option<Tooltip> {
    card(chart, layout, hit, 1.0)
}

/// The card for an animation frame: it follows the frame's most strongly
/// hovered mark ([`ChartState::hover`](crate::ChartState::hover)) and fades
/// with its emphasis, so a hover moving between marks moves the card with
/// it instead of showing the destination from the first frame. Without
/// hover entries it is the card of `fallback` (the focused mark, or the
/// mark under the pointer).
pub(crate) fn frame_tooltip(
    chart: &Chart,
    layout: &ChartLayout,
    fallback: Option<HitResult>,
    hover: &[crate::anim::Hover],
) -> Option<Tooltip> {
    let strongest = hover
        .iter()
        .take(crate::anim::MAX_HOVER_MARKS)
        .map(|h| (h, crate::hover::amount(std::slice::from_ref(h), h.series, h.index)))
        .filter(|(_, a)| *a > 0.0)
        .fold(None, |best: Option<(&crate::anim::Hover, f32)>, (h, a)| match best {
            Some((_, b)) if b >= a => best,
            _ => Some((h, a)),
        });
    let Some((h, amount)) = strongest else {
        return fallback.and_then(|hit| card(chart, layout, hit, 1.0));
    };
    let item = layout
        .hit
        .items()
        .find(|i| (i.series, i.index) == (h.series, h.index))?;
    let hit = HitResult {
        series: item.series,
        index: item.index,
        x: item.x,
        y: item.y,
        anchor: item.anchor,
        distance: 0.0,
    };
    card(chart, layout, hit, amount)
}

/// The card for the hovered mark `hit` (and, in index mode, its x
/// neighbours), at `opacity`.
#[expect(clippy::too_many_lines, reason = "measure, fit and place in one pass")]
fn card(chart: &Chart, layout: &ChartLayout, hit: HitResult, opacity: f32) -> Option<Tooltip> {
    let opacity = crate::num::clamp_f32(opacity, 0.0, 1.0);
    let mut targets = crate::hover::targets_around(chart, layout, hit);
    // Rows in series order (the hovered row too), as Chart.js lists them.
    targets.sort_by_key(|t| (t.series, t.index));
    let title = title_of(chart, layout, &hit);
    let mut rows: Vec<(HitResult, String, Color)> = targets
        .iter()
        .filter_map(|t| row_of(chart, layout, t).map(|(text, color)| (*t, text, color)))
        .collect();
    if rows.is_empty() {
        return None;
    }
    let style = layout.theme.tooltip.sanitized();
    let mut text = TextEngine::new(chart.outliner_ref(), &layout.theme.font_family, &chart.widths);
    let (cw, ch) = (layout.width as f32, layout.height as f32);
    let (room_w, room_h) = (cw - 2.0 * EDGE_MARGIN, ch - 2.0 * EDGE_MARGIN);
    let bw = style.border_width;
    let (title_lh, body_lh) = (style.title_size * LINE_HEIGHT, style.body_size * LINE_HEIGHT);
    let row_h = body_lh.max(style.swatch);

    // Padding: as styled, reduced to what the canvas leaves (at least one
    // row and its swatch must fit).
    let pad_y = style.padding_y.min((room_h - row_h) / 2.0 - bw).max(MIN_PADDING);
    let pad_x = style
        .padding_x
        .min((room_w - style.swatch - SWATCH_GAP - style.body_size) / 2.0 - bw)
        .max(MIN_PADDING);
    let (ix, iy) = (pad_x + bw, pad_y + bw);
    let content_w = room_w - 2.0 * ix;
    // Rows that fit the height; the hovered row is always kept.
    let fit_rows = crate::num::to_count(
        (room_h - 2.0 * iy + style.line_gap) / (row_h + style.line_gap),
        rows.len(),
    )
    .max(1);
    if rows.len() > fit_rows {
        let keep = rows.iter().position(|r| r.0 == hit).unwrap_or(0);
        let start = keep.saturating_sub(fit_rows - 1).min(rows.len() - fit_rows);
        rows = rows.into_iter().skip(start).take(fit_rows).collect();
    }
    let body_room = content_w - style.swatch - SWATCH_GAP;
    let mut fitted = Vec::with_capacity(rows.len());
    for (t, s, color) in rows {
        let (s, w) = fit(&mut text, s, body_room, style.body_size, 400)?;
        fitted.push((t, s, w, color));
    }
    let rows_h = fitted.len() as f32 * row_h + (fitted.len().saturating_sub(1)) as f32 * style.line_gap;
    let mut title = (!title.is_empty())
        .then(|| fit(&mut text, title, content_w, style.title_size, 600))
        .flatten();
    // The title is dropped first when the card is too tall.
    if title.is_some() && 2.0 * iy + title_lh + style.line_gap + rows_h > room_h {
        title = None;
    }
    let text_h = rows_h + title.as_ref().map_or(0.0, |_| title_lh + style.line_gap);
    let widest_row = fitted.iter().map(|r| r.2).fold(0.0, f32::max);
    let (w, h) = (
        2.0 * ix
            + title
                .as_ref()
                .map_or(0.0, |t| t.1)
                .max(style.swatch + SWATCH_GAP + widest_row),
        2.0 * iy + text_h,
    );
    if !(w <= room_w && h <= room_h && w.is_finite() && h.is_finite()) {
        return None;
    }

    let (x0, y0) = place(chart, layout, &hit, w, h, style.offset, opacity);
    let card = Rect::from_xywh(x0, y0, w, h);
    let (tx, mut top) = (x0 + ix, y0 + iy);
    let mut labels = Vec::with_capacity(fitted.len() + 1);
    if let Some((t, tw)) = title {
        let size = style.title_size;
        labels.push(label(
            t,
            tx,
            top + size * ASCENT,
            size,
            600,
            tw,
            Anchor::Start,
            0.0,
            style.title.with_opacity(opacity),
        ));
        top += title_lh + style.line_gap;
    }
    let size = style.body_size;
    let mut swatches = Vec::with_capacity(fitted.len());
    let mut shown = Vec::with_capacity(fitted.len());
    for (t, s, tw, color) in fitted {
        let mid = top + row_h / 2.0;
        let baseline = mid - body_lh / 2.0 + size * ASCENT;
        labels.push(label(
            s,
            tx + style.swatch + SWATCH_GAP,
            baseline,
            size,
            400,
            tw,
            Anchor::Start,
            0.0,
            style.text.with_opacity(opacity),
        ));
        swatches.push((
            Rect::from_xywh(tx, mid - style.swatch / 2.0, style.swatch, style.swatch),
            color.with_opacity(opacity),
        ));
        shown.push(t);
        top += row_h + style.line_gap;
    }
    Some(Tooltip {
        target: hit,
        targets: shown,
        card,
        swatches,
        labels,
        opacity,
    })
}

/// Something a card should not cover, and how much covering it costs per
/// pixel.
enum Obstacle {
    Rect(Rect, f32),
    Disc(Point, f32, f32),
}

impl Obstacle {
    /// The cost of a card at `card`.
    fn cost(&self, card: &Rect) -> f32 {
        match *self {
            Obstacle::Rect(r, w) => overlap(card, &r) * w,
            Obstacle::Disc(c, radius, w) => disc_overlap(card, c, radius) * w,
        }
    }
}

/// Places a `w × h` card near the hovered mark: the first candidate that,
/// clamped inside the canvas, covers none of the obstacles
/// ([`obstacles`]), else the candidate covering the least. On a pie or
/// donut the card starts just outside the (popped-out) ring on the slice's
/// side; elsewhere right and above the mark, then left, below, beside and
/// centered.
fn place(chart: &Chart, layout: &ChartLayout, hit: &HitResult, w: f32, h: f32, gap: f32, pop: f32) -> (f32, f32) {
    let (cw, ch) = (layout.width as f32, layout.height as f32);
    let avoid = obstacles(chart, layout, hit, gap, pop);
    let anchor = hit.anchor;
    let (right, left) = (anchor.x + gap, anchor.x - gap - w);
    let (above, below) = (anchor.y - gap - h, anchor.y + gap);
    let (mid_x, mid_y) = (anchor.x - w / 2.0, anchor.y - h / 2.0);
    let mut candidates = Vec::with_capacity(RING_STEPS + 8);
    // On a pie: beyond the rim along the slice's middle angle first, then
    // swinging around the ring 20° at a time either way, so the card stays
    // outside the ring and off the title wherever there is room.
    for k in 0..RING_STEPS {
        let turn = (k.div_ceil(2) as f32) * if k % 2 == 1 { 1.0 } else { -1.0 };
        let Some((out, dir)) = outside_ring(layout, hit, gap, pop, turn * 20f32.to_radians()) else {
            break;
        };
        // The card's near corner (or edge, near the axes) touches that point.
        let x = if dir.x.abs() < 0.35 {
            out.x - w / 2.0
        } else if dir.x > 0.0 {
            out.x
        } else {
            out.x - w
        };
        let y = if dir.y.abs() < 0.35 {
            out.y - h / 2.0
        } else if dir.y > 0.0 {
            out.y
        } else {
            out.y - h
        };
        candidates.push((x, y));
    }
    candidates.extend([
        (right, above),
        (left, above),
        (right, below),
        (left, below),
        (right, mid_y),
        (left, mid_y),
        (mid_x, above),
        (mid_x, below),
    ]);
    let mut best: Option<((f32, f32), f32)> = None;
    for (x, y) in candidates {
        // The card fits the room (checked by the caller), so this holds.
        let x = crate::num::clamp_f32(x, EDGE_MARGIN, cw - EDGE_MARGIN - w);
        let y = crate::num::clamp_f32(y, EDGE_MARGIN, ch - EDGE_MARGIN - h);
        let card = Rect::from_xywh(x, y, w, h);
        let cost: f32 = avoid.iter().map(|o| o.cost(&card)).sum();
        if cost <= 0.0 {
            return (x, y);
        }
        if best.is_none_or(|(_, c)| cost < c) {
            best = Some(((x, y), cost));
        }
    }
    best.map_or((EDGE_MARGIN, EDGE_MARGIN), |(p, _)| p)
}

/// Places tried around a pie's ring: the slice's middle angle, then up to
/// 160° either way in 20° steps.
const RING_STEPS: usize = 17;

/// For a slice: the point `gap` pixels past the popped-out rim at its
/// middle angle turned by `turn` radians, and that direction.
fn outside_ring(layout: &ChartLayout, hit: &HitResult, gap: f32, pop: f32, turn: f32) -> Option<(Point, Point)> {
    let pie = layout.pie.as_ref()?;
    let s = pie.slices.iter().find(|s| s.index == hit.index)?;
    let mid = (s.start + s.end) / 2.0 + turn;
    let (sin, cos) = mid.sin_cos();
    let r = pie.outer + pop * layout.theme.hover.slice_offset + gap;
    Some((
        Point::new(pie.center.x + r * cos, pie.center.y + r * sin),
        Point::new(cos, sin),
    ))
}

/// What a card should not cover, with weights per covered pixel: the
/// hovered mark (most), the pie or donut ring, a donut's callout, the
/// crosshair, the title and legend, direct value labels, slice labels.
fn obstacles(chart: &Chart, layout: &ChartLayout, hit: &HitResult, gap: f32, pop: f32) -> Vec<Obstacle> {
    let anchor = hit.anchor;
    let reach = (gap - 1.0).max(1.0);
    let mut out = vec![Obstacle::Rect(
        Rect::from_xywh(anchor.x - reach, anchor.y - reach, 2.0 * reach, 2.0 * reach),
        100.0,
    )];
    let header = layout
        .labels
        .iter()
        .take(layout.header_labels)
        .map(|l| l.bounds)
        .chain(layout.legend.iter().map(|e| e.bounds));
    out.extend(header.map(|r| Obstacle::Rect(r, 1.0)));
    // Tick labels and other plot labels matter least, but still count.
    out.extend(
        layout
            .labels
            .iter()
            .skip(layout.header_labels)
            .map(|l| Obstacle::Rect(l.bounds, 0.25)),
    );
    out.extend(
        layout
            .data_labels
            .iter()
            .filter_map(|&i| layout.labels.get(i))
            .map(|l| Obstacle::Rect(l.bounds, 1.0)),
    );
    // The crosshair the hovered mark draws.
    if layout.pie.is_none()
        && let Some(g) = chart.series.get(hit.series)
        && crate::hover::crosshair_for(layout, g.mark())
    {
        let p = layout.plot;
        out.push(Obstacle::Rect(
            Rect::from_xywh(anchor.x - 2.0, p.y0, 4.0, p.height()),
            3.0,
        ));
    }
    if let Some(pie) = &layout.pie {
        // The ring itself (the hovered slice popped out), then the labels.
        out.push(Obstacle::Disc(
            pie.center,
            pie.outer + pop * layout.theme.hover.slice_offset + 1.0,
            5.0,
        ));
        out.extend(
            pie.slices
                .iter()
                .filter_map(|s| s.outside_label)
                .filter_map(|i| layout.labels.get(i))
                .map(|l| Obstacle::Rect(l.bounds, 0.5)),
        );
        out.extend(
            pie.center_labels
                .iter()
                .flatten()
                .filter_map(|&i| layout.labels.get(i))
                .map(|l| Obstacle::Rect(l.bounds, 4.0)),
        );
    }
    out
}

/// Approximate area of `card` inside the disc around `c` of `radius` (a
/// fixed 8 × 8 sample grid), plus a term for how deep the card's point
/// nearest the center reaches in, so a corner grazing the rim between
/// samples still counts.
fn disc_overlap(card: &Rect, c: Point, radius: f32) -> f32 {
    const N: usize = 8;
    let near = Point::new(
        crate::num::clamp_f32(c.x, card.x0, card.x1),
        crate::num::clamp_f32(c.y, card.y0, card.y1),
    );
    let depth = (radius - (near.x - c.x).hypot(near.y - c.y)).max(0.0);
    let inside = (0..N * N)
        .filter(|k| {
            let (i, j) = ((k % N) as f32 + 0.5, (k / N) as f32 + 0.5);
            let x = card.x0 + card.width() * i / N as f32;
            let y = card.y0 + card.height() * j / N as f32;
            (x - c.x).hypot(y - c.y) < radius
        })
        .count();
    card.width() * card.height() * inside as f32 / (N * N) as f32 + depth * depth
}

/// Area of the intersection of two rectangles.
fn overlap(a: &Rect, b: &Rect) -> f32 {
    let w = (a.x1.min(b.x1) - a.x0.max(b.x0)).max(0.0);
    let h = (a.y1.min(b.y1) - a.y0.max(b.y0)).max(0.0);
    w * h
}

/// The card title for the hovered mark: the slice's category, the x
/// category, or the formatted x value.
fn title_of(chart: &Chart, layout: &ChartLayout, hit: &HitResult) -> String {
    let max = chart.limits.max_label_chars;
    let category = |x: f64| {
        (x >= 0.0 && x < chart.categories.len() as f64)
            .then(|| chart.categories.get(x.floor() as usize))
            .flatten()
            .map(|c| truncate_chars(c, max))
    };
    if layout.pie.is_some() {
        return category(hit.index as f64).unwrap_or_else(|| (hit.index + 1).to_string());
    }
    match layout.x_scale.kind() {
        ScaleKind::Categorical => category(hit.x).unwrap_or_else(|| number(hit.x)),
        ScaleKind::Time => {
            let ps = chart.x_axis.time_unit_setting().per_second();
            let (lo, hi) = layout.x_scale.domain();
            // Dates on long spans, times of day on short ones.
            format_time(
                hit.x / ps,
                if (hi - lo) / ps > 3.0 * 86_400.0 {
                    86_400.0
                } else {
                    60.0
                },
            )
        }
        _ if chart.x_axis.is_timeseries() => {
            let ps = chart.x_axis.time_unit_setting().per_second();
            format_time(hit.x / ps, 60.0)
        }
        ScaleKind::Linear | ScaleKind::Log => number(hit.x),
    }
}

/// The row text (`name: value`, plus the share for a slice) and swatch
/// color of mark `t`.
fn row_of(chart: &Chart, layout: &ChartLayout, t: &HitResult) -> Option<(String, Color)> {
    let name = truncate_chars(chart.series.get(t.series)?.name(), chart.limits.max_label_chars);
    let line = |value: String| {
        if name.is_empty() {
            value
        } else {
            format!("{name}: {value}")
        }
    };
    if let Some(pie) = &layout.pie {
        let slice = pie.slices.iter().find(|s| s.index == t.index)?;
        let value = format!("{} ({})", number(t.y), crate::polar::percent(slice.fraction));
        return Some((line(value), slice.color));
    }
    // A polar area slice: its own color.
    if let Some(slice) = layout
        .radial
        .as_ref()
        .filter(|r| r.polar_series == Some(t.series))
        .and_then(|r| r.slices.iter().find(|s| s.index == t.index))
    {
        let value = value(layout.y_formats[0].clone(), layout.y_steps[0], t.y);
        return Some((line(value), slice.color));
    }
    // In the series' y axis format.
    let secondary = chart.series.get(t.series)?.y_axis_id() == crate::AxisId::Secondary && layout.y2_scale.is_some();
    let k = usize::from(secondary);
    let format = layout.y_formats.get(k).cloned().unwrap_or_default();
    let step = layout.y_steps.get(k).copied().unwrap_or(0.0);
    let mut text = value(format.clone(), step, t.y);
    // The point's interval, when it has one: `5 (3 – 7)`.
    if let Some((lo, hi)) = interval_of(chart, t.series, t.index) {
        text = format!(
            "{text} ({} \u{2013} {})",
            value(format.clone(), step, lo),
            value(format, step, hi)
        );
    }
    Some((line(text), layout.series.get(t.series)?.color))
}

/// The sanitized interval of point `index` (in the caller's data) of
/// series `series`, if it has one.
fn interval_of(chart: &Chart, series: usize, index: usize) -> Option<(f64, f64)> {
    let clean = chart.clean_series().ok()?;
    let c = clean.get(series)?;
    if c.intervals.is_empty() {
        return None;
    }
    let k = c.points.partition_point(|p| p.index < index);
    c.points.get(k).filter(|p| p.index == index)?;
    c.intervals.get(k).copied().flatten()
}

/// A value at about four significant digits, trailing zeros dropped.
fn number(v: f64) -> String {
    layout::value_text(v, v.abs() * 1e-3)
}

/// A tooltip value in `format`, as precise as a tenth of the axis tick
/// `step` (when known) and at least four significant digits, so values
/// on a narrow axis (`1.0000002`) keep the digits that tell them apart.
fn value(format: crate::NumberFormat, step: f64, v: f64) -> String {
    let own = (v.abs() * 1e-3).max(f64::MIN_POSITIVE);
    let axis = if step.is_finite() && step > 0.0 {
        step
    } else {
        f64::INFINITY
    };
    match format {
        // Plain values print a tenth of the step as `number` does.
        crate::NumberFormat::Plain => layout::value_text(v, axis.min(own)),
        f => layout::value_label(&f, v, axis.min(own * 10.0)),
    }
}

/// `text` and its width, shortened with an ellipsis until it is at most
/// `room` wide (at most [`MAX_FIT_ROUNDS`] tries); `None` when not even one
/// character fits.
fn fit(text: &mut TextEngine<'_>, s: String, room: f32, size: f32, weight: u16) -> Option<(String, f32)> {
    let mut w = text.width(&s, size, weight);
    if w <= room {
        return Some((s, w));
    }
    let full = s;
    let mut keep = full.chars().count();
    for _ in 0..MAX_FIT_ROUNDS {
        if keep <= 1 || w.is_nan() || w <= 0.0 {
            break;
        }
        // Proportional guess, always at least one character shorter.
        let ratio = (room / w).max(0.0);
        keep = crate::num::to_count(keep as f32 * ratio, keep - 1).min(keep - 1).max(1);
        let s = format!("{}…", truncate_chars(&full, keep));
        w = text.width(&s, size, weight);
        if w <= room {
            return Some((s, w));
        }
    }
    None
}
