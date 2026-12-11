//! Hostile data: NaN, infinities, empty series, mismatched lengths and
//! extreme magnitudes never panic and never reach the scene as
//! non-finite coordinates.

use chart_flat::data::sanitize;
use chart_flat::scale::{Scale, ScaleKind};
use chart_flat::svg_flat::{PathSegment, SceneCommand};
use chart_flat::{Axis, Chart, ChartLimits, ChartState, Series};

/// Every coordinate of every path in the chart's scene is finite.
fn assert_finite_scene(chart: &Chart) {
    let scene = chart.to_scene().expect("scene");
    for cmd in scene.commands() {
        let path = match cmd {
            SceneCommand::Fill(f) => &f.path,
            SceneCommand::Stroke(s) => &s.path,
            _ => continue,
        };
        for seg in path.segments() {
            let pts: Vec<_> = match *seg {
                PathSegment::MoveTo(a) | PathSegment::LineTo(a) => vec![a],
                PathSegment::QuadTo(a, b) => vec![a, b],
                PathSegment::CubicTo(a, b, c) => vec![a, b, c],
                PathSegment::Close => vec![],
            };
            assert!(pts.iter().all(|p| p.is_finite()), "non-finite point in {seg:?}");
        }
    }
    // Rasterizing every hostile chart takes too long in Miri; the scene
    // checks above still run there, and tests/api.rs covers the raster.
    if !cfg!(miri) {
        let png = chart.to_png().expect("png");
        assert!(!png.is_empty());
    }
}

#[test]
fn nan_and_infinity_are_dropped() {
    let s = Series::line("a", vec![f64::NAN, 1.0, f64::INFINITY, 2.0, f64::NEG_INFINITY]);
    let c = sanitize(&s, &ChartLimits::default());
    assert_eq!(c.points.iter().map(|p| p.index).collect::<Vec<_>>(), vec![1, 3]);
    assert_eq!(c.report.non_finite, 3);
    assert_finite_scene(&Chart::new(200, 120).series(s));
}

#[test]
fn non_finite_x_values_are_dropped() {
    let s = Series::scatter("a", vec![1.0, 2.0, 3.0]).with_x(vec![0.0, f64::NAN, 2.0]);
    let c = sanitize(&s, &ChartLimits::default());
    assert_eq!(c.points.len(), 2);
    assert_finite_scene(&Chart::new(200, 120).series(s));
}

#[test]
fn empty_and_all_nan_series_draw_axes_only() {
    for s in [
        Series::line("empty", Vec::<f64>::new()),
        Series::bar("nan", vec![f64::NAN; 10]),
        Series::area("inf", vec![f64::INFINITY; 3]),
    ] {
        let chart = Chart::new(160, 100).series(s);
        let layout = chart.layout().expect("layout");
        assert!(layout.series.iter().all(|g| g.points.is_empty() && g.bars.is_empty()));
        assert_finite_scene(&chart);
    }
    assert_finite_scene(&Chart::new(160, 100));
}

#[test]
fn mismatched_lengths_truncate() {
    let s = Series::line("a", vec![1.0, 2.0]).with_x(vec![0.0, 1.0, 2.0, 3.0]);
    let c = sanitize(&s, &ChartLimits::default());
    assert_eq!((c.points.len(), c.report.length_mismatch), (2, 2));
    assert_finite_scene(&Chart::new(160, 100).series(s));
}

#[test]
fn extreme_magnitudes() {
    let cases = [
        vec![f64::MAX, -f64::MAX, 0.0],
        vec![1e300, 1e300, 1e300],
        vec![f64::MIN_POSITIVE, 0.0, -f64::MIN_POSITIVE],
        vec![1e15, 1e15 + 1.0],
        vec![5.0; 4],
    ];
    for ys in cases {
        assert_finite_scene(&Chart::new(240, 160).series(Series::line("l", ys.clone())));
        assert_finite_scene(&Chart::new(240, 160).series(Series::bar("b", ys.clone())));
        let log = Chart::new(240, 160)
            .y_axis(Axis::new().kind(ScaleKind::Log))
            .series(Series::scatter("s", ys));
        assert_finite_scene(&log);
    }
}

#[test]
fn hostile_axis_bounds_and_state() {
    let chart = Chart::new(200, 120)
        .x_axis(Axis::new().min(f64::NAN).max(f64::NEG_INFINITY))
        .y_axis(Axis::new().min(10.0).max(-10.0))
        .series(Series::line("a", vec![1.0, 2.0, 3.0]));
    assert_finite_scene(&chart);
    let state = ChartState {
        values: vec![vec![f64::NAN, f64::INFINITY, 1e308]],
        opacity: vec![f32::NAN],
        ..ChartState::default()
    };
    let mut scene = chart.to_scene().unwrap();
    chart.render_state_into(&state, &mut scene).unwrap();
}

#[test]
fn degenerate_canvas_sizes() {
    assert!(Chart::new(0, 100).to_png().is_err());
    assert!(Chart::new(u32::MAX, u32::MAX).layout().is_err());
    assert_finite_scene(&Chart::new(1, 1).title("tiny").series(Series::bar("b", vec![1.0, 2.0])));
}

#[test]
#[cfg_attr(miri, ignore = "a million points and a full raster; too slow under Miri")]
fn many_points_are_downsampled_quickly() {
    let n = 1_000_000;
    let ys: Vec<f64> = (0..n).map(|i| ((i as f64) * 0.001).sin() * 100.0).collect();
    let start = std::time::Instant::now();
    let chart = Chart::new(800, 400).series(Series::area("big", ys));
    let layout = chart.layout().unwrap();
    assert!(layout.series[0].points.len() <= ChartLimits::default().max_render_points);
    assert_eq!(layout.reports[0].downsampled_from, Some(n));
    chart.to_png().unwrap();
    // Generous: CI runners are slow; locally this takes milliseconds.
    assert!(start.elapsed().as_secs() < 30);
}

#[test]
fn input_cap_is_enforced() {
    let limits = ChartLimits::default().max_points_per_series(10).max_categories(5);
    let c = sanitize(&Series::line("a", vec![1.0; 100]), &limits);
    assert_eq!((c.points.len(), c.report.over_limit), (10, 90));
    let b = sanitize(&Series::bar("b", vec![1.0; 100]), &limits);
    assert_eq!(b.points.len(), 5);
}

#[test]
fn scale_repairs_domains() {
    let s = Scale::new(ScaleKind::Linear, (3.0, 3.0), (0.0, 10.0));
    let (lo, hi) = s.domain();
    assert!(lo < 3.0 && hi > 3.0);
    let s = Scale::new(ScaleKind::Linear, (-f64::MAX, f64::MAX), (0.0, 10.0));
    assert!(s.map(0.0).unwrap().is_finite());
    assert!(s.map(f64::MAX).unwrap().is_finite());
}

#[test]
fn hostile_labels() {
    let chart = Chart::new(300, 200)
        .title("<script>&\u{0}\u{FFFF}")
        .categories(["a".repeat(10_000), "</text>".to_owned()])
        .series(Series::bar("\"quote\"", vec![1.0, 2.0]))
        .series(Series::bar("b", vec![2.0, 1.0]));
    let layout = chart.layout().unwrap();
    assert!(layout.labels.iter().all(|l| l.text.chars().count() <= 201));
    assert!(chart.to_svg().is_ok());
}

#[test]
#[cfg_attr(miri, ignore = "many hostile pies (56 min under local Miri); too slow under Miri")]
fn hostile_pies() {
    for values in [
        vec![],
        vec![f64::NAN, -1.0, 0.0],
        vec![f64::MAX, f64::MAX, f64::MAX],
        vec![1.0],
        vec![1e-300, 1.0],
        vec![1.0; 10_000],
    ] {
        let chart = Chart::new(240, 200).series(Series::pie("p", values.clone()));
        assert_finite_scene(&chart);
        let donut = Chart::new(240, 200).series(
            Series::donut("d", values)
                .pad_angle(f32::NAN)
                .corner_radius(f32::INFINITY),
        );
        assert_finite_scene(&donut);
    }
    // Hostile radii and a state with non-finite and huge values.
    let chart = Chart::new(200, 200).series(
        Series::pie("p", vec![1.0, 2.0, 3.0])
            .inner_radius(f32::NAN)
            .pad_angle(1e9)
            .corner_radius(-5.0),
    );
    assert_finite_scene(&chart);
    let state = ChartState {
        values: vec![vec![f64::NAN, f64::INFINITY, 1e308]],
        opacity: vec![0.5],
        ..ChartState::default()
    };
    let mut scene = chart.to_scene().unwrap();
    chart.render_state_into(&state, &mut scene).unwrap();
    // The cap on slices is the category cap.
    let limits = ChartLimits::default().max_categories(4);
    assert_eq!(sanitize(&Series::pie("p", vec![1.0; 100]), &limits).points.len(), 4);
}

#[test]
fn hostile_bubbles_and_sparklines() {
    let chart = Chart::new(240, 160).series(Series::bubble(
        "b",
        vec![1.0, 2.0, f64::MAX, 4.0],
        vec![f64::MAX, f64::INFINITY, 1.0, -0.0],
    ));
    assert_finite_scene(&chart);
    for s in [
        Series::line("l", vec![f64::NAN; 5]),
        Series::area("a", vec![1.0]),
        Series::bar("b", vec![-f64::MAX, f64::MAX]),
        Series::line("g", vec![1.0, f64::NAN, 2.0, f64::NAN, 3.0]),
    ] {
        assert_finite_scene(
            &Chart::sparkline(40, 12)
                .highlights(chart_flat::Highlights::ALL)
                .series(s.clone()),
        );
        assert_finite_scene(&Chart::sparkline(1, 1).series(s));
    }
}
