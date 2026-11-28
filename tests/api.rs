//! Basic scene emission, outputs, hit testing, animation and text layout
//! through a host outliner.

use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use chart_flat::svg_flat::{
    Color, GlyphOutliner, Path, Pixmap, Rasterizer, SceneCommand, SvgDocument, TextOutline, TextRequest, VectorScene,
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
    assert!((a.y0 - b.y1).abs() < 1e-3, "b sits on a");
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
    assert!((title.width - 3.5 * 16.0).abs() < 0.5, "{}", title.width);
    let with_text = chart.to_scene().unwrap().commands().len();
    let without = sample().to_scene().unwrap().commands().len();
    assert!(with_text > without);
}

#[test]
fn long_category_labels_rotate_without_overlap() {
    let cats: Vec<String> = (0..24).map(|i| format!("category number {i}")).collect();
    let chart = Chart::new(500, 300)
        .categories(cats)
        .series(Series::bar("v", (0..24).map(f64::from).collect::<Vec<_>>()));
    let layout = chart.layout().unwrap();
    assert_ne!(layout.x_label_rotation, 0.0);
    let gap_needed = layout.theme.tick_size * chart_flat::layout::LINE_HEIGHT;
    let xs: Vec<f32> = layout
        .labels
        .iter()
        .filter(|l| l.rotation == layout.x_label_rotation)
        .map(|l| l.x)
        .collect();
    let sin = layout.x_label_rotation.abs().to_radians().sin();
    for w in xs.windows(2) {
        assert!((w[1] - w[0]) * sin >= gap_needed - 1e-3);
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
