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
//!   hovered mark (right or left of it, above or below, then centered) are
//!   clamped [`EDGE_MARGIN`] inside the canvas; the first that covers
//!   neither the mark, the title and legend rows, a donut's center callout
//!   nor a slice's outside label wins, else the one covering the least
//!   (the mark weighs most, then the callout, the header, slice labels). When the canvas is too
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
    /// The title (when there is one), then one label per row.
    pub labels: Vec<PlacedLabel>,
}

/// The card for the marks under `at` in `layout`, or `None` when nothing
/// is hit or the card cannot fit the canvas.
#[expect(clippy::too_many_lines, reason = "measure, fit and place in one pass")]
pub(crate) fn tooltip(chart: &Chart, layout: &ChartLayout, at: (f32, f32)) -> Option<Tooltip> {
    let mut targets = crate::hover::targets(chart, layout, at);
    let hit = *targets.first()?;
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

    let (x0, y0) = place(layout, hit.anchor, w, h, style.offset);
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
            style.title,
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
            style.text,
        ));
        swatches.push((
            Rect::from_xywh(tx, mid - style.swatch / 2.0, style.swatch, style.swatch),
            color,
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
    })
}

/// Places a `w × h` card near `anchor`: the first candidate (right and
/// above, left and above, right and below, left and below, beside, then
/// centered above or below) that, clamped inside the canvas, covers none
/// of the mark, the header (title and legend) and a donut's center
/// callout; else the candidate covering the least.
fn place(layout: &ChartLayout, anchor: Point, w: f32, h: f32, gap: f32) -> (f32, f32) {
    let (cw, ch) = (layout.width as f32, layout.height as f32);
    let avoid = avoid_rects(layout, anchor, gap);
    let (right, left) = (anchor.x + gap, anchor.x - gap - w);
    let (above, below) = (anchor.y - gap - h, anchor.y + gap);
    let (mid_x, mid_y) = (anchor.x - w / 2.0, anchor.y - h / 2.0);
    let candidates = [
        (right, above),
        (left, above),
        (right, below),
        (left, below),
        (right, mid_y),
        (left, mid_y),
        (mid_x, above),
        (mid_x, below),
    ];
    let mut best: Option<((f32, f32), f32)> = None;
    for (x, y) in candidates {
        // The card fits the room (checked by the caller), so this holds.
        let x = crate::num::clamp_f32(x, EDGE_MARGIN, cw - EDGE_MARGIN - w);
        let y = crate::num::clamp_f32(y, EDGE_MARGIN, ch - EDGE_MARGIN - h);
        let card = Rect::from_xywh(x, y, w, h);
        // Covering the mark costs the most, then the header and callout.
        let cost: f32 = avoid.iter().map(|(r, weight)| overlap(&card, r) * weight).sum();
        if cost <= 0.0 {
            return (x, y);
        }
        if best.is_none_or(|(_, c)| cost < c) {
            best = Some(((x, y), cost));
        }
    }
    best.map_or((EDGE_MARGIN, EDGE_MARGIN), |(p, _)| p)
}

/// What a card should not cover, with weights: the hovered mark's
/// neighbourhood, the title and legend, a donut's center callout.
fn avoid_rects(layout: &ChartLayout, anchor: Point, gap: f32) -> Vec<(Rect, f32)> {
    let reach = (gap - 1.0).max(1.0);
    let mut out = vec![(
        Rect::from_xywh(anchor.x - reach, anchor.y - reach, 2.0 * reach, 2.0 * reach),
        100.0,
    )];
    let header = layout
        .labels
        .iter()
        .take(layout.header_labels)
        .map(|l| l.bounds)
        .chain(layout.legend.iter().map(|e| e.bounds));
    out.extend(header.map(|r| (r, 1.0)));
    if let Some(pie) = &layout.pie {
        // Slice names are worth keeping in view too, less than the callout.
        out.extend(
            pie.slices
                .iter()
                .filter_map(|s| s.outside_label)
                .filter_map(|i| layout.labels.get(i))
                .map(|l| (l.bounds, 0.5)),
        );
        out.extend(
            pie.center_labels
                .iter()
                .flatten()
                .filter_map(|&i| layout.labels.get(i))
                .map(|l| (l.bounds, 4.0)),
        );
        if pie.inner > 0.0 {
            let r = pie.inner * std::f32::consts::FRAC_1_SQRT_2;
            out.push((
                Rect::from_xywh(pie.center.x - r, pie.center.y - r, 2.0 * r, 2.0 * r),
                2.0,
            ));
        }
    }
    out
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
            let (lo, hi) = layout.x_scale.domain();
            // Dates on long spans, times of day on short ones.
            format_time(hit.x, if hi - lo > 3.0 * 86_400.0 { 86_400.0 } else { 60.0 })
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
    Some((line(number(t.y)), layout.series.get(t.series)?.color))
}

/// A value at about four significant digits, trailing zeros dropped.
fn number(v: f64) -> String {
    layout::value_text(v, v.abs() * 1e-3)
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
