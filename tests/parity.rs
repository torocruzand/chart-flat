//! Chart.js behavioral parity: each chart type on the datasets where
//! Chart.js has a well-known convention, with the expected behavior derived
//! from that convention (and from chart-flat's stricter safety rules where
//! they differ, which each test says).

use std::f32::consts::{FRAC_PI_2, TAU};

use chart_flat::layout::Anchor;
use chart_flat::svg_flat::{FillRule, SceneCommand, VectorScene};
use chart_flat::{Axis, Chart, LegendMode, ScaleKind, Series};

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
    let t = chart_flat::Theme::light();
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
    // Auto domains are widened so the largest bubble and its ring fit.
    let chart = Chart::new(360, 240).series(
        Series::bubble("b", vec![0.0, 100.0, 0.0, 100.0], vec![10.0, 10.0, 10.0, 10.0])
            .with_x(vec![0.0, 0.0, 100.0, 100.0]),
    );
    let l = chart.layout().unwrap();
    let ring = l.theme.marker_ring;
    for (p, r) in l.series[0].points.iter().zip(&l.series[0].radii) {
        let r = r + ring;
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
fn empty_datasets_draw_axes_only() {
    for chart in [
        Chart::new(300, 200),
        Chart::new(300, 200).series(Series::line("a", vec![])),
        Chart::new(300, 200).series(Series::bar("a", vec![f64::NAN])),
        Chart::sparkline(100, 20).series(Series::area("a", vec![])),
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
