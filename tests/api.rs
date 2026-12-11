//! Basic scene emission, outputs, hit testing, animation and text layout
//! through a host outliner.

use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use chart_flat::svg_flat::{
    Color, GlyphOutliner, Path, PathSegment, Pixmap, Point, RasterOptions, Rasterizer, SceneCommand, SvgDocument,
    TextOutline, TextRequest, VectorScene,
};
use chart_flat::{
    AnimationState, Annotation, Axis, Chart, ChartError, ChartLimits, Easing, LegendMode, Mark, ScaleKind, Series,
    Theme,
};

/// A fake font: every character is a square of 0.5 em advance 0.6 em.
#[derive(Debug)]
struct BoxFont;

impl GlyphOutliner for BoxFont {
    fn outline(&self, request: &TextRequest<'_>) -> Option<TextOutline> {
        let s = request.font_size;
        let mut path = Path::new();
        let mut x = 0.0;
        for _ in request.text.chars() {
            path.extend(&Path::rect(x, -0.7 * s, 0.5 * s, 0.7 * s, 0.0, 0.0));
            x += 0.6 * s;
        }
        Some(TextOutline::new(path, x))
    }
}

fn sample() -> Chart {
    Chart::new(400, 240)
        .title("Sample")
        .series(Series::line("a", vec![1.0, 3.0, 2.0, 5.0]))
        .series(Series::area("b", vec![2.0, 1.0, 4.0, 3.0]))
}

#[test]
fn emits_marks_grid_and_background() {
    let scene = sample().to_scene().unwrap();
    let fills = scene
        .commands()
        .iter()
        .filter(|c| matches!(c, SceneCommand::Fill(_)))
        .count();
    let strokes = scene
        .commands()
        .iter()
        .filter(|c| matches!(c, SceneCommand::Stroke(_)))
        .count();
    // Background, area, two legend swatches; grid, axis and two lines.
    assert!(fills >= 4, "{fills}");
    assert!(strokes >= 4, "{strokes}");
    assert_eq!(scene.open_layers(), 0);
}

#[test]
fn scene_is_reused_between_frames() {
    let chart = sample();
    let mut scene = VectorScene::default();
    chart.render_into(&mut scene).unwrap();
    let first = scene.commands().to_vec();
    let cap = scene.capacity();
    chart.render_into(&mut scene).unwrap();
    assert_eq!(scene.commands(), first.as_slice());
    assert_eq!(scene.capacity(), cap);
}

#[test]
#[cfg_attr(miri, ignore = "full-canvas rasterization is too slow under Miri")]
fn png_and_pixmap_outputs_match() {
    let chart = sample();
    let pixmap = chart.render_pixmap().unwrap();
    assert_eq!((pixmap.width(), pixmap.height()), (400, 240));
    // The light theme paints an opaque white background.
    assert_eq!(pixmap.pixel(0, 0), Some(Color::rgb(255, 255, 255)));
    let mut scene = VectorScene::default();
    let mut target = Pixmap::empty();
    chart
        .render_pixmap_into(&mut scene, &mut Rasterizer::new(), &mut target)
        .unwrap();
    assert_eq!(target.data(), pixmap.data());
    assert_eq!(chart.to_png().unwrap(), pixmap.encode_png());
}

#[test]
#[cfg_attr(miri, ignore = "full-canvas rasterization is too slow under Miri")]
fn svg_round_trips_through_svg_flat() {
    let chart = sample();
    let svg = chart.to_svg().unwrap();
    let doc = SvgDocument::parse(&svg).unwrap();
    assert_eq!(doc.size(), (400.0, 240.0));
    let reparsed = doc.render_rgba(400, 240, Color::BLACK);
    let direct = chart.render_pixmap().unwrap();
    // Same geometry: pixels agree up to anti-aliasing rounding.
    let max_diff = reparsed
        .data()
        .iter()
        .zip(direct.data())
        .map(|(a, b)| a.abs_diff(*b))
        .max()
        .unwrap();
    assert!(max_diff <= 8, "max channel difference {max_diff}");
}

#[test]
fn hit_test_finds_points_and_bars() {
    let chart = Chart::new(300, 200)
        .series(Series::bar("b", vec![4.0, 8.0, 2.0]))
        .series(Series::bar("c", vec![1.0, 2.0, 3.0]));
    let layout = chart.layout().unwrap();
    let bar = layout.series[0].bars[1];
    let hit = chart
        .hit_test((bar.x0 + bar.x1) / 2.0, (bar.y0 + bar.y1) / 2.0)
        .unwrap();
    assert_eq!((hit.series, hit.index, hit.y), (0, 1, 8.0));
    assert_eq!(hit.distance, 0.0);
    assert_eq!(chart.hit_test(-50.0, -50.0), None);
    assert_eq!(chart.hit_test(f32::NAN, 0.0), None);
}

#[test]
fn stacked_bars_accumulate() {
    let chart = Chart::new(300, 200)
        .stacked(true)
        .series(Series::bar("a", vec![1.0, 2.0]))
        .series(Series::bar("b", vec![3.0, 4.0]));
    let layout = chart.layout().unwrap();
    let (a, b) = (layout.series[0].bars[0], layout.series[1].bars[0]);
    let gap = layout.theme.bar_gap;
    assert!((a.y0 - b.y1 - gap).abs() < 1e-3, "b sits on a, a surface gap apart");
    // Only the outer end of the stack is rounded.
    assert_eq!(
        (layout.series[0].bar_round[0], layout.series[1].bar_round[0]),
        (false, true)
    );
    assert!(layout.y_scale.domain().1 >= 6.0);
}

#[test]
fn animation_frames_interpolate() {
    let chart = sample();
    let target = chart.state().unwrap();
    let mut anim = AnimationState::new(target.with_baseline(0.0), target.clone(), 0.3, Easing::CubicOut);
    let mut scene = VectorScene::default();
    let mut frames = 0;
    while anim.advance(1.0 / 120.0) {
        chart.render_state_into(anim.state(), &mut scene).unwrap();
        frames += 1;
        assert!(frames < 1000);
    }
    assert_eq!(anim.state(), &target);
    // The last frame equals the static chart.
    chart.render_state_into(anim.state(), &mut scene).unwrap();
    assert_eq!(scene.commands(), chart.to_scene().unwrap().commands());
}

#[test]
fn labels_measured_with_outliner_and_drawn() {
    let chart = sample()
        .x_axis(Axis::new().title("x"))
        .y_axis(Axis::new().title("y"))
        .glyph_outliner(Arc::new(BoxFont));
    let layout = chart.layout().unwrap();
    let title = &layout.labels[0];
    // BoxFont: 6 chars, last square ends at 5 × 0.6 em + 0.5 em = 3.5 em.
    let size = layout.theme.title_size;
    assert!((title.width - 3.5 * size).abs() < 0.5, "{}", title.width);
    let with_text = chart.to_scene().unwrap().commands().len();
    let without = sample().to_scene().unwrap().commands().len();
    assert!(with_text > without);
}

#[test]
fn long_category_labels_rotate_without_overlap() {
    let cats: Vec<String> = (0..8).map(|i| format!("category number {i}")).collect();
    let chart = Chart::new(500, 300)
        .categories(cats)
        .series(Series::bar("v", (0..8).map(f64::from).collect::<Vec<_>>()));
    let layout = chart.layout().unwrap();
    assert_eq!((layout.x_label_rotation, layout.x_label_stride), (-45.0, 1));
    let gap_needed = layout.theme.tick_size * chart_flat::layout::LINE_HEIGHT;
    let xs: Vec<f32> = layout
        .labels
        .iter()
        .filter(|l| l.rotation == layout.x_label_rotation)
        .map(|l| l.x)
        .collect();
    assert_eq!(xs.len(), 8);
    let sin = layout.x_label_rotation.abs().to_radians().sin();
    for w in xs.windows(2) {
        assert!((w[1] - w[0]) * sin >= gap_needed - 1e-3);
    }
    // Every label stays on the canvas.
    assert!(layout.labels.iter().all(|l| l.bounds.x0 >= 0.0), "{:?}", layout.labels);
}

#[test]
fn dense_category_labels_thin_to_a_regular_step() {
    let cats: Vec<String> = (0..48).map(|i| format!("{:02}:{:02}", i / 2, (i % 2) * 30)).collect();
    let chart = Chart::new(500, 300)
        .categories(cats)
        .series(Series::bar("v", (0..48).map(f64::from).collect::<Vec<_>>()));
    let layout = chart.layout().unwrap();
    assert_eq!(layout.x_label_rotation, 0.0);
    assert!(chart_flat::layout::THIN_STEPS.contains(&layout.x_label_stride));
    let mut ticks: Vec<_> = layout
        .labels
        .iter()
        .filter(|l| l.anchor == chart_flat::layout::Anchor::Middle && l.y > layout.plot.y1)
        .collect();
    ticks.sort_by(|a, b| a.x.total_cmp(&b.x));
    assert_eq!(ticks.len(), 48usize.div_ceil(layout.x_label_stride));
    for w in ticks.windows(2) {
        assert!(w[1].bounds.x0 - w[0].bounds.x1 >= layout.theme.label_gap - 1e-3);
    }
}

#[test]
fn time_and_log_axes() {
    let day = 86_400.0;
    let xs: Vec<f64> = (0..30).map(|i| 1.7e9 + f64::from(i) * day).collect();
    let chart = Chart::new(500, 260)
        .x_axis(Axis::new().kind(ScaleKind::Time))
        .y_axis(Axis::new().kind(ScaleKind::Log))
        .series(Series::line("t", (1..=30).map(|i| f64::from(i).powi(3)).collect::<Vec<_>>()).with_x(xs));
    let layout = chart.layout().unwrap();
    assert!(
        layout
            .labels
            .iter()
            .any(|l| l.text.starts_with("2023-") || l.text.starts_with("2023"))
    );
    assert!(layout.labels.iter().any(|l| l.text == "1000"));
}

#[test]
fn icons_in_legend_markers_and_annotations() {
    let icon = Arc::new(
        SvgDocument::parse(r#"<svg xmlns="http://www.w3.org/2000/svg" width="8" height="8"><circle cx="4" cy="4" r="4" fill="red"/></svg>"#)
            .unwrap(),
    );
    let chart = Chart::new(300, 200)
        .legend(LegendMode::Show)
        .series(Series::scatter("s", vec![1.0, 2.0, 3.0]).icon(icon.clone()))
        .annotation(Annotation::new(1.0, 2.0, "peak").icon(icon));
    let layout = chart.layout().unwrap();
    assert!(layout.legend[0].icon.is_some());
    assert_eq!(layout.series[0].mark, Mark::Scatter);
    // Legend icon, three markers and the annotation each push a layer.
    let layers = chart
        .to_scene()
        .unwrap()
        .commands()
        .iter()
        .filter(|c| matches!(c, SceneCommand::PushLayer(_)))
        .count();
    assert!(layers >= 6, "{layers}");
}

#[test]
fn limits_and_cancellation() {
    let mut chart = Chart::new(100, 100).limits(ChartLimits::default().max_series(1));
    chart = chart
        .series(Series::line("a", vec![1.0]))
        .series(Series::line("b", vec![1.0]));
    assert!(matches!(
        chart.layout(),
        Err(ChartError::LimitExceeded { what: "series", .. })
    ));

    let small = ChartLimits::default().max_scene_commands(2);
    let err = sample().limits(small).to_scene().unwrap_err();
    assert!(matches!(err, ChartError::Render(_)), "{err:?}");

    let flag = Arc::new(AtomicBool::new(true));
    assert_eq!(sample().cancel_flag(flag).to_png(), Err(ChartError::Cancelled));
}

#[test]
#[cfg_attr(miri, ignore = "full-canvas rasterization is too slow under Miri")]
fn dark_theme_renders() {
    let px = sample().theme(Theme::dark()).render_pixmap().unwrap();
    let bg = px.pixel(0, 0).unwrap();
    assert!(bg.r < 60 && bg.a == 255);
}

/// Number of subpaths (move-tos) in the first stroke of `scene` after the
/// grid, i.e. the first series line.
fn line_runs(chart: &Chart) -> Vec<usize> {
    let layout = chart.layout().unwrap();
    layout.series[0].segments().map(<[_]>::len).collect()
}

#[test]
fn gaps_split_lines_in_layout_and_scene() {
    let nan = f64::NAN;
    // Leading, trailing, consecutive and single interior missing values.
    let ys = vec![nan, 1.0, 2.0, nan, 3.0, nan, nan, 4.0, 5.0, nan];
    assert_eq!(
        line_runs(&Chart::new(300, 200).series(Series::line("l", ys.clone()))),
        vec![2, 1, 2]
    );
    assert_eq!(
        line_runs(&Chart::new(300, 200).series(Series::area("a", ys.clone()))),
        vec![2, 1, 2]
    );
    assert_eq!(
        line_runs(&Chart::new(300, 200).series(Series::line("s", ys.clone()).span_gaps(true))),
        vec![5]
    );
    // The stroke has one subpath per run of two or more points; the single
    // point is a dot.
    let scene = Chart::new(300, 200).series(Series::line("l", ys)).to_scene().unwrap();
    let strokes: Vec<usize> = scene
        .commands()
        .iter()
        .filter_map(|c| match c {
            SceneCommand::Stroke(s) => Some(
                s.path
                    .segments()
                    .iter()
                    .filter(|p| matches!(p, PathSegment::MoveTo(_)))
                    .count(),
            ),
            _ => None,
        })
        .collect();
    // Grid, the series line, the axis.
    assert!(strokes.contains(&2), "{strokes:?}");
}

#[test]
fn log_scale_breaks_at_unshowable_values() {
    let chart = Chart::new(300, 200)
        .y_axis(Axis::new().kind(ScaleKind::Log))
        .series(Series::line("l", vec![1.0, 10.0, 0.0, 100.0, 1000.0]));
    assert_eq!(line_runs(&chart), vec![2, 2]);
}

#[test]
fn pie_angles_follow_values_and_hit_test_in_polar_coordinates() {
    let chart = Chart::new(400, 300)
        .categories(["a", "b", "c"])
        .series(Series::pie("p", vec![50.0, 30.0, 20.0]));
    let layout = chart.layout().unwrap();
    let pie = layout.pie.as_ref().unwrap();
    assert!(layout.grid.is_empty() && layout.series.is_empty());
    // Every slice is named outside, so no legend repeats the names; the
    // percentage goes inside where it fits.
    assert!(layout.legend.is_empty());
    for (s, name) in pie.slices.iter().zip(["a", "b", "c"]) {
        assert_eq!(layout.labels[s.outside_label.unwrap()].text, name);
    }
    assert_eq!(layout.labels[pie.slices[0].label.unwrap()].text, "50%");
    let tau = std::f32::consts::TAU;
    let first = &pie.slices[0];
    assert!(
        (first.start + std::f32::consts::FRAC_PI_2).abs() < 1e-5,
        "starts at 12 o'clock"
    );
    assert!((pie.slices[2].end - first.start - tau).abs() < 1e-4, "a full turn");
    for (s, v) in pie.slices.iter().zip([0.5f64, 0.3, 0.2]) {
        assert!((f64::from((s.end - s.start) / tau) - v).abs() < 1e-5);
        assert!((s.fraction - v).abs() < 1e-12);
    }
    // At each slice's label anchor the hit test returns that slice.
    for (k, s) in pie.slices.iter().enumerate() {
        let mid = (s.start + s.end) / 2.0;
        let r = pie.outer * 0.62;
        let hit = chart
            .hit_test(pie.center.x + r * mid.cos(), pie.center.y + r * mid.sin())
            .unwrap();
        assert_eq!((hit.index, hit.distance), (k, 0.0));
    }
    // Outside the pie, beyond the hit radius: nothing.
    assert_eq!(chart.hit_test(pie.center.x, pie.center.y - pie.outer - 20.0), None);
}

#[test]
fn donut_hole_does_not_hit() {
    let chart = Chart::new(300, 300).series(Series::donut("d", vec![1.0, 1.0]));
    let layout = chart.layout().unwrap();
    let pie = layout.pie.as_ref().unwrap();
    assert!((pie.inner / pie.outer - chart_flat::data::DONUT_INNER_RADIUS).abs() < 1e-5);
    assert_eq!(chart.hit_test(pie.center.x, pie.center.y), None);
}

#[test]
fn small_slices_get_outside_labels_without_overlap() {
    let values = vec![70.0, 6.0, 5.0, 4.0, 3.0, 3.0, 2.5, 2.0, 1.5, 1.0, 1.0, 1.0];
    let chart = Chart::new(480, 320)
        .glyph_outliner(Arc::new(BoxFont))
        .series(Series::pie("p", values));
    let layout = chart.layout().unwrap();
    let pie = layout.pie.as_ref().unwrap();
    let outside: Vec<_> = pie.slices.iter().filter(|s| s.leader.is_some()).collect();
    assert!(!outside.is_empty());
    let lh = (layout.theme.label_size * chart_flat::layout::LINE_HEIGHT).max(chart_flat::polar::OUTSIDE_LABEL_SPACING);
    // Slices under 2% get no label.
    assert!(
        pie.slices
            .iter()
            .filter(|s| s.fraction < 0.02)
            .all(|s| s.outside_label.is_none())
    );
    for side in [true, false] {
        let mut ys: Vec<f32> = outside
            .iter()
            .filter(|s| (s.leader.unwrap()[2].x > pie.center.x) == side)
            .map(|s| layout.labels[s.outside_label.unwrap()].y)
            .collect();
        ys.sort_by(f32::total_cmp);
        for w in ys.windows(2) {
            assert!(w[1] - w[0] >= lh - 1e-3, "{ys:?}");
        }
    }
    // Every label stays on the canvas.
    for l in &layout.labels {
        assert!(l.bounds.x0 >= 0.0 && l.bounds.x1 <= 480.0, "{l:?}");
    }
}

#[test]
fn pie_sweeps_open_from_zero() {
    let chart = Chart::new(300, 300).series(Series::pie("p", vec![2.0, 1.0, 1.0]));
    let target = chart.state().unwrap();
    let mut half = target.with_baseline(0.0);
    half.lerp_into(&target.with_baseline(0.0), &target, 0.5);
    let layout = chart.layout_with_state(&half).unwrap();
    let pie = layout.pie.unwrap();
    let swept = pie.slices.last().unwrap().end - pie.slices[0].start;
    assert!((swept - std::f32::consts::PI).abs() < 1e-4, "half a turn at t = 0.5");
}

#[test]
fn bubbles_scale_by_area_and_hit_as_circles() {
    let chart = Chart::new(400, 300).series(Series::bubble("b", vec![1.0, 2.0, 3.0], vec![0.0, 25.0, 100.0]));
    let layout = chart.layout().unwrap();
    let g = &layout.series[0];
    let t = &layout.theme;
    // r = r_max · √(size / size_max), clamped to the theme range.
    assert_eq!(g.radii[0], t.bubble_min_radius);
    assert_eq!(g.radii[2], t.bubble_max_radius);
    assert!((g.radii[1] - t.bubble_max_radius * 0.5).abs() < 1e-4);
    // Largest first in drawing order.
    assert_eq!(layout.bubble_order, vec![(0, 2), (0, 1), (0, 0)]);
    // The largest bubble fits inside the plot.
    let (p, r) = (g.points[2], g.radii[2]);
    assert!(p.y - r >= layout.plot.y0 - 0.5 && p.x + r <= layout.plot.x1 + 0.5);
    // Just inside the edge hits; the bounding-box corner beyond the hit radius does not.
    let hit = chart.hit_test(p.x + r - 1.0, p.y).unwrap();
    assert_eq!((hit.index, hit.distance), (2, 0.0));
    let corner = r * 0.95;
    let miss = chart.hit_test(p.x - corner, p.y + corner);
    assert!(miss.is_none_or(|h| h.index != 2 || h.distance > 0.0));
}

#[test]
fn sparkline_is_chrome_free() {
    let chart = Chart::sparkline(120, 30)
        .title("ignored")
        .highlights(chart_flat::Highlights::ALL)
        .series(Series::line("s", vec![3.0, 1.0, 4.0, 1.0, 5.0, 2.0]));
    let layout = chart.layout().unwrap();
    assert!(layout.labels.is_empty() && layout.grid.is_empty() && layout.legend.is_empty());
    assert!(layout.plot.x0 <= 5.0 && layout.plot.x1 >= 115.0);
    use chart_flat::layout::HighlightKind::{Last, Max, Min};
    let kinds: Vec<_> = layout.highlights.iter().map(|d| d.kind).collect();
    assert_eq!(kinds, vec![Min, Max, Last]);
    let pts = &layout.series[0].points;
    // Min is the first of the two 1.0 values; max is 5.0.
    assert_eq!(layout.highlights[0].center, pts[1]);
    assert_eq!(layout.highlights[1].center, pts[4]);
    assert_eq!(layout.highlights[2].center, pts[5]);
    // No background, axis or gridlines: a line and three dots (with rings,
    // when the theme has a background).
    let scene = chart.to_scene().unwrap();
    let strokes = scene
        .commands()
        .iter()
        .filter(|c| matches!(c, SceneCommand::Stroke(_)))
        .count();
    assert_eq!(strokes, 1);
}

#[test]
fn live_edits_rebuild_the_layout() {
    use chart_flat::{BarLabelMode, TooltipMode};
    let chart = sample();
    let before = chart.state().ok().and_then(|s| s.y_domain);
    let doubled = chart.map_series(|i, s| {
        let ys: Vec<f64> = s.ys().iter().map(|v| v * 2.0 + i as f64).collect();
        s.with_values(ys)
    });
    assert_eq!(doubled.series_list()[0].ys(), &[2.0, 6.0, 4.0, 10.0]);
    assert_eq!(doubled.series_list()[1].ys(), &[5.0, 3.0, 9.0, 7.0]);
    let after = doubled.state().ok().and_then(|s| s.y_domain);
    assert!(
        after.zip(before).is_some_and(|(a, b)| a.1 > b.1),
        "{before:?} -> {after:?}"
    );
    // Getters return what the builder set.
    let tuned = doubled
        .bar_label_mode(BarLabelMode::All)
        .tooltip_mode(TooltipMode::Nearest);
    assert_eq!(tuned.bar_label_mode_setting(), BarLabelMode::All);
    assert_eq!(tuned.tooltip_mode_setting(), TooltipMode::Nearest);
    let axis = tuned.y_axis_settings().clone().begin_at_zero(true);
    let _ = tuned.x_axis_settings();
    let _ = tuned.y2_axis_settings();
    assert!(tuned.y_axis(axis).state().is_ok());
}

// ----- slice label modes, unlabeled slices, slice colors ---------------------

/// A half donut over the top (9 to 3 o'clock) with an unlabeled remainder.
fn gauge(labels: chart_flat::SliceLabels) -> Chart {
    Chart::new(320, 200).categories(["used", "free"]).series(
        Series::donut("disk", vec![72.0, 28.0])
            .rotation_deg(-180.0)
            .circumference_deg(180.0)
            .unlabeled_slices(&[1])
            .slice_labels(labels),
    )
}

#[test]
fn slice_labels_none_reclaims_the_label_margin() {
    use chart_flat::SliceLabels;
    let labeled = gauge(SliceLabels::Auto);
    let bare = gauge(SliceLabels::None);
    let (l, b) = (labeled.layout().unwrap(), bare.layout().unwrap());
    let (lp, bp) = (l.pie.as_ref().unwrap(), b.pie.as_ref().unwrap());
    // No labels, no leaders, no legend.
    assert!(
        bp.slices
            .iter()
            .all(|s| s.label.is_none() && s.outside_label.is_none() && s.leader.is_none())
    );
    assert!(b.legend.is_empty());
    // The arc's unit box is [-1, 1] × [-1, 0] (the inner radius is inside
    // it), so the whole plot fits a radius of min(w / 2, h), less 1 px.
    let plot = b.plot;
    let want = (plot.width() / 2.0).min(plot.height()) - 1.0;
    assert!((bp.outer - want).abs() < 1e-3, "{} vs {want}", bp.outer);
    assert!(bp.outer > lp.outer + 10.0, "{} vs {}", bp.outer, lp.outer);
    // Centered in the plot: the arc's chord sits on its bottom edge region.
    assert!((bp.center.x - (plot.x0 + plot.x1) / 2.0).abs() < 1e-3);
    assert!((bp.inner - bp.outer * chart_flat::data::DONUT_INNER_RADIUS).abs() < 1e-3);
}

#[test]
fn unlabeled_slices_are_drawn_but_never_named_hit_or_listed() {
    use chart_flat::SliceLabels;
    let chart = gauge(SliceLabels::Auto).legend(LegendMode::Show);
    let layout = chart.layout().unwrap();
    let pie = layout.pie.as_ref().unwrap();
    let (used, free) = (&pie.slices[0], &pie.slices[1]);
    // Drawn: its share of the arc, in the grid color.
    assert!(((free.end - free.start) - 0.28 * std::f32::consts::PI).abs() < 1e-4);
    assert_eq!(free.color, chart.theme_setting().grid);
    // Never labelled; the labelled slice's percentage is of the total.
    assert!(free.label.is_none() && free.outside_label.is_none());
    let text = |i: Option<usize>| i.map(|i| layout.labels[i].text.clone());
    assert!(
        text(used.outside_label).is_some_and(|t| t.contains("72%")),
        "{:?}",
        text(used.outside_label)
    );
    // Not in the legend.
    assert_eq!(layout.legend.len(), 1);
    assert_eq!(layout.legend[0].slice, Some(0));
    // Not hit-tested, so never hovered or given a tooltip.
    let mid = (free.start + free.end) / 2.0;
    let r = (pie.inner + pie.outer) / 2.0;
    let (x, y) = (pie.center.x + r * mid.cos(), pie.center.y + r * mid.sin());
    assert_eq!(chart.hit_test(x, y), None);
    assert!(chart.clone().pointer_at(Some((x, y))).state().unwrap().hover.is_empty());
    assert!(chart.clone().tooltip_at(Some((x, y))).tooltip().unwrap().is_none());
    let mid = (used.start + used.end) / 2.0;
    let hit = chart.hit_test(pie.center.x + r * mid.cos(), pie.center.y + r * mid.sin());
    assert_eq!(hit.map(|h| h.index), Some(0));
}

#[test]
fn slice_label_modes_place_labels_where_asked() {
    use chart_flat::SliceLabels;
    let pie = |labels| {
        Chart::new(400, 300)
            .categories(["a", "b", "c", "d"])
            .series(Series::pie("p", vec![50.0, 30.0, 19.0, 1.0]).slice_labels(labels))
    };
    // Outside: every labeled slice (≥ 2%) named outside with its share,
    // nothing inside.
    let c = pie(SliceLabels::Outside);
    let l = c.layout().unwrap();
    let p = l.pie.as_ref().unwrap();
    for (s, want) in p.slices.iter().zip(["a 50%", "b 30%", "c 19%"]) {
        assert!(s.label.is_none());
        assert_eq!(l.labels[s.outside_label.unwrap()].text, want);
    }
    assert!(p.slices[3].outside_label.is_none() && p.slices[3].label.is_none());
    // Inside: percentages inside, no outside labels, a larger pie than Auto.
    let auto = pie(SliceLabels::Auto).layout().unwrap().pie.clone().unwrap();
    let c = pie(SliceLabels::Inside);
    let l = c.layout().unwrap();
    let p = l.pie.as_ref().unwrap();
    assert!(p.slices.iter().all(|s| s.outside_label.is_none() && s.leader.is_none()));
    assert_eq!(l.labels[p.slices[0].label.unwrap()].text, "50%");
    assert!(p.outer > auto.outer);
    // Inside on a donut puts the percentage in the middle of the ring.
    let c = Chart::new(400, 300)
        .categories(["a", "b"])
        .series(Series::donut("d", vec![60.0, 40.0]).slice_labels(SliceLabels::Inside));
    let l = c.layout().unwrap();
    let p = l.pie.as_ref().unwrap();
    let s = &p.slices[0];
    let label = &l.labels[s.label.unwrap()];
    assert_eq!(label.text, "60%");
    let mid = (s.start + s.end) / 2.0;
    let rm = (p.inner + p.outer) / 2.0;
    assert!((label.x - (p.center.x + rm * mid.cos())).abs() < 1e-3);
    // Default Auto is unchanged: no setting equals Auto.
    let plain = Chart::new(400, 300)
        .categories(["a", "b", "c", "d"])
        .series(Series::pie("p", vec![50.0, 30.0, 19.0, 1.0]));
    assert_same_labels(
        &plain.layout().unwrap().labels,
        &pie(SliceLabels::Auto).layout().unwrap().labels,
    );
}

/// Asserts that two independently laid out label lists are the same:
/// bit for bit natively, where layout is deterministic. Miri deliberately
/// adds a few ulps of error to float functions such as `sin` and `cos`,
/// so under Miri positions and bounds may differ by up to 1e-3 px; every
/// other field must still match exactly.
fn assert_same_labels(a: &[chart_flat::layout::PlacedLabel], b: &[chart_flat::layout::PlacedLabel]) {
    if !cfg!(miri) {
        assert_eq!(a, b);
        return;
    }
    assert_eq!(a.len(), b.len());
    let near = |p: f32, q: f32| (p - q).abs() <= 1e-3;
    for (p, q) in a.iter().zip(b) {
        assert_eq!(
            (&p.text, p.size, p.weight, p.rotation, p.anchor, p.color, p.width),
            (&q.text, q.size, q.weight, q.rotation, q.anchor, q.color, q.width),
        );
        let (r, t) = (p.bounds, q.bounds);
        assert!(
            near(p.x, q.x)
                && near(p.y, q.y)
                && near(r.x0, t.x0)
                && near(r.y0, t.y0)
                && near(r.x1, t.x1)
                && near(r.y1, t.y1),
            "{p:?} != {q:?}"
        );
    }
}

#[test]
fn slice_colors_override_ring_legend_and_tooltip() {
    let red = Color::rgb(220, 40, 40);
    let chart = Chart::new(400, 300)
        .categories(["a", "b", "c"])
        .legend(LegendMode::Show)
        .series(
            Series::pie("p", vec![2.0, 1.0, 1.0])
                .unlabeled_slices(&[2])
                .slice_colors(&[None, Some(red), Some(Color::BLACK), Some(Color::WHITE)]),
        );
    let layout = chart.layout().unwrap();
    let pie = layout.pie.as_ref().unwrap();
    let theme = chart.theme_setting();
    assert_eq!(pie.slices[0].color, theme.series_color(0));
    assert_eq!(pie.slices[1].color, red);
    // An override wins over the unlabeled grid color.
    assert_eq!(pie.slices[2].color, Color::BLACK);
    assert_eq!(layout.legend.len(), 2);
    assert_eq!(layout.legend[1].color, red);
}

// ----- Chart::describe -------------------------------------------------------

/// A hit on mark `(series, index)`: `describe` looks marks up by these
/// two indices only (checked against a real `hit_test` where it matters).
fn hit_at_mark(series: usize, index: usize) -> chart_flat::HitResult {
    chart_flat::HitResult {
        series,
        index,
        x: 0.0,
        y: 0.0,
        anchor: Point::new(0.0, 0.0),
        distance: 0.0,
    }
}

#[test]
fn describe_names_categories_slices_and_values() {
    // Bars and a line on a categorical axis: the category of the slot.
    let combo = Chart::new(400, 260)
        .categories(["Mon", "Tue", "Wed"])
        .series(Series::bar("visits", vec![3.0, 5.0, 4.0]))
        .series(Series::line("goal", vec![4.0, 4.5, 5.0]));
    let bar = combo.layout().unwrap().series[0].bars[2];
    let real = combo.hit_test((bar.x0 + bar.x1) / 2.0, bar.y1 - 1.0).unwrap();
    assert_eq!((real.series, real.index), (0, 2));
    let info = combo.describe(&real).unwrap();
    assert_eq!((info.series_name, info.label, info.value), ("visits", Some("Wed"), 4.0));
    let info = combo.describe(&hit_at_mark(1, 1)).unwrap();
    assert_eq!((info.series_name, info.label, info.value), ("goal", Some("Tue"), 4.5));
    // Stacked bars report their own value, not the stacked top.
    let stacked = Chart::new(400, 260)
        .categories(["a", "b"])
        .stacked(true)
        .series(Series::bar("x", vec![1.0, 2.0]))
        .series(Series::bar("y", vec![3.0, 4.0]));
    let info = stacked.describe(&hit_at_mark(1, 0)).unwrap();
    assert_eq!((info.label, info.value), (Some("a"), 3.0));
    // Horizontal bars: categories run down the y axis.
    let h = Chart::horizontal_bar_chart(400, 260, ["north", "south"], [("sales", [7.0, 9.0])]);
    let info = h.describe(&hit_at_mark(0, 1)).unwrap();
    assert_eq!(
        (info.series_name, info.label, info.value),
        ("sales", Some("south"), 9.0)
    );
    // Scatter and bubble: no label.
    let scatter = Chart::new(400, 260).series(Series::scatter("s", vec![1.0, 9.0]).with_x(vec![2.0, 8.0]));
    let info = scatter.describe(&hit_at_mark(0, 1)).unwrap();
    assert_eq!((info.series_name, info.label, info.value), ("s", None, 9.0));
    // A line on a linear x axis: no category.
    let linear = Chart::new(400, 260).series(Series::line("l", vec![1.0, 2.0]).with_x(vec![0.5, 1.5]));
    assert_eq!(linear.describe(&hit_at_mark(0, 0)).unwrap().label, None);
    // Radar and polar area: the spoke.
    let radar = Chart::radar_chart(360, 300, ["speed", "range", "cost"], [("car", [3.0, 4.0, 2.0])]);
    let info = radar.describe(&hit_at_mark(0, 1)).unwrap();
    assert_eq!((info.label, info.value), (Some("range"), 4.0));
    let polar = Chart::new(360, 300)
        .categories(["n", "e", "s"])
        .series(Series::polar_area("wind", vec![3.0, 5.0, 2.0]));
    let info = polar.describe(&hit_at_mark(0, 2)).unwrap();
    assert_eq!((info.label, info.value), (Some("s"), 2.0));
}

#[test]
fn describe_resolves_pie_slices_by_data_index() {
    let pie = Chart::new(400, 300)
        .categories(["a", "b", "c", "d"])
        .series(Series::pie("p", vec![10.0, 20.0, 30.0, 40.0]))
        .hidden_slices(&[0]);
    // Slice "c" is the second drawn slice but keeps data index 2.
    let hit = hit_at_mark(0, 2);
    let info = pie.describe(&hit).unwrap();
    assert_eq!((info.series_name, info.label, info.value), ("p", Some("c"), 30.0));
    // Hidden, out-of-range and wrong-series hits: None.
    for (series, index) in [(0, 0), (0, 4), (0, usize::MAX), (1, 2), (usize::MAX, 0)] {
        let forged = chart_flat::HitResult { series, index, ..hit };
        assert_eq!(pie.describe(&forged), None, "({series}, {index})");
    }
    // An unlabeled slice (no hover, no hit) is not described either.
    let gauge = Chart::new(400, 300)
        .categories(["used", "free"])
        .series(Series::pie("g", vec![70.0, 30.0]).unlabeled_slices(&[1]));
    assert!(gauge.describe(&hit_at_mark(0, 0)).is_some());
    assert_eq!(gauge.describe(&hit_at_mark(0, 1)), None);
    // A slice without a category has no label.
    let short = Chart::new(400, 300)
        .categories(["only"])
        .series(Series::pie("p", vec![1.0, 2.0]));
    let info = short.describe(&hit_at_mark(0, 1)).unwrap();
    assert_eq!((info.label, info.value), (None, 2.0));
    // A hidden series is not described, and a stale hit from before the
    // toggle no longer resolves.
    let two = Chart::new(400, 260)
        .categories(["a", "b"])
        .series(Series::bar("x", vec![1.0, 2.0]))
        .series(Series::bar("y", vec![3.0, 4.0]));
    let stale = hit_at_mark(1, 0);
    assert!(two.describe(&stale).is_some());
    assert_eq!(two.hidden_series(&[1]).describe(&stale), None);
}

// ----- keyboard focus: focus_mark and mark_order -----------------------------

/// A grouped bar chart with labels drawn through `BoxFont`.
fn focus_bars() -> Chart {
    Chart::new(360, 240)
        .categories(["a", "b", "c"])
        .glyph_outliner(Arc::new(BoxFont))
        .series(Series::bar("x", vec![3.0, 5.0, 4.0]))
        .series(Series::bar("y", vec![2.0, 6.0, 1.0]))
}

#[test]
#[cfg_attr(
    miri,
    ignore = "compares many independently laid out frames, whose floats Miri perturbs by a few ulps (19 min under local Miri)"
)]
fn focus_matches_pointer_hover() {
    let pie = Chart::new(360, 240)
        .categories(["a", "b", "c"])
        .glyph_outliner(Arc::new(BoxFont))
        .series(Series::pie("p", vec![3.0, 2.0, 1.0]));
    for chart in [focus_bars(), pie] {
        for (series, index) in chart.mark_order().unwrap() {
            // The focused mark's anchor, which hit-tests to it.
            let probe = chart.clone().focus_mark(Some((series, index)));
            let hit = probe.tooltip().unwrap().unwrap().target;
            let at = Some((hit.anchor.x, hit.anchor.y));
            assert_eq!(
                chart.hit_test(hit.anchor.x, hit.anchor.y).map(|h| (h.series, h.index)),
                Some((series, index))
            );
            let pointer = chart.clone().pointer_at(at);
            let focused = chart.clone().focus_mark(Some((series, index)));
            // Same hover entries (index mode included), same tooltip, same
            // scene (so the same pixels).
            assert_eq!(focused.state().unwrap().hover, pointer.state().unwrap().hover);
            assert_eq!(focused.tooltip().unwrap(), pointer.tooltip().unwrap());
            assert_eq!(
                focused.to_scene().unwrap().commands(),
                pointer.to_scene().unwrap().commands(),
            );
            // And in an animation frame.
            let state = focused.state().unwrap();
            let (mut a, mut b) = (VectorScene::default(), VectorScene::default());
            focused.render_state_into(&state, &mut a).unwrap();
            pointer.render_state_into(&state, &mut b).unwrap();
            assert_eq!(a.commands(), b.commands());
        }
    }
}

#[test]
fn focus_animates_like_hover_and_skips_hidden_marks() {
    let chart = focus_bars();
    let focused = chart.clone().focus_mark(Some((1, 1)));
    let mut anim = AnimationState::new(chart.state().unwrap(), focused.state().unwrap(), 0.2, Easing::Linear);
    anim.advance(0.1);
    let h = anim
        .state()
        .hover
        .iter()
        .find(|h| (h.series, h.index) == (1, 1))
        .unwrap();
    assert!((h.amount - 0.5).abs() < 1e-4, "{}", h.amount);
    // Focus wins over the pointer while it resolves.
    let b0 = chart.layout().unwrap().series[0].bars[0];
    let both = focused.clone().pointer_at(Some(((b0.x0 + b0.x1) / 2.0, b0.y1 - 1.0)));
    assert_eq!(both.state().unwrap().hover, focused.state().unwrap().hover);
    // A hidden series, a forged index or a missing series: ignored.
    for (mark, chart) in [
        ((1, 1), chart.clone().hidden_series(&[1])),
        ((0, 3), chart.clone()),
        ((0, usize::MAX), chart.clone()),
        ((usize::MAX, 0), chart),
    ] {
        let focused = chart.clone().focus_mark(Some(mark));
        assert!(focused.state().unwrap().hover.is_empty(), "{mark:?}");
        assert!(focused.tooltip().unwrap().is_none(), "{mark:?}");
        // The same scene, so the same pixels.
        assert_eq!(
            focused.to_scene().unwrap().commands(),
            chart.to_scene().unwrap().commands(),
        );
    }
    // Hidden pie slices are skipped too.
    let pie = Chart::new(300, 200)
        .series(Series::pie("p", vec![1.0, 2.0]))
        .hidden_slices(&[0]);
    assert!(pie.clone().focus_mark(Some((0, 0))).state().unwrap().hover.is_empty());
    assert_eq!(pie.clone().focus_mark(Some((0, 1))).state().unwrap().hover.len(), 1);
    assert_eq!(pie.focused_mark(), None);
}

#[test]
#[cfg_attr(miri, ignore = "full-canvas rasterization is too slow under Miri")]
fn theme_focus_draws_a_ring_around_the_mark() {
    let ring = Color::rgb(255, 0, 255);
    let theme = Theme {
        focus: Some(ring),
        ..Theme::default()
    };
    let chart = focus_bars().theme(theme).tooltip_mode(chart_flat::TooltipMode::Nearest);
    let bar = chart.layout().unwrap().series[0].bars[1];
    let focused = chart.focus_mark(Some((0, 1)));
    let pm = focused.render_pixmap().unwrap();
    // The 2 px ring is centred 2 px outside the bar edge, half-way up.
    let y = ((bar.y0 + bar.y1) / 2.0) as u32;
    let x = (bar.x0 - 2.0).floor() as u32;
    let px = pm.pixel(x, y).unwrap();
    assert!(px.r > 200 && px.g < 120 && px.b > 200, "{px:?}");
    // Without the theme color, no ring.
    let plain = focus_bars()
        .tooltip_mode(chart_flat::TooltipMode::Nearest)
        .focus_mark(Some((0, 1)));
    let px = plain.render_pixmap().unwrap().pixel(x, y).unwrap();
    assert!(!(px.r > 200 && px.g < 120 && px.b > 200), "{px:?}");
    // A point and a slice get one too, and rendering stays clean.
    let theme = Theme {
        focus: Some(ring),
        ..Theme::default()
    };
    for chart in [
        Chart::new(300, 200).series(Series::line("l", vec![1.0, 3.0, 2.0])),
        Chart::new(300, 200).series(Series::donut("d", vec![1.0, 3.0])),
        Chart::new(300, 200).series(Series::bubble("b", vec![1.0, 2.0], vec![1.0, 9.0])),
    ] {
        let chart = chart.theme(theme.clone());
        let order = chart.mark_order().unwrap();
        let focused = chart.clone().focus_mark(order.last().copied());
        let a = focused.render_pixmap().unwrap();
        let count = |pm: &Pixmap| {
            pm.data()
                .chunks(4)
                .filter(|p| p[0] > 200 && p[1] < 100 && p[2] > 200)
                .count()
        };
        assert!(count(&a) > 10, "ring pixels: {}", count(&a));
        assert_eq!(count(&chart.render_pixmap().unwrap()), 0);
    }
}

#[test]
fn mark_order_is_reading_order() {
    let chart = focus_bars();
    assert_eq!(
        chart.mark_order().unwrap(),
        vec![(0, 0), (0, 1), (0, 2), (1, 0), (1, 1), (1, 2)]
    );
    assert_eq!(
        chart.hidden_series(&[0]).mark_order().unwrap(),
        vec![(1, 0), (1, 1), (1, 2)]
    );
    // Unsorted x: left to right; NaN points are not marks.
    let line = Chart::new(300, 200)
        .series(Series::scatter("s", vec![1.0, 2.0, f64::NAN, 4.0]).with_x(vec![3.0, -1.0, 0.0, 2.0]));
    assert_eq!(line.mark_order().unwrap(), vec![(0, 1), (0, 3), (0, 0)]);
    // A pie in data order, without hidden slices.
    let pie = Chart::new(300, 200)
        .series(Series::pie("p", vec![1.0, 2.0, 3.0, 4.0]))
        .hidden_slices(&[1]);
    assert_eq!(pie.mark_order().unwrap(), vec![(0, 0), (0, 2), (0, 3)]);
    // Unlabeled slices are not in the order and cannot take focus.
    let gauge = Chart::new(300, 200)
        .categories(["used", "free"])
        .series(Series::pie("g", vec![70.0, 30.0]).unlabeled_slices(&[1]));
    assert_eq!(gauge.mark_order().unwrap(), vec![(0, 0)]);
    assert!(gauge.focus_mark(Some((0, 1))).state().unwrap().hover.is_empty());
    // Horizontal bars: top to bottom (category order).
    let h = Chart::horizontal_bar_chart(300, 200, ["n", "s", "e"], [("v", [3.0, 1.0, 2.0])]);
    let order = h.mark_order().unwrap();
    assert_eq!(order, vec![(0, 0), (0, 1), (0, 2)]);
    let layout = h.layout().unwrap();
    let ys: Vec<f32> = layout.series[0].bars.iter().map(|b| b.y0).collect();
    assert!(ys.windows(2).all(|w| w[0] < w[1]), "{ys:?}");
    // Every mark in the order can be focused, in turn.
    for chart in [focus_bars(), line, pie, h] {
        for mark in chart.mark_order().unwrap() {
            let hover = chart.clone().focus_mark(Some(mark)).state().unwrap().hover;
            assert_eq!(hover.first().map(|h| (h.series, h.index)), Some(mark));
        }
    }
    // Errors surface.
    assert!(
        Chart::new(0, 0)
            .series(Series::line("l", vec![1.0]))
            .mark_order()
            .is_err()
    );
}

// ----- Chart::render_pixmap_scaled_into ---------------------------------------

#[test]
#[cfg_attr(miri, ignore = "full-canvas rasterization is too slow under Miri")]
fn scaled_pixmaps_keep_the_logical_layout() {
    let chart = Chart::new(160, 100)
        .categories(["a", "b", "c"])
        .series(Series::bar("x", vec![3.0, 5.0, 4.0]))
        .series(Series::line("y", vec![2.0, 4.0, 1.0]));
    let state = chart.state().unwrap();
    // Scale 1 is the plain frame.
    let mut one = Pixmap::empty();
    chart.render_pixmap_scaled_into(&state, 1.0, &mut one).unwrap();
    assert_eq!(one.data(), chart.render_pixmap().unwrap().data());
    // Scale 2 doubles the size; averaging 2×2 blocks gives the 1× frame
    // up to anti-aliasing.
    let mut two = Pixmap::empty();
    chart.render_pixmap_scaled_into(&state, 2.0, &mut two).unwrap();
    assert_eq!((two.width(), two.height()), (320, 200));
    let (w, d2, d1) = (two.width() as usize, two.data(), one.data());
    let mut total = 0u64;
    for y in 0..100 {
        for x in 0..160 {
            for k in 0..4 {
                let at = |dx: usize, dy: usize| u32::from(d2[((2 * y + dy) * w + 2 * x + dx) * 4 + k]);
                let mean = (at(0, 0) + at(1, 0) + at(0, 1) + at(1, 1) + 2) / 4;
                total += u64::from(mean.abs_diff(u32::from(d1[(y * 160 + x) * 4 + k])));
            }
        }
    }
    let average = total as f64 / (160.0 * 100.0 * 4.0);
    assert!(average < 2.0, "{average}");
    // Fractional scales round the size up; the layout (and hit testing)
    // is unchanged.
    let mut frac = Pixmap::empty();
    chart.render_pixmap_scaled_into(&state, 1.25, &mut frac).unwrap();
    assert_eq!((frac.width(), frac.height()), (200, 125));
    assert_eq!(chart.layout().unwrap().width, 160);
    // An animation frame is drawn as `render_state_into` draws it.
    let entry = chart.entry_state().unwrap();
    let mut a = Pixmap::empty();
    chart.render_pixmap_scaled_into(&entry, 1.0, &mut a).unwrap();
    let mut scene = VectorScene::new(0, 0, Vec::new());
    chart.render_state_into(&entry, &mut scene).unwrap();
    let mut b = Pixmap::empty();
    Rasterizer::new()
        .render_into(&scene, &mut b, &RasterOptions::default())
        .unwrap();
    assert_eq!(a.data(), b.data());
}
