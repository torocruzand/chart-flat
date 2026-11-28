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
//!   growing every value from 0 sweeps the pie open from 12 o'clock. If
//!   the interpolated values add up to more than the data, they are
//!   normalized by their own sum and never exceed a full turn.
//! * **Labels never overlap.** A percentage label goes inside its slice
//!   when its width fits the chord at the label radius and the ring is
//!   thick enough; otherwise outside, on the slice's side, with a leader
//!   line. Outside labels on each side are sorted by height and pushed
//!   apart to one line height; labels that still do not fit between the
//!   top and bottom of the plot are dropped. Slices under
//!   [`MIN_LABEL_FRACTION`] get no label.
//! * **Bounded.** Slices are capped by `ChartLimits::max_categories` in
//!   sanitization; every loop here is linear in the slices, apart from
//!   one sort per side.

use std::f32::consts::{FRAC_PI_2, PI, TAU};

use svg_flat::{Color, Path, Point, Rect};

use crate::anim::ChartState;
use crate::data::{CleanSeries, SanitizeReport};
use crate::hit::{HitIndex, HitItem, HitShape};
use crate::layout::{
    Anchor, ChartLayout, LINE_HEIGHT, LegendItem, PieGeometry, SliceGeometry, TextEngine, label, label_doc,
    legend_block, title_label, truncate_chars,
};
use crate::num::clamp_f32;
use crate::scale::{Scale, ScaleKind};
use crate::theme::Theme;
use crate::{Chart, ChartError};

/// Slices with a smaller share of the total get no percentage label.
pub const MIN_LABEL_FRACTION: f64 = 0.005;

/// Length of the radial part of a leader line, in pixels.
const LEADER: f32 = 10.0;

/// Horizontal gap between the elbow of a leader line and its label.
const LEADER_RUN: f32 = 8.0;

/// A label waiting to be placed outside the pie.
struct Outside {
    slice: usize,
    mid: f32,
    y: f32,
    text: String,
    width: f32,
}

/// Lays out the pie series `pie` of `chart` (other series are not drawn).
pub(crate) fn layout_pie(
    chart: &Chart,
    pie: usize,
    clean: &[CleanSeries],
    reports: Vec<SanitizeReport>,
    state: Option<&ChartState>,
    theme: Theme,
    text: &mut TextEngine<'_>,
) -> Result<ChartLayout, ChartError> {
    let (width, height) = (chart.width, chart.height);
    let (w, h) = (width as f32, height as f32);
    let empty = CleanSeries::default();
    let c = clean.get(pie).unwrap_or(&empty);
    let series = chart.series.get(pie);
    let name_of = |index: usize| -> String {
        chart.categories.get(index).map_or_else(
            || (index + 1).to_string(),
            |s| truncate_chars(s, chart.limits.max_label_chars),
        )
    };

    // Title and legend (one entry per slice).
    let mut labels = Vec::new();
    let mut legend = Vec::new();
    let top = title_label(chart, &theme, text, &mut labels);
    let names: Vec<String> = c.points.iter().map(|p| name_of(p.index)).collect();
    let items = c
        .points
        .iter()
        .zip(&names)
        .map(|(p, name)| LegendItem {
            series: pie,
            slice: Some(p.index),
            name,
            color: theme.series_color(p.index),
            icon: None,
        })
        .collect();
    let top = legend_block(chart, &theme, text, &mut labels, &mut legend, items, top, w);
    let plot = Rect {
        x0: theme.padding,
        y0: top,
        x1: (w - theme.padding).max(theme.padding + 1.0),
        y1: (h - theme.padding).max(top + 1.0),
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
    let data_total: f64 = c.points.iter().map(|p| scaled(p.y)).sum();
    let drawn_values: Vec<f64> = c
        .points
        .iter()
        .enumerate()
        .map(|(j, p)| {
            let v = drawn.and_then(|d| d.get(j)).copied().unwrap_or(p.y);
            if v.is_finite() { scaled(v.max(0.0)) } else { scaled(p.y) }
        })
        .collect();
    let drawn_total: f64 = drawn_values.iter().sum();
    let denom = data_total.max(drawn_total);
    let mut slices = Vec::with_capacity(c.points.len());
    let mut angle = f64::from(-FRAC_PI_2);
    for (p, &v) in c.points.iter().zip(&drawn_values) {
        let share = if denom > 0.0 { v / denom } else { 0.0 };
        let start = angle;
        angle += share * f64::from(TAU);
        slices.push(SliceGeometry {
            index: p.index,
            value: p.y,
            fraction: if data_total > 0.0 {
                scaled(p.y) / data_total
            } else {
                0.0
            },
            start: start as f32,
            end: angle as f32,
            color: theme.series_color(p.index),
            label: None,
            leader: None,
        });
    }

    // Radius: as large as the plot allows, minus room for outside labels
    // when some label does not fit inside at that size.
    let ratio = series.map_or(0.0, crate::Series::inner_radius_ratio);
    let size = theme.label_size;
    let lh = size * LINE_HEIGHT;
    let label_texts: Vec<Option<(String, f32)>> = slices
        .iter()
        .map(|s| {
            (s.fraction >= MIN_LABEL_FRACTION && s.end - s.start > 0.0).then(|| {
                let t = percent(s.fraction);
                let tw = text.width(&t, size, 600);
                (t, tw)
            })
        })
        .collect();
    let (pw, ph) = (plot.width(), plot.height());
    let r_full = (pw.min(ph) / 2.0 - 1.0).max(1.0);
    let fits = |r: f32, s: &SliceGeometry, tw: f32| {
        let (ro, ri) = (r, r * ratio);
        let rm = label_radius(ri, ro);
        let sweep = s.end - s.start;
        let chord = if sweep >= PI {
            2.0 * rm
        } else {
            2.0 * rm * (sweep / 2.0).sin()
        };
        chord >= tw + 6.0 && ro - ri >= lh + 2.0
    };
    let all_fit = slices
        .iter()
        .zip(&label_texts)
        .all(|(s, t)| t.as_ref().is_none_or(|(_, tw)| fits(r_full, s, *tw)));
    // Room for outside labels is reserved only on the sides that need it.
    // Fitting inside only gets easier as the radius grows, so the sides
    // found at the both-sides radius cover every label at the final one.
    let widest = label_texts.iter().flatten().map(|t| t.1).fold(0.0, f32::max);
    let h_room = widest + LEADER + LEADER_RUN + 4.0;
    let v_room = lh + LEADER;
    let r_both = ((pw - 2.0 * h_room) / 2.0).min((ph - 2.0 * v_room) / 2.0);
    let mut sides = [false; 2];
    for (s, t) in slices.iter().zip(&label_texts) {
        if let Some((_, tw)) = t
            && !fits(r_both, s, *tw)
        {
            let mid = (s.start + s.end) / 2.0;
            if let Some(side) = sides.get_mut(usize::from(mid.cos() < 0.0)) {
                *side = true;
            }
        }
    }
    let room = |on: bool| if on { h_room } else { 0.0 };
    let [right_side, left_side] = sides;
    let (left, right) = (room(left_side), room(right_side));
    let r_sides = ((pw - left - right) / 2.0).min((ph - 2.0 * v_room) / 2.0);
    let (outer, outside_ok, cx) = if all_fit {
        (r_full, false, (plot.x0 + plot.x1) / 2.0)
    } else if r_sides >= 16.0 {
        let slack = (pw - left - right - 2.0 * r_sides).max(0.0);
        (r_sides, true, plot.x0 + left + slack / 2.0 + r_sides)
    } else {
        (r_full, false, (plot.x0 + plot.x1) / 2.0)
    };
    let inner = outer * ratio;
    let center = Point::new(cx, (plot.y0 + plot.y1) / 2.0);

    // Inside labels, and candidates for outside placement.
    let mut outside: [Vec<Outside>; 2] = [Vec::new(), Vec::new()];
    for (k, (s, t)) in slices.iter_mut().zip(label_texts).enumerate() {
        let Some((t, tw)) = t else { continue };
        let mid = (s.start + s.end) / 2.0;
        let (sin, cos) = mid.sin_cos();
        if fits(outer, s, tw) {
            let rm = label_radius(inner, outer);
            labels.push(label(
                t,
                center.x + rm * cos,
                center.y + rm * sin + size * 0.35,
                size,
                600,
                tw,
                Anchor::Middle,
                0.0,
                on_color(s.color, &theme),
            ));
            s.label = Some(labels.len() - 1);
        } else if outside_ok {
            let side = usize::from(cos < 0.0);
            if let Some(list) = outside.get_mut(side) {
                list.push(Outside {
                    slice: k,
                    mid,
                    y: center.y + (outer + LEADER) * sin,
                    text: t,
                    width: tw,
                });
            }
        }
    }
    let (y_min, y_max) = (plot.y0 + lh / 2.0, plot.y1 - lh / 2.0);
    for (side, list) in outside.iter_mut().enumerate() {
        let ys = spread(&list.iter().map(|o| o.y).collect::<Vec<_>>(), lh, y_min, y_max);
        let dir = if side == 0 { 1.0 } else { -1.0 };
        for (o, y) in list.drain(..).zip(ys) {
            let Some(y) = y else { continue };
            let (sin, cos) = o.mid.sin_cos();
            let edge = Point::new(center.x + outer * cos, center.y + outer * sin);
            // The elbow takes the label's height, so the last segment is
            // horizontal and leaders of neighbouring labels do not cross; it
            // stays on or outside the circle of radius `outer + LEADER`, so
            // the leader never cuts through the pie.
            let reach = outer + LEADER;
            let dy = y - center.y;
            let ex = (reach * cos).abs().max((reach * reach - dy * dy).max(0.0).sqrt());
            let elbow = Point::new(center.x + dir * ex, y);
            let x_text = center.x + dir * (outer + LEADER + LEADER_RUN);
            let end = Point::new(x_text - dir * 3.0, y);
            let anchor = if side == 0 { Anchor::Start } else { Anchor::End };
            labels.push(label(
                o.text,
                x_text,
                y + size * 0.35,
                size,
                500,
                o.width,
                anchor,
                0.0,
                theme.text,
            ));
            if let Some(s) = slices.get_mut(o.slice) {
                s.label = Some(labels.len() - 1);
                s.leader = Some([edge, elbow, end]);
            }
        }
    }

    // Hit items: the drawn sectors, tested in polar coordinates.
    // Slices were built one per point, in order.
    let items = slices
        .iter()
        .zip(&c.points)
        .filter(|(s, _)| s.end > s.start)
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
    let pad_deg = series
        .and_then(crate::Series::pad_angle_override)
        .unwrap_or(theme.slice_pad_angle);
    let pad_deg = if pad_deg.is_finite() {
        clamp_f32(pad_deg, 0.0, 30.0)
    } else {
        0.0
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
        pad: outer * (pad_deg.to_radians() / 2.0).sin(),
        corner_radius: corner,
        opacity,
        slices,
    };
    let label_doc = label_doc(chart.outliner_ref(), &labels, width, height, &theme)?;
    let x_scale = Scale::new(ScaleKind::Linear, (0.0, 1.0), (f64::from(plot.x0), f64::from(plot.x1)));
    let y_scale = Scale::new(ScaleKind::Linear, (0.0, 1.0), (f64::from(plot.y1), f64::from(plot.y0)));
    let base = Point::new(plot.x0, plot.y1);
    Ok(ChartLayout {
        width,
        height,
        plot,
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
        highlights: Vec::new(),
        pie: Some(pie_geometry),
        sparkline: false,
        reports,
        theme,
        hit,
        label_doc,
    })
}

/// Radius at which a slice's inside label is centered.
fn label_radius(inner: f32, outer: f32) -> f32 {
    if inner > 0.0 {
        (inner + outer) / 2.0
    } else {
        outer * 0.62
    }
}

/// A share formatted as a percentage: one decimal below 10%.
fn percent(fraction: f64) -> String {
    let pct = fraction * 100.0;
    if pct >= 9.95 {
        format!("{pct:.0}%")
    } else {
        format!("{pct:.1}%")
    }
}

/// Text color with contrast on `fill`: the theme's background-like white
/// on darker fills, the theme's text color on lighter ones. Luminance uses
/// a squared approximation of the sRGB curve (plain arithmetic, the same on
/// every platform).
fn on_color(fill: Color, theme: &Theme) -> Color {
    let lin = |c: u8| {
        let v = f32::from(c) / 255.0;
        v * v
    };
    let y = 0.2126 * lin(fill.r) + 0.7152 * lin(fill.g) + 0.0722 * lin(fill.b);
    if y > 0.3 {
        Color::oklch(0.22, 0.01, 260.0, 1.0)
    } else if theme.background.a > 0 && lin(theme.background.g) > 0.5 {
        theme.background
    } else {
        Color::rgb(255, 255, 255)
    }
}

/// Spreads desired label centers `ys` so neighbours are at least `gap`
/// apart within `lo..=hi`, keeping their order. Labels that cannot fit are
/// `None`. Returned in the input order.
fn spread(ys: &[f32], gap: f32, lo: f32, hi: f32) -> Vec<Option<f32>> {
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
/// `outer`, with straight edges moved `pad` pixels into the slice (so gaps
/// keep a constant width) and corners rounded by `corner`.
///
/// Rounding works by insetting: the returned path is the slice shrunk by
/// the returned corner radius; filling it and stroking it with twice that
/// width and round joins gives the rounded slice. The radius is halved
/// until the inset shape exists (at most eight times), then dropped.
/// Returns `None` when the slice is too thin to draw.
pub(crate) fn slice_outline(
    c: Point,
    inner: f32,
    outer: f32,
    a0: f32,
    a1: f32,
    pad: f32,
    corner: f32,
) -> Option<(Path, f32)> {
    let sweep = a1 - a0;
    if sweep.is_nan() || sweep <= 0.0 || outer.is_nan() || outer <= inner {
        return None;
    }
    let mut rc = clamp_f32(corner, 0.0, (outer - inner) / 2.0);
    for _ in 0..8 {
        if rc < 0.25 {
            break;
        }
        if let Some(path) = inset_slice(c, inner, outer, a0, a1, pad, rc) {
            return Some((path, rc));
        }
        rc /= 2.0;
    }
    inset_slice(c, inner, outer, a0, a1, pad, 0.0).map(|p| (p, 0.0))
}

/// The slice shrunk by `rc` (see [`slice_outline`]).
fn inset_slice(c: Point, inner: f32, outer: f32, a0: f32, a1: f32, pad: f32, rc: f32) -> Option<Path> {
    let at = |r: f32, a: f32| Point::new(c.x + r * a.cos(), c.y + r * a.sin());
    let sweep = a1 - a0;
    let e = pad.max(0.0) + rc;
    let ro = outer - rc;
    if ro <= 0.0 || e >= ro {
        return None;
    }
    let d_out = (e / ro).asin();
    let (o0, o1) = (a0 + d_out, a1 - d_out);
    if o1 <= o0 {
        return None;
    }
    let mut path = Path::new();
    path.move_to(at(ro, o0));
    arc(&mut path, c, ro, o0, o1);
    let ri = if inner > 0.0 { inner + rc } else { 0.0 };
    let inner_arc = (ri > e).then(|| {
        let d_in = (e / ri).asin();
        (a1 - d_in, a0 + d_in)
    });
    match inner_arc {
        Some((i1, i0)) if i1 > i0 && ri < ro => {
            path.line_to(at(ri, i1));
            arc(&mut path, c, ri, i1, i0);
        }
        _ => {
            let half = sweep / 2.0;
            if half <= FRAC_PI_2 {
                // The two moved edges meet at an apex on the bisector
                // (outside any hole, since the inner arc collapsed).
                let d = if e > 0.0 { e / half.sin().max(1e-6) } else { 0.0 };
                if d >= ro {
                    return None;
                }
                path.line_to(at(d, a0 + half));
            } else {
                // A reflex corner: the moved edges end where they are
                // closest to the center, joined by an arc of radius `e`.
                let (from, to) = (a1 - FRAC_PI_2, a0 + FRAC_PI_2);
                path.line_to(at(e, from));
                arc(&mut path, c, e, from, to);
            }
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
        assert_eq!(percent(0.0123), "1.2%");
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

    #[test]
    fn slice_outline_stays_inside_the_slice() {
        let c = Point::new(100.0, 100.0);
        let (path, rc) = slice_outline(c, 40.0, 80.0, 0.0, 1.0, 2.0, 4.0).unwrap();
        assert_eq!(rc, 4.0);
        let b = path.bounds().unwrap();
        assert!(b.x1 <= 100.0 + 80.0 - 4.0 + 1e-3);
        // Too thin to draw, even without rounding.
        assert!(slice_outline(c, 40.0, 80.0, 0.0, 0.01, 2.0, 4.0).is_none());
        // A pie slice (no hole) ends in an apex near the center.
        let (pie, _) = slice_outline(c, 0.0, 80.0, 0.0, FRAC_PI_2, 0.0, 0.0).unwrap();
        assert!(pie.segments().len() > 3);
        // A slice of nearly a full turn with a gap is still drawn.
        assert!(slice_outline(c, 0.0, 80.0, 0.0, TAU - 0.05, 2.0, 3.0).is_some());
        assert!(slice_outline(c, 0.0, 80.0, 0.0, f32::NAN, 0.0, 0.0).is_none());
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
