//! Polar layout: pie and donut charts.
//!
//! A chart with a [`Mark::Pie`](crate::Mark::Pie) series is laid out here instead of on
//! axes. Invariants:
//!
//! * **Shares come from positive values.** Sanitization drops zero,
//!   negative and non-finite values. Shares are computed from values
//!   divided by the largest one, so `f64::MAX` inputs cannot overflow the
//!   total.
//! * **Animation sweeps.** When a [`ChartState`] is drawn, slice angles come
//!   from the interpolated values but the total stays the data's total, so
//!   growing every value from 0 sweeps the pie open from its start angle. If
//!   the interpolated values add up to more than the data, they are
//!   normalized by their own sum and never exceed a full turn.
//!   [`ChartState::reveal`] below 1 scales every angle alike, another way
//!   to sweep the pie open with each slice keeping its share. Labels use
//!   the data's shares; slices at angle 0 get none.
//! * **Full circle by default, any arc on request.** Slices share the
//!   series' arc ([`Series::rotation_deg`], [`Series::circumference_deg`]:
//!   12 o'clock and a full turn by default) in proportion to their values.
//!   Every slice keeps `start <= end` whichever way the arc runs. A
//!   partial arc is sized and centered by its own bounding box, so a half
//!   donut fills the plot instead of leaving half of it empty.
//! * **Slices are named outside** by default ([`SliceLabels::Auto`];
//!   [`Series::slice_labels`] picks `Inside`, `Outside` or `None`, and
//!   the margin for outside labels is kept only when a slice uses it, so
//!   without them the ring fills the plot). Every slice with at least
//!   [`MIN_LABEL_FRACTION`] of the total gets a label outside the pie on a
//!   leader line: on a pie, its category, with the percentage drawn
//!   inside the slice when it fits with [`INSIDE_PAD`] on either side and
//!   added to the outside label when it does not; on a donut, the
//!   category and percentage, leaving the hole for [`Series::center_text`].
//!   Outside labels on each side are sorted by height and kept
//!   [`OUTSIDE_LABEL_SPACING`] apart; labels that do not fit between the
//!   top and bottom of the plot are dropped. With [`LegendMode::Auto`] the
//!   legend is shown when a slice that can be listed is hidden (its entry
//!   is the only way to click it back) or when a labeled slice ended up
//!   without a name (the layout then runs once more with the legend).
//! * **Unlabeled slices** ([`Series::unlabeled_slices`]) are drawn
//!   (in [`Theme::grid`] unless [`Series::slice_colors`] overrides it)
//!   and keep their share of the arc, but get no label, legend entry or
//!   hit item, so they are never hovered either.
//! * **Exact slice outlines.** Gaps keep a constant straight width and
//!   corners are true circular arcs, computed per corner (see
//!   `slice_outline`); near the center the corner radius shrinks with
//!   the slice's angle, so narrow wedges still meet cleanly.
//! * **Bounded.** Slices are capped by `ChartLimits::max_categories` in
//!   sanitization; every loop here is linear in the slices, apart from
//!   one sort per side, and the layout runs at most twice.
//!
//! [`Series::center_text`]: crate::Series::center_text
//! [`Series::slice_labels`]: crate::Series::slice_labels
//! [`Series::unlabeled_slices`]: crate::Series::unlabeled_slices
//! [`Series::slice_colors`]: crate::Series::slice_colors
//! [`Theme::grid`]: crate::Theme::grid
//! [`Series::rotation_deg`]: crate::Series::rotation_deg
//! [`Series::circumference_deg`]: crate::Series::circumference_deg

use std::f32::consts::{FRAC_PI_2, PI, TAU};

use svg_flat::{Color, Path, Point, Rect};

use crate::anim::ChartState;
use crate::data::{CleanSeries, SanitizeReport};
use crate::hit::{HitIndex, HitItem, HitShape};
use crate::layout::{
    ASCENT, Anchor, ChartLayout, LINE_HEIGHT, LegendItem, PieGeometry, SliceGeometry, SwatchShape, TextEngine, chrome,
    label, truncate_chars,
};
use crate::num::clamp_f32;
use crate::scale::{Scale, ScaleKind};
use crate::theme::Theme;
use crate::{Chart, ChartError, LegendMode};

pub use crate::data::SliceLabels;

/// Slices with a smaller share of the total get no label.
pub const MIN_LABEL_FRACTION: f64 = 0.02;

/// Horizontal padding an inside label needs on either side, in pixels.
pub const INSIDE_PAD: f32 = 7.0;

/// Smallest distance between the centers of neighbouring outside labels.
pub const OUTSIDE_LABEL_SPACING: f32 = 16.0;

/// Gap between the pie and the start of a leader line, in pixels.
const LEADER_GAP: f32 = 3.0;

/// Radius past the pie where a leader line bends, in pixels.
const LEADER: f32 = 12.0;

/// Horizontal run from the bend to the label, in pixels.
const LEADER_RUN: f32 = 10.0;

/// A label waiting to be placed outside the pie.
struct Outside {
    slice: usize,
    mid: f32,
    y: f32,
    text: String,
    width: f32,
}

/// Lays out the pie series `pie` of `chart` (other series are not drawn).
/// `frame` is the data layout's legend and label sides, when an animation
/// frame already knows them (see [`ChartLayout`]'s cached layout).
#[expect(clippy::too_many_arguments, reason = "a private stage of the layout")]
pub(crate) fn layout_pie(
    chart: &Chart,
    pie: usize,
    clean: &[CleanSeries],
    reports: Vec<SanitizeReport>,
    state: Option<&ChartState>,
    frame: Option<(bool, [bool; 2])>,
    theme: Theme,
    text: &mut TextEngine<'_>,
) -> Result<ChartLayout, ChartError> {
    // The frame (legend, radius, center, label sides) always comes from
    // the data, so an animation frame never resizes or moves the pie: only
    // the slices and their labels move.
    if let (Some(_), Some((with_legend, sides))) = (state, frame) {
        let (mut layout, ..) = pie_pass(chart, pie, clean, reports, state, theme, text, with_legend, Some(sides))?;
        layout.pie_frame = frame;
        return Ok(layout);
    }
    // A hidden slice has no angle and no label, so with `Auto` the legend
    // is shown whenever a listed slice is hidden: its entry is the only
    // thing left to click to show it again.
    let empty = CleanSeries::default();
    let c = clean.get(pie).unwrap_or(&empty);
    let listed_hidden = c.points.iter().any(|p| {
        let unlabeled = chart.series.get(pie).is_some_and(|s| s.is_slice_unlabeled(p.index));
        !unlabeled && (chart.is_slice_hidden(p.index) || chart.is_series_hidden(pie))
    });
    let legend = match chart.legend {
        LegendMode::Show => true,
        LegendMode::Auto => listed_hidden,
        LegendMode::Hide => false,
    };
    let (mut data, unnamed, mut sides) = pie_pass(
        chart,
        pie,
        clean,
        reports.clone(),
        None,
        theme.clone(),
        text,
        legend,
        None,
    )?;
    let with_legend = legend || (unnamed && chart.legend == LegendMode::Auto);
    if with_legend != legend {
        (data, _, sides) = pie_pass(
            chart,
            pie,
            clean,
            reports.clone(),
            None,
            theme.clone(),
            text,
            true,
            None,
        )?;
    }
    data.pie_frame = Some((with_legend, sides));
    match state {
        None => Ok(data),
        Some(_) => {
            let (mut layout, ..) = pie_pass(chart, pie, clean, reports, state, theme, text, with_legend, Some(sides))?;
            layout.pie_frame = data.pie_frame;
            Ok(layout)
        }
    }
}

/// One layout of the pie, with or without a legend; also returns whether
/// a slice that should be named got no outside label, and which sides
/// (right, left) have room for outside labels. `fixed_sides` reuses the
/// sides of the data's layout for an animation frame.
#[expect(clippy::too_many_arguments, reason = "a private stage of the pie layout")]
#[expect(clippy::too_many_lines, reason = "one linear pass over the slices")]
fn pie_pass(
    chart: &Chart,
    pie: usize,
    clean: &[CleanSeries],
    reports: Vec<SanitizeReport>,
    state: Option<&ChartState>,
    theme: Theme,
    text: &mut TextEngine<'_>,
    with_legend: bool,
    fixed_sides: Option<[bool; 2]>,
) -> Result<(ChartLayout, bool, [bool; 2]), ChartError> {
    let (width, height) = (chart.width, chart.height);
    let (w, h) = (width as f32, height as f32);
    let empty = CleanSeries::default();
    let c = clean.get(pie).unwrap_or(&empty);
    let series = chart.series.get(pie);
    let max_chars = chart.limits.max_label_chars;
    // Hidden slices (or a hidden pie series) count as 0: no angle, no
    // label, no hit, still in the legend.
    let slice_hidden = |index: usize| chart.is_slice_hidden(index) || chart.is_series_hidden(pie);
    // Unlabeled slices are drawn but never named, listed, hit or hovered.
    let unlabeled = |index: usize| series.is_some_and(|s| s.is_slice_unlabeled(index));
    let mode = series.map_or(SliceLabels::Auto, crate::Series::slice_labels_mode);
    let slice_color = |index: usize| {
        series.and_then(|s| s.slice_color(index)).unwrap_or_else(|| {
            if unlabeled(index) {
                theme.grid
            } else {
                theme.series_color(index)
            }
        })
    };
    let data_value = |p: &crate::data::DataPoint| if slice_hidden(p.index) { 0.0 } else { p.y };
    let name_of = |index: usize| -> String {
        chart
            .categories
            .get(index)
            .map_or_else(|| (index + 1).to_string(), |s| truncate_chars(s, max_chars))
    };

    // Title and, when asked for, the legend (one entry per slice).
    let mut labels = Vec::new();
    let mut legend = Vec::new();
    let names: Vec<String> = c.points.iter().map(|p| name_of(p.index)).collect();
    let items = if with_legend {
        c.points
            .iter()
            .zip(&names)
            .filter(|(p, _)| !unlabeled(p.index))
            .map(|(p, name)| LegendItem {
                series: pie,
                slice: Some(p.index),
                name,
                color: slice_color(p.index),
                shape: SwatchShape::Square,
                icon: None,
                hidden: slice_hidden(p.index),
            })
            .collect()
    } else {
        Vec::new()
    };
    let insets = chrome(chart, &theme, text, &mut labels, &mut legend, items, w, h);
    let header_labels = labels.len();
    let plot = Rect {
        x0: insets.left,
        y0: insets.top,
        x1: (w - insets.right).max(insets.left + 1.0),
        y1: (h - insets.bottom).max(insets.top + 1.0),
    };

    // Shares: data values for labels, drawn values for angles.
    let drawn = state
        .and_then(|st| st.values.get(pie))
        .filter(|v| v.len() == c.points.len());
    let opacity = state
        .and_then(|st| st.opacity.get(pie))
        .copied()
        .map_or(1.0, |o| clamp_f32(o, 0.0, 1.0));
    let max = c.points.iter().map(|p| p.y).fold(0.0f64, f64::max);
    let scaled = |v: f64| if max > 0.0 { v / max } else { 0.0 };
    let data_total: f64 = c.points.iter().map(|p| scaled(data_value(p))).sum();
    let drawn_values: Vec<f64> = c
        .points
        .iter()
        .enumerate()
        .map(|(j, p)| {
            let v = drawn.and_then(|d| d.get(j)).copied().unwrap_or(data_value(p));
            if v.is_finite() {
                scaled(v.max(0.0))
            } else {
                scaled(data_value(p))
            }
        })
        .collect();
    let drawn_total: f64 = drawn_values.iter().sum();
    let denom = data_total.max(drawn_total);
    // A partial reveal sweeps the whole pie: every angle shrinks alike.
    let reveal = state.map_or(1.0, |st| {
        if st.reveal.is_finite() {
            f64::from(clamp_f32(st.reveal, 0.0, 1.0))
        } else {
            1.0
        }
    });
    // The arc: from the series' rotation over its circumference (negative
    // arcs run counter-clockwise; slices keep `start <= end`).
    let (arc_start, arc_sweep) = series.map_or((-FRAC_PI_2, TAU), arc_of);
    let mut slices = Vec::with_capacity(c.points.len());
    let mut angle = f64::from(arc_start);
    for (p, &v) in c.points.iter().zip(&drawn_values) {
        let share = if denom > 0.0 { v / denom * reveal } else { 0.0 };
        let from = angle;
        angle += share * f64::from(arc_sweep);
        slices.push(SliceGeometry {
            index: p.index,
            value: p.y,
            fraction: if data_total > 0.0 {
                scaled(data_value(p)) / data_total
            } else {
                0.0
            },
            start: from.min(angle) as f32,
            end: from.max(angle) as f32,
            color: slice_color(p.index),
            label: None,
            outside_label: None,
            leader: None,
        });
    }

    // Label texts: the percentage (inside a pie slice) and the outside
    // text (the name, or name and percentage).
    let ratio = series.map_or(0.0, crate::Series::inner_radius_ratio);
    let donut = ratio > 0.0;
    let (in_size, out_size) = (theme.data_label_size, theme.label_size);
    let (in_lh, lh) = (in_size * LINE_HEIGHT, out_size * LINE_HEIGHT);
    let texts: Vec<Option<LabelTexts>> = slices
        .iter()
        .zip(&names)
        .map(|(s, name)| {
            // From the data's share, so the room for labels (and the
            // radius) does not change while slices animate.
            let labeled = mode != SliceLabels::None && !unlabeled(s.index);
            (labeled && s.fraction >= MIN_LABEL_FRACTION).then(|| {
                let pct = percent(s.fraction);
                let pct_w = text.width(&pct, in_size, 600);
                let full = format!("{name} {pct}");
                let full_w = text.width(&full, out_size, 400);
                let name_w = text.width(name, out_size, 400);
                LabelTexts {
                    pct,
                    pct_w,
                    name: name.clone(),
                    name_w,
                    full,
                    full_w,
                }
            })
        })
        .collect();
    // Whether a slice's percentage fits inside it: on a pie in `Auto` and
    // `Inside` modes, on a donut (in its ring) only in `Inside` mode.
    let fits = |r: f32, s: &SliceGeometry, tw: f32| {
        let inside_ok = match mode {
            SliceLabels::Inside => true,
            SliceLabels::Auto => !donut,
            _ => false,
        };
        if !inside_ok || (donut && r * (1.0 - ratio) < in_lh + 2.0) {
            return false;
        }
        let rm = label_radius(r * ratio, r);
        let half = ((s.end - s.start) / 2.0).min(FRAC_PI_2);
        2.0 * rm * half.sin() >= tw + 2.0 * INSIDE_PAD && r >= in_lh * 2.0
    };
    // Without a legend every labeled slice is named outside; with one,
    // only slices whose percentage does not fit inside.
    // The arc's unit bounding box: a partial arc is sized and centered so
    // it, not the full circle, fills the room it is given.
    let bb = arc_box(arc_start, arc_start + arc_sweep, ratio);
    let room_rect = |left: f32, right: f32, v: f32| Rect {
        x0: plot.x0 + left,
        y0: plot.y0 + v,
        x1: plot.x1 - right,
        y1: plot.y1 - v,
    };
    let r_full = (fit_radius(plot, bb) - 1.0).max(1.0);
    let widest = texts.iter().flatten().map(|t| t.full_w).fold(0.0, f32::max);
    let h_room = widest + LEADER + LEADER_RUN + 4.0;
    let v_room = LEADER + lh / 2.0;
    let r_both = fit_radius(room_rect(h_room, h_room, v_room), bb);
    let wants_outside = |s: &SliceGeometry, t: &LabelTexts, r: f32| match mode {
        SliceLabels::Auto => !with_legend || !fits(r, s, t.pct_w),
        SliceLabels::Outside => true,
        _ => false,
    };
    let mut sides = [false; 2];
    for (s, t) in slices.iter().zip(&texts) {
        if let Some(t) = t
            && wants_outside(s, t, r_both)
        {
            let mid = (s.start + s.end) / 2.0;
            if let Some(side) = sides.get_mut(usize::from(mid.cos() < 0.0)) {
                *side = true;
            }
        }
    }
    let sides = fixed_sides.unwrap_or(sides);
    let room = |on: bool| if on { h_room } else { 0.0 };
    let [right_side, left_side] = sides;
    let (left, right) = (room(left_side), room(right_side));
    let sided = room_rect(left, right, v_room);
    let r_sides = fit_radius(sided, bb);
    let any_outside = left_side || right_side;
    let (outer, outside_ok, center) = if any_outside && r_sides >= 16.0 {
        (r_sides, true, fit_center(sided, bb, r_sides))
    } else {
        (r_full, false, fit_center(plot, bb, r_full))
    };
    let inner = outer * ratio;

    // Inside labels, and candidates for outside placement.
    let mut unnamed = false;
    let mut outside: [Vec<Outside>; 2] = [Vec::new(), Vec::new()];
    for (k, (s, t)) in slices.iter_mut().zip(texts).enumerate() {
        // A slice not drawn yet (an animation at its start) has no label.
        let Some(t) = t.filter(|_| s.end > s.start) else {
            continue;
        };
        let mid = (s.start + s.end) / 2.0;
        let (sin, cos) = mid.sin_cos();
        let inside = fits(outer, s, t.pct_w);
        if inside {
            let rm = label_radius(inner, outer);
            labels.push(label(
                t.pct,
                center.x + rm * cos,
                center.y + rm * sin + in_size * 0.35,
                in_size,
                600,
                t.pct_w,
                Anchor::Middle,
                0.0,
                on_color(s.color, &theme).with_opacity(opacity),
            ));
            s.label = Some(labels.len() - 1);
        }
        if mode == SliceLabels::Inside {
            // Never outside: a slice too narrow for its percentage is
            // named by the legend.
            unnamed |= !inside;
            continue;
        }
        if inside && with_legend {
            continue;
        }
        if !outside_ok {
            unnamed |= !with_legend || !inside;
            continue;
        }
        let (text, width) = if inside { (t.name, t.name_w) } else { (t.full, t.full_w) };
        let side = usize::from(cos < 0.0);
        // An animated slice can swing to a side the data left no room on.
        if !sides.get(side).copied().unwrap_or(false) {
            unnamed = true;
            continue;
        }
        if let Some(list) = outside.get_mut(side) {
            list.push(Outside {
                slice: k,
                mid,
                y: center.y + (outer + LEADER) * sin,
                text,
                width,
            });
        }
    }
    let gap = OUTSIDE_LABEL_SPACING.max(lh);
    let (y_min, y_max) = (plot.y0 + lh / 2.0, plot.y1 - lh / 2.0);
    for (side, list) in outside.iter_mut().enumerate() {
        let ys = spread(&list.iter().map(|o| o.y).collect::<Vec<_>>(), gap, y_min, y_max);
        let dir = if side == 0 { 1.0 } else { -1.0 };
        for (o, y) in list.drain(..).zip(ys) {
            let Some(y) = y else {
                unnamed = true;
                continue;
            };
            let (sin, cos) = o.mid.sin_cos();
            let edge = Point::new(
                center.x + (outer + LEADER_GAP) * cos,
                center.y + (outer + LEADER_GAP) * sin,
            );
            // The bend takes the label's height, so the last run is
            // horizontal and leaders of neighbouring labels do not cross;
            // it stays on or outside the circle of radius `outer + LEADER`,
            // so the leader never cuts through the pie.
            let reach = outer + LEADER;
            let dy = y - center.y;
            let ex = (reach * cos).abs().max((reach * reach - dy * dy).max(0.0).sqrt());
            let elbow = Point::new(center.x + dir * ex, y);
            let x_text = center.x + dir * (ex.max(outer + LEADER) + LEADER_RUN);
            let end = Point::new(x_text - dir * 4.0, y);
            let anchor = if side == 0 { Anchor::Start } else { Anchor::End };
            labels.push(label(
                o.text,
                x_text,
                y + out_size * 0.35,
                out_size,
                400,
                o.width,
                anchor,
                0.0,
                theme.text.with_opacity(opacity),
            ));
            if let Some(s) = slices.get_mut(o.slice) {
                s.outside_label = Some(labels.len() - 1);
                s.leader = Some([edge, elbow, end]);
            }
        }
    }

    // The donut's center callout, when it fits the hole.
    let mut center_labels = [None, None];
    if let (true, Some(series)) = (donut, series) {
        let (title, subtitle) = series.center_labels();
        let room = 2.0 * inner - 2.0 * INSIDE_PAD;
        let ts = theme.center_title_size;
        let sub = subtitle
            .map(|t| truncate_chars(t, max_chars))
            .map(|t| (text.width(&t, out_size, 400), t))
            .filter(|(w, _)| *w <= room && inner * 2.0 >= ts + lh);
        if let Some(t) = title.map(|t| truncate_chars(t, max_chars)) {
            let tw = text.width(&t, ts, 600);
            if tw <= room && inner * 2.0 >= ts {
                let baseline = if sub.is_some() {
                    center.y + ts * ASCENT * 0.5 - lh * 0.5
                } else {
                    center.y + ts * 0.35
                };
                labels.push(label(
                    t,
                    center.x,
                    baseline,
                    ts,
                    600,
                    tw,
                    Anchor::Middle,
                    0.0,
                    theme.text.with_opacity(opacity),
                ));
                center_labels[0] = Some(labels.len() - 1);
                if let Some((sw, st)) = sub {
                    labels.push(label(
                        st,
                        center.x,
                        baseline + lh + 2.0,
                        out_size,
                        400,
                        sw,
                        Anchor::Middle,
                        0.0,
                        theme.text_muted.with_opacity(opacity),
                    ));
                    center_labels[1] = Some(labels.len() - 1);
                }
            }
        }
    }

    // Hit items: the drawn sectors, tested in polar coordinates.
    // Slices were built one per point, in order.
    let items = slices
        .iter()
        .zip(&c.points)
        .filter(|(s, _)| s.end > s.start && !slice_hidden(s.index) && !unlabeled(s.index))
        .map(|(s, p)| {
            let mid = (s.start + s.end) / 2.0;
            let rm = label_radius(inner, outer);
            HitItem {
                series: pie,
                index: s.index,
                x: p.x,
                y: s.value,
                anchor: Point::new(center.x + rm * mid.cos(), center.y + rm * mid.sin()),
                rect: sector_bounds(center, inner, outer, s.start, s.end),
                shape: HitShape::Sector {
                    center,
                    inner,
                    outer,
                    start: s.start,
                    end: s.end.min(s.start + TAU),
                },
            }
        })
        .collect();
    let hit = HitIndex::build(plot, items);
    let pad = match series.and_then(crate::Series::pad_angle_override) {
        Some(deg) if deg.is_finite() => outer * (clamp_f32(deg, 0.0, 30.0).to_radians() / 2.0).sin(),
        Some(_) => 0.0,
        None => theme.slice_gap / 2.0,
    };
    let corner = series
        .and_then(crate::Series::corner_radius_override)
        .unwrap_or(theme.slice_corner_radius);
    let corner = if corner.is_finite() { corner.max(0.0) } else { 0.0 };
    let pie_geometry = PieGeometry {
        series: pie,
        center,
        outer,
        inner,
        pad,
        corner_radius: corner,
        opacity,
        slices,
        center_labels,
    };
    let x_scale = Scale::new(ScaleKind::Linear, (0.0, 1.0), (f64::from(plot.x0), f64::from(plot.x1)));
    let y_scale = Scale::new(ScaleKind::Linear, (0.0, 1.0), (f64::from(plot.y1), f64::from(plot.y0)));
    let base = Point::new(plot.x0, plot.y1);
    let layout = ChartLayout {
        width,
        height,
        plot,
        mark_area: plot,
        x_scale,
        y_scale,
        grid: Vec::new(),
        baseline: (base, base),
        labels,
        x_label_rotation: 0.0,
        x_label_stride: 1,
        legend,
        series: Vec::new(),
        annotations: Vec::new(),
        references: Vec::new(),
        highlights: Vec::new(),
        bubble_order: Vec::new(),
        pie: Some(pie_geometry),
        radial: None,
        sparkline: false,
        horizontal: false,
        reports,
        theme,
        hit,
        pie_frame: None,
        header_labels,
        y2_scale: None,
        grid_dash: Vec::new(),
        decor: Vec::new(),
        y_formats: [crate::NumberFormat::Plain, crate::NumberFormat::Plain],
        y_steps: [0.0; 2],
        crosshair: None,
        data_labels: Vec::new(),
    };
    Ok((layout, unnamed, sides))
}

/// Start angle and signed sweep in radians of `series`' arc (see
/// [`Series::rotation_deg`](crate::Series::rotation_deg) and
/// [`Series::circumference_deg`](crate::Series::circumference_deg)).
fn arc_of(series: &crate::Series) -> (f32, f32) {
    let rad = |deg: f64| (deg as f32).to_radians();
    let start = rad(series.rotation_degrees());
    let c = series.circumference_degrees();
    let sweep = if c.abs() >= crate::data::FULL_CIRCLE {
        TAU.copysign(c as f32)
    } else {
        rad(c)
    };
    (
        if start.is_finite() { start } else { -FRAC_PI_2 },
        if sweep.is_finite() { sweep } else { TAU },
    )
}

/// Smallest side of an arc's unit box, so a sliver of an arc cannot ask
/// for an unbounded radius.
const MIN_ARC_BOX: f32 = 1e-3;

/// Bounding box of the arc from `a0` to `a1` (radians, either order) of a
/// unit ring with inner radius `ratio`: the full circle's box for a full
/// turn and for an empty arc (which draws nothing).
fn arc_box(a0: f32, a1: f32, ratio: f32) -> Rect {
    let (lo, hi) = (a0.min(a1), a0.max(a1));
    let sweep = hi - lo;
    if sweep.is_nan() || sweep <= 1e-6 || sweep >= TAU - 1e-6 {
        return Rect::from_xywh(-1.0, -1.0, 2.0, 2.0);
    }
    let b = sector_bounds(Point::new(0.0, 0.0), ratio, 1.0, lo, hi);
    Rect {
        x0: b.x0,
        y0: b.y0,
        x1: b.x1.max(b.x0 + MIN_ARC_BOX),
        y1: b.y1.max(b.y0 + MIN_ARC_BOX),
    }
}

/// Largest radius at which the arc with unit box `bb` fits `room`.
fn fit_radius(room: Rect, bb: Rect) -> f32 {
    (room.width() / bb.width()).min(room.height() / bb.height())
}

/// Center that places the arc with unit box `bb`, drawn at radius `r`, in
/// the middle of `room`.
fn fit_center(room: Rect, bb: Rect, r: f32) -> Point {
    Point::new(
        room.x0 + (room.width() - r * bb.width()) / 2.0 - r * bb.x0,
        room.y0 + (room.height() - r * bb.height()) / 2.0 - r * bb.y0,
    )
}

/// The label texts of one slice and their widths.
struct LabelTexts {
    pct: String,
    pct_w: f32,
    name: String,
    name_w: f32,
    full: String,
    full_w: f32,
}

/// Radius at which a slice's inside label is centered.
fn label_radius(inner: f32, outer: f32) -> f32 {
    if inner > 0.0 {
        (inner + outer) / 2.0
    } else {
        outer * 0.62
    }
}

/// A share formatted as a whole percentage (labeled slices are at least
/// [`MIN_LABEL_FRACTION`], so never under 2%).
pub(crate) fn percent(fraction: f64) -> String {
    format!("{:.0}%", fraction * 100.0)
}

/// Smallest contrast white text must keep on a fill; below it (the
/// yellows) the near-black ink is used instead.
const MIN_WHITE_CONTRAST: f32 = 2.3;

/// Text color for a label inside `fill`: white, or near-black `#191919`
/// where white would fall under [`MIN_WHITE_CONTRAST`]. Contrast uses WCAG
/// relative luminance.
pub(crate) fn on_color(fill: Color, _theme: &Theme) -> Color {
    let lin = |c: u8| {
        let v = f32::from(c) / 255.0;
        if v <= 0.040_45 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    let y = 0.2126 * lin(fill.r) + 0.7152 * lin(fill.g) + 0.0722 * lin(fill.b);
    if 1.05 / (y + 0.05) >= MIN_WHITE_CONTRAST {
        Color::rgb(255, 255, 255)
    } else {
        crate::theme::hex(0x19_1919)
    }
}

/// Spreads desired label centers `ys` so neighbours are at least `gap`
/// apart within `lo..=hi`, keeping their order. Labels that cannot fit are
/// `None`. Returned in the input order.
pub(crate) fn spread(ys: &[f32], gap: f32, lo: f32, hi: f32) -> Vec<Option<f32>> {
    let mut order: Vec<usize> = (0..ys.len()).collect();
    order.sort_by(|&a, &b| {
        let (ya, yb) = (ys.get(a).copied().unwrap_or(0.0), ys.get(b).copied().unwrap_or(0.0));
        ya.total_cmp(&yb).then(a.cmp(&b))
    });
    let mut placed: Vec<f32> = order
        .iter()
        .map(|&i| clamp_f32(ys.get(i).copied().unwrap_or(lo), lo, hi.max(lo)))
        .collect();
    // Push down, then pull back up from the bottom.
    for k in 1..placed.len() {
        let prev = placed.get(k - 1).copied().unwrap_or(lo);
        if let Some(y) = placed.get_mut(k) {
            *y = y.max(prev + gap);
        }
    }
    let mut limit = hi;
    for y in placed.iter_mut().rev() {
        *y = y.min(limit);
        limit = *y - gap;
    }
    // Drop what still overlaps or overflows the top.
    let mut out = vec![None; ys.len()];
    let mut last: Option<f32> = None;
    for (&i, &y) in order.iter().zip(&placed) {
        let clear = y >= lo - 1e-3 && last.is_none_or(|l| y - l >= gap - 1e-3);
        if clear {
            if let Some(slot) = out.get_mut(i) {
                *slot = Some(y);
            }
            last = Some(y);
        }
    }
    out
}

/// Bounding box of an annular sector.
pub(crate) fn sector_bounds(c: Point, inner: f32, outer: f32, start: f32, end: f32) -> Rect {
    let at = |r: f32, a: f32| Point::new(c.x + r * a.cos(), c.y + r * a.sin());
    if end - start >= TAU {
        return Rect::from_xywh(c.x - outer, c.y - outer, 2.0 * outer, 2.0 * outer);
    }
    let p = at(outer, start);
    let mut b = Rect::from_xywh(p.x, p.y, 0.0, 0.0);
    for q in [at(outer, end), at(inner, start), at(inner, end)] {
        b.include(q);
    }
    // Axis extremes crossed by the outer arc.
    let first = (start / FRAC_PI_2).ceil();
    let mut k = first;
    while k * FRAC_PI_2 <= end && k - first < 5.0 {
        b.include(at(outer, k * FRAC_PI_2));
        k += 1.0;
    }
    b
}

/// Appends an arc of radius `r` around `c` from angle `a0` to `a1`
/// (either direction) as cubic Béziers of at most a quarter turn each; the
/// current point must be the arc's start.
pub(crate) fn arc(path: &mut Path, c: Point, r: f32, a0: f32, a1: f32) {
    let sweep = a1 - a0;
    let n = crate::num::to_count((sweep.abs() / FRAC_PI_2).ceil(), 8).max(1);
    let step = sweep / n as f32;
    let k = 4.0 / 3.0 * (step / 4.0).tan() * r;
    let mut t0 = a0;
    for i in 1..=n {
        let t1 = if i == n { a1 } else { a0 + step * i as f32 };
        let (s0, c0) = t0.sin_cos();
        let (s1, c1) = t1.sin_cos();
        path.cubic_to(
            Point::new(c.x + r * c0 - k * s0, c.y + r * s0 + k * c0),
            Point::new(c.x + r * c1 + k * s1, c.y + r * s1 - k * c1),
            Point::new(c.x + r * c1, c.y + r * s1),
        );
        t0 = t1;
    }
}

/// The outline of a slice from `a0` to `a1` between radii `inner` and
/// `outer`, to be filled with the non-zero rule.
///
/// * Each straight edge is moved `pad` pixels into the slice, so the gap
///   between neighbouring slices keeps a constant width of `2 × pad`.
/// * Each corner is a circular arc tangent to the edge and to the arc it
///   joins. Outer corners use `corner`, capped at half the ring's
///   thickness and at what the slice's angle leaves room for. Inner corners
///   of a donut are capped the same way at the inner radius.
/// * Where the moved edges meet before reaching the inner radius (every
///   pie slice, thin donut slices), they meet at an apex. The apex is
///   rounded by `corner × sin(half angle)` (never more than the edges have
///   room for), so narrow wedges taper cleanly instead of pinching. A slice
///   wider than half a turn has a reflex corner there instead, cut by an
///   arc of radius `pad` around the center.
///
/// Returns `None` when the gap leaves nothing of the slice.
pub(crate) fn slice_outline(c: Point, inner: f32, outer: f32, a0: f32, a1: f32, pad: f32, corner: f32) -> Option<Path> {
    let sweep = a1 - a0;
    if sweep.is_nan() || sweep <= 0.0 || inner.is_nan() || inner < 0.0 || outer.is_nan() || outer <= inner {
        return None;
    }
    let p = if pad.is_finite() { pad.max(0.0) } else { 0.0 };
    let half = (sweep / 2.0).min(PI);
    // Corner room scales with the half angle up to a quarter turn.
    let s_lim = if half >= FRAC_PI_2 { 1.0 } else { half.sin() };
    let at = |r: f32, a: f32| Point::new(c.x + r * a.cos(), c.y + r * a.sin());
    // A point on a moved edge: `t` along the radial direction `a`, moved
    // `off` pixels towards increasing angle.
    let on_edge = |a: f32, t: f32, off: f32| {
        let (s, k) = a.sin_cos();
        Point::new(c.x + t * k - off * s, c.y + t * s + off * k)
    };
    let corner = if corner.is_finite() { corner.max(0.0) } else { 0.0 };
    let room_out = outer * s_lim - p;
    if room_out <= 0.0 {
        return None;
    }
    let rc = corner.min((outer - inner) / 2.0).min(0.999 * room_out / (1.0 + s_lim));
    let mut path = Path::new();

    // Outer start corner, outer arc, outer end corner.
    let ro = outer - rc;
    let d_out = ((p + rc) / ro).min(1.0).asin();
    let (th0, th1) = (a0 + d_out, a1 - d_out);
    path.move_to(on_edge(a0, ro * d_out.cos(), p));
    if rc > 1e-3 {
        arc(&mut path, at(ro, th0), rc, a0 - FRAC_PI_2, th0);
    }
    if path.current_point() != at(outer, th0) {
        path.line_to(at(outer, th0));
    }
    arc(&mut path, c, outer, th0, th1);
    if rc > 1e-3 {
        arc(&mut path, at(ro, th1), rc, th1, a1 + FRAC_PI_2);
    } else {
        path.line_to(on_edge(a1, ro * d_out.cos(), -p));
    }

    // Inner arc, or the apex where the moved edges meet.
    let room_in = inner * s_lim - p;
    if inner > 0.0 && room_in > 1e-3 {
        let ri_max = if s_lim < 1.0 {
            0.999 * room_in / (1.0 - s_lim)
        } else {
            f32::INFINITY
        };
        let rci = rc.min(ri_max);
        let ri = inner + rci;
        let d_in = ((p + rci) / ri).min(1.0).asin();
        let (ph1, ph0) = (a1 - d_in, a0 + d_in);
        path.line_to(on_edge(a1, ri * d_in.cos(), -p));
        if rci > 1e-3 {
            arc(&mut path, at(ri, ph1), rci, a1 + FRAC_PI_2, ph1 + PI);
        }
        arc(&mut path, c, inner, ph1, ph0);
        if rci > 1e-3 {
            arc(&mut path, at(ri, ph0), rci, ph0 + PI, a0 + 3.0 * FRAC_PI_2);
        }
    } else if half < FRAC_PI_2 {
        let sh = half.sin();
        let apex = p / sh;
        if apex >= ro {
            return None;
        }
        // Tangent points stay within the edge before the outer corner.
        let ra = (corner * sh).min(0.5 * (ro - apex) * half.tan());
        if ra > 1e-3 {
            let dc = (p + ra) / sh;
            let ca = at(dc, a0 + half);
            let t = dc * half.cos();
            path.line_to(on_edge(a1, t, -p));
            arc(&mut path, ca, ra, a1 + FRAC_PI_2, a0 + 3.0 * FRAC_PI_2);
        } else {
            path.line_to(at(apex, a0 + half));
        }
    } else {
        // A reflex corner: the moved edges reach the center's circle of
        // radius `pad` and follow it around the far side.
        path.line_to(on_edge(a1, 0.0, -p));
        if p > 1e-3 {
            arc(&mut path, c, p, a1 - FRAC_PI_2, a0 + FRAC_PI_2);
        }
    }
    path.close();
    Some(path)
}

/// A full ring (or disc when `inner` is 0), for a slice that is the whole
/// pie. Fill it with the even-odd rule.
pub(crate) fn ring(c: Point, inner: f32, outer: f32) -> Path {
    let mut path = Path::circle(c.x, c.y, outer);
    if inner > 0.0 {
        path.extend(&Path::circle(c.x, c.y, inner));
    }
    path
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spread_separates_and_drops() {
        let out = spread(&[10.0, 11.0, 12.0], 5.0, 0.0, 100.0);
        assert_eq!(out, vec![Some(10.0), Some(15.0), Some(20.0)]);
        // Pushed up from the bottom edge.
        let out = spread(&[99.0, 98.0], 5.0, 0.0, 100.0);
        assert_eq!(out, vec![Some(100.0), Some(95.0)]);
        // Too many for the space: some are dropped, none overlap.
        let out = spread(&[5.0; 10], 5.0, 0.0, 20.0);
        let mut kept: Vec<f32> = out.into_iter().flatten().collect();
        kept.sort_by(f32::total_cmp);
        assert!(kept.len() <= 5);
        assert!(kept.windows(2).all(|w| w[1] - w[0] >= 5.0 - 1e-3));
    }

    #[test]
    fn percent_format() {
        assert_eq!(percent(0.5), "50%");
        assert_eq!(percent(0.088), "9%");
        assert_eq!(percent(0.0996), "10%");
    }

    #[test]
    fn sector_bounds_cover_crossed_axes() {
        let c = Point::new(0.0, 0.0);
        // From 12 o'clock through 3 o'clock to 6 o'clock: the right half.
        let b = sector_bounds(c, 0.0, 10.0, -FRAC_PI_2, FRAC_PI_2);
        assert!((b.x1 - 10.0).abs() < 1e-4 && (b.y0 + 10.0).abs() < 1e-4 && (b.y1 - 10.0).abs() < 1e-4);
        assert!(b.x0.abs() < 1e-4);
    }

    /// Whether every flattened point of `path` lies in the annular sector
    /// (with `slack` pixels of tolerance).
    fn inside_sector(path: &Path, c: Point, inner: f32, outer: f32, a0: f32, a1: f32, slack: f32) -> bool {
        path.flatten(0.05).iter().flat_map(|poly| poly.points.iter()).all(|q| {
            let (dx, dy) = (q.x - c.x, q.y - c.y);
            let r = dx.hypot(dy);
            let mut a = dy.atan2(dx);
            while a < a0 - 1e-3 {
                a += TAU;
            }
            r <= outer + slack && r >= inner - slack && (r < slack || a <= a1 + 1e-3)
        })
    }

    #[test]
    fn slice_outline_stays_inside_the_slice() {
        let c = Point::new(100.0, 100.0);
        let path = slice_outline(c, 40.0, 80.0, 0.0, 1.0, 1.0, 3.0).unwrap();
        assert!(inside_sector(&path, c, 40.0, 80.0, 0.0, 1.0, 0.05));
        // The rounded rim reaches the outer radius between the corners.
        let far = path
            .flatten(0.05)
            .iter()
            .flat_map(|p| p.points.iter())
            .map(|q| (q.x - c.x).hypot(q.y - c.y))
            .fold(0.0, f32::max);
        assert!((far - 80.0).abs() < 0.05, "rim at {far}");
        // Too thin to draw.
        assert!(slice_outline(c, 40.0, 80.0, 0.0, 0.01, 1.0, 3.0).is_none());
        // Pie slices of every width, including narrow and reflex ones.
        for sweep in [0.05, 0.2, 1.0, FRAC_PI_2, 3.0, 4.0, TAU - 0.05] {
            let path = slice_outline(c, 0.0, 80.0, 0.0, sweep, 1.0, 3.0).unwrap();
            assert!(inside_sector(&path, c, 0.0, 80.0, 0.0, sweep, 0.05), "sweep {sweep}");
        }
        assert!(slice_outline(c, 0.0, 80.0, 0.0, f32::NAN, 0.0, 0.0).is_none());
    }

    #[test]
    fn narrow_wedges_reach_close_to_the_center() {
        // The apex of a 6° pie wedge with a 1 px half gap sits at
        // pad / sin(3°) ≈ 19 px; its rounding moves the tip out by about
        // the corner radius (a full 3 px rounding would put it near 76 px).
        let c = Point::new(0.0, 0.0);
        let half = 3f32.to_radians();
        let path = slice_outline(c, 0.0, 100.0, -half, half, 1.0, 3.0).unwrap();
        let tip = path
            .flatten(0.05)
            .iter()
            .flat_map(|p| p.points.iter())
            .map(|q| q.x.hypot(q.y))
            .fold(f32::INFINITY, f32::min);
        assert!(tip < 1.0 / half.sin() + 3.5, "tip at {tip}");
    }

    #[test]
    fn inside_label_ink() {
        let t = Theme::light();
        assert_eq!(on_color(crate::theme::hex(0x25_7de0), &t), Color::rgb(255, 255, 255));
        assert_eq!(on_color(crate::theme::hex(0xf4_7230), &t), Color::rgb(255, 255, 255));
        assert_eq!(on_color(crate::theme::hex(0xf2_a600), &t), crate::theme::hex(0x19_1919));
    }

    #[test]
    fn arc_ends_on_the_circle() {
        let mut p = Path::new();
        let c = Point::new(0.0, 0.0);
        p.move_to(Point::new(10.0, 0.0));
        arc(&mut p, c, 10.0, 0.0, PI);
        let end = p.current_point();
        assert!((end.x + 10.0).abs() < 1e-4 && end.y.abs() < 1e-4);
    }
}
