//! Hover: which marks a pointer selects, and how they are emphasized.
//!
//! [`Chart::hover_at`](crate::Chart::hover_at) and
//! [`Chart::tooltip_at`](crate::Chart::tooltip_at) resolve a pointer
//! position to marks with the chart's [`TooltipMode`]: the nearest mark,
//! or (index mode) the nearest mark and the point at the same x of every
//! other shown line, area and bar series, like Chart.js's
//! `interaction.mode = 'index'`. Hovered marks are emphasized at emission
//! time, over the cached layout:
//!
//! * a line, area or scatter point grows by
//!   [`HoverStyle::point_grow`](crate::theme::HoverStyle::point_grow) and
//!   gets a translucent halo in its series color;
//! * a bubble gets the halo around its border;
//! * a bar is redrawn lighter (OKLCH lightness,
//!   [`theme::lighten`](crate::theme::lighten));
//! * a pie or donut slice grows outward (its outer radius), keeping its
//!   gaps even;
//! * a hovered line or area point gets a 1 px vertical crosshair at its
//!   x ([`Theme::crosshair`](crate::Theme::crosshair)); bars, scatter
//!   points and bubbles get none unless
//!   [`Axis::crosshair`](crate::Axis::crosshair) asks for it.
//!
//! Each emphasis is scaled by its [`Hover::amount`], so a
//! [`ChartState`](crate::ChartState) can animate hover in and out.
//! Invariants: hidden series are never hovered (they are not in the hit
//! index); at most [`MAX_HOVER_MARKS`] marks; target lookup is linear in
//! the hit items.

use svg_flat::{Color, Point, Rect};

use crate::Chart;
use crate::anim::{Hover, MAX_HOVER_MARKS};
use crate::data::Mark;
use crate::hit::{HitItem, HitResult, HitShape};
use crate::layout::ChartLayout;
use crate::scale::ScaleKind;
use crate::tooltip::TooltipMode;

/// The mode `mode` resolves to for `chart`: [`TooltipMode::Auto`] is index
/// mode when every shown series is a line, area or bar series (and the
/// chart is not a pie), nearest mode otherwise.
pub(crate) fn resolve(chart: &Chart, layout: &ChartLayout, mode: TooltipMode) -> TooltipMode {
    match mode {
        TooltipMode::Auto => {
            let indexed = layout.pie.is_none()
                && (chart.series.iter().enumerate())
                    .filter(|&(i, _)| !chart.is_series_hidden(i))
                    .all(|(_, s)| matches!(s.mark(), Mark::Line | Mark::Area | Mark::Bar));
            if indexed {
                TooltipMode::Index
            } else {
                TooltipMode::Nearest
            }
        }
        m => m,
    }
}

/// The marks under pointer `at`: the nearest one first, then (index mode)
/// one per other shown line, area and bar series at the same x, in series
/// order. Empty when nothing is in reach.
pub(crate) fn targets(chart: &Chart, layout: &ChartLayout, at: (f32, f32)) -> Vec<HitResult> {
    layout
        .hit_test(at.0, at.1)
        .map(|hit| targets_around(chart, layout, hit))
        .unwrap_or_default()
}

/// `hit`, then (index mode) one mark per other shown line, area and bar
/// series at its x, in series order.
pub(crate) fn targets_around(chart: &Chart, layout: &ChartLayout, hit: HitResult) -> Vec<HitResult> {
    if resolve(chart, layout, chart.tooltip_mode) != TooltipMode::Index || layout.pie.is_some() {
        return vec![hit];
    }
    let categorical = layout.x_scale.kind() == ScaleKind::Categorical;
    let same_x = |item: &HitItem| {
        if categorical {
            item.x.floor() == hit.x.floor()
        } else {
            item.x == hit.x
        }
    };
    let indexed = |series: usize| {
        chart
            .series
            .get(series)
            .is_some_and(|s| matches!(s.mark(), Mark::Line | Mark::Area | Mark::Bar))
    };
    // Per series, the matching item closest to the hovered mark in x.
    let mut best: Vec<Option<&HitItem>> = vec![None; layout.series.len()];
    for item in layout.hit.items() {
        if item.series == hit.series || !indexed(item.series) || !same_x(item) {
            continue;
        }
        if let Some(slot) = best.get_mut(item.series) {
            let d = (item.anchor.x - hit.anchor.x).abs();
            if slot.is_none_or(|b| d < (b.anchor.x - hit.anchor.x).abs()) {
                *slot = Some(item);
            }
        }
    }
    let mut out = vec![hit];
    out.extend(best.into_iter().flatten().map(|item| HitResult {
        series: item.series,
        index: item.index,
        x: item.x,
        y: item.y,
        anchor: item.anchor,
        distance: (item.anchor.x - hit.anchor.x).abs(),
    }));
    out.truncate(MAX_HOVER_MARKS);
    out
}

/// Full-strength hover entries for `targets`.
pub(crate) fn entries(targets: &[HitResult]) -> Vec<Hover> {
    targets
        .iter()
        .take(MAX_HOVER_MARKS)
        .map(|h| Hover {
            series: h.series,
            index: h.index,
            amount: 1.0,
        })
        .collect()
}

/// The emphasis of `hover` (0 when the slice or mark is not hovered).
pub(crate) fn amount(hover: &[Hover], series: usize, index: usize) -> f32 {
    hover
        .iter()
        .take(MAX_HOVER_MARKS)
        .filter(|h| (h.series, h.index) == (series, index))
        .map(|h| {
            if h.amount.is_finite() {
                crate::num::clamp_f32(h.amount, 0.0, 1.0)
            } else {
                0.0
            }
        })
        .fold(0.0, f32::max)
}

/// What to draw for one hovered mark.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Emphasis {
    /// A point: a dot of `radius` in `color` inside a halo ring of
    /// `halo` width.
    Point {
        center: Point,
        radius: f32,
        halo: f32,
        color: Color,
        halo_color: Color,
    },
    /// A bubble: a halo ring outside `radius`.
    Ring {
        center: Point,
        radius: f32,
        halo: f32,
        color: Color,
    },
    /// A bar redrawn in `color` (index into the series' bars).
    Bar { series: usize, bar: usize, color: Color },
}

/// The emphasis of every hovered mark of a cartesian `layout`, and the
/// crosshair `(x, strength)`: the amount-weighted x of the hovered marks
/// that get one ([`crosshair_for`]).
pub(crate) fn emphasis(layout: &ChartLayout, hover: &[Hover]) -> (Vec<Emphasis>, Option<(f32, f32)>) {
    let mut out = Vec::new();
    if layout.pie.is_some() {
        return (out, None);
    }
    let polar = layout.radial.as_ref().and_then(|r| r.polar_series);
    let style = layout.theme.hover;
    let (mut wx, mut wsum, mut strongest) = (0.0f32, 0.0f32, 0.0f32);
    for h in hover.iter().take(MAX_HOVER_MARKS) {
        let a = amount(std::slice::from_ref(h), h.series, h.index);
        if a <= 0.0 {
            continue;
        }
        let Some(item) = layout.hit.items().find(|i| (i.series, i.index) == (h.series, h.index)) else {
            continue;
        };
        let Some(g) = layout.series.get(h.series) else { continue };
        // Polar area slices grow outward instead (drawn by the scene).
        if Some(h.series) == polar {
            continue;
        }
        let a = a * g.opacity;
        let color = g.color;
        match (g.mark, item.shape) {
            (Mark::Bubble, HitShape::Circle { center, radius }) => out.push(Emphasis::Ring {
                center,
                radius: radius + layout.theme.bubble_border_width / 2.0,
                halo: style.halo * a,
                color: color.with_opacity(style.halo_opacity * a),
            }),
            (Mark::Bar, _) => {
                if let Some(bar) = g.bars.iter().position(|r| *r == item.rect) {
                    let lit = crate::theme::lighten(color, style.bar_lighten * a);
                    out.push(Emphasis::Bar {
                        series: h.series,
                        bar,
                        color: lit.with_opacity(g.opacity),
                    });
                }
            }
            _ => {
                let base = layout.theme.point_radius;
                out.push(Emphasis::Point {
                    center: item.anchor,
                    radius: base + style.point_grow * a,
                    halo: style.halo * a,
                    // A line point fades in; a scatter point is already drawn.
                    color: color.with_opacity(if g.mark == Mark::Scatter { g.opacity } else { a }),
                    halo_color: color.with_opacity(style.halo_opacity * a),
                });
            }
        }
        // By default only lines and areas get a crosshair: through a bar
        // group or a scatter cloud it reads as a stray axis line.
        if crosshair_for(layout, g.mark) {
            wx += item.anchor.x * a;
            wsum += a;
            strongest = strongest.max(a);
        }
    }
    let crosshair = (wsum > 0.0 && !layout.sparkline).then(|| (wx / wsum, strongest));
    (out, crosshair)
}

/// Whether a hovered mark of `mark` gets the crosshair: the x axis's
/// [`Axis::crosshair`](crate::Axis::crosshair) setting, else lines and
/// areas only.
pub(crate) fn crosshair_for(layout: &ChartLayout, mark: Mark) -> bool {
    layout.theme.crosshair.is_some() && layout.crosshair.unwrap_or(matches!(mark, Mark::Line | Mark::Area))
}

/// The vertical crosshair rectangle at `x` across `plot`, snapped to the
/// pixel grid.
pub(crate) fn crosshair_rect(plot: Rect, x: f32, width: f32) -> Option<Rect> {
    if !(x.is_finite() && x >= plot.x0 - 0.5 && x <= plot.x1 + 0.5) || width <= 0.0 {
        return None;
    }
    let x = (x - 0.5).round() + 0.5;
    Some(Rect::from_xywh(x - width / 2.0, plot.y0, width, plot.height()))
}
