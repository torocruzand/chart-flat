//! Animation: every chart type's entry and update transitions, checked
//! against geometry derived from the target layout at many progress
//! values, plus buffer reuse and hostile timing.

use std::f32::consts::{FRAC_PI_2, TAU};

use chart_flat::svg_flat::{Rect, SceneCommand, VectorScene};
use chart_flat::{AnimationState, Axis, Chart, ChartState, Easing, Highlights, ScaleKind, Series};

/// Linear progress values every transition is checked at.
const STEPS: [f32; 9] = [0.0, 0.1, 0.25, 0.4, 0.5, 0.6, 0.75, 0.9, 1.0];

/// The interpolated state at linear progress `t` of `from → to`.
fn frame(from: &ChartState, to: &ChartState, easing: Easing, t: f32) -> ChartState {
    let mut a = AnimationState::new(from.clone(), to.clone(), 1.0, easing);
    a.advance(t);
    a.state().clone()
}

#[test]
#[cfg_attr(miri, ignore = "renders many frames; too slow under Miri")]
fn advance_reuses_its_buffers() {
    let chart = Chart::new(300, 200)
        .series(Series::area("a", vec![1.0, 4.0, 2.0, 8.0]))
        .series(Series::bubble("b", vec![1.0, 2.0], vec![3.0, 4.0]));
    let to = chart.state().unwrap();
    let mut anim = AnimationState::new(chart.entry_state().unwrap(), to.clone(), 1.0, Easing::QuartOut);
    anim.advance(0.01);
    let ptrs = |s: &ChartState| {
        (
            s.values.as_ptr(),
            s.values.iter().map(Vec::as_ptr).collect::<Vec<_>>(),
            s.xs.iter().map(Vec::as_ptr).collect::<Vec<_>>(),
            s.marker_scale.iter().map(Vec::as_ptr).collect::<Vec<_>>(),
            s.opacity.as_ptr(),
        )
    };
    let before = ptrs(anim.state());
    let mut scene = VectorScene::default();
    while anim.advance(1.0 / 120.0) {
        // Same buffers every frame: nothing was reallocated.
        assert_eq!(ptrs(anim.state()), before);
        chart.render_state_into(anim.state(), &mut scene).unwrap();
    }
    assert_eq!(anim.state(), &to);
}

#[test]
fn hostile_timing() {
    let chart = Chart::new(200, 120).series(Series::line("a", vec![1.0, 2.0]));
    let to = chart.state().unwrap();
    let from = chart.entry_state().unwrap();
    let mut a = AnimationState::new(from.clone(), to.clone(), 0.5, Easing::SPRING);
    for dt in [-1.0, f32::NAN, f32::NEG_INFINITY, 0.0, -0.0] {
        assert!(a.advance(dt));
        assert_eq!(a.progress(), 0.0);
    }
    assert!(!a.advance(1e9));
    assert_eq!(a.state(), &to);
    assert!(!a.advance(f32::INFINITY));
    for d in [f32::NAN, -1.0, 0.0, f32::INFINITY] {
        assert!(AnimationState::new(from.clone(), to.clone(), d, Easing::Linear).is_finished());
    }
}

#[test]
fn quart_out_is_chartjs_ease_out_quart() {
    for i in 0..=20 {
        let t = i as f32 / 20.0;
        let want = 1.0 - (1.0 - t).powi(4);
        assert!((Easing::QuartOut.ease(t) - want).abs() < 1e-6);
    }
}

#[test]
#[cfg_attr(miri, ignore = "renders many frames; too slow under Miri")]
fn line_rises_from_the_baseline() {
    let chart = Chart::new(320, 200).series(Series::line("a", vec![2.0, 6.0, 4.0, 8.0]));
    let to = chart.state().unwrap();
    let from = chart.entry_state().unwrap();
    let target = chart.layout().unwrap();
    // Zero is below the domain: the baseline is the bottom of the plot.
    let base = target.series[0].baseline;
    assert_eq!(base, target.plot.y1);
    for t in STEPS {
        let s = frame(&from, &to, Easing::Linear, t);
        let l = chart.layout_with_state(&s).unwrap();
        for (p, q) in l.series[0].points.iter().zip(&target.series[0].points) {
            assert_eq!(p.x, q.x);
            let want = base + (q.y - base) * t;
            assert!((p.y - want).abs() < 0.01, "t {t}: {} vs {want}", p.y);
        }
    }
}

#[test]
#[cfg_attr(miri, ignore = "renders many frames; too slow under Miri")]
fn line_and_area_reveal_left_to_right() {
    let ys = vec![3.0, 9.0, 1.0, 7.0, 5.0];
    for series in [Series::line("l", ys.clone()), Series::area("a", ys)] {
        let chart = Chart::new(360, 220).series(series);
        let full = chart.layout().unwrap();
        let pts = full.series[0].points.clone();
        let plot = full.plot;
        let to = chart.state().unwrap();
        let from = to.with_reveal(0.0);
        for t in STEPS {
            let s = frame(&from, &to, Easing::Linear, t);
            assert!((s.reveal - t).abs() < 1e-6);
            let l = chart.layout_with_state(&s).unwrap();
            let g = &l.series[0];
            let edge = plot.x0 + t * plot.width();
            if t == 0.0 {
                assert!(g.points.is_empty());
                assert!(l.hit_test(pts[0].x, pts[0].y).is_none());
                continue;
            }
            assert!(g.points.iter().all(|p| p.x <= edge + 1e-3), "t {t}");
            // Every data point left of the cut is drawn, in order.
            let kept: Vec<_> = pts.iter().filter(|p| p.x <= edge).collect();
            assert!(kept.iter().all(|k| g.points.contains(k)));
            // The run ends on the cut, on the segment that crosses it.
            let last = *g.points.last().unwrap();
            if let Some(w) = pts.windows(2).find(|w| w[0].x <= edge && w[1].x > edge) {
                assert!((last.x - edge).abs() < 1e-3);
                let u = (edge - w[0].x) / (w[1].x - w[0].x);
                let y = w[0].y + (w[1].y - w[0].y) * u;
                assert!((last.y - y).abs() < 1e-3, "t {t}: {} vs {y}", last.y);
            }
            // Points right of the cut cannot be hit.
            for p in pts.iter().filter(|p| p.x > edge + 2.0 * l.theme.hit_radius) {
                assert!(l.hit_test(p.x, p.y).is_none());
            }
            let mut scene = VectorScene::default();
            chart.render_state_into(&s, &mut scene).unwrap();
        }
    }
}

#[test]
fn reveal_cuts_each_run_of_a_gapped_line() {
    let chart = Chart::new(360, 220).series(Series::line("g", vec![1.0, 2.0, f64::NAN, 4.0, 5.0, f64::NAN, 2.0]));
    let full = chart.layout().unwrap();
    let state = chart.state().unwrap().with_reveal(0.6);
    let l = chart.layout_with_state(&state).unwrap();
    let edge = full.plot.x0 + 0.6 * full.plot.width();
    let runs: Vec<Vec<_>> = l.series[0].segments().map(<[_]>::to_vec).collect();
    // The first run is whole, the second is cut on the edge, the third is
    // hidden.
    assert_eq!(runs.len(), 2);
    assert_eq!(runs[0], full.series[0].segments().next().unwrap().to_vec());
    assert!((runs[1].last().unwrap().x - edge).abs() < 1e-3);
}

#[test]
#[cfg_attr(miri, ignore = "renders many frames; too slow under Miri")]
fn morphing_lines_of_different_lengths_never_snaps() {
    // The old line has a gap; the new one has more points and its own gap.
    let old = Chart::new(360, 220).series(Series::line("a", vec![0.0, f64::NAN, 10.0]));
    let new = Chart::new(360, 220).series(Series::line("a", vec![1.0, 2.0, 3.0, f64::NAN, 5.0]));
    let from = new.transition_from(&old).unwrap();
    // The old curve (gap bridged from 0 to 10 over x = 0..2), evaluated at
    // the new x values 0, 1, 2 and 4 (held at 10 past x = 2).
    assert_eq!(from.values, vec![vec![0.0, 5.0, 10.0, 10.0]]);
    assert_eq!(from.xs, vec![vec![0.0, 1.0, 2.0, 4.0]]);
    let to = new.state().unwrap();
    let start = new.layout_with_state(&from).unwrap();
    // The first frame draws on the old axis range; the last on the new.
    let (old_l, new_l) = (old.layout().unwrap(), new.layout().unwrap());
    assert_eq!(start.y_scale.domain(), old_l.y_scale.domain());
    assert_eq!(start.x_scale.domain(), old_l.x_scale.domain());
    for (p, v) in start.series[0].points.iter().zip(&from.values[0]) {
        assert_eq!(p.y, start.y_scale.map(*v).unwrap());
    }
    let end = new
        .layout_with_state(&frame(&from, &to, Easing::CubicInOut, 1.0))
        .unwrap();
    assert_eq!(end.y_scale.domain(), new_l.y_scale.domain());
    assert_eq!(end.series[0].points, new_l.series[0].points);
    let mut prev: Option<Vec<f32>> = None;
    for k in 0..=40 {
        let s = frame(&from, &to, Easing::CubicInOut, k as f32 / 40.0);
        let l = new.layout_with_state(&s).unwrap();
        let y: Vec<f32> = l.series[0].points.iter().map(|p| p.y).collect();
        assert_eq!(y.len(), 4);
        if let Some(p) = &prev {
            // Small frame-to-frame steps: no point jumps.
            assert!(y.iter().zip(p).all(|(a, b)| (a - b).abs() < 25.0));
        }
        prev = Some(y);
    }
}

#[test]
#[cfg_attr(miri, ignore = "renders many frames; too slow under Miri")]
fn stacked_bars_grow_keeping_direction_and_caps() {
    let chart = Chart::new(360, 240)
        .stacked(true)
        .categories(["Q1", "Q2", "Q3"])
        .series(Series::bar("new", vec![8.0, 10.0, 12.0]))
        .series(Series::bar("expansion", vec![4.0, 5.0, 3.0]))
        .series(Series::bar("churn", vec![-3.0, -2.0, -4.0]));
    let to = chart.state().unwrap();
    let from = chart.entry_state().unwrap();
    assert!(from.values.iter().flatten().all(|&v| v == 0.0));
    for easing in [Easing::CubicOut, Easing::QuartOut] {
        for t in STEPS {
            let s = frame(&from, &to, easing, t);
            let l = chart.layout_with_state(&s).unwrap();
            let base = l.series[0].baseline;
            for (gi, g) in l.series.iter().enumerate() {
                for (k, r) in g.bars.iter().enumerate() {
                    // Positive stacks grow up from the baseline, negative
                    // ones down.
                    if gi < 2 {
                        assert!(r.y1 <= base + 1e-3 && !g.bar_negative[k], "t {t}");
                    } else {
                        assert!(r.y0 >= base - 1e-3, "t {t}");
                    }
                    // Only the outer segment of each direction is rounded.
                    let outer = gi == 1 || gi == 2;
                    if t > 0.0 {
                        assert_eq!(g.bar_round[k], outer, "series {gi} bar {k} t {t}");
                    }
                }
            }
        }
    }
}

#[test]
fn a_zero_outer_segment_hands_its_cap_down() {
    let chart = Chart::new(360, 240)
        .stacked(true)
        .series(Series::bar("a", vec![5.0, 5.0]))
        .series(Series::bar("b", vec![3.0, 3.0]));
    // Mid-morph, series b passes through 0 in the first category.
    let state = ChartState::from_values(vec![vec![5.0, 5.0], vec![0.0, 3.0]]);
    let l = chart.layout_with_state(&state).unwrap();
    assert_eq!(l.series[0].bar_round, vec![true, false]);
    assert_eq!(l.series[1].bar_round, vec![false, true]);
}

#[test]
fn grouped_bars_grow_and_new_bars_rise() {
    let old = Chart::new(360, 240).series(Series::bar("a", vec![4.0, 6.0]));
    let new = Chart::new(360, 240).series(Series::bar("a", vec![5.0, 2.0, 7.0]));
    let from = new.transition_from(&old).unwrap();
    assert_eq!(from.values, vec![vec![4.0, 6.0, 0.0]]);
}

#[test]
#[cfg_attr(miri, ignore = "renders many frames; too slow under Miri")]
fn bubbles_grow_from_zero_with_intact_borders() {
    let chart = Chart::new(360, 240).series(Series::bubble("b", vec![2.0, 5.0, 3.0], vec![1.0, 9.0, 4.0]));
    let target = chart.layout().unwrap();
    let to = chart.state().unwrap();
    let from = chart.entry_state().unwrap();
    assert_eq!(from.marker_scale, vec![vec![0.0; 3]]);
    let border = target.theme.bubble_border_width;
    assert!(border > 0.0);
    for t in STEPS {
        let s = frame(&from, &to, Easing::Linear, t);
        let l = chart.layout_with_state(&s).unwrap();
        let g = &l.series[0];
        assert_eq!(g.points, target.series[0].points);
        for (r, want) in g.radii.iter().zip(&target.series[0].radii) {
            assert!((r - want * t).abs() < 1e-4, "t {t}");
        }
        // Each drawn bubble is a translucent body followed by a border of
        // the full theme width on the same circle, at every scale.
        let mut scene = VectorScene::default();
        chart.render_state_into(&s, &mut scene).unwrap();
        let cmds: Vec<(char, f32, f32)> = scene
            .commands()
            .iter()
            .filter_map(|c| match c {
                SceneCommand::Fill(f) => f.path.bounds().map(|b| ('f', b.x1 - b.x0, 0.0)),
                SceneCommand::Stroke(k) => k.path.bounds().map(|b| ('s', b.x1 - b.x0, k.style.width)),
                _ => None,
            })
            .collect();
        for r in g.radii.iter().filter(|&&r| r > 0.0) {
            let body = cmds
                .iter()
                .position(|&(k, w, _)| k == 'f' && (w - 2.0 * r).abs() < 1e-3);
            let edge = cmds
                .iter()
                .position(|&(k, w, sw)| k == 's' && (w - 2.0 * r).abs() < 1e-3 && sw == border);
            assert!(body.is_some() && edge == body.map(|b| b + 1), "t {t} r {r}");
        }
        if t == 0.0 {
            let p = target.series[0].points[1];
            assert!(l.hit_test(p.x, p.y).is_none());
        }
    }
}

#[test]
fn scatter_points_move_and_new_ones_grow() {
    let old = Chart::new(360, 240)
        .x_axis(Axis::new().min(0.0).max(10.0))
        .series(Series::scatter("s", vec![1.0, 2.0]).with_x(vec![1.0, 2.0]));
    let new = Chart::new(360, 240)
        .x_axis(Axis::new().min(0.0).max(10.0))
        .series(Series::scatter("s", vec![5.0, 6.0, 7.0]).with_x(vec![5.0, 6.0, 7.0]));
    let from = new.transition_from(&old).unwrap();
    assert_eq!(from.values, vec![vec![1.0, 2.0, 7.0]]);
    assert_eq!(from.xs, vec![vec![1.0, 2.0, 7.0]]);
    assert_eq!(from.marker_scale, vec![vec![1.0, 1.0, 0.0]]);
    let to = new.state().unwrap();
    let mid = frame(&from, &to, Easing::Linear, 0.5);
    let l = new.layout_with_state(&mid).unwrap();
    let xs = l.x_scale;
    assert_eq!(l.series[0].points[0].x, xs.map(3.0).unwrap());
    assert_eq!(l.series[0].radii[2], l.theme.point_radius * 0.5);
}

/// The total angle swept by the drawn slices.
fn swept(chart: &Chart, s: &ChartState) -> f32 {
    let l = chart.layout_with_state(s).unwrap();
    let pie = l.pie.unwrap();
    pie.slices.iter().map(|s| s.end - s.start).sum()
}

#[test]
#[cfg_attr(miri, ignore = "renders many frames; too slow under Miri")]
fn donut_sweeps_clockwise_from_twelve() {
    let chart = Chart::new(320, 240)
        .categories(["A", "B", "C"])
        .series(Series::donut("d", vec![50.0, 30.0, 20.0]));
    let to = chart.state().unwrap();
    for from in [chart.entry_state().unwrap(), to.with_reveal(0.0)] {
        for t in STEPS {
            let s = frame(&from, &to, Easing::Linear, t);
            let l = chart.layout_with_state(&s).unwrap();
            let pie = l.pie.as_ref().unwrap();
            assert!((pie.slices[0].start + FRAC_PI_2).abs() < 1e-5);
            assert!((swept(&chart, &s) - t * TAU).abs() < 1e-4, "t {t}");
            // Slices keep their order and shares while sweeping.
            for w in pie.slices.windows(2) {
                assert!((w[0].end - w[1].start).abs() < 1e-5);
            }
            let mut scene = VectorScene::default();
            chart.render_state_into(&s, &mut scene).unwrap();
        }
    }
}

#[test]
#[cfg_attr(miri, ignore = "renders many frames; too slow under Miri")]
fn pie_weights_morph_as_a_full_circle() {
    let old = Chart::new(320, 240).series(Series::pie("p", vec![50.0, 50.0]));
    let new = Chart::new(320, 240).series(Series::pie("p", vec![10.0, 10.0, 80.0]));
    let from = new.transition_from(&old).unwrap();
    // Rescaled to the new total (100), the new slice starts at 0.
    assert_eq!(from.values, vec![vec![50.0, 50.0, 0.0]]);
    let to = new.state().unwrap();
    for t in STEPS {
        let s = frame(&from, &to, Easing::CubicInOut, t);
        assert!((swept(&new, &s) - TAU).abs() < 1e-4, "t {t}");
    }
}

#[test]
#[cfg_attr(miri, ignore = "renders many frames; too slow under Miri")]
fn single_slice_sweeps_to_a_clean_ring() {
    // One slice sweeping through 0°..360°: every frame's outline stays in
    // the ring, and the last frame is the full ring.
    let chart = Chart::new(240, 240).series(Series::donut("d", vec![1.0]));
    let to = chart.state().unwrap();
    let from = to.with_reveal(0.0);
    let l = chart.layout().unwrap();
    let pie = l.pie.as_ref().unwrap();
    let (c, outer, inner) = (pie.center, pie.outer, pie.inner);
    for k in 0..=50 {
        let t = k as f32 / 50.0;
        let s = frame(&from, &to, Easing::Linear, t);
        let mut scene = VectorScene::default();
        chart.render_state_into(&s, &mut scene).unwrap();
        for cmd in scene.commands() {
            let SceneCommand::Fill(f) = cmd else { continue };
            // Skip the canvas background.
            if f.path.bounds().is_some_and(|b| b.x1 - b.x0 > 2.0 * outer + 1.0) {
                continue;
            }
            for poly in f.path.flatten(0.1) {
                for q in &poly.points {
                    let r = (q.x - c.x).hypot(q.y - c.y);
                    assert!(q.x.is_finite() && q.y.is_finite());
                    assert!(r <= outer + 0.1 && r >= inner - 0.1, "t {t}: r {r}");
                }
            }
        }
    }
}

#[test]
#[cfg_attr(miri, ignore = "renders many frames; too slow under Miri")]
fn sparkline_reveal_carries_its_highlights() {
    let chart = Chart::sparkline(120, 28)
        .highlights(Highlights::ALL)
        .series(Series::line("s", vec![4.0, 9.0, 2.0, 7.0, 5.0]));
    let full = chart.layout().unwrap();
    let to = chart.state().unwrap();
    for t in STEPS {
        let s = to.with_reveal(t);
        let l = chart.layout_with_state(&s).unwrap();
        let edge = full.plot.x0 + t * full.plot.width();
        if t == 0.0 {
            assert!(l.highlights.is_empty());
            continue;
        }
        assert_eq!(l.highlights.len(), 3);
        assert!(l.highlights.iter().all(|d| d.center.x <= edge + 1e-3));
        // The last dot rides the cut.
        let last = l
            .highlights
            .iter()
            .find(|d| d.kind == chart_flat::layout::HighlightKind::Last);
        assert!((last.unwrap().center.x - edge).abs() < 1e-3 || t == 1.0);
    }
    // The baseline rise moves the dots with the line.
    let rise = chart.entry_state().unwrap();
    let l = chart.layout_with_state(&rise).unwrap();
    let floor = l.series[0].points[0].y;
    assert!(l.highlights.iter().all(|d| (d.center.y - floor).abs() < 1e-3));
}

#[test]
fn entry_state_uses_the_drawn_baseline() {
    let log = Chart::new(300, 200)
        .y_axis(Axis::new().kind(ScaleKind::Log))
        .series(Series::bar("b", vec![10.0, 1000.0]));
    let lo = log.layout().unwrap().y_scale.domain().0;
    assert_eq!(log.entry_state().unwrap().values, vec![vec![lo, lo]]);
    let positive = Chart::new(300, 200)
        .y_axis(Axis::new().min(50.0).max(100.0))
        .series(Series::line("l", vec![60.0, 70.0]));
    assert_eq!(positive.entry_state().unwrap().values, vec![vec![50.0, 50.0]]);
}

#[test]
fn hostile_states_never_break_geometry() {
    let chart = Chart::new(300, 200)
        .series(Series::line("l", vec![1.0, 2.0, 3.0]))
        .series(Series::bubble("b", vec![1.0, 2.0], vec![1.0, 2.0]));
    let bad = ChartState {
        values: vec![vec![f64::NAN, f64::MAX, -f64::MAX], vec![f64::INFINITY]],
        xs: vec![vec![f64::NAN, f64::MIN, f64::MAX], vec![1.0, f64::NAN]],
        marker_scale: vec![vec![], vec![f32::NAN, f32::INFINITY]],
        opacity: vec![f32::NAN, -1.0],
        reveal: f32::NAN,
        visibility: vec![f32::NAN, f32::INFINITY],
        y_domain: Some((f64::NAN, f64::INFINITY)),
        x_domain: Some((f64::NEG_INFINITY, 0.0)),
        y2_domain: Some((f64::NAN, -1.0)),
        plot: Some(Rect {
            x0: f32::NAN,
            y0: 0.0,
            x1: f32::INFINITY,
            y1: 10.0,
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
    let l = chart.layout_with_state(&bad).unwrap();
    for g in &l.series {
        assert!(g.points.iter().all(|p| p.x.is_finite() && p.y.is_finite()));
        assert!(g.radii.iter().all(|r| r.is_finite() && *r >= 0.0));
    }
    let mut scene = VectorScene::default();
    chart.render_state_into(&bad, &mut scene).unwrap();
    // Interpolating with hostile endpoints stays finite and in range.
    let mut out = ChartState::default();
    out.lerp_into(&bad, &chart.state().unwrap(), 0.5);
    assert!(out.values.iter().flatten().all(|v| v.is_finite()));
    assert!(out.marker_scale.iter().flatten().all(|m| (0.0..=2.0).contains(m)));
    assert!((0.0..=1.0).contains(&out.reveal));
}

#[test]
#[cfg_attr(miri, ignore = "renders many frames; too slow under Miri")]
fn pie_frame_stays_put_while_slices_move() {
    // Early in the sweep only right-hand slices are drawn; the pie must not
    // grow into the room the left-hand labels need, and no legend may
    // appear mid-animation.
    let old = Chart::new(360, 240)
        .categories(["Video", "Images", "Docs", "Code", "Logs"])
        .series(Series::pie("p", vec![5.0, 5.0, 10.0, 30.0, 50.0]));
    let new = Chart::new(360, 240)
        .categories(["Video", "Images", "Docs", "Code", "Logs"])
        .series(Series::pie("p", vec![46.0, 27.0, 14.0, 9.0, 4.0]));
    let to = new.state().unwrap();
    let data = new.layout().unwrap();
    let frame = data.pie.as_ref().unwrap();
    for from in [
        new.entry_state().unwrap(),
        to.with_reveal(0.0),
        new.transition_from(&old).unwrap(),
    ] {
        for t in STEPS {
            let s = frame_at(&from, &to, t);
            let l = new.layout_with_state(&s).unwrap();
            let pie = l.pie.as_ref().unwrap();
            assert_eq!(
                (pie.center, pie.outer, pie.inner),
                (frame.center, frame.outer, frame.inner),
                "t {t}"
            );
            assert_eq!(l.legend.len(), data.legend.len(), "t {t}");
            // Labels never leave the canvas.
            for label in &l.labels {
                assert!(label.bounds.x0 >= -0.5 && label.bounds.x1 <= 360.5, "t {t}: {label:?}");
            }
        }
    }
}

/// [`frame`] with the default easing.
fn frame_at(from: &ChartState, to: &ChartState, t: f32) -> ChartState {
    frame(from, to, Easing::CubicInOut, t)
}
