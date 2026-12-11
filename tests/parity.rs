//! Chart.js behavioral parity: each chart type on the datasets where
//! Chart.js has a well-known convention, with the expected behavior derived
//! from that convention (and from chart-flat's stricter safety rules where
//! they differ, which each test says).

use std::f32::consts::{FRAC_PI_2, TAU};

#[path = "support/vector_font.rs"]
mod vector_font;

use std::sync::Arc;

use chart_flat::layout::{Anchor, HIDDEN_LEGEND_OPACITY};
use chart_flat::svg_flat::{Color, FillRule, Paint, Point, Rect, SceneCommand, Transform, VectorScene};
use chart_flat::{
    AnimationState, Axis, Chart, ChartState, Easing, HitTarget, LegendMode, ScaleKind, Series, Theme, TooltipMode,
};

/// Number of fill commands in `chart`'s scene.
fn fills(chart: &Chart) -> usize {
    chart
        .to_scene()
        .unwrap()
        .commands()
        .iter()
        .filter(|c| matches!(c, SceneCommand::Fill(_)))
        .count()
}

// ---------------------------------------------------------------- lines

#[test]
fn line_single_point_is_a_dot() {
    // Chart.js draws a lone point as its point marker; a line needs two.
    let chart = Chart::new(300, 200).series(Series::line("a", vec![4.0]));
    let l = chart.layout().unwrap();
    let runs: Vec<usize> = l.series[0].segments().map(<[_]>::len).collect();
    assert_eq!(runs, vec![1]);
    let p = l.series[0].points[0];
    assert!(l.plot.x0 <= p.x && p.x <= l.plot.x1 && l.plot.y0 <= p.y && p.y <= l.plot.y1);
    // Background, the dot, the end dot's ring and the end dot.
    assert!(fills(&chart) >= 2);
}

#[test]
fn flat_values_sit_inside_a_padded_domain() {
    // Chart.js pads a zero-span range around the value; so does the scale
    // repair, then rounds it to nice ticks.
    let chart = Chart::new(300, 200).series(Series::line("a", vec![5.0, 5.0, 5.0]));
    let l = chart.layout().unwrap();
    let (lo, hi) = l.y_scale.domain();
    assert!(lo < 5.0 && hi > 5.0);
    let ys: Vec<f32> = l.series[0].points.iter().map(|p| p.y).collect();
    assert!(ys.windows(2).all(|w| w[0] == w[1]));
    assert!(ys[0] > l.plot.y0 && ys[0] < l.plot.y1);
}

#[test]
fn extreme_magnitude_jumps_stay_finite() {
    let chart = Chart::new(300, 200).series(Series::line("a", vec![1e-12, 1e12, 1e-12, 1e12]));
    let l = chart.layout().unwrap();
    let pts = &l.series[0].points;
    assert!(pts.iter().all(|p| p.x.is_finite() && p.y.is_finite()));
    // The tiny values sit on the zero line, the large ones at the top.
    assert!((pts[0].y - l.y_scale.map(0.0).unwrap()).abs() < 0.5);
    assert!(pts[1].y < pts[0].y);
}

#[test]
fn negative_only_lines_do_not_force_zero_but_bars_do() {
    // Chart.js: `beginAtZero` is off for lines, on for bars.
    let line = Chart::new(300, 200).series(Series::line("a", vec![-50.0, -40.0, -45.0]));
    assert!(line.layout().unwrap().y_scale.domain().1 < 0.0);
    let bars = Chart::new(300, 200).series(Series::bar("a", vec![-50.0, -40.0, -45.0]));
    let l = bars.layout().unwrap();
    assert!(l.y_scale.domain().1 >= 0.0);
    // Negative bars hang down from the zero line.
    let zero = l.y_scale.map(0.0).unwrap();
    assert!(l.series[0].bars.iter().all(|r| (r.y0 - zero).abs() < 1e-3));
}

#[test]
fn unsorted_and_duplicate_x_draw_in_data_order() {
    // Chart.js draws a line through its data in the order given.
    let chart =
        Chart::new(300, 200).series(Series::line("a", vec![1.0, 2.0, 3.0, 4.0]).with_x(vec![3.0, 1.0, 1.0, 2.0]));
    let l = chart.layout().unwrap();
    let xs = l.x_scale;
    let got: Vec<f32> = l.series[0].points.iter().map(|p| p.x).collect();
    let want: Vec<f32> = [3.0, 1.0, 1.0, 2.0].iter().map(|&x| xs.map(x).unwrap()).collect();
    assert_eq!(got, want);
}

#[test]
fn nan_at_start_middle_and_end_and_span_gaps() {
    let nan = f64::NAN;
    let ys = vec![nan, 1.0, 2.0, nan, 3.0, 4.0, nan];
    // Chart.js `spanGaps: false` (the default) breaks the line at null.
    let split = Chart::new(300, 200).series(Series::line("a", ys.clone()));
    let runs: Vec<usize> = split.layout().unwrap().series[0].segments().map(<[_]>::len).collect();
    assert_eq!(runs, vec![2, 2]);
    // `spanGaps: true` bridges it.
    let spanned = Chart::new(300, 200).series(Series::line("a", ys).span_gaps(true));
    let runs: Vec<usize> = spanned.layout().unwrap().series[0].segments().map(<[_]>::len).collect();
    assert_eq!(runs, vec![4]);
}

// ----------------------------------------------------------------- bars

#[test]
fn mixed_sign_stacks_grow_both_ways_from_zero() {
    // Chart.js stacks positive and negative values separately.
    let chart = Chart::new(300, 200)
        .stacked(true)
        .series(Series::bar("a", vec![5.0, -2.0]))
        .series(Series::bar("b", vec![-3.0, 4.0]))
        .series(Series::bar("c", vec![2.0, -1.0]));
    let l = chart.layout().unwrap();
    let zero = l.y_scale.map(0.0).unwrap();
    let y = |v: f64| l.y_scale.map(v).unwrap();
    // Category 0: a (0..5) and c (5..7) up, b (0..-3) down.
    assert!((l.series[0].bars[0].y1 - zero).abs() < 1e-3);
    assert!((l.series[2].bars[0].y0 - y(7.0)).abs() < 1e-3);
    assert!((l.series[1].bars[0].y0 - zero).abs() < 1e-3);
    assert!((l.series[1].bars[0].y1 - y(-3.0)).abs() < 1e-3);
    // Category 1: b (0..4) up, a (0..-2) then c (-2..-3) down.
    assert!((l.series[2].bars[1].y1 - y(-3.0)).abs() < 1e-3);
    // The outer segment of each direction is the rounded one.
    assert_eq!(
        l.series.iter().map(|g| g.bar_round.clone()).collect::<Vec<_>>(),
        vec![vec![false, false], vec![true, true], vec![true, true]]
    );
}

#[test]
#[cfg_attr(miri, ignore = "full-canvas rasterization is too slow under Miri")]
fn all_zero_bars_draw_nothing_but_axes() {
    let chart = Chart::new(300, 200)
        .categories(["a", "b", "c"])
        .series(Series::bar("z", vec![0.0, 0.0, 0.0]));
    let l = chart.layout().unwrap();
    let (lo, hi) = l.y_scale.domain();
    assert!(lo <= 0.0 && hi > 0.0);
    assert!(l.series[0].bars.iter().all(|r| r.y1 - r.y0 < 1e-3));
    chart.to_png().unwrap();
}

/// X tick labels of `l` never overlap.
fn x_labels_apart(l: &chart_flat::ChartLayout) -> bool {
    let xs: Vec<_> = l
        .labels
        .iter()
        .filter(|t| t.y > l.plot.y1 && t.rotation == 0.0 && t.anchor == Anchor::Middle)
        .map(|t| t.bounds)
        .collect();
    xs.windows(2).all(|w| w[0].x1 <= w[1].x0 + 1e-3)
}

#[test]
fn one_to_five_hundred_categories() {
    for n in [1usize, 2, 12, 500] {
        let cats: Vec<String> = (0..n).map(|i| format!("cat {i}")).collect();
        let vals: Vec<f64> = (0..n).map(|i| (i % 7) as f64 + 1.0).collect();
        let chart = Chart::new(360, 240).categories(cats).series(Series::bar("b", vals));
        let l = chart.layout().unwrap();
        assert_eq!(l.series[0].bars.len(), n);
        assert!(x_labels_apart(&l), "{n} categories overlap");
        // Every bar lies in the plot and inside its band.
        for r in &l.series[0].bars {
            assert!(r.x0 >= l.plot.x0 - 1e-3 && r.x1 <= l.plot.x1 + 1e-3);
        }
    }
}

#[test]
#[cfg_attr(miri, ignore = "full-canvas rasterization is too slow under Miri")]
fn tiny_canvas_and_tight_labels() {
    let chart = Chart::new(120, 80)
        .title("Quarterly deploys by region")
        .categories(["North America", "South America", "Europe", "Asia"])
        .series(Series::bar("a", vec![3.0, 4.0, 5.0, 6.0]))
        .series(Series::bar("b", vec![1.0, 2.0, 3.0, 4.0]));
    let l = chart.layout().unwrap();
    assert!(l.plot.width() >= 1.0 && l.plot.height() >= 1.0);
    assert!(x_labels_apart(&l));
    // The plot is a few pixels tall: y tick labels are thinned, not
    // stacked on top of each other.
    let mut ys: Vec<_> = l
        .labels
        .iter()
        .filter(|t| t.anchor == Anchor::End && t.rotation == 0.0)
        .map(|t| t.bounds)
        .collect();
    ys.sort_by(|a, b| a.y0.total_cmp(&b.y0));
    assert!(!ys.is_empty());
    assert!(ys.windows(2).all(|w| w[0].y1 <= w[1].y0 + 1e-3), "{ys:?}");
    chart.to_png().unwrap();
}

// ------------------------------------------------------ scatter, bubbles

#[test]
fn bubble_sizes_zero_negative_and_equal() {
    let t = Theme::light();
    // Zero is the smallest bubble; negative and non-finite sizes are
    // dropped (Chart.js would draw a NaN radius as nothing).
    let chart = Chart::new(300, 200).series(Series::bubble(
        "b",
        vec![1.0, 2.0, 3.0, 4.0],
        vec![0.0, -1.0, f64::NAN, 9.0],
    ));
    let l = chart.layout().unwrap();
    assert_eq!(l.series[0].radii, vec![t.bubble_min_radius, t.bubble_max_radius]);
    // Equal sizes (size_min == size_max) are all the largest bubble.
    let equal = Chart::new(300, 200).series(Series::bubble("b", vec![1.0, 2.0, 3.0], vec![7.0; 3]));
    assert!(
        equal.layout().unwrap().series[0]
            .radii
            .iter()
            .all(|&r| r == t.bubble_max_radius)
    );
    // All-zero sizes are all the smallest.
    let zero = Chart::new(300, 200).series(Series::bubble("b", vec![1.0, 2.0], vec![0.0; 2]));
    assert!(
        zero.layout().unwrap().series[0]
            .radii
            .iter()
            .all(|&r| r == t.bubble_min_radius)
    );
}

#[test]
fn bubbles_near_corners_stay_in_the_plot() {
    // Auto domains are widened so the largest bubble and the outer half of
    // its border fit.
    let chart = Chart::new(360, 240).series(
        Series::bubble("b", vec![0.0, 100.0, 0.0, 100.0], vec![10.0, 10.0, 10.0, 10.0])
            .with_x(vec![0.0, 0.0, 100.0, 100.0]),
    );
    let l = chart.layout().unwrap();
    let border = l.theme.bubble_border_width / 2.0;
    assert!(border > 0.0);
    for (p, r) in l.series[0].points.iter().zip(&l.series[0].radii) {
        let r = r + border;
        assert!(
            p.x - r >= l.plot.x0 - 0.5 && p.x + r <= l.plot.x1 + 0.5,
            "x {p:?} r {r}"
        );
        assert!(
            p.y - r >= l.plot.y0 - 0.5 && p.y + r <= l.plot.y1 + 0.5,
            "y {p:?} r {r}"
        );
    }
    // With fixed bounds the bubbles are cut by the plot clip: every bubble
    // fill comes after the clip layer is pushed and before it is popped.
    let fixed = Chart::new(360, 240)
        .x_axis(Axis::new().min(0.0).max(100.0))
        .y_axis(Axis::new().min(0.0).max(100.0))
        .series(Series::bubble("b", vec![0.0, 100.0], vec![10.0, 10.0]).with_x(vec![0.0, 100.0]));
    let scene = fixed.to_scene().unwrap();
    let cmds = scene.commands();
    let push = cmds
        .iter()
        .position(|c| matches!(c, SceneCommand::PushLayer(l) if l.clip.is_some()))
        .unwrap();
    let pop = cmds.iter().position(|c| matches!(c, SceneCommand::PopLayer)).unwrap();
    let max_r = fixed.layout().unwrap().theme.bubble_max_radius;
    for (k, c) in cmds.iter().enumerate() {
        if let SceneCommand::Fill(f) = c
            && f.path
                .bounds()
                .is_some_and(|b| (b.x1 - b.x0 - 2.0 * max_r).abs() < 1e-3)
        {
            assert!(push < k && k < pop);
        }
    }
}

#[test]
fn small_bubbles_on_top_win_hit_ties() {
    // The small bubble is drawn over the large one, so a pointer inside
    // both hits the small one, whatever the series order.
    for small_first in [true, false] {
        let big = Series::bubble("big", vec![50.0], vec![100.0]).with_x(vec![50.0]);
        let small = Series::bubble("small", vec![50.0], vec![1.0]).with_x(vec![50.0]);
        let chart = if small_first {
            Chart::new(360, 240).series(small).series(big)
        } else {
            Chart::new(360, 240).series(big).series(small)
        };
        let l = chart.layout().unwrap();
        let p = l.series[0].points[0];
        let hit = chart.hit_test(p.x, p.y).unwrap();
        let small_index = usize::from(!small_first);
        assert_eq!(hit.series, small_index);
        // Inside only the large bubble: the large one.
        let r_big = l.theme.bubble_max_radius;
        let hit = chart.hit_test(p.x + r_big - 2.0, p.y).unwrap();
        assert_eq!(hit.series, 1 - small_index);
    }
}

// ------------------------------------------------------------ pie, donut

#[test]
fn single_full_slice_is_a_clean_ring() {
    // Chart.js draws a lone 100% slice as a full circle.
    for chart in [
        Chart::new(240, 240).series(Series::pie("p", vec![42.0])),
        Chart::new(240, 240).series(Series::donut("d", vec![42.0, 0.0, -3.0])),
    ] {
        let l = chart.layout().unwrap();
        let pie = l.pie.as_ref().unwrap();
        assert_eq!(pie.slices.len(), 1);
        assert!((pie.slices[0].end - pie.slices[0].start - TAU).abs() < 1e-4);
        assert!((pie.slices[0].start + FRAC_PI_2).abs() < 1e-6);
        let scene = chart.to_scene().unwrap();
        // One even-odd ring fill made of full circles: no zero-length arcs.
        let rings: Vec<_> = scene
            .commands()
            .iter()
            .filter_map(|c| match c {
                SceneCommand::Fill(f) if f.rule == FillRule::EvenOdd => Some(f),
                _ => None,
            })
            .collect();
        assert_eq!(rings.len(), 1);
        let b = rings[0].path.bounds().unwrap();
        assert!((b.x1 - b.x0 - 2.0 * pie.outer).abs() < 1e-3);
    }
}

#[test]
#[cfg_attr(miri, ignore = "full-canvas rasterization is too slow under Miri")]
fn zero_and_negative_pies_are_empty() {
    for values in [vec![0.0, 0.0], vec![-1.0, -2.0], vec![]] {
        let chart = Chart::new(240, 240).series(Series::pie("p", values));
        let l = chart.layout().unwrap();
        assert!(l.pie.as_ref().unwrap().slices.is_empty());
        assert!(l.hit_test(120.0, 120.0).is_none());
        chart.to_png().unwrap();
    }
}

#[test]
#[cfg_attr(miri, ignore = "full-canvas rasterization is too slow under Miri")]
fn many_tiny_slices_drop_their_labels() {
    // One 90% slice and twenty of 0.5%: the tiny ones are below the 2%
    // label threshold, so only the large slice is named and no labels
    // overlap.
    let mut values = vec![90.0];
    values.extend(std::iter::repeat_n(0.5, 20));
    let cats: Vec<String> = (0..21).map(|i| format!("slice {i}")).collect();
    let chart = Chart::new(360, 240)
        .legend(LegendMode::Hide)
        .categories(cats)
        .series(Series::pie("p", values));
    let l = chart.layout().unwrap();
    let pie = l.pie.as_ref().unwrap();
    assert_eq!(pie.slices.len(), 21);
    let named = pie
        .slices
        .iter()
        .filter(|s| s.label.is_some() || s.outside_label.is_some())
        .count();
    assert_eq!(named, 1);
    let boxes: Vec<_> = l.labels.iter().map(|t| t.bounds).collect();
    for (i, a) in boxes.iter().enumerate() {
        for b in boxes.iter().skip(i + 1) {
            assert!(!a.intersects(b), "labels overlap");
        }
    }
    chart.to_png().unwrap();
}

#[test]
fn inner_radius_extremes() {
    for (ratio, want) in [(0.0, 0.0), (0.99, 0.95), (-1.0, 0.0)] {
        let chart = Chart::new(240, 240).series(Series::pie("p", vec![1.0, 2.0, 3.0]).inner_radius(ratio));
        let l = chart.layout().unwrap();
        let pie = l.pie.as_ref().unwrap();
        assert!((pie.inner - pie.outer * want).abs() < 1e-3, "ratio {ratio}");
        let mut scene = VectorScene::default();
        chart.render_into(&mut scene).unwrap();
        // Every slice is drawn, even in a 5% ring.
        let fills = scene
            .commands()
            .iter()
            .filter(|c| matches!(c, SceneCommand::Fill(_)))
            .count();
        // The background and three slices.
        assert!(fills > 3);
    }
}

// ------------------------------------------------------ axes, hit tests

#[test]
#[cfg_attr(miri, ignore = "full-canvas rasterization is too slow under Miri")]
fn log_scale_drops_values_it_cannot_show() {
    let chart = Chart::new(300, 200)
        .y_axis(Axis::new().kind(ScaleKind::Log))
        .series(Series::line("a", vec![10.0, 0.0, 100.0, -5.0, 1000.0]))
        .series(Series::bar("b", vec![10.0, 0.0, 100.0, -5.0, 1000.0]));
    let l = chart.layout().unwrap();
    // The line is split at the values a log scale cannot show.
    assert_eq!(l.series[0].segments().count(), 3);
    assert_eq!(l.series[1].bars.len(), 3);
    chart.to_png().unwrap();
}

#[test]
fn reversed_and_custom_axes() {
    // Inverted fixed bounds are put in order rather than mirroring the
    // chart (chart-flat has no reversed axes).
    let chart = Chart::new(300, 200)
        .y_axis(Axis::new().min(10.0).max(0.0).ticks(3))
        .x_axis(Axis::new().ticks(1000))
        .series(Series::line("a", vec![1.0, 5.0, 9.0]));
    let l = chart.layout().unwrap();
    assert_eq!(l.y_scale.domain(), (0.0, 10.0));
    let p = &l.series[0].points;
    assert!(p[0].y > p[2].y);
    // The tick count is bounded however many are asked for.
    let ticks = l.labels.iter().filter(|t| t.y > l.plot.y1).count();
    assert!(ticks <= chart.chart_limits().max_ticks);
}

#[test]
#[cfg_attr(miri, ignore = "full-canvas rasterization is too slow under Miri")]
fn empty_datasets_draw_axes_only() {
    for chart in [
        Chart::new(300, 200),
        Chart::new(300, 200).series(Series::line("a", Vec::<f64>::new())),
        Chart::new(300, 200).series(Series::bar("a", vec![f64::NAN])),
        Chart::sparkline(100, 20).series(Series::area("a", Vec::<f64>::new())),
    ] {
        let l = chart.layout().unwrap();
        assert!(l.series.iter().all(|g| g.points.is_empty() && g.bars.is_empty()));
        assert!(chart.hit_test(150.0, 100.0).is_none());
        chart.to_png().unwrap();
    }
}

#[test]
fn hit_tests_reject_hostile_and_far_points() {
    let chart = Chart::new(300, 200).series(Series::scatter("s", vec![1.0, 2.0]));
    for (x, y) in [
        (f32::NAN, 10.0),
        (10.0, f32::INFINITY),
        (f32::NEG_INFINITY, f32::NAN),
        (-1e9, -1e9),
        (1e9, 50.0),
        (f32::MAX, f32::MAX),
    ] {
        assert!(chart.hit_test(x, y).is_none());
    }
}

// ------------------------------------------------- bubble translucency

#[test]
fn bubbles_are_translucent_with_a_series_border() {
    // Chart.js bubbles: a translucent fill and a border in the series
    // color, no surface knockout ring.
    let chart = Chart::new(360, 240).series(Series::bubble("b", vec![1.0, 2.0], vec![1.0, 4.0]));
    let scene = chart.to_scene().unwrap();
    let t = chart.layout().unwrap().theme.clone();
    let color = t.series_color(0);
    let bodies = scene
        .commands()
        .iter()
        .filter(|c| matches!(c, SceneCommand::Fill(f) if f.paint == Paint::Solid(color.with_opacity(t.bubble_opacity))))
        .count();
    let borders = scene
        .commands()
        .iter()
        .filter(|c| {
            matches!(c, SceneCommand::Stroke(k)
            if k.paint == Paint::Solid(color) && k.style.width == t.bubble_border_width)
        })
        .count();
    assert_eq!((bodies, borders), (2, 2));
    assert!((0.68..=0.72).contains(&t.bubble_opacity));
    // No fill in the surface color the size of a bubble's ring.
    let surface = scene
        .commands()
        .iter()
        .filter(|c| matches!(c, SceneCommand::Fill(f) if f.paint == Paint::Solid(t.background)))
        .count();
    assert_eq!(surface, 1, "only the background");
}

#[test]
#[cfg_attr(miri, ignore = "full-canvas rasterization is too slow under Miri")]
fn overlapping_bubbles_blend_and_stay_hittable() {
    // A small orange bubble over a large blue one: the blue shows through
    // the orange, and the pointer still reaches the blue bubble around the
    // orange one.
    let axes = |c: Chart| {
        c.x_axis(Axis::new().min(0.0).max(100.0))
            .y_axis(Axis::new().min(0.0).max(100.0))
    };
    let big = Series::bubble("big", vec![50.0], vec![100.0]).with_x(vec![50.0]);
    let small = Series::bubble("small", vec![50.0], vec![10.0]).with_x(vec![54.0]);
    let both = axes(Chart::new(360, 240)).series(big.clone()).series(small.clone());
    let alone = axes(Chart::new(360, 240))
        .series(big.with_x(vec![-500.0]))
        .series(small);
    let l = both.layout().unwrap();
    let q = l.series[1].points[0];
    let (x, y) = (q.x as u32, q.y as u32);
    let over = both.render_pixmap().unwrap().pixel(x, y).unwrap();
    let solo = alone.render_pixmap().unwrap().pixel(x, y).unwrap();
    // Orange (#f47230) at 70% over white is (247, 156, 110); over the
    // translucent blue (#257de0) the blue shows through, pulling the red
    // channel down by about 45.
    assert!(over.r + 30 < solo.r, "{over:?} vs {solo:?}");
    assert_ne!(over, solo);
    // Inside both: the small one on top. Inside only the big one: the big.
    assert_eq!(both.hit_test(q.x, q.y).unwrap().series, 1);
    let p = l.series[0].points[0];
    assert_eq!(both.hit_test(p.x - 15.0, p.y).unwrap().series, 0);
}

// ------------------------------------------------------ partial arcs

/// Total swept angle of the chart's slices.
fn sweep(chart: &Chart) -> f32 {
    let pie = chart.layout().unwrap().pie.clone().unwrap();
    pie.slices.iter().map(|s| s.end - s.start).sum()
}

#[test]
fn pies_are_full_circles_by_default() {
    let chart = Chart::new(320, 240).series(Series::pie("p", vec![3.0, 1.0, 2.0]));
    let pie = chart.layout().unwrap().pie.clone().unwrap();
    assert!((pie.slices[0].start + FRAC_PI_2).abs() < 1e-5);
    assert!((sweep(&chart) - TAU).abs() < 1e-4);
    // Shares of the positive total.
    assert!(((pie.slices[0].end - pie.slices[0].start) / TAU - 0.5).abs() < 1e-5);
}

#[test]
#[cfg_attr(miri, ignore = "full-canvas rasterization is too slow under Miri")]
fn rotation_and_circumference_like_chart_js() {
    let base = || Series::donut("d", vec![1.0, 1.0, 2.0]);
    let at = |s: Series| Chart::new(320, 240).series(s);
    for (deg, want) in [
        (180.0, TAU / 2.0),
        (270.0, TAU * 0.75),
        (90.0, TAU / 4.0),
        (-180.0, TAU / 2.0),
    ] {
        assert!((sweep(&at(base().circumference_deg(deg))) - want).abs() < 1e-4, "{deg}");
    }
    // A negative arc runs counter-clockwise from the start angle: the
    // first slice ends there.
    let ccw = at(base().rotation_deg(0.0).circumference_deg(-180.0));
    let pie = ccw.layout().unwrap().pie.clone().unwrap();
    assert!(pie.slices[0].end.abs() < 1e-5 && pie.slices[0].start < 0.0);
    assert!(pie.slices.iter().all(|s| s.start <= s.end));
    // Out of range and non-finite angles are clamped or defaulted.
    for (rot, circ) in [(f64::NAN, f64::NAN), (f64::INFINITY, f64::NEG_INFINITY), (720.0, 1e300)] {
        let s = base().rotation_deg(rot).circumference_deg(circ);
        assert!((-360.0..=360.0).contains(&s.rotation_degrees()));
        assert!((-360.0..=360.0).contains(&s.circumference_degrees()));
        assert!((sweep(&at(s)).abs() - TAU).abs() < 1e-4);
    }
    // A 0° arc draws no slices and hits nothing.
    let none = at(base().circumference_deg(0.0));
    let l = none.layout().unwrap();
    assert!(l.pie.as_ref().unwrap().slices.iter().all(|s| s.start == s.end));
    assert!(l.hit_index().is_empty());
    assert!(none.to_png().is_ok());
}

#[test]
fn half_donuts_fill_the_plot() {
    // A gauge arching over the top is sized by its own bounding box, so it
    // is drawn larger than the full circle on the same wide canvas.
    let full = Chart::new(400, 220).series(Series::donut("d", vec![70.0, 30.0]));
    let half = Chart::new(400, 220).series(
        Series::donut("d", vec![70.0, 30.0])
            .rotation_deg(-180.0)
            .circumference_deg(180.0),
    );
    let (f, h) = (full.layout().unwrap(), half.layout().unwrap());
    let (fp, hp) = (f.pie.as_ref().unwrap(), h.pie.as_ref().unwrap());
    assert!(hp.outer > fp.outer * 1.3, "{} vs {}", hp.outer, fp.outer);
    // The arch stays inside the plot.
    assert!(hp.center.x - hp.outer >= h.plot.x0 - 0.5 && hp.center.x + hp.outer <= h.plot.x1 + 0.5);
    assert!(hp.center.y - hp.outer >= h.plot.y0 - 0.5 && hp.center.y <= h.plot.y1 + 0.5);
    // Hits follow the drawn arc: above the center is the first slice, below
    // it nothing.
    let r = (hp.inner + hp.outer) / 2.0;
    let left = half.hit_test(hp.center.x - r, hp.center.y - 2.0).unwrap();
    assert_eq!(left.index, 0);
    assert!(half.hit_test(hp.center.x, hp.center.y + r).is_none());
}

// -------------------------------------------------- legend interaction

#[test]
#[cfg_attr(
    miri,
    ignore = "many layouts, frames or tooltips (62 s under local Miri); too slow under Miri"
)]
fn legend_items_are_hit_targets_on_every_row() {
    let names = [
        "North America",
        "South America",
        "Western Europe",
        "Eastern Europe",
        "Middle East",
        "South Asia",
        "East Asia",
    ];
    let mut chart = Chart::new(320, 240).glyph_outliner(Arc::new(vector_font::VectorFont::new()));
    for (i, n) in names.iter().enumerate() {
        chart = chart.series(Series::line(*n, vec![i as f64, 2.0, 1.0]));
    }
    let l = chart.layout().unwrap();
    let rows: std::collections::BTreeSet<i32> = l.legend.iter().map(|e| e.bounds.y0 as i32).collect();
    assert!(rows.len() >= 2, "the legend wraps");
    for e in &l.legend {
        let (x, y) = ((e.bounds.x0 + e.bounds.x1) / 2.0, (e.bounds.y0 + e.bounds.y1) / 2.0);
        assert_eq!(
            chart.hit_target(x, y),
            Some(HitTarget::LegendItem {
                series_index: e.series,
                slice: None
            })
        );
        // The swatch and the text are both inside the box.
        assert!(e.bounds.x0 <= e.swatch.x0 && l.labels[e.label].bounds.x1 <= e.bounds.x1 + 1e-3);
    }
    // Over a mark: the mark. Over nothing: nothing.
    let p = l.series[0].points[1];
    assert!(matches!(chart.hit_target(p.x, p.y), Some(HitTarget::Mark(h)) if h.series == 0));
    assert_eq!(chart.hit_target(1.0, 239.0), None);
    assert_eq!(chart.hit_target(f32::NAN, 10.0), None);
    // A pie's legend toggles slices.
    let pie = Chart::new(320, 240)
        .legend(LegendMode::Show)
        .categories(["a", "b", "c"])
        .series(Series::pie("p", vec![1.0, 2.0, 3.0]));
    let e = &pie.layout().unwrap().legend[2];
    let target = pie.hit_target(e.bounds.x0 + 1.0, e.bounds.y0 + 1.0).unwrap();
    assert_eq!(
        target,
        HitTarget::LegendItem {
            series_index: 0,
            slice: Some(2)
        }
    );
    assert!(pie.toggled(&target).is_slice_hidden(2));
}

/// Whether `chart`'s scene strikes through the text of legend entry
/// `entry` of `layout`: a 1 px fill across its label, in the label's ink.
fn struck_through(chart: &Chart, layout: &chart_flat::layout::ChartLayout, entry: usize) -> bool {
    let l = &layout.labels[layout.legend[entry].label];
    chart.to_scene().unwrap().commands().iter().any(|c| {
        let SceneCommand::Fill(f) = c else { return false };
        f.path.bounds().is_some_and(|b| {
            (b.x0 - l.x).abs() < 1e-3 && (b.x1 - b.x0 - l.width).abs() < 1e-3 && (b.y1 - b.y0 - 1.0).abs() < 1e-3
        }) && f.paint == Paint::Solid(l.color)
    })
}

/// A pie and a donut over the same three categories, every slice named by
/// its label (so `LegendMode::Auto` shows no legend).
fn three_slice_pies() -> [Chart; 2] {
    [
        Series::pie("p", vec![1.0, 2.0, 3.0]),
        Series::donut("d", vec![1.0, 2.0, 3.0]),
    ]
    .map(|s| {
        Chart::new(320, 240)
            .glyph_outliner(Arc::new(vector_font::VectorFont::new()))
            .categories(["a", "b", "c"])
            .series(s)
    })
}

/// Clicks the center of legend entry `entry` of `chart`'s layout.
fn click_legend(chart: &Chart, entry: usize) -> Chart {
    let l = chart.layout().unwrap();
    let b = l.legend[entry].bounds;
    let target = chart.hit_target((b.x0 + b.x1) / 2.0, (b.y0 + b.y1) / 2.0).unwrap();
    assert_eq!(
        target,
        HitTarget::LegendItem {
            series_index: 0,
            slice: l.legend[entry].slice
        }
    );
    chart.toggled(&target)
}

#[test]
#[cfg_attr(miri, ignore = "several full layouts and scenes per chart; too slow under Miri")]
fn a_hidden_slice_keeps_a_clickable_legend_entry() {
    for chart in three_slice_pies() {
        let shown = chart.layout().unwrap();
        assert!(shown.legend.is_empty(), "every slice is named by its label");
        let hidden = chart.clone().hidden_slices(&[1]);
        let l = hidden.layout().unwrap();
        // Every slice is listed; the hidden one muted and struck through.
        let slices: Vec<_> = l.legend.iter().map(|e| e.slice).collect();
        assert_eq!(slices, [Some(0), Some(1), Some(2)]);
        assert!(l.legend[1].hidden && !l.legend[0].hidden && !l.legend[2].hidden);
        let b = l.legend[1].bounds;
        assert!(b.width() > 0.0 && b.height() > 0.0);
        assert_eq!(
            l.labels[l.legend[1].label].color.a,
            (255.0 * HIDDEN_LEGEND_OPACITY).round() as u8
        );
        assert!(struck_through(&hidden, &l, 1) && !struck_through(&hidden, &l, 0));
        // A second click shows the slice again, and the chart is as before.
        let restored = click_legend(&hidden, 1);
        assert!(!restored.is_slice_hidden(1));
        let r = restored.layout().unwrap();
        assert!(r.legend.is_empty());
        assert_eq!(
            restored.to_scene().unwrap().commands(),
            chart.to_scene().unwrap().commands()
        );
    }
}

#[test]
#[cfg_attr(miri, ignore = "several full layouts and scenes per chart; too slow under Miri")]
fn hiding_every_slice_keeps_the_legend_clickable() {
    for chart in three_slice_pies() {
        let mut c = chart.hidden_slices(&[0, 1, 2]);
        let l = c.layout().unwrap();
        assert_eq!(l.legend.len(), 3);
        assert!(l.legend.iter().all(|e| e.hidden));
        assert!((0..3).all(|i| struck_through(&c, &l, i)));
        // Each entry brings its slice back, one click at a time.
        for i in 0..3 {
            c = click_legend(&c, i);
            assert!(!c.is_slice_hidden(i));
            assert!((i + 1..3).all(|j| c.is_slice_hidden(j)));
        }
        assert!(c.hidden_slices_list().is_empty());
        assert!(c.layout().unwrap().legend.is_empty());
    }
}

#[test]
fn hidden_slices_leave_explicit_and_unlabeled_legends_alone() {
    let gauge = Chart::new(320, 200).categories(["used", "free"]).series(
        Series::donut("disk", vec![72.0, 28.0])
            .rotation_deg(-180.0)
            .circumference_deg(180.0)
            .unlabeled_slices(&[1])
            .slice_labels(chart_flat::SliceLabels::None),
    );
    // A gauge has no legend; hiding its unlabeled remainder lists nothing.
    assert!(gauge.layout().unwrap().legend.is_empty());
    assert!(gauge.clone().hidden_slices(&[1]).layout().unwrap().legend.is_empty());
    // Hiding the labeled slice lists it alone, so it can be clicked back.
    let used = gauge.clone().hidden_slices(&[0]).layout().unwrap();
    assert_eq!(used.legend.len(), 1);
    assert!(used.legend[0].hidden && used.legend[0].slice == Some(0));
    // An explicitly hidden legend stays hidden.
    for chart in three_slice_pies().into_iter().chain([gauge]) {
        let none = chart.legend(LegendMode::Hide).hidden_slices(&[0, 1]);
        assert!(none.layout().unwrap().legend.is_empty());
    }
}

#[test]
fn hidden_series_leave_domains_groups_stacks_and_hits() {
    let chart = Chart::new(360, 240)
        .categories(["a", "b"])
        .series(Series::bar("small", vec![2.0, 3.0]))
        .series(Series::bar("huge", vec![1000.0, 900.0]))
        .series(Series::bar("mid", vec![4.0, 5.0]));
    // Indices past the series are kept but change nothing; indices past
    // `max_series` are not read.
    let hidden = chart.clone().hidden_series(&[7, 1, 1, 99]);
    assert_eq!(hidden.hidden_series_list(), &[1, 7]);
    let (all, l) = (chart.layout().unwrap(), hidden.layout().unwrap());
    // The axis fits the shown series only.
    assert!(l.y_scale.domain().1 < 10.0 && all.y_scale.domain().1 >= 1000.0);
    // Nothing drawn or hit for the hidden series; the other two share the
    // group as if it were a two-bar chart.
    assert!(l.series[1].bars.is_empty());
    let two = Chart::new(360, 240)
        .categories(["a", "b"])
        .series(Series::bar("small", vec![2.0, 3.0]))
        .series(Series::bar("mid", vec![4.0, 5.0]));
    let tl = two.layout().unwrap();
    assert_eq!(l.series[0].bars[0].x0, tl.series[0].bars[0].x0);
    assert_eq!(l.series[2].bars[0].x0, tl.series[1].bars[0].x0);
    for r in &all.series[1].bars {
        let hit = hidden.hit_test((r.x0 + r.x1) / 2.0, l.plot.y0 + 2.0);
        assert!(hit.is_none_or(|h| h.series != 1));
    }
    // Still in the legend, muted.
    let e = &l.legend[1];
    assert!(e.hidden && !l.legend[0].hidden);
    assert_eq!(l.labels[e.label].color.a, (255.0 * HIDDEN_LEGEND_OPACITY).round() as u8);
    // Stacks leave the hidden series out.
    let stacked = chart.stacked(true).hidden_series(&[1]);
    let sl = stacked.layout().unwrap();
    assert!(sl.y_scale.domain().1 < 10.0);
    assert_eq!(sl.series[2].bars[0].y1, sl.series[0].bars[0].y0 - sl.theme.bar_gap);
}

#[test]
#[cfg_attr(miri, ignore = "full-canvas rasterization is too slow under Miri")]
fn hiding_every_series_draws_empty_axes() {
    let chart = Chart::new(360, 240)
        .glyph_outliner(Arc::new(vector_font::VectorFont::new()))
        .series(Series::line("a", vec![1.0, 2.0]))
        .series(Series::bar("b", vec![3.0, 4.0]))
        .series(Series::bubble("c", vec![1.0], vec![2.0]))
        .hidden_series(&[0, 1, 2]);
    let l = chart.layout().unwrap();
    assert!(l.series.iter().all(|g| g.points.is_empty() && g.bars.is_empty()));
    assert!(!l.grid.is_empty() && l.hit_index().is_empty());
    assert_eq!(l.legend.len(), 3);
    assert!(l.legend.iter().all(|e| e.hidden));
    assert!(chart.to_png().is_ok() && chart.to_svg().is_ok());
    // A hidden pie series hides every slice.
    let pie = Chart::new(240, 240)
        .series(Series::pie("p", vec![1.0, 2.0]))
        .hidden_series(&[0]);
    let pl = pie.layout().unwrap();
    assert!(pl.pie.as_ref().unwrap().slices.iter().all(|s| s.start == s.end));
    assert!(pie.to_png().is_ok());
}

#[test]
#[cfg_attr(
    miri,
    ignore = "many layouts, frames or tooltips (5 min under local Miri); too slow under Miri"
)]
fn legend_toggles_animate_without_jumps() {
    let shown = Chart::new(360, 240)
        .categories(["a", "b", "c"])
        .series(Series::bar("a", vec![2.0, 3.0, 4.0]))
        .series(Series::bar("b", vec![9.0, 8.0, 7.0]))
        .series(Series::bar("c", vec![4.0, 5.0, 6.0]));
    let hidden = shown.clone().hidden_series(&[1]);
    for (from_chart, to_chart) in [(&shown, &hidden), (&hidden, &shown)] {
        let from = to_chart.transition_from(from_chart).unwrap();
        let to = to_chart.state().unwrap();
        // The first frame is the previous chart, the last the new one.
        let first = to_chart.layout_with_state(&from).unwrap();
        let before = from_chart.layout().unwrap();
        assert_eq!(first.y_scale.domain(), before.y_scale.domain());
        for k in [0usize, 2] {
            assert_eq!(first.series[k].bars, before.series[k].bars);
        }
        let mut prev: Option<chart_flat::ChartLayout> = None;
        for i in 0..=40 {
            let mut a = AnimationState::new(from.clone(), to.clone(), 1.0, Easing::Linear);
            a.advance(i as f32 / 40.0);
            let l = to_chart.layout_with_state(a.state()).unwrap();
            if let Some(p) = &prev {
                for k in [0usize, 2] {
                    for (r, q) in l.series[k].bars.iter().zip(&p.series[k].bars) {
                        let step = (r.x0 - q.x0).abs().max((r.y0 - q.y0).abs()).max((r.x1 - q.x1).abs());
                        assert!(step < 6.0, "frame {i}: series {k} moved {step}px");
                    }
                }
            }
            prev = Some(l);
        }
        let last = prev.unwrap();
        let target = to_chart.layout().unwrap();
        for k in 0..3 {
            assert_eq!(last.series[k].bars, target.series[k].bars);
        }
    }
}

// ------------------------------------------------------------ tooltips

/// Asserts `chart`'s tooltip exists and lies inside the canvas.
fn tip_inside(chart: &Chart) -> chart_flat::Tooltip {
    let tip = chart.tooltip().unwrap().expect("a tooltip");
    let l = chart.layout().unwrap();
    let c = tip.card;
    assert!(
        c.x0 >= 0.0 && c.y0 >= 0.0 && c.x1 <= l.width as f32 && c.y1 <= l.height as f32,
        "card {c:?} outside {}x{}",
        l.width,
        l.height
    );
    for t in &tip.labels {
        assert!(t.bounds.x0 >= c.x0 && t.bounds.x1 <= c.x1 + 0.5, "{t:?} {c:?}");
    }
    tip
}

#[test]
#[cfg_attr(
    miri,
    ignore = "many layouts, frames or tooltips (65 s under local Miri); too slow under Miri"
)]
fn tooltips_name_the_hovered_mark() {
    let font = Arc::new(vector_font::VectorFont::new());
    let bars = Chart::new(360, 240)
        .glyph_outliner(font.clone())
        .categories(["Q1", "Q2"])
        .series(Series::bar("North", vec![12.5, 18.0]));
    let r = bars.layout().unwrap().series[0].bars[0];
    let tip = tip_inside(&bars.clone().tooltip_at(Some(((r.x0 + r.x1) / 2.0, r.y0 + 3.0))));
    let texts: Vec<&str> = tip.labels.iter().map(|l| l.text.as_str()).collect();
    assert_eq!(texts, ["Q1", "North: 12.5"]);
    assert_eq!(tip.swatches[0].1, bars.layout().unwrap().series[0].color);
    let pie = Chart::new(360, 240)
        .glyph_outliner(font)
        .categories(["Video", "Docs"])
        .series(Series::donut("storage", vec![3.0, 1.0]));
    let p = pie.layout().unwrap().pie.clone().unwrap();
    let s = &p.slices[1];
    let mid = (s.start + s.end) / 2.0;
    let rm = (p.inner + p.outer) / 2.0;
    let tip = tip_inside(
        &pie.clone()
            .tooltip_at(Some((p.center.x + rm * mid.cos(), p.center.y + rm * mid.sin()))),
    );
    let texts: Vec<&str> = tip.labels.iter().map(|l| l.text.as_str()).collect();
    assert_eq!(texts, ["Docs", "storage: 1 (25%)"]);
    // Nothing under the pointer: no card; no pointer: no card.
    assert!(pie.clone().tooltip_at(Some((1.0, 1.0))).tooltip().unwrap().is_none());
    assert!(pie.tooltip().unwrap().is_none());
}

#[test]
fn tooltips_flip_and_clamp_at_every_edge() {
    let chart = Chart::new(300, 200)
        .glyph_outliner(Arc::new(vector_font::VectorFont::new()))
        .legend(LegendMode::Hide)
        .x_axis(Axis::new().min(0.0).max(10.0))
        .y_axis(Axis::new().min(0.0).max(10.0))
        .series(Series::scatter("corners", vec![10.0, 10.0, 0.0, 0.0, 5.0]).with_x(vec![0.0, 10.0, 0.0, 10.0, 5.0]));
    let l = chart.layout().unwrap();
    for (k, p) in l.series[0].points.iter().enumerate() {
        let tip = tip_inside(&chart.clone().tooltip_at(Some((p.x, p.y))));
        assert_eq!(tip.target.index, k);
        let c = tip.card;
        // Right of the point unless that overflows; above unless that does.
        let right = p.x + l.theme.tooltip.offset + c.width() <= 300.0 - 2.0;
        assert_eq!(c.x0 > p.x, right, "point {k}");
        let above = p.y - l.theme.tooltip.offset - c.height() >= 2.0;
        assert_eq!(c.y1 < p.y, above, "point {k}");
    }
}

#[test]
#[cfg_attr(
    miri,
    ignore = "many layouts, frames or tooltips (3 min under local Miri); too slow under Miri"
)]
fn tooltips_bound_huge_labels_and_need_no_font() {
    let long = "x".repeat(50_000);
    let chart = Chart::new(320, 200)
        .glyph_outliner(Arc::new(vector_font::VectorFont::new()))
        .categories([long.clone()])
        .series(Series::bar(long, vec![5.0]));
    let r = chart.layout().unwrap().series[0].bars[0];
    let at = Some(((r.x0 + r.x1) / 2.0, r.y0 + 2.0));
    let tip = tip_inside(&chart.clone().tooltip_at(at));
    let max = chart.chart_limits().max_label_chars;
    assert!(tip.labels.iter().all(|l| l.text.chars().count() <= max + 2));
    assert!(tip.labels.iter().all(|l| l.text.ends_with('…')));
    // Without a font the card and swatch are drawn, the text is not.
    let bare = Chart::new(320, 200)
        .categories(["a"])
        .series(Series::bar("s", vec![5.0]));
    let r = bare.layout().unwrap().series[0].bars[0];
    let bare = bare.tooltip_at(Some(((r.x0 + r.x1) / 2.0, r.y0 + 2.0)));
    tip_inside(&bare);
    let with = bare.to_scene().unwrap().commands().len();
    let without = bare.tooltip_at(None).to_scene().unwrap().commands().len();
    assert_eq!(with, without + 3, "card, border and swatch");
}

#[test]
#[cfg_attr(miri, ignore = "full-canvas rasterization is too slow under Miri")]
fn tooltips_draw_in_every_output_and_keep_the_layout() {
    let chart = Chart::new(320, 200)
        .glyph_outliner(Arc::new(vector_font::VectorFont::new()))
        .series(Series::line("s", vec![1.0, 3.0, 2.0]));
    let before = chart.layout().unwrap();
    let p = before.series[0].points[1];
    let hovered = chart.tooltip_at(Some((p.x, p.y)));
    assert!(
        Arc::ptr_eq(&before, &hovered.layout().unwrap()),
        "the cached layout is kept"
    );
    let bg = Theme::light().tooltip.background;
    let svg = hovered.to_svg().unwrap();
    // Translucent by default, Chart.js style: rgba(24, 24, 27, 0.82).
    assert_eq!((bg.r, bg.g, bg.b), (24, 24, 27));
    assert!((f32::from(bg.a) / 255.0 - 0.82).abs() < 0.01);
    assert!(svg.contains(&format!("rgba({},{},{},0.82", bg.r, bg.g, bg.b)));
    let tip = hovered.tooltip().unwrap().unwrap();
    let px = hovered.render_pixmap().unwrap();
    // A corner of the card over the white surface: the card blended over
    // white, so the surface shows through a little.
    let c = px
        .pixel((tip.card.x0 + 3.0) as u32, (tip.card.y1 - 3.0) as u32)
        .unwrap();
    let blend = |ch: u8| f32::from(ch) * 0.82 + 255.0 * 0.18;
    for (got, ch) in [(c.r, bg.r), (c.g, bg.g), (c.b, bg.b)] {
        assert!((f32::from(got) - blend(ch)).abs() <= 6.0, "{c:?}");
    }
    // Animation frames draw it too.
    let mut scene = VectorScene::default();
    hovered.render_state_into(&ChartState::default(), &mut scene).unwrap();
    assert_eq!(scene.commands().len(), hovered.to_scene().unwrap().commands().len());
}

// ------------------------------------------------- index mode and hover

/// The row texts of `chart`'s tooltip with the pointer at `(x, y)`.
fn rows(chart: &Chart, x: f32, y: f32) -> Vec<String> {
    let tip = chart.clone().tooltip_at(Some((x, y))).tooltip().unwrap().unwrap();
    let skip = tip.labels.len() - tip.swatches.len();
    tip.labels[skip..].iter().map(|l| l.text.clone()).collect()
}

#[test]
#[cfg_attr(
    miri,
    ignore = "many layouts, frames or tooltips (2 min under local Miri); too slow under Miri"
)]
fn index_mode_lists_every_series_at_the_hovered_x() {
    let font = Arc::new(vector_font::VectorFont::new());
    let bars = Chart::new(360, 240)
        .glyph_outliner(font.clone())
        .categories(["Q1", "Q2"])
        .series(Series::bar("North", vec![12.0, 18.0]))
        .series(Series::bar("South", vec![9.0, 14.0]))
        .series(Series::bar("West", vec![6.0, 8.0]));
    let r = bars.layout().unwrap().series[2].bars[1];
    let (x, y) = ((r.x0 + r.x1) / 2.0, r.y0 + 2.0);
    // Auto is index mode on bar charts: one row per series, in order.
    assert_eq!(rows(&bars, x, y), ["North: 18", "South: 14", "West: 8"]);
    // Hidden series get no row; nearest mode gets one.
    assert_eq!(rows(&bars.clone().hidden_series(&[0]), x, y), ["South: 14", "West: 8"]);
    assert_eq!(rows(&bars.tooltip_mode(TooltipMode::Nearest), x, y), ["West: 8"]);
    // Lines with a gap: a series with no point at that x has no row.
    let lines = Chart::new(360, 240)
        .glyph_outliner(font.clone())
        .series(Series::line("api", vec![3.0, 6.0, 4.0]))
        .series(Series::line("web", vec![2.0, f64::NAN, 5.0]));
    let p = lines.layout().unwrap().series[0].points[1];
    assert_eq!(rows(&lines, p.x, p.y), ["api: 6"]);
    let p = lines.layout().unwrap().series[0].points[2];
    assert_eq!(rows(&lines, p.x, p.y), ["api: 4", "web: 5"]);
    // Scatter, bubble and pie charts default to nearest; index mode on a
    // pie still shows one slice.
    let scatter = Chart::new(360, 240)
        .glyph_outliner(font.clone())
        .series(Series::scatter("a", vec![1.0, 2.0]))
        .series(Series::scatter("b", vec![2.0, 1.0]));
    let q = scatter.layout().unwrap().series[0].points[0];
    assert_eq!(rows(&scatter, q.x, q.y), ["a: 1"]);
    let pie = Chart::new(300, 240)
        .glyph_outliner(font)
        .tooltip_mode(TooltipMode::Index)
        .series(Series::pie("p", vec![1.0, 1.0]));
    let anchor = pie.layout().unwrap().hit_test(150.0, 100.0).unwrap().anchor;
    assert_eq!(rows(&pie, anchor.x, anchor.y).len(), 1);
}

#[test]
fn tooltip_cards_are_compact_and_translucent() {
    let t = Theme::light().tooltip;
    assert_eq!(
        (t.padding_x, t.padding_y, t.corner_radius, t.offset),
        (11.0, 8.0, 6.0, 10.0)
    );
    assert_eq!((t.title_size, t.body_size, t.border_width), (11.0, 11.0, 1.0));
    let d = Theme::dark().tooltip;
    assert_eq!((d.background.r, d.background.g, d.background.b), (38, 38, 42));
    assert!((f32::from(d.background.a) / 255.0 - 0.86).abs() < 0.01);
    assert_eq!((d.border.r, d.border.g, d.border.b), (255, 255, 255));
    assert!((f32::from(d.border.a) / 255.0 - 0.14).abs() < 0.01);
}

#[test]
#[cfg_attr(
    miri,
    ignore = "many layouts, frames or tooltips (2 min under local Miri); too slow under Miri"
)]
fn tooltips_keep_off_the_header_and_the_donut_callout() {
    let font = Arc::new(vector_font::VectorFont::new());
    let donut = Chart::new(360, 240)
        .glyph_outliner(font.clone())
        .title("Hours by activity")
        .categories(["Build", "Test", "Docs"])
        .series(Series::donut("hours", vec![38.0, 24.0, 6.0]).center_text("68", "hours"));
    let l = donut.layout().unwrap();
    let pie = l.pie.clone().unwrap();
    let callout: Vec<_> = pie
        .center_labels
        .iter()
        .flatten()
        .map(|&i| l.labels[i].bounds)
        .collect();
    let intersects = |a: &Rect, b: &Rect| a.x0 < b.x1 && b.x0 < a.x1 && a.y0 < b.y1 && b.y0 < a.y1;
    for s in &pie.slices {
        let mid = (s.start + s.end) / 2.0;
        let rm = (pie.inner + pie.outer) / 2.0;
        let at = (pie.center.x + rm * mid.cos(), pie.center.y + rm * mid.sin());
        let tip = donut.clone().tooltip_at(Some(at)).tooltip().unwrap().unwrap();
        assert!(!callout.iter().any(|c| intersects(&tip.card, c)), "slice {}", s.index);
        assert!(!intersects(&tip.card, &l.labels[0].bounds), "title, slice {}", s.index);
    }
    // A point right under the legend: the card goes below it, not over it.
    let lines = Chart::new(360, 240)
        .glyph_outliner(font)
        .title("Requests")
        .series(Series::line("api", vec![9.0, 1.0, 1.0]))
        .series(Series::line("web", vec![8.5, 2.0, 1.0]));
    let l = lines.layout().unwrap();
    let p = l.series[0].points[0];
    let tip = lines.tooltip_at(Some((p.x, p.y))).tooltip().unwrap().unwrap();
    for e in &l.legend {
        assert!(!intersects(&tip.card, &e.bounds));
    }
    assert!(!intersects(&tip.card, &l.labels[0].bounds));
}

/// Fill commands of `chart`'s scene as (paint, path bounds, transform).
fn fill_cmds(chart: &Chart) -> Vec<(Paint, Rect, Transform)> {
    chart
        .to_scene()
        .unwrap()
        .commands()
        .iter()
        .filter_map(|c| match c {
            SceneCommand::Fill(f) => f.path.bounds().map(|b| (f.paint.clone(), b, f.transform)),
            _ => None,
        })
        .collect()
}

#[test]
fn hovered_points_grow_inside_a_halo_with_a_crosshair() {
    // A line point grows inside its halo and gets the crosshair.
    let chart = Chart::new(360, 240).series(Series::line("s", vec![1.0, 3.0, 2.0]));
    let l = chart.layout().unwrap();
    let p = l.series[0].points[1];
    let t = l.theme.clone();
    let color = t.series_color(0);
    let hovered = chart.clone().hover_at(Some((p.x, p.y)));
    let cmds = fill_cmds(&hovered);
    let r = t.point_radius + t.hover.point_grow;
    assert_eq!(r, 6.0);
    let dot = cmds
        .iter()
        .position(|(paint, b, _)| *paint == Paint::Solid(color) && (b.width() - 2.0 * r).abs() < 1e-3);
    let halo = cmds.iter().position(|(paint, b, _)| {
        *paint == Paint::Solid(color.with_opacity(0.22)) && (b.width() - 2.0 * (r + t.hover.halo)).abs() < 1e-3
    });
    assert!(halo.is_some() && dot == halo.map(|h| h + 1), "{halo:?} {dot:?}");
    // A 1 px crosshair at the point's x, the full plot tall, drawn before
    // the halo (and so under any tooltip).
    let cross = t.crosshair.unwrap();
    let at = cmds
        .iter()
        .position(|(paint, _, _)| *paint == Paint::Solid(cross))
        .unwrap();
    let line = cmds[at].1;
    assert!(at < halo.unwrap());
    assert!((line.width() - 1.0).abs() < 1e-3 && (line.height() - l.plot.height()).abs() < 1e-3);
    assert!(((line.x0 + line.x1) / 2.0 - p.x).abs() <= 0.5);
    // No pointer, no emphasis; hidden series are never hovered.
    assert_eq!(fill_cmds(&chart).len() + 3, cmds.len());
    assert_eq!(
        fill_cmds(&chart.clone().hidden_series(&[0]).hover_at(Some((p.x, p.y)))).len(),
        fill_cmds(&chart.clone().hidden_series(&[0])).len()
    );
    // The tooltip keeps clear of the crosshair line.
    let tip = chart.pointer_at(Some((p.x, p.y))).tooltip().unwrap().unwrap();
    assert!(tip.card.x0 > line.x1 || tip.card.x1 < line.x0, "{:?}", tip.card);
}

#[test]
fn crosshairs_only_on_lines_and_areas_by_default() {
    let t = Theme::light();
    let has_cross = |c: &Chart, x: f32, y: f32| {
        fill_cmds(&c.clone().hover_at(Some((x, y))))
            .iter()
            .any(|(paint, _, _)| *paint == Paint::Solid(t.crosshair.unwrap()))
    };
    let point = |c: &Chart| {
        let p = c.layout().unwrap().series[0].points[1];
        (p.x, p.y)
    };
    let scatter = Chart::new(360, 240).series(Series::scatter("s", vec![1.0, 3.0, 2.0]));
    let bubble = Chart::new(360, 240).series(Series::bubble("b", vec![1.0, 3.0], vec![1.0, 2.0]));
    let area = Chart::new(360, 240).series(Series::area("a", vec![1.0, 3.0, 2.0]));
    for (c, want) in [(&scatter, false), (&bubble, false), (&area, true)] {
        let (x, y) = point(c);
        assert_eq!(has_cross(c, x, y), want);
    }
    // Axis::crosshair overrides the default either way; Theme::crosshair
    // None turns it off.
    let (x, y) = point(&scatter);
    assert!(has_cross(&scatter.x_axis(Axis::new().crosshair(true)), x, y));
    let (x, y) = point(&area);
    assert!(!has_cross(&area.clone().x_axis(Axis::new().crosshair(false)), x, y));
    let mut theme = Theme::light();
    theme.crosshair = None;
    assert!(!has_cross(&area.theme(theme), x, y));
}

#[test]
fn hovered_bars_lighten_and_slices_pop_out() {
    let bars = Chart::new(360, 240)
        .categories(["a", "b"])
        .series(Series::bar("s", vec![3.0, 5.0]));
    let r = bars.layout().unwrap().series[0].bars[1];
    let t = Theme::light();
    let lit = chart_flat::theme::lighten(t.series_color(0), 0.08);
    let cmds = fill_cmds(&bars.hover_at(Some(((r.x0 + r.x1) / 2.0, r.y0 + 2.0))));
    let redrawn = cmds.iter().find(|(paint, _, _)| *paint == Paint::Solid(lit)).unwrap().1;
    assert_eq!((redrawn.x0, redrawn.x1, redrawn.y0), (r.x0, r.x1, r.y0));
    // Bars get no crosshair.
    assert!(
        !cmds
            .iter()
            .any(|(paint, _, _)| *paint == Paint::Solid(t.crosshair.unwrap()))
    );
    // A hovered slice moves 4 px out along its middle angle.
    let pie = Chart::new(300, 240).series(Series::pie("p", vec![1.0, 1.0, 2.0]));
    let l = pie.layout().unwrap();
    let s = l.pie.as_ref().unwrap().slices[2].clone();
    let mid = (s.start + s.end) / 2.0;
    let anchor = l
        .hit_test(
            l.pie.as_ref().unwrap().center.x + 40.0 * mid.cos(),
            l.pie.as_ref().unwrap().center.y + 40.0 * mid.sin(),
        )
        .unwrap();
    assert_eq!(anchor.index, 2);
    let cmds = fill_cmds(&pie.clone().hover_at(Some((anchor.anchor.x, anchor.anchor.y))));
    assert!(cmds.iter().all(|(_, _, at)| at.is_identity()));
    // The hovered slice grows outward by 4 px (its gaps stay even): its
    // fill reaches that much further from the center, the others do not.
    let center = l.pie.as_ref().unwrap().center;
    let reach = |cmds: &[(Paint, Rect, Transform)], color: Color| {
        cmds.iter()
            .filter(|(paint, _, _)| *paint == Paint::Solid(color))
            .map(|(_, b, _)| {
                [b.x0 - center.x, b.x1 - center.x, b.y0 - center.y, b.y1 - center.y]
                    .into_iter()
                    .map(f32::abs)
                    .fold(0.0, f32::max)
            })
            .fold(0.0, f32::max)
    };
    let before = fill_cmds(&pie);
    let grown = reach(&cmds, s.color) - reach(&before, s.color);
    assert!(
        (grown - Theme::light().hover.slice_offset).abs() < 0.6,
        "{grown} at {mid}"
    );
    let other = l.pie.as_ref().unwrap().slices[0].color;
    assert!((reach(&cmds, other) - reach(&before, other)).abs() < 1e-3);
}

#[test]
fn hover_animates_from_one_mark_to_the_next() {
    let chart = Chart::new(360, 240).series(Series::line("a", vec![1.0, 3.0, 2.0]));
    let pts = chart.layout().unwrap().series[0].points.clone();
    let from = chart.clone().hover_at(Some((pts[0].x, pts[0].y))).state().unwrap();
    let to = chart.clone().hover_at(Some((pts[2].x, pts[2].y))).state().unwrap();
    let mut a = AnimationState::new(from, to.clone(), 1.0, Easing::Linear);
    a.advance(0.5);
    let h = &a.state().hover;
    assert_eq!(h.len(), 2);
    assert!(h.iter().all(|e| (e.amount - 0.5).abs() < 1e-5));
    a.advance(0.5);
    assert_eq!(a.state().hover, to.hover);
    // Leaving the chart fades the mark out completely.
    let out = chart.state().unwrap();
    let mut a = AnimationState::new(to, out, 1.0, Easing::Linear);
    a.advance(1.0);
    assert!(a.state().hover.is_empty());
}

#[test]
fn layers_follow_the_documented_order() {
    // Grid and baseline, area wash, line, scatter, bubble, labels, legend,
    // crosshair and halo, tooltip.
    let font = Arc::new(vector_font::VectorFont::new());
    let chart = Chart::new(360, 240)
        .glyph_outliner(font)
        .title("Layers")
        .series(Series::area("area", vec![1.0, 3.0, 2.0]))
        .series(Series::scatter("dots", vec![2.0, 1.0, 3.0]))
        .series(Series::bubble("bubbles", vec![1.5, 2.5, 2.0], vec![1.0, 2.0, 3.0]));
    let l = chart.layout().unwrap();
    let p = l.series[0].points[0];
    let hovered = chart.pointer_at(Some((p.x, p.y)));
    let scene = hovered.to_scene().unwrap();
    let t = &l.theme;
    let pos = |pred: &dyn Fn(&SceneCommand) -> bool| scene.commands().iter().position(pred).unwrap();
    let solid = |c: &SceneCommand, want: Color| match c {
        SceneCommand::Fill(f) => f.paint == Paint::Solid(want),
        SceneCommand::Stroke(k) => k.paint == Paint::Solid(want),
        _ => false,
    };
    let grid = pos(&|c| matches!(c, SceneCommand::Stroke(k) if k.paint == Paint::Solid(t.grid)));
    let baseline = pos(&|c| matches!(c, SceneCommand::Stroke(k) if k.paint == Paint::Solid(t.axis)));
    let wash = pos(&|c| matches!(c, SceneCommand::Fill(f) if matches!(f.paint, Paint::LinearGradient(_))));
    let line = pos(&|c| matches!(c, SceneCommand::Stroke(k) if k.paint == Paint::Solid(t.series_color(0))));
    // The scatter series shares the area's blue (point palettes count
    // separately): its dots are the first blue fills.
    let dot = pos(&|c| matches!(c, SceneCommand::Fill(f) if f.paint == Paint::Solid(l.series[1].color)));
    let bubble = pos(&|c| solid(c, l.series[2].color.with_opacity(t.bubble_opacity)));
    let cross = pos(&|c| solid(c, t.crosshair.unwrap()));
    let card = pos(&|c| solid(c, t.tooltip.background));
    assert!(
        grid < baseline && baseline < wash && wash < line && line < dot && dot < bubble,
        "marks"
    );
    assert!(bubble < cross && cross < card, "overlay");
    // The legend swatches come after every mark and before the crosshair.
    let swatch = pos(
        &|c| matches!(c, SceneCommand::Fill(f) if f.path.bounds().is_some_and(|b| (b.width() - 12.0).abs() < 1e-3 && (b.height() - 2.0).abs() < 1e-3)),
    );
    assert!(bubble < swatch && swatch < cross);
    // Only the card's own border, swatches and text come after it.
    assert!(scene.commands().len() - card <= 2 + 2 + 64);
}

#[test]
fn fixed_axis_bubbles_are_whole_and_the_axes_exact() {
    // Fixed axes are kept exactly: the zero line is the plot's bottom edge
    // and 100 its top. Bubbles at the ends are drawn whole: the marks'
    // clip reaches past the plot into the margin by the bubble room.
    let chart = Chart::new(360, 240)
        .x_axis(Axis::new().min(0.0).max(100.0))
        .y_axis(Axis::new().min(0.0).max(100.0))
        .series(Series::bubble("c", vec![100.0, 100.0, 0.0, 0.0], vec![4.0; 4]).with_x(vec![0.0, 100.0, 0.0, 100.0]));
    let l = chart.layout().unwrap();
    assert_eq!(l.x_scale.domain(), (0.0, 100.0));
    assert_eq!(l.y_scale.domain(), (0.0, 100.0));
    assert!(
        (l.baseline.0.y - l.plot.y1).abs() <= 0.5,
        "zero line at the plot bottom"
    );
    assert_eq!(l.y_scale.map(100.0), Some(l.plot.y0));
    let a = l.mark_area;
    let edge = l.theme.bubble_border_width / 2.0;
    for (p, r) in l.series[0].points.iter().zip(&l.series[0].radii) {
        let r = r + edge;
        assert!(p.x - r >= a.x0 - 0.5 && p.x + r <= a.x1 + 0.5, "{p:?}");
        assert!(p.y - r >= a.y0 - 0.5 && p.y + r <= a.y1 + 0.5, "{p:?}");
    }
    // The scene's clip is that area.
    let scene = chart.to_scene().unwrap();
    let clip = scene
        .commands()
        .iter()
        .find_map(|c| match c {
            SceneCommand::PushLayer(l) => l.clip.as_ref().and_then(|c| c.shapes[0].path.bounds()),
            _ => None,
        })
        .unwrap();
    assert!((clip.x0 - a.x0).abs() < 1e-3 && (clip.y1 - a.y1).abs() < 1e-3);
}

#[test]
fn auto_scaled_bubbles_never_clip() {
    // Auto domains leave the largest radius, the full border and 2 px on
    // every side, at several canvas sizes, so nothing is ever cut.
    for (w, h) in [(360, 240), (320, 200), (240, 160)] {
        let chart = Chart::new(w, h).series(
            Series::bubble("b", vec![0.0, 85.0, 100.0, 50.0], vec![10.0, 10.0, 10.0, 1.0])
                .with_x(vec![0.0, 50.0, 100.0, 20.0]),
        );
        let l = chart.layout().unwrap();
        let room = l.theme.bubble_border_width + chart_flat::layout::BUBBLE_EDGE_GAP - 0.01;
        for (p, r) in l.series[0].points.iter().zip(&l.series[0].radii) {
            let (lo_x, hi_x) = (p.x - r - room, p.x + r + room);
            let (lo_y, hi_y) = (p.y - r - room, p.y + r + room);
            assert!(
                lo_x >= l.plot.x0 - 0.5 && hi_x <= l.plot.x1 + 0.5,
                "{w}x{h} {p:?} r {r}"
            );
            assert!(
                lo_y >= l.plot.y0 - 0.5 && hi_y <= l.plot.y1 + 0.5,
                "{w}x{h} {p:?} r {r}"
            );
        }
        assert!(l.mark_area.x0 <= l.plot.x0 && l.mark_area.y1 >= l.plot.y1);
    }
}

#[test]
#[cfg_attr(
    miri,
    ignore = "many layouts, frames or tooltips (102 s under local Miri); too slow under Miri"
)]
fn slice_tooltips_sit_outside_the_ring() {
    let donut = Chart::new(360, 240)
        .glyph_outliner(Arc::new(vector_font::VectorFont::new()))
        .title("Hours by activity")
        .categories(["Build", "Test", "Docs", "Review"])
        .series(Series::donut("hours", vec![38.0, 24.0, 6.0, 14.0]).center_text("68", "hours"));
    let l = donut.layout().unwrap();
    let pie = l.pie.clone().unwrap();
    let rim = pie.outer + l.theme.hover.slice_offset;
    for s in &pie.slices {
        let mid = (s.start + s.end) / 2.0;
        let rm = (pie.inner + pie.outer) / 2.0;
        let at = (pie.center.x + rm * mid.cos(), pie.center.y + rm * mid.sin());
        let tip = donut.clone().pointer_at(Some(at)).tooltip().unwrap().unwrap();
        // The point of the card closest to the center is outside the rim.
        let c = tip.card;
        let nx = pie.center.x.max(c.x0).min(c.x1);
        let ny = pie.center.y.max(c.y0).min(c.y1);
        let d = (nx - pie.center.x).hypot(ny - pie.center.y);
        assert!(d >= rim, "slice {}: {d} < {rim}, card {c:?}", s.index);
    }
}

#[test]
#[cfg_attr(
    miri,
    ignore = "many layouts, frames or tooltips (93 s under local Miri); too slow under Miri"
)]
fn tooltips_avoid_direct_value_labels() {
    let font = Arc::new(vector_font::VectorFont::new());
    let bars = Chart::new(360, 240)
        .glyph_outliner(font)
        .title("Deploys per quarter")
        .categories(["Q1", "Q2", "Q3", "Q4"])
        .series(Series::bar("North", vec![12.0, 18.0, 15.0, 22.0]))
        .series(Series::bar("South", vec![9.0, 14.0, 17.0, 19.0]))
        .series(Series::bar("West", vec![6.0, 8.0, 11.0, 13.0]));
    let l = bars.layout().unwrap();
    let peak = l.labels.iter().find(|t| t.text == "22").unwrap().bounds;
    for g in &l.series {
        for r in &g.bars {
            let tip = bars
                .clone()
                .pointer_at(Some(((r.x0 + r.x1) / 2.0, r.y0 + 2.0)))
                .tooltip()
                .unwrap()
                .unwrap();
            let c = tip.card;
            let hits = c.x0 < peak.x1 && peak.x0 < c.x1 && c.y0 < peak.y1 && peak.y0 < c.y1;
            assert!(!hits, "card {c:?} covers the peak label {peak:?}");
        }
    }
}

#[test]
fn gridlines_cover_the_plot_mid_transition() {
    // From 0..30 to 0..20: early frames still reach 30, and the target's
    // 5-step gridlines continue up there instead of leaving it bare.
    let shown = Chart::new(360, 240)
        .categories(["a", "b"])
        .series(Series::bar("tall", vec![28.0, 25.0]))
        .series(Series::bar("short", vec![12.0, 19.0]));
    let hidden = shown.clone().hidden_series(&[0]);
    let from = hidden.transition_from(&shown).unwrap();
    let to = hidden.state().unwrap();
    let mut a = AnimationState::new(from, to, 1.0, Easing::Linear);
    a.advance(0.25);
    let l = hidden.layout_with_state(a.state()).unwrap();
    let (lo, hi) = l.y_scale.domain();
    assert!(hi > 22.0, "{lo}..{hi}");
    let top = l.grid.iter().map(|(p, _)| p.y).fold(f32::INFINITY, f32::min);
    // A gridline within one 5-unit step of the plot top.
    let step_px = l.y_scale.map(0.0).unwrap() - l.y_scale.map(5.0).unwrap();
    assert!(
        top - l.plot.y0 <= step_px + 1.0,
        "top gridline {top}, plot top {}",
        l.plot.y0
    );
    // The final frame is the static chart's grid.
    a.advance(1.0);
    assert_eq!(
        hidden.layout_with_state(a.state()).unwrap().grid,
        hidden.layout().unwrap().grid
    );
}

#[test]
#[cfg_attr(
    miri,
    ignore = "many layouts, frames or tooltips (69 s under local Miri); too slow under Miri"
)]
fn frame_tooltips_follow_the_animated_hover() {
    let chart = Chart::new(360, 240)
        .glyph_outliner(Arc::new(vector_font::VectorFont::new()))
        .series(Series::line("a", vec![1.0, 3.0, 2.0, 4.0]));
    let pts = chart.layout().unwrap().series[0].points.clone();
    let from = chart.clone().hover_at(Some((pts[0].x, pts[0].y))).state().unwrap();
    let hovered = chart.pointer_at(Some((pts[3].x, pts[3].y)));
    let to = hovered.state().unwrap();
    let card_at = |t: f32| {
        let mut a = AnimationState::new(from.clone(), to.clone(), 1.0, Easing::Linear);
        a.advance(t);
        let l = hovered.layout_with_state(a.state()).unwrap();
        let _ = l;
        let mut scene = VectorScene::default();
        hovered.render_state_into(a.state(), &mut scene).unwrap();
        // The card is the fill in the tooltip background color.
        let bg = Theme::light().tooltip.background;
        scene.commands().iter().find_map(|c| match c {
            SceneCommand::Fill(f) if matches!(f.paint, Paint::Solid(col) if (col.r, col.g, col.b) == (bg.r, bg.g, bg.b)) => {
                f.path.bounds().map(|b| (b, match f.paint { Paint::Solid(col) => col.a, _ => 0 }))
            }
            _ => None,
        })
    };
    // Early on the card belongs to the first point, faded; at the end to
    // the last, fully opaque.
    let (early, early_a) = card_at(0.1).unwrap();
    assert!(early.x0 < (pts[0].x + pts[3].x) / 2.0, "{early:?}");
    assert!(early_a < Theme::light().tooltip.background.a);
    let (late, late_a) = card_at(1.0).unwrap();
    assert!(late.x1 > (pts[0].x + pts[3].x) / 2.0 || late.x0 > pts[1].x, "{late:?}");
    assert_eq!(late_a, Theme::light().tooltip.background.a);
}

#[test]
fn edge_points_keep_their_hover_halo() {
    // Points at the domain's maximum and at both x ends sit on the plot's
    // edge: the marks' clip leaves room for the grown marker and halo.
    let chart = Chart::new(360, 240)
        .y_axis(Axis::new().min(0.0).max(10.0))
        .series(Series::line("a", vec![10.0, 3.0, 10.0]));
    let l = chart.layout().unwrap();
    let t = &l.theme;
    let reach = t.point_radius + t.hover.point_grow + t.hover.halo;
    let a = l.mark_area;
    for p in &l.series[0].points {
        assert!(
            p.y - reach >= a.y0 && p.x - reach >= a.x0 && p.x + reach <= a.x1,
            "{p:?} {a:?}"
        );
    }
    // The scene clips to that area.
    let scene = chart.to_scene().unwrap();
    let clip = scene
        .commands()
        .iter()
        .find_map(|c| match c {
            SceneCommand::PushLayer(l) => l.clip.as_ref().and_then(|c| c.shapes[0].path.bounds()),
            _ => None,
        })
        .unwrap();
    assert!((clip.y0 - a.y0).abs() < 1e-3 && (clip.x0 - a.x0).abs() < 1e-3);
}

// --------------------------------------------- axes, scales, labelling

#[test]
fn number_formats_label_ticks_and_tooltips() {
    use chart_flat::NumberFormat;
    let font = Arc::new(vector_font::VectorFont::new());
    let chart = Chart::new(360, 240)
        .glyph_outliner(font)
        .y_axis(Axis::new().format(NumberFormat::Compact))
        .series(Series::line("users", vec![1.0e6, 2.5e6, 4.0e6]));
    let l = chart.layout().unwrap();
    let texts: Vec<&str> = l.labels.iter().map(|t| t.text.as_str()).collect();
    assert!(texts.contains(&"2M") && texts.contains(&"4M"), "{texts:?}");
    assert!(texts.contains(&"4M"), "end label in the axis format");
    let p = l.series[0].points[1];
    let tip = chart.tooltip_at(Some((p.x, p.y))).tooltip().unwrap().unwrap();
    assert_eq!(tip.labels.last().unwrap().text, "users: 2.5M");
    assert_eq!(NumberFormat::Percent.format(0.125, 0.025), "12.5%");
    assert_eq!(NumberFormat::Currency('€').format(0.0, 1.0), "€0");
    assert_eq!(NumberFormat::Compact.format(999.0, 1.0), "999");
    assert_eq!(NumberFormat::Compact.format(-2.5e9, 5e8), "-2.5B");
    assert_eq!(NumberFormat::Compact.format(f64::NAN, 1.0), "");
}

#[test]
fn suggested_bounds_grace_and_begin_at_zero() {
    let base = || Chart::new(360, 240).series(Series::line("a", vec![40.0, 60.0]));
    let d = |c: Chart| c.layout().unwrap().y_scale.domain();
    let (lo, hi) = d(base());
    assert!(lo > 0.0 && hi <= 70.0);
    // Suggested bounds widen, data past them still counts.
    let (lo, hi) = d(base().y_axis(Axis::new().suggested_min(0.0).suggested_max(100.0)));
    assert!(lo <= 0.0 && hi >= 100.0);
    let (_, hi) = d(base().y_axis(Axis::new().suggested_max(10.0)));
    assert!(hi >= 60.0);
    // Grace: 50% of the 20-unit span above the top.
    let (lo, hi) = d(base().y_axis(Axis::new().grace(0.5)));
    assert!(hi >= 70.0 && lo >= 30.0, "{lo}..{hi}");
    assert_eq!(d(base().y_axis(Axis::new().begin_at_zero(true))).0, 0.0);
    // Hostile values are ignored.
    let (lo, hi) = d(base().y_axis(Axis::new().grace(f64::NAN).suggested_min(f64::NEG_INFINITY)));
    assert!(lo.is_finite() && hi.is_finite() && lo > 0.0);
}

#[test]
fn reversed_and_repositioned_axes() {
    use chart_flat::AxisPosition;
    let chart = Chart::new(360, 240)
        .x_axis(Axis::new().reverse(true).position(AxisPosition::Top))
        .y_axis(Axis::new().reverse(true).position(AxisPosition::Right))
        .series(Series::line("a", vec![1.0, 5.0]));
    let l = chart.layout().unwrap();
    let pts = &l.series[0].points;
    // x runs right to left, y top to bottom.
    assert!(pts[0].x > pts[1].x && pts[0].y < pts[1].y);
    // Tick labels sit right of the plot and the x labels above it.
    assert!(l.labels.iter().any(|t| t.text == "4" && t.x > l.plot.x1));
    assert!(l.labels.iter().any(|t| t.bounds.y1 <= l.plot.y0));
    // Reversed bars keep their rounded tip at the far end (the bottom).
    let bars = Chart::new(300, 200)
        .y_axis(Axis::new().reverse(true))
        .series(Series::bar("b", vec![3.0, 5.0]));
    let bl = bars.layout().unwrap();
    assert!(bl.series[0].bar_negative.iter().all(|&n| n));
    assert!(bl.series[0].bars.iter().all(|r| (r.y0 - bl.plot.y0).abs() < 1.0));
}

#[test]
fn dual_axes_measure_series_separately() {
    use chart_flat::AxisId;
    let chart = Chart::new(420, 280)
        .categories(["a", "b", "c"])
        .series(Series::bar("revenue", vec![100.0, 200.0, 300.0]))
        .series(Series::line("margin", vec![0.1, 0.2, 0.3]).y_axis(AxisId::Secondary));
    let l = chart.layout().unwrap();
    let y2 = l.y2_scale.unwrap();
    assert!(l.y_scale.domain().1 >= 300.0 && y2.domain().1 < 1.0);
    // The line's top point is at the top of its own axis, not squashed.
    let top = l.series[1].points[2].y;
    assert!((top - y2.map(0.3).unwrap()).abs() < 1e-3 && top < l.plot.y0 + l.plot.height() * 0.2);
    // Secondary tick labels are right of the plot.
    assert!(l.labels.iter().any(|t| t.x > l.plot.x1 && t.text.starts_with("0.")));
    // Without secondary series there is no secondary axis.
    assert!(
        Chart::new(300, 200)
            .series(Series::line("a", vec![1.0]))
            .layout()
            .unwrap()
            .y2_scale
            .is_none()
    );
    // Hiding the secondary series keeps the axis (no layout jump).
    assert!(chart.hidden_series(&[1]).layout().unwrap().y2_scale.is_some());
}

#[test]
fn styling_dashes_borders_ticks_and_rotation() {
    let chart = Chart::new(360, 240)
        .categories(["alpha", "beta", "gamma", "delta"])
        .x_axis(
            Axis::new()
                .border(2.0, None, &[3.0, 2.0])
                .tick_marks(6.0, 1.0)
                .rotation(60.0, 90.0),
        )
        .y_axis(Axis::new().grid_dash(&[4.0, 4.0]).tick_padding(14.0))
        .series(Series::bar("b", vec![1.0, 2.0, 3.0, 4.0]));
    let l = chart.layout().unwrap();
    assert_eq!(l.x_label_rotation, -60.0);
    let scene = chart.to_scene().unwrap();
    let dashed = scene
        .commands()
        .iter()
        .filter(|c| matches!(c, SceneCommand::Stroke(k) if !k.style.dash_array.is_empty()))
        .count();
    assert_eq!(dashed, 2, "the y grid and the x border");
    // Tick padding moves the y labels 14 px from the plot.
    let y_label = l.labels.iter().find(|t| t.text == "4").unwrap();
    assert!((l.plot.x0 - y_label.x - 14.0).abs() < 1e-3);
    // Never rotated: thinned instead.
    let flat = Chart::new(200, 160)
        .categories(["a long label", "another long one", "and a third", "fourth"])
        .x_axis(Axis::new().rotation(0.0, 0.0))
        .series(Series::bar("b", vec![1.0, 2.0, 3.0, 4.0]));
    let fl = flat.layout().unwrap();
    assert_eq!(fl.x_label_rotation, 0.0);
    assert!(fl.x_label_stride > 1);
    // A tiny dash period is solid; hostile widths are clamped.
    let solid = Axis::new()
        .grid_dash(&[0.1, 0.1])
        .border(f32::NAN, None, &[f32::INFINITY]);
    assert!(solid.grid_dash_pattern().is_empty());
    assert_eq!(solid.border_style().unwrap().width, 0.0);
}

#[test]
#[cfg_attr(
    miri,
    ignore = "many layouts, frames or tooltips (2 min under local Miri); too slow under Miri"
)]
fn titles_subtitles_and_legend_positions() {
    use chart_flat::{Align, LegendPosition};
    let font = Arc::new(vector_font::VectorFont::new());
    let base = || {
        Chart::new(400, 260)
            .glyph_outliner(font.clone())
            .title("Title")
            .subtitle("Subtitle")
            .series(Series::line("one", vec![1.0, 2.0]))
            .series(Series::line("two", vec![2.0, 1.0]))
    };
    let l = base().title_align(Align::End).layout().unwrap();
    let title = l.labels.iter().find(|t| t.text == "Title").unwrap();
    let sub = l.labels.iter().find(|t| t.text == "Subtitle").unwrap();
    assert_eq!(title.anchor, Anchor::End);
    assert!(sub.y > title.y && sub.bounds.y1 <= l.legend[0].bounds.y0 + 1.0);
    for (pos, check) in [
        (LegendPosition::Bottom, 0usize),
        (LegendPosition::Left, 1),
        (LegendPosition::Right, 2),
    ] {
        let l = base().legend_position(pos).layout().unwrap();
        for e in &l.legend {
            let ok = match check {
                0 => e.bounds.y0 >= l.plot.y1,
                1 => e.bounds.x1 <= l.plot.x0,
                _ => e.bounds.x0 >= l.plot.x1,
            };
            assert!(ok, "{pos:?}: {:?} vs plot {:?}", e.bounds, l.plot);
            // Still clickable.
            let (x, y) = ((e.bounds.x0 + e.bounds.x1) / 2.0, (e.bounds.y0 + e.bounds.y1) / 2.0);
            assert!(matches!(l.hit_target(x, y), Some(HitTarget::LegendItem { .. })));
        }
    }
    // Centered rows.
    let c = base().legend_align(Align::Center).layout().unwrap();
    let mid = (c.legend[0].bounds.x0 + c.legend.last().unwrap().bounds.x1) / 2.0;
    assert!((mid - 200.0).abs() < 2.0, "{mid}");
}

#[test]
fn time_and_timeseries_axes() {
    use chart_flat::TimeUnit;
    // Milliseconds: calendar month ticks.
    let jan = 1_704_067_200_000.0;
    let xs: Vec<f64> = (0..6).map(|i| jan + f64::from(i) * 30.0 * 86_400_000.0).collect();
    let chart = Chart::new(420, 260)
        .x_axis(Axis::time().time_unit(TimeUnit::Milliseconds))
        .series(Series::line("a", vec![1.0, 2.0, 3.0, 2.0, 4.0, 3.0]).with_x(xs));
    let l = chart.layout().unwrap();
    assert!(
        l.labels.iter().any(|t| t.text == "2024-03"),
        "{:?}",
        l.labels.iter().map(|t| &t.text).collect::<Vec<_>>()
    );
    // A time series spaces points evenly whatever their gaps.
    let ts = [0.0, 86_400.0, 3.0 * 86_400.0, 10.0 * 86_400.0];
    let chart = Chart::new(420, 260)
        .x_axis(Axis::timeseries())
        .series(Series::line("a", vec![1.0, 2.0, 3.0, 4.0]).with_x(ts.to_vec()));
    let l = chart.layout().unwrap();
    let p = &l.series[0].points;
    let gaps: Vec<f32> = p.windows(2).map(|w| w[1].x - w[0].x).collect();
    assert!(gaps.iter().all(|g| (g - gaps[0]).abs() < 1e-3), "{gaps:?}");
    // The tooltip shows the point's time, hits keep the data x.
    let hit = chart.hit_test(p[2].x, p[2].y).unwrap();
    assert_eq!(hit.x, 3.0 * 86_400.0);
}

// ------------------------------------------------ radar and polar area

#[test]
fn radar_vertices_sit_on_their_spokes() {
    let chart = Chart::new(360, 300)
        .categories(["a", "b", "c", "d"])
        .y_axis(Axis::new().min(0.0).max(100.0))
        .series(Series::radar("s", vec![100.0, 50.0, 0.0, 25.0]));
    let l = chart.layout().unwrap();
    let r = l.radial.clone().unwrap();
    assert_eq!(r.spokes.len(), 4);
    assert!(r.polygon_rings);
    // 12 o'clock first, clockwise; distance proportional to the value.
    let p = &l.series[0].points;
    let d = |q: &Point| (q.x - r.center.x).hypot(q.y - r.center.y);
    assert!((d(&p[0]) - r.radius).abs() < 1e-3 && (p[0].x - r.center.x).abs() < 1e-3 && p[0].y < r.center.y);
    assert!((d(&p[1]) - r.radius / 2.0).abs() < 1e-3 && p[1].x > r.center.x);
    assert!(d(&p[2]) < 1e-3);
    // Spoke names outside the outer ring; hits name the category.
    let speed = l.labels.iter().find(|t| t.text == "a").unwrap();
    assert!(speed.bounds.y1 <= r.center.y - r.radius);
    let hit = chart.hit_test(p[1].x, p[1].y).unwrap();
    assert_eq!((hit.series, hit.index, hit.x), (0, 1, 1.0));
    // The tooltip's title is the category.
    let font = Arc::new(vector_font::VectorFont::new());
    let tip = chart
        .glyph_outliner(font)
        .tooltip_at(Some((p[1].x, p[1].y)))
        .tooltip()
        .unwrap()
        .unwrap();
    assert_eq!(tip.labels[0].text, "b");
}

#[test]
fn polar_area_slices_share_the_circle() {
    let chart = Chart::new(360, 300)
        .categories(["n", "e", "s", "w"])
        .series(Series::polar_area("wind", vec![10.0, 20.0, 5.0, f64::NAN]));
    let l = chart.layout().unwrap();
    let r = l.radial.clone().unwrap();
    // The NaN is dropped: three slices of a third of the circle each.
    assert_eq!(r.slices.len(), 3);
    for s in &r.slices {
        assert!((s.end - s.start - TAU / 3.0).abs() < 1e-4);
    }
    assert!((r.slices[0].start + FRAC_PI_2).abs() < 1e-5);
    // Radius proportional to the value from zero.
    let scale = l.y_scale;
    assert_eq!(scale.domain().0, 0.0);
    assert!((r.slices[1].outer - scale.map(20.0).unwrap()).abs() < 1e-3);
    assert!(r.slices[1].outer > r.slices[0].outer && r.slices[0].outer > r.slices[2].outer);
    // A legend entry per slice toggles it: the slice shrinks to nothing.
    let hidden = chart.clone().hidden_slices(&[1]);
    let hr = hidden.layout().unwrap().radial.clone().unwrap();
    assert_eq!(hr.slices[1].outer, 0.0);
    assert!(hidden.layout().unwrap().legend[1].hidden);
    // Hit testing inside a slice.
    let s = &r.slices[1];
    let mid = (s.start + s.end) / 2.0;
    let hit = chart
        .hit_test(
            r.center.x + s.outer * 0.5 * mid.cos(),
            r.center.y + s.outer * 0.5 * mid.sin(),
        )
        .unwrap();
    assert_eq!(hit.index, 1);
}

#[test]
fn radial_charts_animate_and_toggle() {
    let chart = Chart::new(360, 300)
        .categories(["a", "b", "c"])
        .series(Series::radar("one", vec![3.0, 6.0, 9.0]))
        .series(Series::radar("two", vec![9.0, 2.0, 4.0]));
    let to = chart.state().unwrap();
    let from = chart.entry_state().unwrap();
    let start = chart.layout_with_state(&from).unwrap();
    let r = start.radial.clone().unwrap();
    // Everything starts in the center.
    assert!(
        start.series[0]
            .points
            .iter()
            .all(|p| (p.x - r.center.x).hypot(p.y - r.center.y) < 1e-3)
    );
    let mut a = AnimationState::new(from, to, 1.0, Easing::Linear);
    a.advance(1.0);
    // Equal up to float noise (Miri varies the last bits of sin and cos).
    let end = chart.layout_with_state(a.state()).unwrap().series[0].points.clone();
    let target = chart.layout().unwrap().series[0].points.clone();
    assert_eq!(end.len(), target.len());
    assert!(
        end.iter()
            .zip(&target)
            .all(|(p, q)| (p.x - q.x).abs() < 1e-3 && (p.y - q.y).abs() < 1e-3)
    );
    // Hiding a series fades it out and rescales the rings smoothly.
    let hidden = chart.clone().hidden_series(&[1]);
    let from = hidden.transition_from(&chart).unwrap();
    let first = hidden.layout_with_state(&from).unwrap();
    assert_eq!(first.y_scale.domain(), chart.layout().unwrap().y_scale.domain());
    assert!(hidden.layout().unwrap().series[1].points.is_empty());
    // Hover: the vertex grows with no crosshair.
    let p = chart.layout().unwrap().series[0].points[1];
    let cmds = fill_cmds(&chart.hover_at(Some((p.x, p.y))));
    let t = Theme::light();
    assert!(
        !cmds
            .iter()
            .any(|(paint, _, _)| *paint == Paint::Solid(t.crosshair.unwrap()))
    );
}

#[test]
#[cfg_attr(
    miri,
    ignore = "many layouts, frames or tooltips (2 min under local Miri); too slow under Miri"
)]
fn bar_label_modes() {
    use chart_flat::BarLabelMode;
    let font = Arc::new(vector_font::VectorFont::new());
    let chart = Chart::new(420, 260)
        .glyph_outliner(font)
        .categories(["Q1", "Q2", "Q3"])
        .series(Series::bar("north", vec![12.0, 18.0, 15.0]))
        .series(Series::bar("south", vec![9.0, -4.0, 17.0]));
    let data = |c: &Chart| -> Vec<String> {
        let l = c.layout().unwrap();
        l.data_labels.iter().map(|&i| l.labels[i].text.clone()).collect()
    };
    // The default: only the tallest bar.
    assert_eq!(data(&chart), ["18"]);
    assert_eq!(
        data(&chart.clone().bar_label_mode(BarLabelMode::None)),
        Vec::<String>::new()
    );
    let all = chart.clone().bar_label_mode(BarLabelMode::All);
    let mut got = data(&all);
    got.sort();
    assert_eq!(got, ["-4", "12", "15", "17", "18", "9"]);
    // A negative bar's label hangs below it.
    let l = all.layout().unwrap();
    let neg = l.labels.iter().find(|t| t.text == "-4").unwrap();
    assert!(neg.bounds.y0 >= l.series[1].bars[1].y1);
    // Labels never overlap.
    let bounds: Vec<_> = l.data_labels.iter().map(|&i| l.labels[i].bounds).collect();
    for (k, a) in bounds.iter().enumerate() {
        for b in &bounds[k + 1..] {
            assert!(!(a.x0 < b.x1 && b.x0 < a.x1 && a.y0 < b.y1 && b.y0 < a.y1));
        }
    }
    // A series override wins over the chart's mode.
    let mixed = Chart::new(420, 260)
        .categories(["Q1", "Q2", "Q3"])
        .bar_label_mode(BarLabelMode::None)
        .series(Series::bar("north", vec![12.0, 18.0, 15.0]).bar_label_mode(BarLabelMode::All))
        .series(Series::bar("south", vec![9.0, 4.0, 17.0]));
    assert_eq!(data(&mixed).len(), 3);
    // Stacked: inside segments tall enough, none from PeakOnly.
    let stacked = chart.stacked(true);
    assert!(data(&stacked).is_empty());
    let inside = stacked.bar_label_mode(BarLabelMode::All);
    let l = inside.layout().unwrap();
    for &i in &l.data_labels {
        let t = &l.labels[i];
        assert!(
            l.series
                .iter()
                .flat_map(|g| &g.bars)
                .any(|r| t.y > r.y0 && t.y < r.y1 + 1.0),
            "{t:?}"
        );
    }
    // direct_labels(false) turns every bar label off.
    assert!(data(&all.direct_labels(false)).is_empty());
}

// ------------------------------------------- extreme domains and labels

/// The y tick labels of `chart`, top to bottom order not guaranteed.
fn y_tick_texts(chart: &Chart) -> Vec<String> {
    let l = chart.layout().unwrap();
    l.labels
        .iter()
        .filter(|t| t.bounds.x1 <= l.plot.x0 + 0.5 && t.rotation == 0.0)
        .map(|t| t.text.clone())
        .collect()
}

/// `true` when no two strings in `v` are equal.
fn distinct(v: &[String]) -> bool {
    v.iter().enumerate().all(|(i, a)| v.iter().skip(i + 1).all(|b| a != b))
}

#[test]
fn narrow_and_extreme_domains_never_repeat_tick_labels() {
    use chart_flat::NumberFormat;
    // Chart.js prints `1`, `1`, `1` on a 1e-7-wide axis; chart-flat keeps
    // the digits the step needs, in one notation per axis.
    let cases: [(&[f64], NumberFormat); 9] = [
        (&[1.000_000_1, 1.000_000_2], NumberFormat::Plain),
        (&[1.0001, 1.0002], NumberFormat::Plain),
        (&[1.0001e-10, 1.0002e-10], NumberFormat::Plain),
        (&[0.0, 1e15], NumberFormat::Plain),
        (&[1e15, 1e15 + 1000.0], NumberFormat::Plain),
        (&[1e-300, 2e-300], NumberFormat::Plain),
        (&[1000.001, 1000.002], NumberFormat::Compact),
        (&[0.999_01, 0.999_03], NumberFormat::Percent),
        (&[2_000_000.01, 2_000_000.02], NumberFormat::Currency('$')),
    ];
    for (values, format) in cases {
        let chart = Chart::new(480, 300)
            .y_axis(Axis::new().format(format.clone()))
            .series(Series::line("a", values.to_vec()));
        let ticks = y_tick_texts(&chart);
        assert!(ticks.len() >= 2, "{values:?}: {ticks:?}");
        assert!(distinct(&ticks), "{values:?} {format:?}: {ticks:?}");
        // One notation per axis: all scientific or none (zero aside).
        let sci = ticks.iter().filter(|t| t.contains('e')).count();
        let zero = ticks.iter().filter(|t| *t == "0").count();
        assert!(sci == 0 || sci + zero == ticks.len(), "{ticks:?}");
        assert!(!ticks.iter().any(|t| t.starts_with("0.0000000")), "{ticks:?}");
    }
    // A 1000-wide variation at 1e15 is drawn, not flattened by padding.
    let chart = Chart::new(480, 300).series(Series::line("a", vec![1e15, 1e15 + 1000.0]));
    let (lo, hi) = chart.layout().unwrap().y_scale.domain();
    assert!(lo >= 1e15 - 1.0 && hi <= 1e15 + 2000.0, "{lo} {hi}");
}

#[test]
fn direct_labels_and_tooltips_keep_narrow_precision() {
    let chart = Chart::new(480, 300).series(Series::line("a", vec![1.000_000_1, 1.000_000_15, 1.000_000_2]));
    let l = chart.layout().unwrap();
    let end = l
        .data_labels
        .iter()
        .map(|&i| l.labels[i].text.clone())
        .collect::<Vec<_>>();
    assert_eq!(end, ["1.0000002"]);
    let p = l.series[0].points[1];
    let tip = chart.tooltip_at(Some((p.x, p.y))).tooltip().unwrap().unwrap();
    assert_eq!(tip.labels.last().unwrap().text, "a: 1.00000015");
    // Percent end labels drop trailing zeros like the plain ones.
    let pct = Chart::new(480, 300)
        .y_axis(Axis::new().format(chart_flat::NumberFormat::Percent))
        .series(Series::line("a", vec![0.999_01, 0.999_03]));
    let l = pct.layout().unwrap();
    assert_eq!(l.labels[l.data_labels[0]].text, "99.903%");
}

#[test]
fn log_axes_without_enough_decades_get_ticks() {
    let log = |v: Vec<f64>| {
        y_tick_texts(
            &Chart::new(480, 300)
                .y_axis(Axis::new().kind(ScaleKind::Log))
                .series(Series::line("a", v)),
        )
    };
    // No power of ten inside: nice linear ticks, not just the two ends.
    let narrow = log(vec![1.01, 1.02]);
    assert!(narrow.len() >= 4 && distinct(&narrow), "{narrow:?}");
    // One or two decades: the 2× and 5× multiples too, as Chart.js does.
    let few = log(vec![1.0, 50.0]);
    for t in ["1", "2", "5", "10", "20", "50"] {
        assert!(few.iter().any(|s| s == t), "{t} missing from {few:?}");
    }
    // Twelve decades: powers of ten only, all distinct.
    let wide = log(vec![1e-6, 1e6]);
    assert!(wide.iter().any(|s| s == "1e-6") && distinct(&wide), "{wide:?}");
}

#[test]
fn fixed_number_format_prints_exact_decimals() {
    use chart_flat::NumberFormat;
    assert_eq!(NumberFormat::Fixed(2).format(3.1, 1.0), "3.10");
    assert_eq!(NumberFormat::Fixed(0).format(-0.4, 1.0), "0");
    assert_eq!(
        NumberFormat::Fixed(200).format(1.0, 1.0).len(),
        17,
        "capped at MAX_DECIMALS"
    );
    let chart = Chart::new(360, 240)
        .y_axis(Axis::new().format(NumberFormat::Fixed(1)))
        .series(Series::line("a", vec![0.0, 10.0]));
    assert!(y_tick_texts(&chart).iter().all(|t| t.ends_with(".0")));
}

// ------------------------------------------------------ combo charts

#[test]
fn combo_bar_and_line_share_the_category_axis() {
    // Chart.js mixed charts: a line dataset over bar datasets, both on
    // the category axis, the line through the band centers.
    let chart = Chart::new(480, 300)
        .categories(["a", "b", "c", "d"])
        .series(Series::bar("bars", vec![3.0, 5.0, 2.0, 6.0]))
        .series(Series::line("trend", vec![4.0, 4.5, 3.0, 5.5]));
    let l = chart.layout().unwrap();
    let (bars, line) = (&l.series[0], &l.series[1]);
    assert_eq!((bars.bars.len(), line.points.len()), (4, 4));
    for (b, p) in bars.bars.iter().zip(&line.points) {
        assert!(((b.x0 + b.x1) / 2.0 - p.x).abs() < 0.5, "line off the band center");
    }
    assert_eq!(l.legend.len(), 2);
    // Stacking stacks the bars only: the line keeps its own values.
    let stacked = chart
        .clone()
        .stacked(true)
        .series(Series::bar("more", vec![1.0, 1.0, 1.0, 1.0]));
    let l = stacked.layout().unwrap();
    let y4 = l.y_scale.map(4.0).unwrap();
    assert!((l.series[1].points[0].y - y4).abs() < 0.5, "the line was stacked");
    // The combo hit-tests both marks.
    let p = chart.layout().unwrap().series[1].points[2];
    assert_eq!(chart.hit_test(p.x, p.y).map(|h| h.series), Some(1));
}

// --------------------------------------------------- reference lines

#[test]
fn reference_lines_mark_thresholds_on_every_axis() {
    use chart_flat::{ReferenceAxis, ReferenceLine};
    let font = Arc::new(vector_font::VectorFont::new());
    let chart = Chart::new(480, 300)
        .glyph_outliner(font)
        .categories(["Mon", "Tue", "Wed", "Thu", "Fri"])
        .series(Series::bar("deploys", vec![3.0, 5.0, 2.0, 6.0, 4.0]))
        .reference_line(ReferenceLine::horizontal(8.0, "Budget"))
        .reference_line(ReferenceLine::vertical(2.0, "Release").dash(&[]))
        .reference_line(ReferenceLine::horizontal(1.0, "").secondary());
    let l = chart.layout().unwrap();
    assert_eq!(l.references.len(), 3);
    // The budget is above every bar, so the domain grew to show it.
    assert!(l.y_scale.domain().1 >= 8.0);
    let budget = &l.references[0];
    assert!((budget.from.y - l.y_scale.map(8.0).unwrap()).abs() < 1e-3);
    assert_eq!((budget.from.x, budget.to.x), (l.plot.x0, l.plot.x1));
    assert_eq!(budget.dash, [4.0, 4.0]);
    // The vertical line runs through Wed's band center, solid.
    let release = &l.references[1];
    let wed = &l.series[0].bars[2];
    assert!((release.from.x - (wed.x0 + wed.x1) / 2.0).abs() < 0.5);
    assert!(release.dash.is_empty());
    // No secondary axis: the y2 line falls back to the primary scale and
    // has no label (empty text).
    assert!((l.references[2].from.y - l.y_scale.map(1.0).unwrap()).abs() < 1e-3);
    assert!(l.references[2].label.is_none());
    // Labels sit inside the plot, clear of each other and every label.
    let placed: Vec<&Rect> = l
        .references
        .iter()
        .filter_map(|r| r.label)
        .map(|i| &l.labels[i].bounds)
        .collect();
    assert_eq!(placed.len(), 2);
    for (k, b) in placed.iter().enumerate() {
        assert!(b.x0 >= l.plot.x0 - 0.5 && b.x1 <= l.plot.x1 + 0.5 && b.y0 >= l.plot.y0 - 0.5);
        for o in placed.iter().skip(k + 1) {
            assert!(b.x1 <= o.x0 || o.x1 <= b.x0 || b.y1 <= o.y0 || o.y1 <= b.y0);
        }
    }
    // Two labels competing for the top-right corner both find a spot.
    let crowded = Chart::new(480, 300)
        .series(Series::line("a", vec![1.0, 2.0, 3.0]))
        .reference_line(ReferenceLine::horizontal(3.0, "Max"))
        .reference_line(ReferenceLine::vertical(2.0, "End"));
    let l = crowded.layout().unwrap();
    let [a, b] = [0, 1].map(|k| l.labels[l.references[k].label.unwrap()].bounds);
    assert!(a.x1 <= b.x0 || b.x1 <= a.x0 || a.y1 <= b.y0 || b.y1 <= a.y0);
    // A secondary line on a real secondary axis uses that axis.
    let dual = Chart::new(480, 300)
        .series(Series::line("a", vec![1.0, 2.0]))
        .series(Series::line("b", vec![100.0, 300.0]).y_axis(chart_flat::AxisId::Secondary))
        .reference_line(ReferenceLine::horizontal(500.0, "cap").secondary());
    let l = dual.layout().unwrap();
    let y2 = l.y2_scale.unwrap();
    assert!(y2.domain().1 >= 500.0 && l.y_scale.domain().1 < 100.0);
    assert!((l.references[0].from.y - y2.map(500.0).unwrap()).abs() < 1e-3);
    assert_eq!(ReferenceLine::horizontal(1.0, "").secondary().axis, ReferenceAxis::Y2);
    assert_eq!(ReferenceLine::vertical(1.0, "").secondary().axis, ReferenceAxis::X);
}

// ------------------------------------------------- degenerate radars

#[test]
fn radar_with_one_or_two_spokes_still_shows_its_values() {
    // Chart.js draws the point of a one-spoke radar; chart-flat used to
    // skip the whole mark below two points.
    for n in [1usize, 2] {
        let chart = Chart::new(360, 260)
            .categories((0..n).map(|i| format!("s{i}")).collect::<Vec<_>>())
            .series(Series::radar("r", (0..n).map(|i| i as f64 + 3.0).collect::<Vec<_>>()));
        let l = chart.layout().unwrap();
        assert_eq!(l.series[0].points.len(), n);
        let dots = chart
            .to_scene()
            .unwrap()
            .commands()
            .iter()
            .filter(|c| matches!(c, SceneCommand::Fill(f) if f.paint == Paint::Solid(l.series[0].color)))
            .count();
        assert!(dots >= 1, "{n} spokes: no dots drawn");
        let p = l.series[0].points[n - 1];
        assert_eq!(chart.hit_test(p.x, p.y).map(|h| h.index), Some(n - 1));
    }
}

#[test]
#[cfg_attr(
    miri,
    ignore = "many layouts, frames or tooltips (2 min under local Miri); too slow under Miri"
)]
fn crowded_radar_spoke_names_are_thinned_not_overlapped() {
    let font = Arc::new(vector_font::VectorFont::new());
    let names: Vec<String> = (0..30).map(|i| format!("Spoke label {i}")).collect();
    let chart = Chart::new(480, 300)
        .glyph_outliner(font)
        .categories(names.clone())
        .series(Series::radar(
            "r",
            (0..30).map(|i| (i % 5) as f64 + 1.0).collect::<Vec<_>>(),
        ));
    let l = chart.layout().unwrap();
    let spokes: Vec<&Rect> = l
        .labels
        .iter()
        .filter(|t| t.text.starts_with("Spoke"))
        .map(|t| &t.bounds)
        .collect();
    assert!(spokes.len() >= 5 && spokes.len() < 30, "{}", spokes.len());
    for (k, a) in spokes.iter().enumerate() {
        for b in spokes.iter().skip(k + 1) {
            assert!(
                a.x1 <= b.x0 || b.x1 <= a.x0 || a.y1 <= b.y0 || b.y1 <= a.y0,
                "{a:?} {b:?}"
            );
        }
    }
    // Spoke 0 always keeps its name; every spoke keeps its point.
    assert!(l.labels.iter().any(|t| t.text == "Spoke label 0"));
    assert_eq!(l.series[0].points.len(), 30);
    // Few spokes keep every name.
    let five = Chart::new(480, 300)
        .categories(names.iter().take(5).cloned().collect::<Vec<_>>())
        .series(Series::radar("r", vec![1.0, 2.0, 3.0, 4.0, 5.0]));
    let l = five.layout().unwrap();
    assert_eq!(l.labels.iter().filter(|t| t.text.starts_with("Spoke")).count(), 5);
}

#[test]
fn time_series_annotations_and_vertical_lines_use_the_rank() {
    use chart_flat::{Annotation, ReferenceLine};
    // Trading days with a weekend gap: x positions are ranks, so a marker
    // at a point's time must land on that point.
    let day = 86_400.0;
    let xs = vec![0.0, day, 2.0 * day, 5.0 * day, 6.0 * day];
    let chart = Chart::new(480, 300)
        .x_axis(Axis::timeseries())
        .series(Series::line("p", vec![1.0, 2.0, 3.0, 2.0, 4.0]).with_x(xs))
        .annotation(Annotation::new(5.0 * day, 2.0, "Mon"))
        .reference_line(ReferenceLine::vertical(5.0 * day, "Open"));
    let l = chart.layout().unwrap();
    let p = l.series[0].points[3];
    assert!((l.annotations[0].anchor.x - p.x).abs() < 0.5);
    assert!((l.references[0].from.x - p.x).abs() < 0.5);
}

// ---------------------------------------------------- horizontal bars

fn langs() -> Chart {
    Chart::new(480, 300)
        .glyph_outliner(Arc::new(vector_font::VectorFont::new()))
        .horizontal(true)
        .categories(["Rust", "Go", "TypeScript", "Zig"])
        .series(Series::bar("2024", [98.0, 120.0, 100.0, -20.0]))
        .series(Series::bar("2025", [110.0, 125.0, 104.0, 41.0]))
}

#[test]
fn horizontal_bars_lay_rows_down_and_values_across() {
    // Chart.js `indexAxis: 'y'`: categories on the left, values along x,
    // bars from zero, negatives to the left.
    let chart = langs();
    let l = chart.layout().unwrap();
    assert!(l.horizontal && chart.is_horizontal());
    let zero = l.y_scale.map(0.0).unwrap();
    let (a, b) = (&l.series[0], &l.series[1]);
    for (k, (r, &v)) in a.bars.iter().zip(&a.values).enumerate() {
        let tip = l.y_scale.map(v).unwrap();
        if v >= 0.0 {
            assert!((r.x0 - zero).abs() < 0.5 && (r.x1 - tip).abs() < 0.5, "{k}: {r:?}");
        } else {
            assert!((r.x1 - zero).abs() < 0.5 && (r.x0 - tip).abs() < 0.5 && a.bar_negative[k]);
        }
        // Grouped: the 2025 bar sits just below the 2024 bar of its row.
        assert!(r.y1 <= b.bars[k].y0 + 1e-3 && b.bars[k].y0 - r.y1 < 4.0);
        // Rows run top to bottom in category order.
        if k > 0 {
            assert!(a.bars[k - 1].y1 < r.y0);
        }
    }
    // Category names right-aligned left of the plot, ticks below it.
    let names: Vec<_> = l
        .labels
        .iter()
        .filter(|t| t.text == "Rust" || t.text == "Zig")
        .collect();
    assert!(
        names
            .iter()
            .all(|t| t.anchor == Anchor::End && t.bounds.x1 <= l.plot.x0)
    );
    assert!(l.labels.iter().any(|t| t.text == "100" && t.bounds.y0 >= l.plot.y1));
    // The peak label sits right of the longest bar.
    let peak = &l.labels[l.data_labels[0]];
    assert_eq!(peak.text, "125");
    assert!(peak.bounds.x0 >= b.bars[1].x1);
    // Gridlines are vertical.
    assert!(l.grid.iter().all(|(p, q)| (p.x - q.x).abs() < 1e-3));
}

#[test]
#[cfg_attr(
    miri,
    ignore = "many layouts, frames or tooltips (2 min under local Miri); too slow under Miri"
)]
fn horizontal_bars_animate_hover_tooltip_and_toggle() {
    let chart = langs();
    let l = chart.layout().unwrap();
    // The entry grows every bar from zero to the right.
    let mut anim = AnimationState::new(
        chart.entry_state().unwrap(),
        chart.state().unwrap(),
        1.0,
        Easing::Linear,
    );
    anim.advance(0.5);
    let mid = chart.layout_with_state(anim.state()).unwrap();
    let full = l.series[1].bars[0].width();
    let half = mid.series[1].bars[0].width();
    assert!((half - full / 2.0).abs() < 1.0, "{half} vs {full}");
    assert!((mid.series[1].bars[0].x0 - l.series[1].bars[0].x0).abs() < 0.5);
    // Hover lightens the bar; the tooltip lists both series of the row.
    let r = l.series[0].bars[1];
    let at = ((r.x0 + r.x1) / 2.0, (r.y0 + r.y1) / 2.0);
    let lit = chart_flat::theme::lighten(Theme::light().series_color(0), 0.08);
    let cmds = fill_cmds(&chart.clone().hover_at(Some(at)));
    let redrawn = cmds.iter().find(|(p, _, _)| *p == Paint::Solid(lit)).unwrap().1;
    assert!((redrawn.x1 - r.x1).abs() < 0.5 && (redrawn.y0 - r.y0).abs() < 0.5);
    let tip = chart.clone().tooltip_at(Some(at)).tooltip().unwrap().unwrap();
    let texts: Vec<&str> = tip.labels.iter().map(|t| t.text.as_str()).collect();
    assert_eq!(texts, ["Go", "2024: 120", "2025: 125"]);
    let nearest = chart
        .clone()
        .tooltip_mode(TooltipMode::Nearest)
        .tooltip_at(Some(at))
        .tooltip()
        .unwrap()
        .unwrap();
    assert_eq!(nearest.labels.len(), 2);
    // A legend click hides a series; its bars narrow out of the rows.
    let legend = &l.legend[0];
    let target = chart
        .hit_target(legend.bounds.x0 + 2.0, legend.bounds.y0 + 2.0)
        .unwrap();
    let hidden = chart.toggled(&target);
    assert!(hidden.layout().unwrap().series[0].bars.is_empty());
    assert!(hidden.transition_from(&chart).is_ok());
    // A reversed value axis grows bars to the left.
    let rev = langs().y_axis(Axis::new().reverse(true));
    let lr = rev.layout().unwrap();
    let zero = lr.y_scale.map(0.0).unwrap();
    assert!((lr.series[0].bars[0].x1 - zero).abs() < 0.5);
}

#[test]
fn horizontal_stacks_keep_signs_apart_and_label_inside() {
    let chart = Chart::new(480, 300)
        .glyph_outliner(Arc::new(vector_font::VectorFont::new()))
        .categories(["Q1", "Q2", "Q3"])
        .stacked(true)
        .bar_label_mode(chart_flat::BarLabelMode::All)
        .series(Series::horizontal_bar("New", [8.0, 10.0, 0.0]))
        .series(Series::horizontal_bar("More", [4.0, 5.0, 3.0]))
        .series(Series::horizontal_bar("Churn", [-3.0, f64::NAN, -2.0]));
    let l = chart.layout().unwrap();
    assert!(l.horizontal);
    let zero = l.y_scale.map(0.0).unwrap();
    for g in &l.series {
        for (r, neg) in g.bars.iter().zip(&g.bar_negative) {
            if *neg {
                assert!(r.x1 <= zero + 0.5);
            } else {
                assert!(r.x0 >= zero - 0.5);
            }
        }
    }
    // Only the outer segment of each positive stack is rounded.
    assert!(!l.series[0].bar_round[0] && l.series[1].bar_round[0]);
    // Inside labels, centered in their segments.
    let eight = l.labels.iter().find(|t| t.text == "8").unwrap();
    let seg = l.series[0].bars[0];
    assert!(eight.bounds.x0 >= seg.x0 && eight.bounds.x1 <= seg.x1);
    assert_eq!(l.y_scale.domain().0, -5.0);
}

// ------------------------------------------- error bars and bands

#[test]
fn error_bars_and_confidence_bands() {
    let bars = Chart::new(360, 240)
        .categories(["a", "b", "c"])
        .series(Series::bar("p50", [4.0, 6.0, 3.0]).error_bars([3.0, 9.0, f64::NAN], [5.0, 5.0, 4.0]));
    let l = bars.layout().unwrap();
    let g = &l.series[0];
    assert_eq!(g.intervals.len(), 3);
    // A reversed pair is swapped; a pair with a NaN end draws nothing.
    let (lo, hi) = g.intervals[1].unwrap();
    assert!((lo.y - l.y_scale.map(5.0).unwrap()).abs() < 0.5 && (hi.y - l.y_scale.map(9.0).unwrap()).abs() < 0.5);
    assert!(g.intervals[2].is_none());
    // Whiskers stand on the bar centers; the domain covers them.
    let r = g.bars[0];
    assert!((g.intervals[0].unwrap().0.x - (r.x0 + r.x1) / 2.0).abs() < 1e-3);
    assert!(l.y_scale.domain().1 >= 9.0);
    // Tooltips print the interval.
    let tip = bars
        .tooltip_at(Some(((r.x0 + r.x1) / 2.0, r.y0 + 2.0)))
        .tooltip()
        .unwrap()
        .unwrap();
    assert_eq!(tip.labels.last().unwrap().text, "p50: 4 (3 \u{2013} 5)");
    // Symmetric margins.
    let sym = Series::line("m", [10.0, 20.0]).error_margins([1.0, -1.0]);
    let (lows, highs) = sym.intervals().unwrap();
    assert_eq!(lows[0], 9.0);
    assert!(highs[1].is_nan(), "a negative margin draws none");
    // A band splits at missing intervals and at the line's gaps, and is
    // filled under the line.
    let band = Chart::new(360, 240).series(
        Series::line("p50", [1.0, 2.0, 3.0, f64::NAN, 5.0, 6.0])
            .confidence_band([0.5, 1.5, 2.5, 0.0, 4.5, 5.5], [1.5, 2.5, 3.5, 0.0, 5.5, 6.5]),
    );
    let l = band.layout().unwrap();
    assert_eq!(l.series[0].interval_style, chart_flat::IntervalStyle::Band);
    assert_eq!(l.series[0].intervals.len(), 5);
    let wash = Theme::light().series_color(0).with_opacity(Theme::light().band_opacity);
    let fills = fill_cmds(&band);
    assert!(fills.iter().any(|(p, _, _)| *p == Paint::Solid(wash)), "no band fill");
    // The entry animation carries the intervals with the drawn values.
    let mut anim = AnimationState::new(band.entry_state().unwrap(), band.state().unwrap(), 1.0, Easing::Linear);
    anim.advance(0.5);
    let mid = band.layout_with_state(anim.state()).unwrap();
    let (p, (a, b)) = (mid.series[0].points[0], mid.series[0].intervals[0].unwrap());
    assert!(a.y > p.y && b.y < p.y, "interval around the moving point");
    // Horizontal bars get horizontal whiskers.
    let h = Chart::new(360, 240)
        .series(Series::horizontal_bar("p50", [4.0]).error_bars([3.0], [6.0]))
        .layout()
        .unwrap();
    let (a, b) = h.series[0].intervals[0].unwrap();
    assert!((a.y - b.y).abs() < 1e-3 && b.x > a.x);
}

// ------------------------------------------------ custom formatter

#[test]
fn custom_formatter_labels_ticks_ends_and_tooltips() {
    use chart_flat::NumberFormat;
    let ms = NumberFormat::Custom(Arc::new(|v: f64| format!("{v:.0} ms")));
    let chart = Chart::new(360, 240)
        .y_axis(Axis::new().format(ms.clone()))
        .series(Series::line("latency", [120.0, 180.0, 150.0]));
    let l = chart.layout().unwrap();
    let ticks = y_tick_texts(&chart);
    assert!(ticks.iter().all(|t| t.ends_with(" ms")), "{ticks:?}");
    assert_eq!(l.labels[l.data_labels[0]].text, "150 ms");
    let p = l.series[0].points[1];
    let tip = chart.clone().tooltip_at(Some((p.x, p.y))).tooltip().unwrap().unwrap();
    assert_eq!(tip.labels.last().unwrap().text, "latency: 180 ms");
    // Equal when they share the closure; Debug never prints it.
    assert_eq!(ms, ms.clone());
    assert_ne!(ms, NumberFormat::Custom(Arc::new(|v: f64| format!("{v}"))));
    assert_eq!(format!("{ms:?}"), "Custom(..)");
    assert_eq!(chart.y_axis_settings().number_format(), ms);
}

// ---------------------------------------------------- ergonomics

#[test]
fn constructors_take_any_values_and_helpers_build_whole_charts() {
    let v = vec![1.0, 2.0, 3.0];
    let from_slice = Series::line("a", v.as_slice());
    let from_ref = Series::line("a", &v);
    let from_array = Series::line("a", [1.0, 2.0, 3.0]);
    let from_iter = Series::line("a", (1..=3).map(f64::from));
    for s in [&from_slice, &from_ref, &from_array, &from_iter] {
        assert_eq!(s.ys(), &[1.0, 2.0, 3.0]);
    }
    assert_eq!(Series::bubble("b", [1.0], [2.0]).sizes(), Some(&[2.0][..]));
    // One-call charts.
    let line = Chart::line_chart(480, 280, ["a", "b"], [("x", [1.0, 2.0]), ("y", [2.0, 1.0])]);
    assert_eq!((line.series_list().len(), line.categories_list().len()), (2, 2));
    assert_eq!(line.series_list()[1].mark(), chart_flat::Mark::Line);
    let bar = Chart::bar_chart(480, 280, ["a"], [("x", vec![1.0])]);
    assert_eq!(bar.series_list()[0].mark(), chart_flat::Mark::Bar);
    assert!(
        Chart::horizontal_bar_chart(480, 280, ["a"], [("x", [1.0])])
            .layout()
            .unwrap()
            .horizontal
    );
    assert!(
        Chart::pie_chart(300, 200, ["a", "b"], [1.0, 2.0])
            .layout()
            .unwrap()
            .pie
            .is_some()
    );
    let donut = Chart::donut_chart(300, 200, ["a"], [1.0]);
    assert!(donut.series_list()[0].inner_radius_ratio() > 0.0);
    assert!(
        Chart::radar_chart(300, 200, ["a", "b", "c"], [("r", [1.0, 2.0, 3.0])])
            .layout()
            .unwrap()
            .radial
            .is_some()
    );
    let scatter = Chart::scatter_chart(300, 200, [("s", vec![(1.0, 2.0), (3.0, 4.0)])]);
    assert_eq!(scatter.series_list()[0].xs(), Some(&[1.0, 3.0][..]));
}

#[test]
fn getters_mirror_every_builder() {
    use chart_flat::{Align, Highlights, LegendPosition, ReferenceLine};
    let chart = Chart::new(320, 200)
        .title("T")
        .subtitle("S")
        .categories(["a"])
        .title_align(Align::Start)
        .legend_position(LegendPosition::Bottom)
        .legend_align(Align::End)
        .theme(Theme::dark())
        .stacked(true)
        .legend(LegendMode::Show)
        .reference_line(ReferenceLine::horizontal(1.0, "r"))
        .highlights(Highlights::ALL)
        .direct_labels(false)
        .horizontal(true)
        .tooltip_at(Some((1.0, 2.0)))
        .hover_at(Some((3.0, 4.0)));
    assert_eq!(chart.dimensions(), (320, 200));
    assert_eq!((chart.title_text(), chart.subtitle_text()), (Some("T"), Some("S")));
    assert_eq!(chart.categories_list(), ["a"]);
    assert_eq!(chart.title_alignment(), Align::Start);
    assert_eq!(chart.legend_position_setting(), LegendPosition::Bottom);
    assert_eq!(chart.legend_alignment(), Align::End);
    assert_eq!(chart.theme_setting(), &Theme::dark());
    assert!(chart.is_stacked() && chart.is_horizontal() && !chart.is_sparkline());
    assert_eq!(chart.legend_mode(), LegendMode::Show);
    assert_eq!(chart.reference_lines().len(), 1);
    assert_eq!(chart.highlights_setting(), Highlights::ALL);
    assert!(!chart.direct_labels_setting());
    assert_eq!(chart.tooltip_position(), Some((1.0, 2.0)));
    assert_eq!(chart.hover_position(), Some((3.0, 4.0)));
    assert!(chart.glyph_outliner_setting().is_none() && chart.cancel_flag_setting().is_none());
    assert!(chart.annotations_list().is_empty());
}

// ------------------------------------------------------ short canvases

/// The vertical boxes of the y tick labels of `l` (left of the plot).
fn y_label_boxes(l: &chart_flat::ChartLayout) -> Vec<Rect> {
    l.labels
        .iter()
        .filter(|t| t.bounds.x1 <= l.plot.x0 + 0.5 && t.rotation == 0.0 && t.bounds.y0 >= l.plot.y0 - 20.0)
        .map(|t| t.bounds)
        .collect()
}

#[test]
#[cfg_attr(
    miri,
    ignore = "many layouts, frames or tooltips (87 s under local Miri); too slow under Miri"
)]
fn short_canvases_thin_y_labels_and_keep_bubbles_small() {
    use chart_flat::layout::{MAX_BUBBLE_SHARE, MIN_Y_LABEL_GAP};
    let font = Arc::new(vector_font::VectorFont::new());
    let bubbles = Chart::new(960, 110)
        .glyph_outliner(font.clone())
        .series(Series::bubble("a", [10.0, 50.0, 30.0, 80.0], [5.0, 40.0, 10.0, 90.0]).with_x([1.0, 2.0, 3.0, 4.0]))
        .series(Series::bubble("b", [60.0, 20.0, 70.0], [20.0, 60.0, 30.0]).with_x([1.5, 2.5, 3.5]));
    let line = Chart::new(960, 110)
        .glyph_outliner(font.clone())
        .series(Series::line("a", [-40.0, 10.0, 230.0, 120.0]));
    let bars = Chart::new(960, 110)
        .glyph_outliner(font.clone())
        .title("Deploys")
        .categories(["a", "b", "c"])
        .series(Series::bar("a", [3.0, 9.0, 5.0]))
        .series(Series::bar("b", [4.0, 2.0, 7.0]));
    // Seven ticks on an 80 px plot: thinned to keep labels apart.
    let many = Chart::new(960, 110)
        .glyph_outliner(font)
        .y_axis(Axis::new().ticks(7))
        .series(Series::line("a", [-50.0, 250.0]));
    for chart in [&bubbles, &line, &bars, &many] {
        let l = chart.layout().unwrap();
        let mut boxes = y_label_boxes(&l);
        boxes.sort_by(|a, b| a.y0.total_cmp(&b.y0));
        for w in boxes.windows(2) {
            assert!(w[1].y0 - w[0].y1 >= MIN_Y_LABEL_GAP - 0.5, "{boxes:?}");
        }
    }
    // Bubbles shrink with the plot and do not blow the domain up.
    let l = bubbles.layout().unwrap();
    let side = l.plot.height().min(l.plot.width());
    let r_max = l
        .series
        .iter()
        .flat_map(|g| g.radii.iter().copied())
        .fold(0.0, f32::max);
    assert!(r_max <= side * MAX_BUBBLE_SHARE + 1e-3, "{r_max} on {side}");
    let (lo, hi) = l.y_scale.domain();
    assert!(hi - lo <= 3.0 * 70.0, "{lo}..{hi}");
    // A coarse step no longer doubles a short line's domain.
    let (lo, hi) = line.layout().unwrap().y_scale.domain();
    assert!(hi - lo <= 1.5 * 270.0 && lo <= -40.0 && hi >= 230.0, "{lo}..{hi}");
    // A full-size bubble chart keeps the theme's radius.
    let big = Chart::new(720, 480)
        .series(Series::bubble("a", [1.0, 2.0], [1.0, 100.0]))
        .layout()
        .unwrap();
    let r = big.series[0].radii.iter().copied().fold(0.0, f32::max);
    assert_eq!(r, Theme::light().bubble_max_radius);
}
