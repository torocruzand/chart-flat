//! Destructive tests: every public builder and render method attacked with
//! hostile numbers, canvases, sizes, strings and timings. Every case must
//! return `Ok` or a clean `Err`, never panic or hang, and every scene it
//! produces must hold finite coordinates inside the coordinate limit.
//!
//! Inputs are sized to finish in well under a second each in the test
//! profile; the work they would cause is bounded by `ChartLimits`.

use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use chart_flat::svg_flat::{Color, PathSegment, Pixmap, Rasterizer, SceneCommand, VectorScene};
use chart_flat::{
    AnimationState, Annotation, Axis, Chart, ChartError, ChartLimits, ChartState, Easing, Highlights, LegendMode,
    ScaleKind, Series, Theme,
};

/// The coordinate limit of the scales (`num::MAX_COORD`).
const MAX_COORD: f32 = 1.0e6;

/// Hostile scalars.
const HOSTILE: [f64; 10] = [
    f64::NAN,
    f64::INFINITY,
    f64::NEG_INFINITY,
    f64::MIN,
    f64::MAX,
    f64::MIN_POSITIVE,
    5e-324,
    -5e-324,
    -0.0,
    1e-308,
];

/// Every coordinate of every command in `scene` is finite and within the
/// coordinate limit.
fn assert_sane(scene: &VectorScene) {
    let ok = |x: f32| x.is_finite() && x.abs() <= MAX_COORD * 1.01;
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
            for p in pts {
                assert!(ok(p.x) && ok(p.y), "bad coordinate {p:?}");
            }
        }
    }
}

/// Runs every output of `chart`: `Ok` or a clean error, sane scenes.
fn attack(chart: &Chart) {
    let layout = chart.layout();
    if let Ok(l) = &layout {
        for g in &l.series {
            assert!(g.points.iter().all(|p| p.x.is_finite() && p.y.is_finite()));
            assert!(g.radii.iter().all(|r| r.is_finite() && *r >= 0.0));
            assert!(
                g.bars
                    .iter()
                    .all(|r| r.x0.is_finite() && r.y1.is_finite() && r.x0 <= r.x1 && r.y0 <= r.y1)
            );
        }
        assert!(l.labels.iter().all(|t| t.x.is_finite() && t.y.is_finite()));
        let _ = l.hit_test(f32::NAN, f32::INFINITY);
        let _ = l.hit_test(l.plot.x0, l.plot.y0);
    }
    match chart.to_scene() {
        Ok(scene) => assert_sane(&scene),
        Err(e) => assert!(layout.is_err() || matches!(e, ChartError::Render(_) | ChartError::LimitExceeded { .. })),
    }
    let _ = chart.to_svg();
    if let (Ok(state), Ok(entry)) = (chart.state(), chart.entry_state()) {
        let mut anim = AnimationState::new(entry, state, 0.2, Easing::SPRING);
        let mut scene = VectorScene::default();
        for dt in [-1.0, f32::NAN, 0.05, 1e9] {
            anim.advance(dt);
            if chart.render_state_into(anim.state(), &mut scene).is_ok() {
                assert_sane(&scene);
            }
        }
        let _ = chart.transition_from(chart);
    }
    for (x, y) in [
        (f32::NAN, 0.0),
        (0.0, f32::INFINITY),
        (f32::MAX, f32::MIN),
        (-1e30, 1e30),
    ] {
        assert!(chart.hit_test(x, y).is_none());
    }
}

/// A chart of `series` on a 240 × 160 canvas.
fn chart_of(series: Series) -> Chart {
    Chart::new(240, 160).series(series)
}

#[test]
fn hostile_values_in_every_mark() {
    let vals: Vec<f64> = HOSTILE.to_vec();
    let builders: [fn(Vec<f64>) -> Series; 6] = [
        |v| Series::line("l", v),
        |v| Series::area("a", v),
        |v| Series::bar("b", v),
        |v| Series::scatter("s", v),
        |v| Series::pie("p", v),
        |v| Series::donut("d", v),
    ];
    for b in builders {
        attack(&chart_of(b(vals.clone())));
        attack(&chart_of(
            b(vals.clone()).with_x(vals.iter().rev().copied().collect::<Vec<_>>()),
        ));
        attack(
            &Chart::sparkline(80, 20)
                .highlights(Highlights::ALL)
                .series(b(vals.clone())),
        );
        attack(&chart_of(b(vals.clone())).stacked(true));
    }
    attack(&chart_of(Series::bubble("b", vals.clone(), vals)));
    // Every hostile value next to ordinary ones, one at a time.
    for &h in &HOSTILE {
        for ys in [vec![h, 1.0, 2.0], vec![1.0, h, 2.0], vec![1.0, 2.0, h], vec![h; 3]] {
            attack(&chart_of(Series::line("l", ys.clone())).series(Series::bar("b", ys.clone())));
            attack(&chart_of(Series::bubble("b", ys.clone(), vec![h, 1.0, 2.0])));
            attack(&chart_of(Series::scatter("s", ys).with_x(vec![h, 0.0, 1.0])));
        }
    }
}

#[test]
fn hostile_axes_and_scales() {
    let kinds = [
        ScaleKind::Linear,
        ScaleKind::Log,
        ScaleKind::Time,
        ScaleKind::Categorical,
    ];
    for kind in kinds {
        for &(lo, hi) in &[
            (f64::NAN, f64::NAN),
            (f64::MAX, f64::MIN),
            (10.0, -10.0),
            (0.0, 0.0),
            (-5.0, 0.0),
            (5e-324, 1e-323),
            (f64::NEG_INFINITY, 1.0),
        ] {
            for ticks in [0, 1, 2, usize::MAX] {
                let axis = Axis::new().kind(kind).min(lo).max(hi).ticks(ticks).title("t");
                let chart = Chart::new(240, 160)
                    .x_axis(axis.clone())
                    .y_axis(axis)
                    .series(Series::line("l", vec![-3.0, 0.0, 5.0]))
                    .series(Series::bar("b", vec![1.0, -1.0]));
                attack(&chart);
            }
        }
    }
}

#[test]
fn canvas_sizes() {
    for (w, h) in [(0, 0), (0, 100), (100, 0)] {
        let c = Chart::new(w, h).series(Series::line("l", vec![1.0, 2.0]));
        assert!(matches!(c.layout(), Err(ChartError::InvalidSize { .. })));
        assert!(matches!(c.to_png(), Err(ChartError::InvalidSize { .. })));
        attack(&c);
    }
    // 100 000 × 100 000 is past the pixel cap: a clean error, no
    // allocation.
    let huge = Chart::new(100_000, 100_000).series(Series::line("l", vec![1.0, 2.0]));
    assert_eq!(
        huge.layout().err(),
        Some(ChartError::InvalidSize {
            width: 100_000,
            height: 100_000
        })
    );
    assert!(huge.to_png().is_err() && huge.to_svg().is_err());
    // A host can lower the cap.
    let capped = Chart::new(1000, 1000)
        .limits(ChartLimits::default().max_canvas_pixels(500 * 500))
        .series(Series::line("l", vec![1.0, 2.0]));
    assert!(matches!(capped.layout(), Err(ChartError::InvalidSize { .. })));
    for (w, h) in [(1, 1), (1, 400), (400, 1), (120, 80), (3, 3)] {
        for s in [
            Series::line("l", vec![1.0, 5.0, 2.0]),
            Series::bar("b", vec![1.0, -5.0, 2.0]),
            Series::bubble("u", vec![1.0, 2.0], vec![3.0, 4.0]),
            Series::donut("d", vec![1.0, 2.0]).center_text("12", "x"),
        ] {
            let c = Chart::new(w, h).title("A long title").series(s);
            attack(&c);
            let l = c.layout().unwrap();
            assert!(l.plot.x1 > l.plot.x0 && l.plot.y1 > l.plot.y0, "{w}x{h}");
        }
    }
}

#[test]
fn a_million_points_per_mark() {
    let n = 1_000_000;
    let ys: Vec<f64> = (0..n).map(|i| f64::from(i % 1000) - 500.0).collect();
    let start = std::time::Instant::now();
    for s in [
        Series::line("l", ys.clone()),
        Series::scatter("s", ys.clone()),
        Series::bubble("u", ys.clone(), ys.iter().map(|v| v.abs()).collect::<Vec<_>>()),
        Series::bar("b", ys.clone()),
        Series::pie("p", ys.clone()),
    ] {
        let c = Chart::new(400, 240).series(s);
        let l = c.layout().unwrap();
        let limits = ChartLimits::default();
        assert!(l.series.iter().all(|g| g.points.len() <= limits.max_render_points));
        assert!(l.series.iter().all(|g| g.bars.len() <= limits.max_categories));
        assert!(l.pie.as_ref().is_none_or(|p| p.slices.len() <= limits.max_categories));
        assert_sane(&c.to_scene().unwrap());
        // A frame redraws from the cached sanitized data.
        let mut scene = VectorScene::default();
        c.render_state_into(&c.entry_state().unwrap(), &mut scene).unwrap();
    }
    // Generous for slow CI runners; locally this takes well under a second.
    assert!(start.elapsed().as_secs() < 60);
}

#[test]
fn huge_labels() {
    let long = "W".repeat(50_000);
    let chart = Chart::new(300, 200)
        .title(long.clone())
        .categories(vec![long.clone(); 3])
        .x_axis(Axis::new().title(long.clone()))
        .y_axis(Axis::new().title(long.clone()))
        .legend(LegendMode::Show)
        .series(Series::bar(long.clone(), vec![1.0, 2.0, 3.0]))
        .series(Series::line(long.clone(), vec![3.0, 2.0, 1.0]))
        .annotation(Annotation::new(1.0, 2.0, long.clone()));
    attack(&chart);
    let max = ChartLimits::default().max_label_chars;
    let l = chart.layout().unwrap();
    assert!(l.labels.iter().all(|t| t.text.chars().count() <= max + 1));
    let pie = Chart::new(300, 200)
        .categories(vec![long.clone(); 3])
        .series(Series::donut(long.clone(), vec![1.0, 2.0, 3.0]).center_text(long.clone(), long));
    attack(&pie);
}

#[test]
fn mismatched_lengths() {
    let a: Vec<f64> = (0..100).map(f64::from).collect();
    for s in [
        Series::line("l", a.clone()).with_x(vec![1.0, 2.0]),
        Series::scatter("s", vec![1.0]).with_x(a.clone()),
        Series::bubble("b", a.clone(), vec![1.0, 2.0, 3.0]).with_x(vec![0.0; 50]),
        Series::bar("b", a.clone()).with_x(vec![]),
        Series::pie("p", a).with_x(vec![f64::NAN; 3]),
    ] {
        attack(&chart_of(s));
    }
    // States of the wrong shape draw the data.
    let chart = chart_of(Series::line("l", vec![1.0, 2.0, 3.0]));
    let wrong = ChartState {
        values: vec![vec![9.0; 7], vec![1.0]],
        xs: vec![vec![1.0]],
        marker_scale: vec![vec![0.0; 9]],
        opacity: vec![0.5; 4],
        reveal: 0.5,
    };
    let l = chart.layout_with_state(&wrong).unwrap();
    assert_eq!(l.series[0].values.first(), Some(&1.0));
}

#[test]
fn hostile_limits() {
    let zero = ChartLimits::default()
        .max_series(0)
        .max_points_per_series(0)
        .max_render_points(0)
        .max_categories(0)
        .max_ticks(0)
        .max_label_chars(0)
        .max_annotations(0)
        .max_scene_commands(0)
        .max_svg_bytes(0)
        .max_canvas_pixels(0);
    let c = Chart::new(200, 100).limits(zero).series(Series::line("l", vec![1.0]));
    assert!(c.layout().is_err());
    attack(&c);
    let c = Chart::new(200, 100)
        .limits(
            ChartLimits::default()
                .max_render_points(0)
                .max_ticks(0)
                .max_categories(0),
        )
        .categories(["a", "b"])
        .series(Series::line("l", vec![1.0, 2.0, 3.0, 4.0]))
        .series(Series::bar("b", vec![1.0, 2.0]));
    attack(&c);
    let c = Chart::new(200, 100)
        .limits(ChartLimits::default().max_scene_commands(3))
        .series(Series::line("l", vec![1.0, 2.0]));
    assert!(matches!(c.to_scene(), Err(ChartError::Render(_))));
    let c = Chart::new(200, 100)
        .limits(ChartLimits::default().max_svg_bytes(64))
        .series(Series::line("l", vec![1.0, 2.0]));
    assert!(matches!(c.to_svg(), Err(ChartError::LimitExceeded { .. })));
    let big = ChartLimits::default()
        .max_series(usize::MAX)
        .max_points_per_series(usize::MAX)
        .max_render_points(usize::MAX)
        .max_categories(usize::MAX)
        .max_ticks(usize::MAX)
        .max_label_chars(usize::MAX)
        .max_canvas_pixels(u64::MAX);
    attack(
        &Chart::new(200, 100)
            .limits(big)
            .stacked(true)
            .series(Series::bar("b", vec![1.0, 2.0])),
    );
    let too_many = (0..65).fold(Chart::new(200, 100), |c, i| {
        c.series(Series::line(format!("s{i}"), vec![1.0]))
    });
    assert!(matches!(
        too_many.layout(),
        Err(ChartError::LimitExceeded { what: "series", .. })
    ));
    assert!(too_many.state().is_err() && too_many.entry_state().is_err());
}

#[test]
fn hostile_series_options_and_theme() {
    for r in [f32::NAN, f32::INFINITY, -1.0, 0.0, 0.99, 1.0, f32::MAX] {
        for pad in [f32::NAN, -10.0, 0.0, 359.0, f32::INFINITY] {
            let s = Series::pie("p", vec![1.0, 2.0, 3.0])
                .inner_radius(r)
                .pad_angle(pad)
                .corner_radius(pad);
            attack(&chart_of(s));
        }
    }
    let mut theme = Theme::dark();
    theme.palette.clear();
    theme.padding = f32::NAN;
    theme.line_width = f32::INFINITY;
    theme.bubble_max_radius = -5.0;
    theme.marker_ring = f32::MAX;
    theme.font_family = "\u{0}".repeat(10_000);
    theme.background = Color::TRANSPARENT;
    attack(
        &chart_of(Series::bubble("b", vec![1.0, 2.0], vec![1.0, 2.0]))
            .theme(theme.clone())
            .series(Series::line("l", vec![1.0, 2.0])),
    );
    attack(&chart_of(Series::donut("d", vec![1.0, 2.0])).theme(theme));
    let annotations = (0..10).fold(chart_of(Series::line("l", vec![1.0, 2.0])), |c, i| {
        let v = HOSTILE[i];
        c.annotation(Annotation::new(v, -v, "a"))
    });
    attack(&annotations);
}

#[test]
fn cancellation_is_clean() {
    let flag = Arc::new(AtomicBool::new(true));
    let c = chart_of(Series::line("l", vec![1.0; 100])).cancel_flag(flag);
    assert_eq!(c.layout().err(), Some(ChartError::Cancelled));
    assert_eq!(c.state().err(), Some(ChartError::Cancelled));
    attack(&c);
    let mut scene = VectorScene::default();
    let mut target = Pixmap::empty();
    assert!(
        c.render_pixmap_into(&mut scene, &mut Rasterizer::new(), &mut target)
            .is_err()
    );
}

#[test]
fn hostile_animation_timing() {
    let chart = Chart::new(240, 160)
        .series(Series::area("a", vec![1.0, 3.0, 2.0]))
        .series(Series::bubble("b", vec![1.0, 2.0], vec![5.0, 1.0]));
    let to = chart.state().unwrap();
    for duration in [f32::NAN, -1.0, 0.0, 1e-30, 1e30, f32::INFINITY] {
        for easing in [
            Easing::Linear,
            Easing::QuartOut,
            Easing::SPRING,
            Easing::Spring {
                frequency: f32::NAN,
                damping: -1.0,
            },
        ] {
            let mut a = AnimationState::new(chart.entry_state().unwrap(), to.clone(), duration, easing);
            for dt in [-1.0, f32::NAN, f32::INFINITY, 1e9, 1e-40, f32::MIN_POSITIVE] {
                a.advance(dt);
                assert!((0.0..=1.0).contains(&a.progress()));
                let mut scene = VectorScene::default();
                chart.render_state_into(a.state(), &mut scene).unwrap();
                assert_sane(&scene);
            }
            a.retarget(chart.entry_state().unwrap());
            assert!(a.state().values.iter().flatten().all(|v| v.is_finite()));
        }
    }
}
