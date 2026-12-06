//! The base / overlay split: `render_overlay_into` composited over
//! `render_base_into` reproduces `render_state_into`, and paints only
//! inside `overlay_bounds`.

#[path = "support/vector_font.rs"]
mod vector_font;

use std::sync::Arc;

use chart_flat::svg_flat::{Color, Pixmap, RasterOptions, Rasterizer, Rect, VectorScene};
use chart_flat::{Chart, ChartState, Hover, Series, Theme};

/// Largest per-channel difference allowed between the composite and the
/// whole frame: anti-aliased edges drawn over transparency are stored as
/// straight-alpha RGBA8 and rounded twice.
const TOLERANCE: u8 = 2;

fn font() -> chart_flat::SharedOutliner {
    Arc::new(vector_font::VectorFont::new())
}

fn raster(scene: &VectorScene) -> Pixmap {
    let mut pm = Pixmap::empty();
    Rasterizer::new()
        .render_into(scene, &mut pm, &RasterOptions::default())
        .unwrap();
    pm
}

struct Frames {
    whole: Pixmap,
    base: Pixmap,
    overlay: Pixmap,
    bounds: Option<Rect>,
}

fn frames(chart: &Chart, state: &ChartState) -> Frames {
    let mut scene = VectorScene::new(0, 0, Vec::new());
    chart.render_state_into(state, &mut scene).unwrap();
    let whole = raster(&scene);
    chart.render_base_into(state, &mut scene).unwrap();
    let base = raster(&scene);
    chart.render_overlay_into(state, &mut scene).unwrap();
    let overlay = raster(&scene);
    let bounds = chart.overlay_bounds(state).unwrap();
    Frames {
        whole,
        base,
        overlay,
        bounds,
    }
}

/// Straight-alpha source-over of `top` on `bottom` (float-to-`u8` casts
/// saturate).
fn over(top: [u8; 4], bottom: [u8; 4]) -> [u8; 4] {
    let sa = f32::from(top[3]) / 255.0;
    let da = f32::from(bottom[3]) / 255.0;
    let oa = sa + da * (1.0 - sa);
    let mut out = [0u8; 4];
    for k in 0..3 {
        let c = if oa > 0.0 {
            (f32::from(top[k]) * sa + f32::from(bottom[k]) * da * (1.0 - sa)) / oa
        } else {
            0.0
        };
        out[k] = c.round() as u8;
    }
    out[3] = (oa * 255.0).round() as u8;
    out
}

fn inside(b: Option<Rect>, x: u32, y: u32) -> bool {
    b.is_some_and(|b| {
        let (x, y) = (x as f32 + 0.5, y as f32 + 0.5);
        x > b.x0 && x < b.x1 && y > b.y0 && y < b.y1
    })
}

/// Checks the split for `chart` drawn with `state`; returns how many
/// pixels the overlay paints.
fn check(name: &str, chart: &Chart, state: &ChartState) -> usize {
    let f = frames(chart, state);
    let (w, h) = (f.whole.width(), f.whole.height());
    assert_eq!((f.base.width(), f.base.height()), (w, h), "{name}");
    assert_eq!((f.overlay.width(), f.overlay.height()), (w, h), "{name}");
    if let Some(b) = f.bounds {
        // Whole pixels, inside the canvas.
        for v in [b.x0, b.y0, b.x1, b.y1] {
            assert_eq!(v, v.round(), "{name}: {b:?}");
        }
        assert!(
            b.x0 >= 0.0 && b.y0 >= 0.0 && b.x1 <= w as f32 && b.y1 <= h as f32,
            "{name}: {b:?}"
        );
        assert!(b.x1 > b.x0 && b.y1 > b.y0, "{name}: {b:?}");
    }
    let px = |pm: &Pixmap, x: u32, y: u32| {
        let i = ((y * w + x) * 4) as usize;
        let d = pm.data();
        [d[i], d[i + 1], d[i + 2], d[i + 3]]
    };
    let mut painted = 0;
    for y in 0..h {
        for x in 0..w {
            let o = px(&f.overlay, x, y);
            if o[3] > 0 {
                painted += 1;
                assert!(
                    inside(f.bounds, x, y),
                    "{name}: overlay paints ({x}, {y}) outside {:?}",
                    f.bounds
                );
            }
            let whole = px(&f.whole, x, y);
            let base = px(&f.base, x, y);
            if whole != base {
                assert!(
                    inside(f.bounds, x, y),
                    "{name}: frame changes at ({x}, {y}) outside {:?}",
                    f.bounds
                );
            }
            let got = over(o, base);
            assert!(
                (0..4).all(|k| got[k].abs_diff(whole[k]) <= TOLERANCE),
                "{name}: ({x}, {y}) composite {got:?} != frame {whole:?} (base {base:?}, overlay {o:?})"
            );
        }
    }
    painted
}

/// Checks every mark of `chart` focused in turn (full strength, with its
/// tooltip), then the first one at half strength; returns the total of
/// painted pixels.
fn check_marks(name: &str, chart: &Chart) -> usize {
    let order = chart.mark_order().unwrap();
    assert!(!order.is_empty(), "{name}");
    let mut painted = 0;
    for &mark in &order {
        let focused = chart.clone().focus_mark(Some(mark));
        let state = focused.state().unwrap();
        assert!(!state.hover.is_empty(), "{name}: {mark:?}");
        painted += check(&format!("{name} {mark:?}"), &focused, &state);
    }
    let focused = chart.clone().focus_mark(Some(order[0]));
    let mut state = focused.state().unwrap();
    for h in &mut state.hover {
        h.amount = 0.5;
    }
    painted + check(&format!("{name} half"), &focused, &state)
}

fn bars() -> Chart {
    Chart::new(320, 200)
        .glyph_outliner(font())
        .title("Visits")
        .categories(["Mon", "Tue", "Wed"])
        .series(Series::bar("a", vec![3.0, 5.0, 4.0]))
        .series(Series::bar("b", vec![2.0, -1.0, 6.0]))
}

#[test]
fn overlay_over_base_matches_the_frame_for_bars() {
    assert!(check_marks("bars", &bars()) > 0);
    assert!(check_marks("stacked", &bars().stacked(true)) > 0);
    let h = Chart::horizontal_bar_chart(300, 200, ["n", "s", "e"], [("v", [3.0, 1.0, 2.0])]).glyph_outliner(font());
    assert!(check_marks("horizontal", &h) > 0);
}

#[test]
fn overlay_over_base_matches_the_frame_for_lines_and_points() {
    let lines = Chart::new(320, 200)
        .glyph_outliner(font())
        .categories(["a", "b", "c", "d"])
        .series(Series::line("l", vec![1.0, 3.0, 2.0, 4.0]))
        .series(Series::area("r", vec![2.0, 1.0, 3.0, 2.5]));
    assert!(check_marks("lines", &lines) > 0);
    let scatter = Chart::new(320, 200)
        .glyph_outliner(font())
        .series(Series::scatter("s", vec![1.0, 2.0, 3.0]).with_x(vec![1.0, 5.0, 3.0]))
        .series(Series::bubble("b", vec![2.0, 1.0], vec![4.0, 9.0]).with_x(vec![2.0, 4.0]));
    assert!(check_marks("scatter", &scatter) > 0);
    let radar = Chart::new(320, 240)
        .glyph_outliner(font())
        .categories(["a", "b", "c", "d", "e"])
        .series(Series::radar("r", vec![3.0, 4.0, 2.0, 5.0, 1.0]));
    assert!(check_marks("radar", &radar) > 0);
}

#[test]
fn overlay_over_base_matches_the_frame_for_slices() {
    let pie = Chart::new(400, 300)
        .glyph_outliner(font())
        .categories(["a", "b", "c", "d"])
        .series(Series::pie("p", vec![10.0, 20.0, 30.0, 40.0]));
    assert!(check_marks("pie", &pie) > 0);
    let donut = Chart::donut_chart(400, 300, ["x", "y", "z"], [5.0, 3.0, 2.0]).glyph_outliner(font());
    assert!(check_marks("donut", &donut) > 0);
    let polar = Chart::new(400, 300)
        .glyph_outliner(font())
        .categories(["a", "b", "c"])
        .series(Series::polar_area("p", vec![3.0, 5.0, 2.0]));
    assert!(check_marks("polar", &polar) > 0);
    // A single slice is a full ring that never grows.
    let whole = Chart::new(300, 200)
        .categories(["all"])
        .series(Series::pie("p", vec![1.0]));
    check_marks("whole", &whole);
}

#[test]
fn overlay_follows_the_pointer_and_draws_the_focus_ring() {
    let theme = Theme {
        focus: Some(Color::rgba(20, 90, 220, 255)),
        ..Theme::default()
    };
    assert!(check_marks("ring", &bars().theme(theme.clone())) > 0);
    let pie = Chart::new(400, 300)
        .theme(theme)
        .categories(["a", "b", "c"])
        .series(Series::pie("p", vec![1.0, 2.0, 3.0]));
    assert!(check_marks("pie ring", &pie) > 0);
    // Pointer hover and tooltip, no focus.
    let chart = bars();
    let bar = chart.layout().unwrap().series[0].bars[1];
    let at = Some(((bar.x0 + bar.x1) / 2.0, bar.y0 + 2.0));
    let hovered = chart.hover_at(at).tooltip_at(at);
    let state = hovered.state().unwrap();
    assert!(!state.hover.is_empty());
    assert!(check("pointer", &hovered, &state) > 0);
}

#[test]
fn nothing_hovered_means_an_empty_overlay() {
    for chart in [bars(), bars().focus_mark(Some((7, 7)))] {
        let state = chart.state().unwrap();
        assert!(state.hover.is_empty());
        assert_eq!(chart.overlay_bounds(&state).unwrap(), None);
        assert_eq!(check("idle", &chart, &state), 0);
        let mut scene = VectorScene::new(0, 0, Vec::new());
        chart.render_overlay_into(&state, &mut scene).unwrap();
        assert!(scene.commands().is_empty());
        // The base is the whole idle frame.
        let f = frames(&chart, &state);
        assert_eq!(f.base.data(), f.whole.data());
    }
}

#[test]
fn the_overlay_is_small_and_the_base_ignores_hover() {
    let chart = bars();
    let idle = chart.state().unwrap();
    let mut scene = VectorScene::new(0, 0, Vec::new());
    chart.render_base_into(&idle, &mut scene).unwrap();
    let idle_base = raster(&scene);
    let focused = chart.clone().focus_mark(Some((0, 1)));
    let state = focused.state().unwrap();
    focused.render_base_into(&state, &mut scene).unwrap();
    assert_eq!(raster(&scene).data(), idle_base.data());
    // The overlay covers the bar and its tooltip, not the canvas.
    let b = focused.overlay_bounds(&state).unwrap().unwrap();
    assert!(b.width() * b.height() < 0.5 * 320.0 * 200.0, "{b:?}");
}

#[test]
fn hostile_hover_states_are_bounded() {
    let charts = [
        bars(),
        Chart::new(400, 300)
            .categories(["a", "b"])
            .series(Series::pie("p", vec![1.0, 2.0])),
        Chart::new(400, 300)
            .categories(["a", "b"])
            .series(Series::polar_area("p", vec![1.0, 2.0])),
    ];
    for chart in charts {
        let mut state = chart.state().unwrap();
        state.hover = [0.0, 1.0, f32::NAN, f32::INFINITY, -1.0, 1e30]
            .iter()
            .flat_map(|&amount| {
                [(0, 0), (0, 1), (1, 0), (usize::MAX, usize::MAX)].map(|(series, index)| Hover {
                    series,
                    index,
                    amount,
                })
            })
            .collect();
        let mut scene = VectorScene::new(0, 0, Vec::new());
        chart.render_base_into(&state, &mut scene).unwrap();
        chart.render_overlay_into(&state, &mut scene).unwrap();
        if let Some(b) = chart.overlay_bounds(&state).unwrap() {
            assert!(b.x0 >= 0.0 && b.y0 >= 0.0 && b.x1 <= 400.0 && b.y1 <= 300.0, "{b:?}");
        }
        check("hostile", &chart, &state);
    }
    // A broken chart errors in all three.
    let broken = Chart::new(0, 0).series(Series::line("l", vec![1.0]));
    let state = ChartState::default();
    let mut scene = VectorScene::new(0, 0, Vec::new());
    assert!(broken.render_base_into(&state, &mut scene).is_err());
    assert!(broken.render_overlay_into(&state, &mut scene).is_err());
    assert!(broken.overlay_bounds(&state).is_err());
}
