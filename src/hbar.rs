//! Horizontal bar charts: one row per category down the left, the value
//! axis along the bottom.
//!
//! A chart is horizontal when [`Chart::horizontal`] is set or any series
//! is a [`Series::horizontal_bar`](crate::Series::horizontal_bar). Its
//! layout mirrors the vertical bar chart's rules with x and y swapped:
//!
//! * **Value axis.** Its options come from
//!   [`Chart::y_axis`](crate::Chart::y_axis) in either orientation (kind,
//!   bounds, suggested bounds, grace, format, ticks, grid, reverse), so a
//!   chart flips orientation without being reconfigured.
//!   [`ChartLayout::y_scale`] is that scale, mapped across the plot's
//!   width, and its domain is what [`ChartState::y_domain`] animates.
//! * **Category axis.** [`Chart::x_axis`](crate::Chart::x_axis) names it
//!   (title, reverse). [`ChartLayout::x_scale`] is the category band scale
//!   mapped down the plot's height; category 0 is the top row. Names that
//!   do not fit a row are thinned to every `stride`-th one.
//! * **Bars.** Grouped bars share a row like vertical bars share a band
//!   (at most `bar_max_width` thick, `bar_gap` apart, at least
//!   [`MIN_BAR_WIDTH`]); stacked bars keep
//!   positive and negative stacks apart on either side of zero. Only the
//!   outer end of a bar or stack is rounded. Entry animations grow bars
//!   from zero to the right (or left).
//! * **Labels.** Bar values go past the end of the bar (or its error bar),
//!   right of positive bars and left of negative ones, or inside stacked
//!   segments wide enough, following each series'
//!   [`BarLabelMode`].
//! * **What is drawn.** Only bar series: other marks get no geometry and
//!   no legend entry. Reference lines on y run down the plot at their
//!   value; lines on x run across a category row. Annotations sit at
//!   `(value, category)`.

use svg_flat::{Color, Point, Rect};

use crate::anim::ChartState;
use crate::data::{AxisId, BarLabelMode, CleanSeries, Mark, SanitizeReport, Series};
use crate::hit::{HitIndex, HitItem, HitShape};
use crate::layout::{
    ASCENT, Anchor, AnnotationGeometry, ChartLayout, LINE_HEIGHT, LegendItem, MIN_BAR_WIDTH, PlacedLabel,
    SeriesGeometry, SwatchShape, TextEngine, axis_domain, axis_ticks, category_slot, chrome, interval_at, label,
    series_colors, stack_extents, tick_step, truncate_chars, value_label,
};
use crate::num::{clamp_f32, clamp_f64};
use crate::scale::{NumberFormat, Scale, ScaleKind};
use crate::theme::Theme;
use crate::{Chart, ChartError};

/// Gap between the plot and its tick labels, in pixels.
const TICK_GAP: f32 = 8.0;

/// Space kept between a bar's end and its value label, in pixels.
const LABEL_GAP: f32 = 4.0;

/// Lays out a horizontal bar chart (see the module docs).
#[expect(clippy::too_many_lines, reason = "one pass: frame, scales, bars, labels")]
pub(crate) fn layout_horizontal(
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
    let max_ticks = limits.max_ticks.max(2);
    let colors = series_colors(chart, &theme);
    let is_bar = |i: usize| chart.series.get(i).is_some_and(|s| s.mark() == Mark::Bar);
    let shown: Vec<bool> = (0..chart.series.len())
        .map(|i| is_bar(i) && !chart.is_series_hidden(i))
        .collect();
    let visible = |i: usize| shown.get(i).copied().unwrap_or(false);

    // Title, subtitle and a legend entry per bar series.
    let mut labels: Vec<PlacedLabel> = Vec::new();
    let mut legend = Vec::new();
    let items: Vec<LegendItem<'_>> = chart
        .series
        .iter()
        .enumerate()
        .filter(|&(i, _)| is_bar(i))
        .map(|(i, s)| LegendItem {
            series: i,
            slice: None,
            name: s.name(),
            color: colors.get(i).copied().unwrap_or_else(|| theme.series_color(i)),
            shape: SwatchShape::for_mark(Mark::Bar),
            icon: s.icon_document().cloned(),
            hidden: chart.is_series_hidden(i),
        })
        .collect();
    let insets = chrome(chart, &theme, text, &mut labels, &mut legend, items, w, h);
    let header_labels = labels.len();

    // Categories: the longest bar series or the category names.
    let n_cat = clean
        .iter()
        .enumerate()
        .filter(|&(i, _)| is_bar(i))
        .filter_map(|(_, c)| c.points.iter().map(|p| clamp_f64(p.x, 0.0, 1.0e9) as usize + 1).max())
        .max()
        .unwrap_or(0)
        .max(chart.categories.len())
        .clamp(1, limits.max_categories.max(1));
    let category = |k: usize| -> String {
        chart
            .categories
            .get(k)
            .map_or_else(|| (k + 1).to_string(), |s| truncate_chars(s, max_chars))
    };

    // The value domain and its ticks.
    let axis = &chart.y_axis;
    let kind = match axis.scale_kind() {
        ScaleKind::Log => ScaleKind::Log,
        _ => ScaleKind::Linear,
    };
    let stacks = chart
        .stacked
        .then(|| stack_extents(chart, clean, &shown, limits.max_categories));
    let est_w = (w - insets.left - insets.right).max(1.0);
    let hint = clamp_f32(est_w / 90.0, 2.0, axis.tick_hint().max(2) as f32) as usize;
    let lines = [crate::ReferenceAxis::Y, crate::ReferenceAxis::Y2];
    let (domain, nice_step) = axis_domain(chart, &lines, axis, clean, &shown, stacks.as_ref(), kind, hint);
    let ticks = axis_ticks(
        axis,
        kind,
        domain,
        nice_step,
        hint,
        max_ticks,
        max_chars,
        theme.tick_size,
        text,
    );
    let step = tick_step(&ticks, domain);
    let format = axis.number_format();

    // Margins: category names left, tick labels (and the value axis
    // title) below, room for end labels right.
    let tick_h = theme.tick_size * LINE_HEIGHT;
    let names: Vec<(String, f32)> = (0..n_cat)
        .map(|k| {
            let s = category(k);
            let tw = text.width(&s, theme.tick_size, 400);
            (s, tw)
        })
        .collect();
    // Names are measured up to the cap; past it the widest so far stands.
    let name_w = names.iter().map(|n| n.1).fold(0.0, f32::max).min(w * 0.4);
    let cat_title = chart.x_axis.title_text().map(|t| truncate_chars(t, max_chars));
    let value_title = axis.title_text().map(|t| truncate_chars(t, max_chars));
    let title_room = theme.label_size * LINE_HEIGHT + theme.label_gap;
    let labelled = chart.direct_labels
        && (chart.bar_labels != BarLabelMode::None
            || chart
                .series
                .iter()
                .any(|s| s.bar_label_mode_override().is_some_and(|m| m != BarLabelMode::None)));
    let mut end_w = |v: f64| text.width(&value_label(&format, v, step), theme.data_label_size, 600);
    let right_room = if labelled {
        end_w(domain.1).max(end_w(domain.0)) + LABEL_GAP + 2.0
    } else {
        0.0
    };
    let left_room = if labelled && domain.0 < 0.0 {
        end_w(domain.0) + LABEL_GAP
    } else {
        0.0
    };
    let overhang = ticks.last().map_or(0.0, |t| t.2 / 2.0);
    let x0 = insets.left + name_w + TICK_GAP + if cat_title.is_some() { title_room } else { 0.0 };
    let x1 = w - insets.right - right_room.max(overhang);
    let y1 = h - insets.bottom - tick_h - TICK_GAP - if value_title.is_some() { title_room } else { 0.0 };
    let plot = Rect {
        x0: (x0 + left_room).min(x1 - 1.0).max(x0),
        y0: insets.top,
        x1: x1.max(x0 + 1.0),
        y1: y1.max(insets.top + 1.0),
    };

    // Scales: an animation frame may carry its own value domain.
    let domain = state
        .and_then(|st| st.y_domain)
        .filter(|&d| crate::anim::valid_domain(d))
        .unwrap_or(domain);
    let value_range = if axis.is_reversed() {
        (f64::from(plot.x1), f64::from(plot.x0))
    } else {
        (f64::from(plot.x0), f64::from(plot.x1))
    };
    let y_scale = Scale::new(kind, domain, value_range);
    let cat_range = if chart.x_axis.is_reversed() {
        (f64::from(plot.y1), f64::from(plot.y0))
    } else {
        (f64::from(plot.y0), f64::from(plot.y1))
    };
    let x_scale = Scale::new(ScaleKind::Categorical, (0.0, (n_cat - 1) as f64), cat_range);
    let (dlo, dhi) = y_scale.domain();
    let base_value = if kind == ScaleKind::Log {
        dlo
    } else {
        clamp_f64(0.0, dlo, dhi)
    };
    let base_px = y_scale.map(base_value).unwrap_or(plot.x0);

    // Gridlines (vertical, one per tick) and their labels below the plot.
    let snap = |v: f32| (v - 0.5).round() + 0.5;
    let mut grid = Vec::new();
    let grid_on = axis.grid_setting().unwrap_or(true);
    let mut last_label: Option<Rect> = None;
    for (value, s, tw) in ticks {
        let Some(px) = y_scale.map(value) else { continue };
        if px < plot.x0 - 0.5 || px > plot.x1 + 0.5 {
            continue;
        }
        if grid_on {
            let x = snap(px);
            grid.push((Point::new(x, plot.y0), Point::new(x, plot.y1)));
        }
        let l = label(
            s,
            px,
            plot.y1 + TICK_GAP + theme.tick_size * ASCENT,
            theme.tick_size,
            400,
            tw,
            Anchor::Middle,
            0.0,
            theme.text_muted,
        );
        // A label touching the previous one is left out (its line stays).
        if last_label.is_some_and(|p| l.bounds.x0 < p.x1 + 4.0 && p.x0 < l.bounds.x1 + 4.0) {
            continue;
        }
        last_label = Some(l.bounds);
        labels.push(l);
    }
    let grid_dash = if axis.grid_dash_pattern().is_empty() || grid.is_empty() {
        Vec::new()
    } else {
        vec![(0..grid.len(), axis.grid_dash_pattern().to_vec())]
    };
    let bx = snap(base_px);
    let baseline = (Point::new(bx, plot.y0), Point::new(bx, plot.y1));

    // Category names, every `stride`-th one when rows are shorter than a
    // label.
    let band = x_scale.band_width().max(f32::MIN_POSITIVE);
    let stride = crate::num::to_count((tick_h / band).ceil(), n_cat).clamp(1, n_cat.max(1));
    for (k, (s, tw)) in names.into_iter().enumerate() {
        if k % stride != 0 {
            continue;
        }
        let Some(cy) = x_scale.map(k as f64) else { continue };
        labels.push(label(
            s,
            plot.x0 - TICK_GAP,
            cy + theme.tick_size * 0.35,
            theme.tick_size,
            400,
            tw,
            Anchor::End,
            0.0,
            theme.text_muted,
        ));
    }
    // Axis titles: the value axis under its ticks, the category axis
    // rotated along the left edge.
    if let Some(t) = value_title {
        let tw = text.width(&t, theme.label_size, 500);
        labels.push(label(
            t,
            (plot.x0 + plot.x1) / 2.0,
            plot.y1 + TICK_GAP + tick_h + theme.label_gap + theme.label_size * ASCENT,
            theme.label_size,
            500,
            tw,
            Anchor::Middle,
            0.0,
            theme.text_muted,
        ));
    }
    if let Some(t) = cat_title {
        let tw = text.width(&t, theme.label_size, 500);
        labels.push(label(
            t,
            insets.left + theme.label_size * ASCENT,
            (plot.y0 + plot.y1) / 2.0,
            theme.label_size,
            500,
            tw,
            Anchor::Middle,
            -90.0,
            theme.text_muted,
        ));
    }

    // Bars.
    let (series, items) = bars(
        chart, clean, &shown, state, &theme, &colors, &x_scale, &y_scale, plot, base_value,
    );

    // Bar value labels, past each bar's end.
    let first_data_label = labels.len();
    if chart.direct_labels {
        bar_labels(chart, &series, &shown, step, &format, &theme, text, &mut labels);
    }
    let data_labels: Vec<usize> = (first_data_label..labels.len()).collect();

    // Annotations at (value, category); reference lines.
    let mut annotations = Vec::new();
    for a in &chart.annotations {
        let (Some(px), Some(py)) = (y_scale.map(a.y), x_scale.map(a.x)) else {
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
    let references = crate::layout::reference_lines(
        chart,
        &theme,
        plot,
        (&x_scale, &y_scale, None),
        &|x| x,
        max_chars,
        text,
        &mut labels,
        true,
    );

    let mark_area = Rect {
        x0: plot.x0 - 1.0,
        y0: plot.y0 - 1.0,
        x1: plot.x1 + 1.0,
        y1: plot.y1 + 1.0,
    };
    let hit = HitIndex::build(Rect::from_xywh(0.0, 0.0, w, h), items);
    let _ = visible;
    Ok(ChartLayout {
        width,
        height,
        plot,
        mark_area,
        x_scale,
        y_scale,
        y2_scale: None,
        grid,
        baseline,
        labels,
        x_label_rotation: 0.0,
        x_label_stride: stride,
        legend,
        series,
        annotations,
        references,
        highlights: Vec::new(),
        bubble_order: Vec::new(),
        pie: None,
        radial: None,
        sparkline: false,
        horizontal: true,
        reports,
        theme,
        hit,
        pie_frame: None,
        header_labels,
        grid_dash,
        decor: Vec::new(),
        y_formats: [format, NumberFormat::Plain],
        y_steps: [step, 0.0],
        crosshair: Some(false),
        data_labels,
    })
}

/// The bars of every shown bar series and their hit items (see the module
/// docs). Mirrors the vertical layout's bars with the axes swapped.
#[expect(clippy::too_many_arguments, reason = "a private stage of the layout")]
#[expect(clippy::too_many_lines, reason = "grouped and stacked bars in one pass")]
fn bars(
    chart: &Chart,
    clean: &[CleanSeries],
    shown: &[bool],
    state: Option<&ChartState>,
    theme: &Theme,
    colors: &[Color],
    x_scale: &Scale,
    y_scale: &Scale,
    plot: Rect,
    base_value: f64,
) -> (Vec<SeriesGeometry>, Vec<HitItem>) {
    let visible = |i: usize| shown.get(i).copied().unwrap_or(false);
    let presence = |i: usize| {
        state
            .and_then(|st| st.visibility.get(i))
            .copied()
            .filter(|v| v.is_finite())
            .map_or(if visible(i) { 1.0 } else { 0.0 }, |v| clamp_f32(v, 0.0, 1.0))
    };
    let reversed = chart.y_axis.is_reversed();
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
    let mut pos_top: Vec<Option<(usize, usize)>> = vec![None; stack_slots];
    let mut neg_top = pos_top.clone();
    // Bar thickness along the row, as the vertical layout's bar width.
    let weights: Vec<f32> = bar_series.iter().map(|&i| presence(i)).collect();
    let shown_bars = if chart.stacked {
        1.0
    } else {
        weights.iter().sum::<f32>()
    };
    let slots = shown_bars.max(1.0);
    let avail = x_scale.band_width() * (1.0 - theme.bar_group_gap);
    let gap = theme.bar_gap.min(avail / slots * 0.5);
    let thick = ((avail - gap * (slots - 1.0)) / slots)
        .max(MIN_BAR_WIDTH)
        .min(theme.bar_max_width)
        .max(0.0);
    let last_w = if chart.stacked {
        1.0
    } else {
        weights.iter().rev().copied().find(|&w| w > 0.0).unwrap_or(0.0)
    };
    let group_h = (shown_bars * (thick + gap) - gap * last_w).max(0.0);
    let (r0, r1) = x_scale.range();
    let (top_y, bottom_y) = (r0.min(r1) as f32, r0.max(r1) as f32);

    let mut out: Vec<SeriesGeometry> = Vec::with_capacity(chart.series.len());
    let mut items = Vec::new();
    for (i, (s, c)) in chart.series.iter().zip(clean).enumerate() {
        let p_i = presence(i);
        let opacity = state
            .and_then(|st| st.opacity.get(i))
            .copied()
            .map_or(1.0, |o| clamp_f32(o, 0.0, 1.0))
            * p_i;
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
            baseline: y_scale.map(base_value).unwrap_or(plot.x0),
            icon: None,
            intervals: Vec::new(),
            interval_style: s.interval_style(),
        };
        if s.mark() != Mark::Bar || p_i <= 0.0 || crate::data::is_cancelled(chart.cancel.as_deref()) {
            out.push(g);
            continue;
        }
        let drawn = state
            .and_then(|st| st.values.get(i))
            .filter(|v| v.len() == c.points.len());
        let k = bar_series.iter().position(|&b| b == i).unwrap_or(0);
        let (offset, size) = if chart.stacked {
            (0.0, thick)
        } else {
            (weights.iter().take(k).sum::<f32>(), thick * p_i)
        };
        for (j, p) in c.points.iter().enumerate() {
            let Some(cy) = x_scale.map(p.x.floor()) else { continue };
            let v = drawn
                .and_then(|d| d.get(j))
                .copied()
                .filter(|v| v.is_finite())
                .unwrap_or(p.y);
            let slot = category_slot(p.x, stack_slots);
            let (from, to) = match slot {
                Some(si) => {
                    let acc = if v >= 0.0 {
                        pos_acc.get_mut(si)
                    } else {
                        neg_acc.get_mut(si)
                    };
                    match acc {
                        Some(a) => {
                            let from = *a;
                            *a += v * f64::from(p_i);
                            (from, *a)
                        }
                        None => (base_value, v),
                    }
                }
                None => (base_value, v),
            };
            let (Some(px_from), Some(px_to)) = (y_scale.map(from), y_scale.map(to)) else {
                continue;
            };
            let y0 = (cy - group_h / 2.0 + offset * (thick + gap)).max(top_y);
            let y1 = (y0 + size).min(bottom_y).max(y0);
            let data_negative = to < from;
            // Pixel direction: a reversed value axis grows positive bars left.
            let negative = data_negative != reversed;
            let mut rect = Rect {
                x0: px_from.min(px_to),
                y0,
                x1: px_from.max(px_to),
                y1,
            };
            if slot.is_some() && from != base_value {
                if negative {
                    rect.x1 = (rect.x1 - theme.bar_gap).max(rect.x0);
                } else {
                    rect.x0 = (rect.x0 + theme.bar_gap).min(rect.x1);
                }
            }
            if visible(i) {
                items.push(HitItem {
                    series: i,
                    index: p.index,
                    x: p.x,
                    y: p.y,
                    anchor: Point::new(px_to, (rect.y0 + rect.y1) / 2.0),
                    rect,
                    shape: HitShape::Rect,
                });
            }
            if let Some(si) = slot.filter(|_| to != from) {
                let tops = if data_negative { &mut neg_top } else { &mut pos_top };
                if let Some(t) = tops.get_mut(si) {
                    *t = Some((out.len(), g.bars.len()));
                }
            }
            if !c.intervals.is_empty() {
                let mid = (rect.y0 + rect.y1) / 2.0;
                g.intervals
                    .push(interval_at(c.intervals.get(j), to - p.y, y_scale, |px| {
                        Point::new(px, mid)
                    }));
            }
            g.bars.push(rect);
            g.values.push(v);
            g.bar_negative.push(negative);
            g.bar_round.push(slot.is_none());
        }
        out.push(g);
    }
    for (gi, bi) in pos_top.into_iter().chain(neg_top).flatten() {
        if let Some(r) = out.get_mut(gi).and_then(|g| g.bar_round.get_mut(bi)) {
            *r = true;
        }
    }
    (out, items)
}

/// Bar value labels of a horizontal chart (see the module docs).
#[expect(clippy::too_many_arguments, reason = "a private stage of the layout")]
fn bar_labels(
    chart: &Chart,
    series: &[SeriesGeometry],
    shown: &[bool],
    step: f64,
    format: &NumberFormat,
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
    let size = theme.data_label_size;
    let mut placed: Vec<Rect> = Vec::new();
    let mut push = |labels: &mut Vec<PlacedLabel>, l: PlacedLabel| {
        let b = l.bounds;
        if !placed
            .iter()
            .any(|p| b.x0 < p.x1 && p.x0 < b.x1 && b.y0 < p.y1 && p.y0 < b.y1)
        {
            placed.push(b);
            labels.push(l);
        }
    };
    // How far a bar reaches past its end: to the end of its error bar.
    let reach = |g: &SeriesGeometry, k: usize, r: &Rect, neg: bool| {
        let iv = g.intervals.get(k).copied().flatten();
        let (lo, hi) = iv.map_or((r.x0, r.x1), |(a, b)| (a.x.min(b.x), a.x.max(b.x)));
        if neg { r.x0.min(lo) } else { r.x1.max(hi) }
    };
    let end_label = |t: String, w: f32, g: &SeriesGeometry, k: usize, r: &Rect, neg: bool, opacity: f32| {
        let cy = (r.y0 + r.y1) / 2.0 + size * 0.35;
        let edge = reach(g, k, r, neg);
        let (x, anchor) = if neg {
            (edge - LABEL_GAP, Anchor::End)
        } else {
            (edge + LABEL_GAP, Anchor::Start)
        };
        label(t, x, cy, size, 600, w, anchor, 0.0, theme.text.with_opacity(opacity))
    };
    let bars = || {
        series
            .iter()
            .filter(|g| g.mark == Mark::Bar && shown.get(g.series).copied().unwrap_or(false) && g.opacity > 0.0)
    };
    for g in bars().filter(|g| mode_of(g.series) == BarLabelMode::All) {
        for (k, ((r, &v), &neg)) in g.bars.iter().zip(&g.values).zip(&g.bar_negative).enumerate() {
            let t = value_label(format, v, step);
            let w = text.width(&t, size, 600);
            if chart.stacked {
                if r.width() >= w + 8.0 && r.height() >= size * LINE_HEIGHT * 0.9 {
                    let ink = crate::polar::on_color(g.color, theme).with_opacity(g.opacity);
                    let cx = (r.x0 + r.x1) / 2.0;
                    let cy = (r.y0 + r.y1) / 2.0 + size * 0.35;
                    push(labels, label(t, cx, cy, size, 600, w, Anchor::Middle, 0.0, ink));
                }
            } else {
                push(labels, end_label(t, w, g, k, r, neg, g.opacity));
            }
        }
    }
    if chart.stacked {
        return;
    }
    // The longest positive bar among the `PeakOnly` series.
    let mut best: Option<(f64, &SeriesGeometry, usize)> = None;
    for g in bars().filter(|g| {
        mode_of(g.series) == BarLabelMode::PeakOnly
            && chart
                .series
                .get(g.series)
                .is_some_and(|s| s.y_axis_id() == AxisId::Primary)
    }) {
        for (k, (&v, &neg)) in g.values.iter().zip(&g.bar_negative).enumerate() {
            if !neg && v > 0.0 && best.is_none_or(|(b, _, _)| v > b) {
                best = Some((v, g, k));
            }
        }
    }
    if let Some((v, g, k)) = best
        && let Some(r) = g.bars.get(k)
    {
        let t = value_label(format, v, step);
        let w = text.width(&t, size, 600);
        push(labels, end_label(t, w, g, k, r, false, g.opacity));
    }
}
