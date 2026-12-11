//! Destructive tests: every public builder and render method attacked with
//! hostile numbers, canvases, sizes, strings and timings. Every case must
//! return `Ok` or a clean `Err`, never panic or hang, and every scene it
//! produces must hold finite coordinates inside the coordinate limit.
//!
//! Inputs are sized to finish in well under a second each in the test
//! profile; the work they would cause is bounded by `ChartLimits`.

#[path = "support/vector_font.rs"]
mod vector_font;

use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use chart_flat::svg_flat::{Color, PathSegment, Pixmap, Point, Rasterizer, Rect, SceneCommand, VectorScene};
use chart_flat::{
    AnimationState, Annotation, Axis, Chart, ChartError, ChartLimits, ChartState, Easing, Highlights, HitTarget,
    LegendMode, ScaleKind, Series, Theme, TooltipMode,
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
        assert!(chart.hit_target(x, y).is_none());
        assert!(matches!(
            chart.clone().tooltip_at(Some((x, y))).tooltip(),
            Ok(None) | Err(_)
        ));
    }
    if let Ok(l) = &layout {
        // Legend boxes, plot corners and every mark: hit targets and
        // tooltips, the card always inside the canvas.
        let mut probes: Vec<(f32, f32)> = l
            .legend
            .iter()
            .map(|e| ((e.bounds.x0 + e.bounds.x1) / 2.0, (e.bounds.y0 + e.bounds.y1) / 2.0))
            .collect();
        let p = l.plot;
        probes.extend([(p.x0, p.y0), (p.x1, p.y0), (p.x0, p.y1), (p.x1, p.y1)]);
        probes.extend(
            l.series
                .iter()
                .flat_map(|g| g.points.iter().take(8).map(|q| (q.x, q.y))),
        );
        for (x, y) in probes {
            let _ = chart.hit_target(x, y);
            assert_card_inside(chart, x, y);
        }
        // Toggling the first legend entry, animated both ways.
        if let Some(e) = l.legend.first() {
            let target = HitTarget::LegendItem {
                series_index: e.series,
                slice: e.slice,
            };
            let toggled = chart.toggled(&target);
            for (a, b) in [(chart, &toggled), (&toggled, chart)] {
                if let (Ok(from), Ok(to)) = (b.transition_from(a), b.state()) {
                    let mut anim = AnimationState::new(from, to, 0.2, Easing::SPRING);
                    let mut scene = VectorScene::default();
                    for dt in [0.0, 0.05, 0.1, 1.0] {
                        anim.advance(dt);
                        if b.render_state_into(anim.state(), &mut scene).is_ok() {
                            assert_sane(&scene);
                        }
                    }
                }
            }
        }
    }
}

/// With the pointer at `(x, y)`, `chart`'s tooltip is absent or lies
/// inside the canvas, in the layout and in the scene.
fn assert_card_inside(chart: &Chart, x: f32, y: f32) {
    let hovered = chart.clone().pointer_at(Some((x, y)));
    let Ok(Some(tip)) = hovered.tooltip() else { return };
    let l = hovered.layout().unwrap();
    let (w, h) = (l.width as f32, l.height as f32);
    let c = tip.card;
    assert!(
        c.x0 >= 0.0 && c.y0 >= 0.0 && c.x1 <= w && c.y1 <= h,
        "card {c:?} on {w}x{h}"
    );
    assert!(
        tip.labels
            .iter()
            .all(|t| t.bounds.x1 <= c.x1 + 0.5 && t.bounds.x0 >= c.x0 - 0.5)
    );
    if let Ok(scene) = hovered.to_scene() {
        assert_sane(&scene);
    }
}

/// A chart of `series` on a 240 × 160 canvas.
fn chart_of(series: Series) -> Chart {
    Chart::new(240, 160).series(series)
}

#[test]
#[cfg_attr(miri, ignore = "hundreds of layouts and frames; too slow under Miri")]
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
#[cfg_attr(miri, ignore = "hundreds of layouts and frames; too slow under Miri")]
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
#[cfg_attr(miri, ignore = "hundreds of layouts and frames; too slow under Miri")]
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
#[cfg_attr(miri, ignore = "hundreds of layouts and frames; too slow under Miri")]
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
#[cfg_attr(
    miri,
    ignore = "many hostile layouts and renders (3 min under local Miri); too slow under Miri"
)]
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
#[cfg_attr(
    miri,
    ignore = "many hostile layouts and renders (98 s under local Miri); too slow under Miri"
)]
fn mismatched_lengths() {
    let a: Vec<f64> = (0..100).map(f64::from).collect();
    for s in [
        Series::line("l", a.clone()).with_x(vec![1.0, 2.0]),
        Series::scatter("s", vec![1.0]).with_x(a.clone()),
        Series::bubble("b", a.clone(), vec![1.0, 2.0, 3.0]).with_x(vec![0.0; 50]),
        Series::bar("b", a.clone()).with_x(Vec::<f64>::new()),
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
        visibility: vec![f32::NAN, f32::INFINITY, -f32::INFINITY, 7.0, 0.5],
        y_domain: Some((f64::MAX, f64::MIN)),
        x_domain: Some((1.0, 1.0)),
        y2_domain: Some((f64::NAN, -1.0)),
        plot: Some(Rect {
            x0: -10.0,
            y0: 5.0,
            x1: 1e9,
            y1: 4.0,
        }),
        hover: vec![
            chart_flat::Hover {
                series: 99,
                index: usize::MAX,
                amount: f32::NAN,
            },
            chart_flat::Hover {
                series: 0,
                index: 0,
                amount: f32::INFINITY,
            },
            chart_flat::Hover {
                series: 1,
                index: 0,
                amount: -3.0,
            },
        ],
    };
    let l = chart.layout_with_state(&wrong).unwrap();
    assert_eq!(l.series[0].values.first(), Some(&1.0));
}

#[test]
#[cfg_attr(miri, ignore = "hundreds of layouts and frames; too slow under Miri")]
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
#[cfg_attr(miri, ignore = "hundreds of layouts and frames; too slow under Miri")]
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
#[cfg_attr(miri, ignore = "hundreds of layouts and frames; too slow under Miri")]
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

#[test]
#[cfg_attr(miri, ignore = "hundreds of layouts and frames; too slow under Miri")]
fn hostile_arcs() {
    let angles = [
        f64::NAN,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::MAX,
        f64::MIN,
        5e-324,
        0.0,
        -0.0,
        1e-9,
        90.0,
        180.0,
        270.0,
        -180.0,
        -270.0,
        359.999,
        360.0,
        -360.0,
        720.0,
    ];
    for &rot in &angles {
        for &circ in &angles {
            for s in [
                Series::pie("p", vec![1.0, 2.0, 3.0]),
                Series::donut("d", vec![5.0, 1e-300, f64::MAX]).center_text("99", "x"),
            ] {
                let s = s.rotation_deg(rot).circumference_deg(circ);
                assert!((-360.0..=360.0).contains(&s.rotation_degrees()));
                assert!((-360.0..=360.0).contains(&s.circumference_degrees()));
                let c = Chart::new(200, 150).categories(["a", "b", "c"]).series(s);
                attack(&c);
                let l = c.layout().unwrap();
                let pie = l.pie.as_ref().unwrap();
                assert!(pie.outer.is_finite() && pie.outer > 0.0 && pie.center.x.is_finite());
                assert!(
                    pie.slices
                        .iter()
                        .all(|s| s.start <= s.end && s.end - s.start <= std::f32::consts::TAU + 1e-3)
                );
            }
        }
    }
}

#[test]
#[cfg_attr(miri, ignore = "hundreds of layouts and frames; too slow under Miri")]
fn hostile_hidden_sets() {
    let chart = Chart::new(240, 160)
        .categories(["a", "b"])
        .series(Series::bar("a", vec![1.0, -2.0]))
        .series(Series::line("b", vec![f64::NAN, 3.0]))
        .series(Series::bubble("c", vec![1.0], vec![f64::MAX]));
    // A million indices, most out of range, many duplicated: the set read
    // is bounded by `max_series`.
    let many: Vec<usize> = (0..1_000_000).map(|i| i % 97).chain([usize::MAX]).collect();
    let hidden = chart.clone().hidden_series(&many);
    assert!(hidden.hidden_series_list().len() <= ChartLimits::default().max_series);
    attack(&hidden);
    for set in [&[][..], &[0], &[1, 2], &[0, 1, 2], &[usize::MAX, 0, 0, 0]] {
        let c = chart.clone().hidden_series(set);
        attack(&c);
        attack(&c.clone().stacked(true));
        attack(&c.legend(LegendMode::Hide));
    }
    let pie = Chart::new(240, 160).series(Series::donut("d", vec![1.0, 2.0, 3.0]));
    for set in [&[][..], &[0, 1, 2], &[2, 2, 99, usize::MAX]] {
        attack(&pie.clone().hidden_slices(set));
        attack(&pie.clone().hidden_slices(set).hidden_series(&[0]));
    }
    let slices: Vec<usize> = (0..1_000_000).collect();
    let all = pie.hidden_slices(&slices);
    assert!(all.hidden_slices_list().len() <= ChartLimits::default().max_categories);
    attack(&all);
}

#[test]
#[cfg_attr(miri, ignore = "hundreds of layouts and frames; too slow under Miri")]
fn hostile_tooltips() {
    let long = "W".repeat(50_000);
    let font: chart_flat::SharedOutliner = Arc::new(vector_font::VectorFont::new());
    for (w, h) in [(1, 1), (2, 2), (10, 10), (40, 20), (120, 60), (300, 200)] {
        for with_font in [false, true] {
            for s in [
                Series::bar(long.clone(), vec![5.0, -3.0]),
                Series::line("l", vec![1.0, 5.0, 2.0]),
                Series::bubble("u", vec![1.0, 2.0], vec![3.0, 4.0]),
                Series::donut(long.clone(), vec![1.0, 2.0]),
            ] {
                let mut c = Chart::new(w, h).categories([long.clone(), "b".into()]).series(s);
                if with_font {
                    c = c.glyph_outliner(font.clone());
                }
                let (fw, fh) = (w as f32, h as f32);
                // Every edge and corner, the center and a grid of points.
                for i in 0..=4 {
                    for j in 0..=4 {
                        assert_card_inside(&c, fw * i as f32 / 4.0, fh * j as f32 / 4.0);
                    }
                }
            }
        }
    }
    // A hostile tooltip style: sizes sanitized, the card still inside or
    // absent.
    let mut theme = Theme::light();
    theme.tooltip.padding_x = f32::NAN;
    theme.tooltip.padding_y = -1.0;
    theme.hover.slice_offset = f32::INFINITY;
    theme.hover.halo = f32::NAN;
    theme.hover.bar_lighten = 9.0;
    theme.crosshair = Some(Color::TRANSPARENT);
    theme.tooltip.corner_radius = f32::INFINITY;
    theme.tooltip.border_width = f32::MAX;
    theme.tooltip.title_size = 1e9;
    theme.tooltip.body_size = -4.0;
    theme.tooltip.swatch = f32::NAN;
    theme.tooltip.offset = f32::NEG_INFINITY;
    theme.tooltip.line_gap = 1e30;
    let c = Chart::new(300, 200)
        .glyph_outliner(font)
        .theme(theme)
        .series(Series::bar("b", vec![1.0, 2.0]));
    attack(&c);
    let l = c.layout().unwrap();
    for r in &l.series[0].bars {
        assert_card_inside(&c, (r.x0 + r.x1) / 2.0, r.y0 + 1.0);
    }
}

#[test]
#[cfg_attr(miri, ignore = "hundreds of layouts and frames; too slow under Miri")]
fn hover_and_index_mode_on_degenerate_charts() {
    let nan = f64::NAN;
    let charts = [
        Chart::new(240, 160),
        Chart::new(240, 160).series(Series::line("empty", Vec::<f64>::new())),
        Chart::new(240, 160).series(Series::line("nan", vec![nan; 5])),
        Chart::new(240, 160)
            .series(Series::area("a", vec![nan, 1.0, nan, 2.0]))
            .series(Series::bar("b", vec![0.0, 0.0, 0.0])),
        Chart::new(240, 160).series(Series::pie("zeros", vec![0.0, 0.0, -1.0])),
        Chart::new(240, 160).series(Series::pie("one", vec![0.0, 5.0, 0.0])),
        Chart::new(240, 160).series(Series::donut("none", vec![1.0, 2.0]).circumference_deg(0.0)),
        Chart::new(240, 160).series(Series::bubble("b", vec![nan, 1.0], vec![1.0, f64::MAX])),
        Chart::new(240, 160)
            .x_axis(Axis::new().min(0.0).max(0.0))
            .series(Series::bubble("b", vec![0.0], vec![1.0]).with_x(vec![0.0])),
        Chart::sparkline(60, 20).series(Series::line("s", vec![1.0, 2.0])),
        Chart::new(3, 3).series(Series::scatter("s", vec![1.0, 2.0])),
    ];
    for chart in charts {
        for mode in [TooltipMode::Auto, TooltipMode::Nearest, TooltipMode::Index] {
            let c = chart.clone().tooltip_mode(mode);
            attack(&c);
            let Ok(l) = c.layout() else { continue };
            let (w, h) = (l.width as f32, l.height as f32);
            for i in 0..=6 {
                for j in 0..=6 {
                    let (x, y) = (w * i as f32 / 6.0, h * j as f32 / 6.0);
                    assert_card_inside(&c, x, y);
                    // Hover in and out, animated.
                    let hovered = c.clone().hover_at(Some((x, y)));
                    if let (Ok(a), Ok(b)) = (c.state(), hovered.state()) {
                        assert!(b.hover.len() <= chart_flat::anim::MAX_HOVER_MARKS);
                        let mut anim = AnimationState::new(a, b, 0.1, Easing::SPRING);
                        let mut scene = VectorScene::default();
                        for dt in [0.03, 0.03, 1.0] {
                            anim.advance(dt);
                            if hovered.render_state_into(anim.state(), &mut scene).is_ok() {
                                assert_sane(&scene);
                            }
                        }
                    }
                }
            }
        }
    }
}

#[test]
#[cfg_attr(miri, ignore = "hundreds of layouts and frames; too slow under Miri")]
fn hostile_hover_entries_and_styles() {
    let chart = Chart::new(240, 160)
        .categories(["a", "b"])
        .series(Series::bar("b", vec![1.0, 2.0]))
        .series(Series::line("l", vec![2.0, 1.0]));
    // A thousand entries, hostile amounts and indices: bounded and finite.
    let mut state = chart.state().unwrap();
    state.hover = (0..1000)
        .map(|i| chart_flat::Hover {
            series: i % 3,
            index: if i % 2 == 0 { i } else { usize::MAX },
            amount: [f32::NAN, f32::INFINITY, -1.0, 0.5, 1e30][i % 5],
        })
        .collect();
    let mut scene = VectorScene::default();
    chart.render_state_into(&state, &mut scene).unwrap();
    assert_sane(&scene);
    let mut a = AnimationState::new(state.clone(), chart.state().unwrap(), 0.2, Easing::Linear);
    a.advance(0.1);
    assert!(a.state().hover.len() <= 2 * chart_flat::anim::MAX_HOVER_MARKS);
    assert!(a.state().hover.iter().all(|h| (0.0..=1.0).contains(&h.amount)));
    let mut theme = Theme::dark();
    theme.hover.point_grow = f32::MAX;
    theme.hover.halo = f32::INFINITY;
    theme.hover.halo_opacity = f32::NAN;
    theme.hover.slice_offset = -5.0;
    theme.hover.crosshair_width = f32::NAN;
    theme.crosshair = None;
    for c in [
        chart.clone().theme(theme.clone()),
        Chart::new(240, 160)
            .theme(theme)
            .series(Series::donut("d", vec![1.0, 2.0])),
    ] {
        let l = c.layout().unwrap();
        let p = l.plot;
        for (x, y) in [((p.x0 + p.x1) / 2.0, (p.y0 + p.y1) / 2.0), (p.x0 + 2.0, p.y1 - 2.0)] {
            assert_card_inside(&c, x, y);
        }
    }
}

#[test]
#[cfg_attr(miri, ignore = "hundreds of layouts and frames; too slow under Miri")]
fn hostile_crosshair_settings_and_domain_transitions() {
    // Crosshair forced on and off for every mark, hovered everywhere.
    for on in [true, false] {
        for s in [
            Series::bar("b", vec![1.0, f64::MAX]),
            Series::scatter("s", vec![f64::MIN, 0.0]),
            Series::bubble("u", vec![1.0, 2.0], vec![f64::MAX, 0.0]),
            Series::area("a", vec![f64::NAN, 1.0, 2.0]),
        ] {
            let c = chart_of(s).x_axis(Axis::new().crosshair(on));
            attack(&c);
        }
    }
    // Transitions between wildly different axis ranges: the continued
    // gridlines stay within max_ticks and the scenes stay finite.
    let tiny = chart_of(Series::bar("b", vec![1e-300, 2e-300]));
    let huge = chart_of(Series::bar("b", vec![1e300, -1e300]));
    let limits = ChartLimits::default();
    for (a, b) in [(&tiny, &huge), (&huge, &tiny)] {
        let (Ok(from), Ok(to)) = (b.transition_from(a), b.state()) else {
            continue;
        };
        let mut anim = AnimationState::new(from, to, 1.0, Easing::SPRING);
        let mut scene = VectorScene::default();
        for dt in [0.0, 0.1, 0.3, 0.6, 1.0] {
            anim.advance(dt);
            if let Ok(l) = b.layout_with_state(anim.state()) {
                assert!(l.grid.len() <= limits.max_ticks * 2);
            }
            if b.render_state_into(anim.state(), &mut scene).is_ok() {
                assert_sane(&scene);
            }
        }
    }
    // Fixed-axis bubbles on tiny canvases: the marks' clip stays on the
    // canvas.
    for (w, h) in [(10, 10), (40, 30), (90, 60)] {
        let c = Chart::new(w, h)
            .x_axis(Axis::new().min(0.0).max(1.0))
            .y_axis(Axis::new().min(0.0).max(1.0))
            .series(Series::bubble("b", vec![0.0, 1.0], vec![1.0, 9.0]).with_x(vec![0.0, 1.0]));
        attack(&c);
        let l = c.layout().unwrap();
        let a = l.mark_area;
        assert!(
            a.x0 >= 0.0 && a.y0 >= 0.0 && a.x1 <= w as f32 && a.y1 <= h as f32,
            "{a:?}"
        );
    }
}

#[test]
#[cfg_attr(miri, ignore = "hundreds of layouts and frames; too slow under Miri")]
fn hostile_axis_options() {
    use chart_flat::{Align, AxisId, AxisPosition, LegendPosition, NumberFormat, TimeUnit};
    let axes = |v: f64, f: f32| {
        Axis::new()
            .suggested_min(v)
            .suggested_max(-v)
            .grace(v)
            .reverse(true)
            .format(NumberFormat::Currency('\u{0}'))
            .grid_dash(&[f, -f, f32::NAN, 1e30, 0.0, 1.0, 2.0, 3.0, 4.0, 5.0])
            .border(f, None, &[f; 100])
            .tick_marks(f, f)
            .tick_padding(f)
            .rotation(f, -f)
    };
    for &v in &HOSTILE {
        for f in [f32::NAN, f32::INFINITY, -1.0, 0.0, 1e30] {
            for pos in [
                AxisPosition::Top,
                AxisPosition::Right,
                AxisPosition::Left,
                AxisPosition::Auto,
            ] {
                let c = Chart::new(240, 160)
                    .title("t")
                    .subtitle("s\n".repeat(1000))
                    .title_align(Align::End)
                    .legend_position(LegendPosition::Left)
                    .legend_align(Align::Center)
                    .x_axis(axes(v, f).position(pos))
                    .y_axis(axes(v, f).position(pos).format(NumberFormat::Compact))
                    .y2_axis(axes(-v, f).format(NumberFormat::Percent))
                    .categories(["a\nb\nc\nd\ne\nf", "g"])
                    .series(Series::bar("b", vec![v, 1.0]))
                    .series(Series::line("l", vec![v, -v]).y_axis(AxisId::Secondary));
                attack(&c);
            }
        }
        for unit in [TimeUnit::Seconds, TimeUnit::Milliseconds] {
            for x in [Axis::time(), Axis::timeseries()] {
                let c =
                    chart_of(Series::line("t", vec![1.0, 2.0, v]).with_x(vec![v, -v, 0.0])).x_axis(x.time_unit(unit));
                attack(&c);
            }
        }
    }
    // A million points on a time series: ranks are bounded by the drawn
    // points (LTTB), not the input.
    let xs: Vec<f64> = (0..1_000_000).map(|i| f64::from(i) * 60.0).collect();
    let ys: Vec<f64> = xs.iter().map(|x| (x / 6000.0).sin()).collect();
    let c = Chart::new(400, 240)
        .x_axis(Axis::timeseries())
        .series(Series::line("big", ys).with_x(xs));
    let l = c.layout().unwrap();
    assert!(l.series[0].points.len() <= ChartLimits::default().max_render_points);
    assert_sane(&c.to_scene().unwrap());
    // Every legend position on tiny canvases.
    for pos in [
        LegendPosition::Top,
        LegendPosition::Bottom,
        LegendPosition::Left,
        LegendPosition::Right,
    ] {
        for (w, h) in [(1, 1), (20, 10), (120, 80)] {
            let c = Chart::new(w, h)
                .legend_position(pos)
                .series(Series::line("a".repeat(500), vec![1.0, 2.0]))
                .series(Series::line("b", vec![2.0, 1.0]));
            attack(&c);
        }
    }
}

#[test]
#[cfg_attr(miri, ignore = "hundreds of layouts and frames; too slow under Miri")]
fn hostile_radial_charts() {
    for &v in &HOSTILE {
        let vals = vec![v, 1.0, -v, 0.0, f64::MAX, f64::MIN];
        for s in [
            Series::radar("r", vals.clone()),
            Series::polar_area("p", vals.clone()),
            Series::radar("r", vals.clone()).rotation_deg(v),
            Series::polar_area("p", vals).rotation_deg(f64::NAN),
        ] {
            for (w, h) in [(1, 1), (40, 30), (240, 160)] {
                let c = Chart::new(w, h)
                    .categories(vec!["x".repeat(5000); 6])
                    .y_axis(Axis::new().min(v).max(-v).grace(v))
                    .series(s.clone())
                    .series(Series::radar("r2", vec![v; 3]));
                attack(&c);
                attack(&c.clone().hidden_series(&[0, 1]));
                attack(&c.hidden_slices(&[0, 1, 2, 3, 4, 5]));
            }
        }
    }
    // Many categories: spokes capped by max_categories.
    let many: Vec<f64> = (0..100_000).map(f64::from).collect();
    let c = Chart::new(300, 300)
        .limits(ChartLimits::default().max_categories(500))
        .series(Series::radar("r", many.clone()));
    let l = c.layout().unwrap();
    assert!(l.radial.as_ref().unwrap().spokes.len() <= 500);
    assert_sane(&c.to_scene().unwrap());
    let c = Chart::new(300, 300).series(Series::polar_area("p", many));
    assert!(c.layout().unwrap().radial.clone().unwrap().slices.len() <= ChartLimits::default().max_categories);
}

#[test]
#[cfg_attr(miri, ignore = "thousands of bars; too slow under Miri")]
fn thousands_of_bars_never_vanish_below_a_pixel() {
    for n in [200usize, 1000, 5000] {
        let chart = Chart::new(480, 300)
            .categories((0..n).map(|i| format!("c{i}")).collect::<Vec<_>>())
            .series(Series::bar(
                "a",
                (0..n).map(|i| (i % 7) as f64 + 1.0).collect::<Vec<_>>(),
            ));
        let l = chart.layout().unwrap();
        assert_eq!(l.series[0].bars.len(), n);
        for r in &l.series[0].bars {
            assert!(
                r.width() >= 1.0 - 1e-3 || r.x0 <= l.plot.x0 + 1.0 || r.x1 >= l.plot.x1 - 1.0,
                "{n}: {r:?}"
            );
            assert!(
                r.x0 >= l.plot.x0 - 1e-3 && r.x1 <= l.plot.x1 + 1e-3,
                "{n}: bar off the plot"
            );
        }
        attack(&chart);
    }
}

#[test]
#[cfg_attr(
    miri,
    ignore = "many hostile layouts and renders (3 min under local Miri); too slow under Miri"
)]
fn stacked_columns_mixing_signs_zero_and_nan() {
    let chart = Chart::new(480, 300)
        .categories(["a", "b", "c", "d"])
        .stacked(true)
        .series(Series::bar("p", vec![5.0, -3.0, 0.0, f64::NAN]))
        .series(Series::bar("q", vec![-2.0, f64::NAN, 4.0, -1.0]))
        .series(Series::bar("r", vec![0.0, 6.0, -5.0, 2.0]));
    let l = chart.layout().unwrap();
    // Positive and negative stacks grow from zero apart.
    let zero = l.y_scale.map(0.0).unwrap();
    for g in &l.series {
        for (r, neg) in g.bars.iter().zip(&g.bar_negative) {
            if *neg {
                assert!(r.y0 >= zero - 2.5, "negative segment above zero: {r:?}");
            } else {
                assert!(r.y1 <= zero + 2.5, "positive segment below zero: {r:?}");
            }
        }
    }
    assert_eq!(l.y_scale.domain(), (-6.0, 6.0));
    attack(&chart);
    // Negative-only stacks: the domain tops out at zero.
    let neg = Chart::new(480, 300)
        .categories(["a", "b"])
        .stacked(true)
        .series(Series::bar("p", vec![-5.0, -3.0]))
        .series(Series::bar("q", vec![-2.0, -4.0]));
    assert_eq!(neg.layout().unwrap().y_scale.domain().1, 0.0);
    attack(&neg);
}

#[test]
#[cfg_attr(
    miri,
    ignore = "many hostile layouts and renders (3 min under local Miri); too slow under Miri"
)]
fn lines_and_areas_with_lone_valid_points() {
    let nan = f64::NAN;
    for ys in [
        vec![nan, nan, 3.0, nan],
        vec![10.0, nan, 10.0, nan, 10.0],
        vec![nan; 5],
        vec![nan, 1e-300, nan, -1e300],
    ] {
        for s in [Series::line("a", ys.clone()), Series::area("a", ys.clone())] {
            let chart = Chart::new(360, 240).series(s);
            let l = chart.layout().unwrap();
            // Every valid value is a point; each lone one its own segment.
            let valid = ys.iter().filter(|v| v.is_finite()).count();
            assert_eq!(l.series[0].points.len(), valid);
            assert_eq!(l.series[0].segments().count(), valid.min(l.series[0].points.len()));
            attack(&chart);
        }
    }
}

#[test]
#[cfg_attr(
    miri,
    ignore = "many hostile layouts and renders (2 min under local Miri); too slow under Miri"
)]
fn skewed_and_empty_slices() {
    let skew = vec![99.999, 0.0002, 0.0002, 0.0002, 0.0002, 0.0002];
    for s in [
        Series::pie("p", skew.clone()),
        Series::donut("p", skew.clone()),
        Series::polar_area("p", skew),
        Series::pie("p", vec![0.0, 0.0, 0.0]),
        Series::polar_area("p", vec![0.0, 0.0]),
        Series::pie("p", vec![f64::MAX, f64::MAX, f64::MIN_POSITIVE]),
    ] {
        let chart = Chart::new(360, 240).series(s);
        attack(&chart);
        if let Some(p) = &chart.layout().unwrap().pie {
            assert!(
                p.slices
                    .iter()
                    .all(|s| s.start.is_finite() && s.end.is_finite() && s.end >= s.start)
            );
        }
    }
}

#[test]
#[cfg_attr(
    miri,
    ignore = "many hostile layouts and renders (2 min under local Miri); too slow under Miri"
)]
fn degenerate_radars() {
    for (n, vals) in [
        (1usize, vec![3.0]),
        (2, vec![3.0, 5.0]),
        (5, vec![-3.0, 2.0, -1.0, 4.0, 0.0]),
        (3, vec![f64::NAN, f64::INFINITY, 1.0]),
        (40, vec![1.0; 40]),
    ] {
        let chart = Chart::new(360, 240)
            .categories((0..n).map(|i| format!("spoke {i}")).collect::<Vec<_>>())
            .series(Series::radar("r", vals));
        attack(&chart);
    }
}

#[test]
#[cfg_attr(
    miri,
    ignore = "many hostile layouts and renders (4 min under local Miri); too slow under Miri"
)]
fn hostile_reference_lines() {
    use chart_flat::ReferenceLine;
    let base = || Chart::new(360, 240).series(Series::line("a", vec![1.0, 2.0, 3.0]));
    for v in HOSTILE {
        let chart = base()
            .reference_line(ReferenceLine::horizontal(v, "h"))
            .reference_line(ReferenceLine::vertical(v, "v").secondary())
            .reference_line(ReferenceLine::horizontal(v, "y2").secondary())
            .reference_line(
                ReferenceLine::horizontal(1.5, "x".repeat(10_000))
                    .dash(&[f32::NAN, -1.0, f32::INFINITY])
                    .width(f32::NAN),
            );
        attack(&chart);
        for r in &chart.layout().unwrap().references {
            assert!(r.from.x.is_finite() && r.to.y.is_finite() && r.width.is_finite());
        }
    }
    // Log axes ignore non-positive lines instead of breaking the domain.
    let log = base()
        .y_axis(Axis::new().kind(ScaleKind::Log))
        .reference_line(ReferenceLine::horizontal(-5.0, "below"));
    assert!(log.layout().unwrap().y_scale.domain().0 > 0.0);
    // Reference lines count against the annotation limit.
    let limits = ChartLimits::default().max_annotations(2);
    let over = (0..3).fold(base().limits(limits), |c, k| {
        c.reference_line(ReferenceLine::horizontal(f64::from(k), ""))
    });
    assert!(matches!(over.layout(), Err(ChartError::LimitExceeded { .. })));
    // Sparklines draw none.
    let spark = Chart::sparkline(120, 30)
        .series(Series::line("a", vec![1.0, 2.0]))
        .reference_line(ReferenceLine::horizontal(1.5, "t"));
    assert!(spark.layout().unwrap().references.is_empty());
}

#[test]
fn extreme_number_formats_stay_bounded() {
    use chart_flat::NumberFormat;
    for f in [
        NumberFormat::Plain,
        NumberFormat::Compact,
        NumberFormat::Percent,
        NumberFormat::Currency('$'),
        NumberFormat::Fixed(255),
    ] {
        for v in HOSTILE.iter().chain(&[1e15, -1e-12, 123.456]) {
            for step in HOSTILE {
                let s = f.format(*v, step);
                assert!(s.len() <= 40, "{f:?} {v} {step}: {s}");
                assert!(!s.contains("NaN") && !s.contains("inf"), "{s}");
            }
        }
    }
}

#[test]
#[cfg_attr(miri, ignore = "500-row charts on five canvases; too slow under Miri")]
fn hostile_horizontal_bars() {
    // 500 rows, narrow and degenerate canvases, negative-only stacks,
    // non-finite values, error bars, every option.
    let cats = |n: usize| (0..n).map(|i| format!("row {i}")).collect::<Vec<_>>();
    let many = (0..500).map(|i| (i % 9) as f64 - 3.0).collect::<Vec<_>>();
    for (w, h) in [(480, 300), (60, 300), (480, 40), (1, 1), (8, 8)] {
        let chart = Chart::new(w, h)
            .horizontal(true)
            .categories(cats(500))
            .series(Series::bar("v", many.clone()));
        attack(&chart);
    }
    let l = Chart::new(200, 300)
        .horizontal(true)
        .categories(cats(500))
        .series(Series::bar("v", many))
        .layout()
        .unwrap();
    assert_eq!(l.series[0].bars.len(), 500);
    for r in &l.series[0].bars {
        assert!(r.height() >= 1.0 - 1e-3 || r.y0 <= l.plot.y0 + 1.0 || r.y1 >= l.plot.y1 - 1.0);
        assert!(r.y0 >= l.plot.y0 - 1e-3 && r.y1 <= l.plot.y1 + 1e-3);
    }
}

#[test]
#[cfg_attr(
    miri,
    ignore = "many hostile layouts and renders (31 min under local Miri); too slow under Miri"
)]
fn hostile_horizontal_values() {
    let neg = Chart::new(360, 240)
        .stacked(true)
        .series(Series::horizontal_bar("a", [-5.0, -3.0]))
        .series(Series::horizontal_bar("b", [-2.0, -4.0]));
    assert_eq!(neg.layout().unwrap().y_scale.domain().1, 0.0);
    attack(&neg);
    for v in HOSTILE {
        for stacked in [false, true] {
            let chart = Chart::new(360, 240)
                .stacked(stacked)
                .bar_label_mode(chart_flat::BarLabelMode::All)
                .y_axis(Axis::new().kind(if v > 0.0 { ScaleKind::Log } else { ScaleKind::Linear }))
                .series(Series::horizontal_bar("a", [v, 1.0, -v]).error_bars([v, 0.0, f64::NAN], [-v, 2.0, v]))
                .series(Series::line("ignored", [1.0, 2.0]))
                .series(Series::horizontal_bar("b", [0.0, f64::NAN, 2.0]));
            attack(&chart);
        }
    }
}

#[test]
#[cfg_attr(miri, ignore = "72 attacked charts; too slow under Miri")]
fn hostile_intervals() {
    let nasty = [f64::NAN, f64::INFINITY, f64::MAX, -f64::MAX, 5e-324, 1.0];
    for mark in [
        Series::line("a", [1.0, 2.0, 3.0, 4.0, 5.0, 6.0]),
        Series::area("a", [1.0, f64::NAN, 3.0, 4.0, 5.0, 6.0]),
        Series::bar("a", [1.0, -2.0, 3.0, 0.0, 5.0, 6.0]),
        Series::scatter("a", [1.0, 2.0, 3.0, 4.0, 5.0, 6.0]),
        Series::pie("a", [1.0, 2.0, 3.0]),
        Series::radar("a", [1.0, 2.0, 3.0]),
    ] {
        for (lows, highs) in [
            (nasty.to_vec(), nasty.iter().rev().copied().collect::<Vec<_>>()),
            (vec![0.0; 2], vec![1.0; 50]),
            (Vec::new(), Vec::new()),
        ] {
            for band in [false, true] {
                let s = if band {
                    mark.clone().confidence_band(&lows, &highs)
                } else {
                    mark.clone().error_bars(&lows, &highs)
                };
                attack(&Chart::new(360, 240).series(s));
                let s = mark.clone().error_margins(nasty);
                attack(&Chart::new(360, 240).stacked(true).series(s));
            }
        }
    }
}

#[test]
#[cfg_attr(miri, ignore = "a million points; too slow under Miri")]
fn a_million_intervals_downsample_with_their_points() {
    let n = 1_000_000;
    let ys: Vec<f64> = (0..n).map(|i| (i as f64 * 0.001).sin()).collect();
    let chart = Chart::new(480, 300)
        .series(Series::line("big", &ys).confidence_band(ys.iter().map(|v| v - 0.1), ys.iter().map(|v| v + 0.1)));
    let l = chart.layout().unwrap();
    assert_eq!(l.series[0].intervals.len(), l.series[0].points.len());
    assert!(l.series[0].points.len() <= ChartLimits::default().max_render_points + 2);
}

#[test]
#[cfg_attr(
    miri,
    ignore = "many hostile layouts and renders (4 min under local Miri); too slow under Miri"
)]
fn hostile_custom_formatters() {
    use chart_flat::NumberFormat;
    let huge = NumberFormat::Custom(Arc::new(|_| "\u{1b}[31m\u{0}\u{7f}x\n".repeat(100_000)));
    let s = huge.format(1.0, 1.0);
    assert!(s.chars().count() <= chart_flat::scale::MAX_CUSTOM_CHARS);
    assert!(!s.chars().any(|c| c.is_control() && c != '\n'));
    let panics = NumberFormat::Custom(Arc::new(
        |v| if v > 0.0 { panic!("formatter bug") } else { "ok".into() },
    ));
    assert_eq!(panics.format(1.0, 1.0), "");
    assert_eq!(panics.format(-1.0, 1.0), "ok");
    for f in [huge, panics, NumberFormat::Custom(Arc::new(|v| format!("{v:e}")))] {
        for v in HOSTILE {
            assert!(f.format(v, v).chars().count() <= chart_flat::scale::MAX_CUSTOM_CHARS);
        }
        let chart = Chart::new(360, 240)
            .y_axis(Axis::new().format(f.clone()))
            .x_axis(Axis::new().format(f))
            .series(Series::line("a", [1.0, 2.0, 3.0]))
            .series(Series::bar("b", [1.0, -2.0, 3.0]));
        attack(&chart);
        let max = ChartLimits::default().max_label_chars;
        assert!(
            chart
                .layout()
                .unwrap()
                .labels
                .iter()
                .all(|t| t.text.chars().count() <= max + 1)
        );
    }
}

#[test]
#[cfg_attr(miri, ignore = "collects 16 million values; too slow under Miri")]
fn endless_iterators_are_bounded() {
    let s = Series::line("endless", std::iter::repeat(1.0));
    assert_eq!(s.ys().len(), chart_flat::data::MAX_INPUT_VALUES);
    let chart = Chart::scatter_chart(100, 100, std::iter::repeat(("s", vec![(1.0, 1.0)])));
    assert_eq!(chart.series_list().len(), chart_flat::MAX_HELPER_SERIES);
    assert!(matches!(chart.layout(), Err(ChartError::LimitExceeded { .. })));
}

#[test]
#[cfg_attr(
    miri,
    ignore = "many hostile layouts and renders (23 min under local Miri); too slow under Miri"
)]
fn short_and_flat_canvases() {
    let marks = || {
        vec![
            Series::bubble("b", [10.0, 50.0, 80.0], [5.0, 40.0, 90.0]),
            Series::line("l", [-40.0, 10.0, 230.0, f64::NAN, 120.0]),
            Series::bar("r", [3.0, -9.0, 5.0]),
            Series::scatter("s", [1.0, 2.0, 3.0]).error_margins([0.5, 0.5, 0.5]),
            Series::horizontal_bar("h", [3.0, 9.0, 5.0]),
        ]
    };
    for h in [110, 60, 40, 24, 12, 2] {
        for s in marks() {
            let chart = Chart::new(960, h)
                .title("A title")
                .y_axis(Axis::new().ticks(12))
                .series(s.clone())
                .series(s);
            attack(&chart);
            if let Ok(l) = chart.layout() {
                let mut ys: Vec<Rect> = l
                    .labels
                    .iter()
                    .filter(|t| t.bounds.x1 <= l.plot.x0 + 0.5 && t.bounds.y0 >= l.plot.y0 - 20.0)
                    .map(|t| t.bounds)
                    .collect();
                ys.sort_by(|a, b| a.y0.total_cmp(&b.y0));
                assert!(ys.windows(2).all(|w| w[1].y0 >= w[0].y1 - 1e-3), "{h}: {ys:?}");
            }
        }
    }
}

#[test]
#[cfg_attr(miri, ignore = "64 attacked donuts of up to 5,000 slices; too slow under Miri")]
fn hostile_slice_options_are_safe() {
    use chart_flat::SliceLabels;
    let many: Vec<usize> = (0..200_000).chain([usize::MAX, usize::MAX - 1]).collect();
    let colors: Vec<Option<Color>> = (0..100_000).map(|i| (i % 2 == 0).then_some(Color::BLACK)).collect();
    for labels in [
        SliceLabels::Auto,
        SliceLabels::Inside,
        SliceLabels::Outside,
        SliceLabels::None,
    ] {
        for values in [
            vec![],
            vec![f64::NAN, f64::INFINITY],
            vec![1.0; 5000],
            vec![f64::MAX, f64::MIN_POSITIVE],
        ] {
            for (rot, circ) in [(0.0, 360.0), (-180.0, 180.0), (f64::NAN, 0.0), (1e300, -1e-300)] {
                let chart = Chart::new(240, 160).series(
                    Series::donut("d", values.clone())
                        .slice_labels(labels)
                        .unlabeled_slices(&many)
                        .slice_colors(&colors)
                        .rotation_deg(rot)
                        .circumference_deg(circ),
                );
                let _ = chart
                    .layout()
                    .map(|l| assert!(l.legend.is_empty() || l.legend.len() <= 5000));
                let _ = chart.hit_test(120.0, 80.0);
                let _ = chart.pointer_at(Some((120.0, 80.0))).render_pixmap();
            }
        }
    }
    // Every slice unlabeled: nothing to hit, nothing in the legend.
    let chart = Chart::new(240, 160)
        .legend(LegendMode::Show)
        .series(Series::pie("p", vec![1.0, 2.0, 3.0]).unlabeled_slices(&[0, 1, 2]));
    let layout = chart.layout().unwrap();
    assert!(layout.legend.is_empty());
    assert_eq!(chart.hit_test(120.0, 80.0), None);
}

#[test]
fn describe_survives_forged_hits_and_broken_charts() {
    let charts = [
        Chart::new(240, 160).series(Series::line("l", vec![f64::NAN, f64::INFINITY])),
        Chart::new(0, 0).series(Series::bar("b", vec![1.0])),
        Chart::new(240, 160)
            .categories(["x"; 3])
            .series(Series::pie("p", vec![1.0, -1.0, f64::MAX])),
        Chart::new(240, 160),
    ];
    for chart in &charts {
        for (series, index) in [(0, 0), (0, 1), (0, 2), (usize::MAX, usize::MAX), (1, 0)] {
            for (x, y) in [(0.0, 0.0), (f64::NAN, f64::INFINITY)] {
                let hit = chart_flat::HitResult {
                    series,
                    index,
                    x,
                    y,
                    anchor: Point::new(f32::NAN, 0.0),
                    distance: f32::NAN,
                };
                if let Some(info) = chart.describe(&hit) {
                    assert!(info.value.is_finite());
                }
            }
        }
    }
}

#[test]
#[cfg_attr(
    miri,
    ignore = "52 focused rasterizations per chart, one of 20,000 points; too slow under Miri"
)]
fn hostile_focus_and_mark_order() {
    let charts = [
        Chart::new(240, 160).series(Series::line("l", vec![f64::NAN; 100])),
        Chart::new(240, 160).series(Series::scatter("s", vec![1.0; 20_000]).with_x(vec![f64::MAX; 20_000])),
        Chart::new(240, 160).series(Series::pie("p", vec![f64::MAX, 1e-300, 1.0])),
        Chart::new(240, 160).series(Series::radar("r", vec![1.0, 2.0, 3.0])),
        Chart::new(240, 160),
    ];
    let theme = Theme {
        focus: Some(Color::rgba(255, 0, 0, 128)),
        ..Theme::default()
    };
    for chart in charts {
        let order = chart.mark_order().unwrap_or_default();
        let mut sorted = order.clone();
        sorted.dedup();
        assert_eq!(sorted.len(), order.len(), "no duplicates");
        for mark in order
            .iter()
            .take(50)
            .copied()
            .chain([(usize::MAX, usize::MAX), (0, usize::MAX)])
        {
            let focused = chart.clone().theme(theme.clone()).focus_mark(Some(mark));
            let _ = focused.render_pixmap();
            if let Ok(state) = focused.entry_state() {
                let mut scene = VectorScene::default();
                let _ = focused.render_state_into(&state, &mut scene);
            }
        }
    }
}

#[test]
fn hostile_scales_are_errors() {
    use chart_flat::svg_flat::SvgError;
    let chart = Chart::new(200, 120).series(Series::line("l", vec![1.0, 2.0]));
    let state = chart.state().unwrap();
    let mut target = Pixmap::empty();
    for scale in [0.0, -1.0, -0.0, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        assert!(
            matches!(
                chart.render_pixmap_scaled_into(&state, scale, &mut target),
                Err(ChartError::Render(SvgError::InvalidScale))
            ),
            "{scale}"
        );
    }
    // Past the pixel limit: an error, not an allocation.
    for scale in [1e4, f32::MAX] {
        assert!(
            chart.render_pixmap_scaled_into(&state, scale, &mut target).is_err(),
            "{scale}"
        );
    }
    // A tiny scale still gives at least one pixel.
    chart.render_pixmap_scaled_into(&state, 1e-30, &mut target).unwrap();
    assert_eq!((target.width(), target.height()), (1, 1));
    // A broken chart or a cancelled render errors.
    let broken = Chart::new(0, 0).series(Series::line("l", vec![1.0]));
    assert!(broken.render_pixmap_scaled_into(&state, 2.0, &mut target).is_err());
    let cancel = Arc::new(AtomicBool::new(true));
    let cancelled = chart.clone().cancel_flag(cancel);
    assert!(cancelled.render_pixmap_scaled_into(&state, 2.0, &mut target).is_err());
}
