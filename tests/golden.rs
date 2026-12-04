//! Golden pixel tests: each chart below is rendered and compared with a
//! reviewed PNG under `tests/golden/`.
//!
//! Text is drawn with the deterministic vector font in
//! `tests/support/vector_font.rs`, so the images cover labels too. The
//! comparison allows small anti-aliasing differences (std's `sin` / `cos`
//! can differ in the last bit between platforms), not changed geometry.
//!
//! The `keyframes_*` tests render transitions at progress 0, 0.25, 0.5,
//! 0.75 and 1 (`tests/golden/keyframes/<chart>_t<ttt>.png`) and check that
//! the last frame is the static chart.
//!
//! To regenerate after an intentional, visually checked rendering change:
//!
//! ```sh
//! CHART_FLAT_BLESS=1 cargo test --test golden
//! ```

#[path = "support/vector_font.rs"]
mod vector_font;

use std::path::PathBuf;
use std::sync::Arc;

use chart_flat::svg_flat::image::decode_png;
use chart_flat::svg_flat::{Pixmap, RasterOptions, Rasterizer, VectorScene};
use chart_flat::{AnimationState, Annotation, Axis, Chart, ChartState, Easing, Highlights, Series, Theme};
use vector_font::VectorFont;

/// Largest per-channel difference that counts as anti-aliasing noise.
const CHANNEL_TOLERANCE: u8 = 16;

/// Most pixels (per million) allowed past the channel tolerance.
const MAX_BAD_PPM: usize = 500;

fn font() -> Arc<VectorFont> {
    Arc::new(VectorFont::new())
}

/// Renders `chart` and compares it with `tests/golden/<name>.png`.
fn check(name: &str, chart: &Chart) {
    compare(name, &chart.to_png().expect("render"));
}

/// Compares `png` with `tests/golden/<name>.png` (or writes it when
/// blessing).
fn compare(name: &str, png: &[u8]) {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/golden");
    let path = dir.join(format!("{name}.png"));
    let bless = std::env::var_os("CHART_FLAT_BLESS").is_some();
    // The published crate leaves the images out (crates.io caps a crate
    // at 10 MB): without the directory there is nothing to compare. In the
    // repository a single missing image still fails below.
    if !bless && !dir.is_dir() {
        return;
    }
    if bless {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, png).unwrap();
        return;
    }
    let expected = std::fs::read(&path)
        .unwrap_or_else(|e| panic!("{}: {e}; run with CHART_FLAT_BLESS=1 to create it", path.display()));
    let want = decode_png(&expected).expect("golden PNG decodes");
    let got = decode_png(png).expect("rendered PNG decodes");
    assert_eq!(
        (got.width(), got.height()),
        (want.width(), want.height()),
        "{name}: size changed"
    );
    let bad = got
        .data()
        .as_chunks::<4>()
        .0
        .iter()
        .zip(want.data().as_chunks::<4>().0)
        .filter(|(a, b)| a.iter().zip(b.iter()).any(|(x, y)| x.abs_diff(*y) > CHANNEL_TOLERANCE))
        .count();
    let pixels = (got.width() as usize * got.height() as usize).max(1);
    assert!(
        bad * 1_000_000 <= pixels * MAX_BAD_PPM,
        "{name}: {bad} of {pixels} pixels differ; if the change is intended, inspect it and re-bless"
    );
}

/// Progress values of the keyframe goldens.
const KEYFRAMES: [(f32, &str); 5] = [(0.0, "000"), (0.25, "025"), (0.5, "050"), (0.75, "075"), (1.0, "100")];

/// Renders `chart` drawing `state` to PNG bytes.
fn state_png(chart: &Chart, state: &ChartState) -> Vec<u8> {
    let mut scene = VectorScene::default();
    chart.render_state_into(state, &mut scene).expect("frame");
    let mut pixmap = Pixmap::empty();
    Rasterizer::new()
        .render_into(&scene, &mut pixmap, &RasterOptions::default())
        .expect("raster");
    pixmap.encode_png()
}

/// Checks the frames of `from → chart.state()` with `easing` at every
/// keyframe against `tests/golden/keyframes/<name>_t<ttt>.png`, and that
/// the last frame equals the static chart.
fn check_keyframes(name: &str, chart: &Chart, from: &ChartState, easing: Easing) {
    let to = chart.state().expect("state");
    for (t, tag) in KEYFRAMES {
        let mut anim = AnimationState::new(from.clone(), to.clone(), 1.0, easing);
        anim.advance(t);
        let png = state_png(chart, anim.state());
        compare(&format!("keyframes/{name}_t{tag}"), &png);
        if t == 1.0 {
            assert_eq!(
                png,
                chart.to_png().expect("render"),
                "{name}: the last frame is the chart"
            );
        }
    }
}

fn quarters() -> Vec<&'static str> {
    vec!["Q1", "Q2", "Q3", "Q4"]
}

/// The design manual's line and area example.
fn requests(theme: Theme) -> Chart {
    Chart::new(360, 240)
        .glyph_outliner(font())
        .theme(theme)
        .title("Requests")
        .x_axis(Axis::new().title("hour"))
        .series(Series::area("api", vec![3.0, 5.0, 4.0, 8.0, 6.0]))
        .series(Series::line("web", vec![2.0, f64::NAN, 3.5, 4.0, 7.0]))
}

/// The design manual's grouped bar example.
fn deploys(theme: Theme) -> Chart {
    Chart::new(360, 240)
        .glyph_outliner(font())
        .theme(theme)
        .title("Deploys per quarter")
        .categories(quarters())
        .series(Series::bar("North", vec![12.0, 18.0, 15.0, 22.0]))
        .series(Series::bar("South", vec![9.0, 14.0, 17.0, 19.0]))
        .series(Series::bar("West", vec![6.0, 8.0, 11.0, 13.0]))
}

/// The design manual's bubble example.
fn traffic(theme: Theme) -> Chart {
    let latency = vec![27.0, 29.0, 32.0, 54.0, 60.0, 63.0, 66.0, 84.0, 88.0];
    let cost = vec![54.0, 29.0, 13.0, 54.0, 83.0, 22.0, 15.0, 52.0, 48.0];
    let traffic = vec![30.0, 90.0, 12.0, 45.0, 100.0, 6.0, 1.5, 1.0, 2.0];
    let jobs_latency = vec![48.0, 50.0, 51.0, 53.0, 70.0, 71.0, 76.0, 85.0, 87.0];
    let jobs_cost = vec![68.0, 31.0, 41.0, 42.0, 84.0, 56.0, 79.0, 18.0, 65.0];
    let jobs_traffic = vec![50.0, 50.0, 30.0, 8.0, 50.0, 4.0, 50.0, 4.0, 1.0];
    Chart::new(360, 240)
        .glyph_outliner(font())
        .theme(theme)
        .title("Cost vs. latency, sized by traffic")
        .x_axis(Axis::new().title("p95 latency (ms)").min(0.0).max(100.0))
        .y_axis(Axis::new().min(0.0).max(100.0))
        .series(Series::bubble("Services", cost, traffic).with_x(latency))
        .series(Series::bubble("Jobs", jobs_cost, jobs_traffic).with_x(jobs_latency))
}

/// The design manual's donut example.
fn hours(theme: Theme) -> Chart {
    Chart::new(360, 240)
        .glyph_outliner(font())
        .theme(theme)
        .title("Hours by activity")
        .categories(["Build", "Test", "Docs"])
        .series(Series::donut("hours", vec![38.0, 24.0, 6.0]).center_text("68", "hours"))
}

#[test]
#[cfg_attr(miri, ignore = "full-canvas rasterization is too slow under Miri")]
fn line_and_area() {
    check("line_area", &requests(Theme::light()));
    check("line_area_dark", &requests(Theme::dark()));
}

#[test]
#[cfg_attr(miri, ignore = "full-canvas rasterization is too slow under Miri")]
fn line_area_with_gaps() {
    let nan = f64::NAN;
    let chart = Chart::new(360, 240)
        .glyph_outliner(font())
        .title("Latency with outages")
        .x_axis(Axis::new().title("minute"))
        .series(Series::area(
            "p50",
            vec![nan, 12.0, 14.0, 13.0, nan, nan, 18.0, 17.0, 19.0, nan, 16.0, 15.0],
        ))
        .series(Series::line(
            "p99",
            vec![30.0, 34.0, 31.0, nan, 38.0, 41.0, 39.0, 44.0, nan, 40.0, 42.0, 37.0],
        ))
        .series(
            Series::line(
                "spanned",
                vec![22.0, nan, 25.0, nan, 27.0, 26.0, nan, 29.0, 28.0, nan, 30.0, 31.0],
            )
            .span_gaps(true),
        )
        .annotation(Annotation::new(7.0, 44.0, "peak"));
    check("line_area_gaps", &chart);
}

#[test]
#[cfg_attr(miri, ignore = "full-canvas rasterization is too slow under Miri")]
fn grouped_bars() {
    check("bars_grouped", &deploys(Theme::light()));
    check("bars_grouped_dark", &deploys(Theme::dark()));
}

#[test]
#[cfg_attr(miri, ignore = "full-canvas rasterization is too slow under Miri")]
fn stacked_bars_with_negatives() {
    let chart = Chart::new(360, 240)
        .glyph_outliner(font())
        .title("Net revenue (stacked)")
        .stacked(true)
        .categories(quarters())
        .series(Series::bar("New", vec![8.0, 10.0, 12.0, 9.0]))
        .series(Series::bar("Expansion", vec![4.0, 5.0, 3.0, 6.0]))
        .series(Series::bar("Churn", vec![-3.0, -2.0, -4.0, -2.0]));
    check("bars_stacked", &chart);
}

#[test]
#[cfg_attr(miri, ignore = "full-canvas rasterization is too slow under Miri")]
fn scatter_and_bubbles() {
    let xs: Vec<f64> = (0..12).map(f64::from).collect();
    let chart = Chart::new(360, 240)
        .glyph_outliner(font())
        .title("Accounts")
        .series(
            Series::scatter(
                "trial",
                vec![3.0, 5.0, 4.0, 6.5, 5.5, 7.0, 6.0, 8.0, 7.5, 9.0, 8.5, 10.0],
            )
            .with_x(xs.clone()),
        )
        .series(
            Series::bubble(
                "paid",
                vec![2.0, 3.5, 6.0, 4.0, 8.0, 5.0, 9.5, 7.0, 4.5, 6.0, 10.5, 9.0],
                vec![1.0, 4.0, 9.0, 2.0, 16.0, 6.0, 25.0, 12.0, 3.0, 8.0, 30.0, 14.0],
            )
            .with_x(xs),
        );
    check("scatter_bubble", &chart);
    check("bubble_traffic", &traffic(Theme::light()));
    check("bubble_traffic_dark", &traffic(Theme::dark()));
}

#[test]
#[cfg_attr(miri, ignore = "full-canvas rasterization is too slow under Miri")]
fn pie_with_outside_labels() {
    let chart = Chart::new(360, 240)
        .glyph_outliner(font())
        .title("Storage by type")
        .categories(["Video", "Images", "Docs", "Code", "Logs", "Other"])
        .series(Series::pie("storage", vec![46.0, 27.0, 14.0, 9.0, 3.0, 1.0]));
    check("pie", &chart);
}

#[test]
#[cfg_attr(miri, ignore = "full-canvas rasterization is too slow under Miri")]
fn donuts() {
    check("donut", &hours(Theme::light()));
    check("donut_dark", &hours(Theme::dark()));
}

#[test]
#[cfg_attr(miri, ignore = "full-canvas rasterization is too slow under Miri")]
fn crowded_labels() {
    let regions = [
        "North America",
        "South America",
        "Western Europe",
        "Eastern Europe",
        "Middle East",
        "South Asia",
        "East Asia",
        "Oceania",
    ];
    let rotated = Chart::new(360, 240)
        .glyph_outliner(font())
        .title("Labels wider than their band rotate 45°")
        .categories(regions)
        .series(Series::bar(
            "users",
            vec![42.0, 18.0, 35.0, 22.0, 15.0, 28.0, 39.0, 11.0],
        ));
    check("labels_rotated", &rotated);
    let hours: Vec<String> = (0..48).map(|h| format!("{:02}:{:02}", h / 2, (h % 2) * 30)).collect();
    let load: Vec<f64> = (0..48)
        .map(|i| 20.0 + 13.0 * (f64::from(i) / 7.0).sin() + f64::from(i % 5))
        .collect();
    let thinned = Chart::new(360, 240)
        .glyph_outliner(font())
        .title("Dense labels thin to a regular step")
        .categories(hours)
        .series(Series::bar("load", load));
    check("labels_thinned", &thinned);
}

#[test]
#[cfg_attr(miri, ignore = "full-canvas rasterization is too slow under Miri")]
fn sparklines() {
    let data = vec![4.0, 6.0, 5.0, 9.0, 7.0, 3.0, 8.0, 10.0, 6.0, 7.5, 9.0, 8.0];
    check(
        "sparkline_line",
        &Chart::sparkline(120, 28)
            .highlights(Highlights::ALL)
            .series(Series::line("cpu", data.clone())),
    );
    check(
        "sparkline_area",
        &Chart::sparkline(120, 28).series(Series::area("mem", data.clone())),
    );
    check(
        "sparkline_bar_dark",
        &Chart::sparkline(120, 28)
            .theme(Theme::dark())
            .highlights(Highlights {
                max: true,
                ..Highlights::NONE
            })
            .series(Series::bar("req", data)),
    );
}

#[test]
#[cfg_attr(miri, ignore = "full-canvas rasterization is too slow under Miri")]
fn keyframes_line_area() {
    // Rising from the baseline while drawing from left to right.
    let chart = requests(Theme::light());
    let from = chart.entry_state().expect("entry").with_reveal(0.0);
    check_keyframes("line_area", &chart, &from, Easing::CubicOut);
}

#[test]
#[cfg_attr(miri, ignore = "full-canvas rasterization is too slow under Miri")]
fn keyframes_stacked_bars() {
    // Positive stacks grow up and the negative one down, from zero.
    let chart = Chart::new(360, 240)
        .glyph_outliner(font())
        .title("Net revenue (stacked)")
        .stacked(true)
        .categories(quarters())
        .series(Series::bar("New", vec![8.0, 10.0, 12.0, 9.0]))
        .series(Series::bar("Expansion", vec![4.0, 5.0, 3.0, 6.0]))
        .series(Series::bar("Churn", vec![-3.0, -2.0, -4.0, -2.0]));
    let from = chart.entry_state().expect("entry");
    check_keyframes("bars_stacked", &chart, &from, Easing::QuartOut);
}

#[test]
#[cfg_attr(miri, ignore = "full-canvas rasterization is too slow under Miri")]
fn keyframes_bubbles() {
    // Radii grow from 0 with their borders.
    let chart = traffic(Theme::light());
    let from = chart.entry_state().expect("entry");
    check_keyframes("bubbles", &chart, &from, Easing::CubicOut);
}

#[test]
#[cfg_attr(miri, ignore = "full-canvas rasterization is too slow under Miri")]
fn keyframes_donut() {
    // A clockwise sweep from 12 o'clock.
    let chart = hours(Theme::light());
    let from = chart.entry_state().expect("entry");
    check_keyframes("donut", &chart, &from, Easing::CubicOut);
}

#[test]
#[cfg_attr(miri, ignore = "full-canvas rasterization is too slow under Miri")]
fn partial_arcs() {
    // A gauge arching over the top, from 9 o'clock to 3 o'clock.
    let gauge = Chart::new(360, 240)
        .glyph_outliner(font())
        .title("Disk used")
        .categories(["Used", "Free"])
        .series(
            Series::donut("disk", vec![72.0, 28.0])
                .rotation_deg(-180.0)
                .circumference_deg(180.0)
                .center_text("72%", "of 2 TB"),
        );
    check("gauge_half", &gauge);
    // Three quarters of a donut, from 12 o'clock.
    let three_quarters = Chart::new(360, 240)
        .glyph_outliner(font())
        .title("Hours by activity, 270°")
        .categories(["Build", "Test", "Docs"])
        .series(Series::donut("hours", vec![38.0, 24.0, 6.0]).circumference_deg(270.0));
    check("donut_270", &three_quarters);
    // The right half of a pie, counter-clockwise from 6 o'clock.
    let half = Chart::new(360, 240)
        .glyph_outliner(font())
        .title("Storage, right half")
        .categories(["Video", "Images", "Docs", "Code"])
        .series(
            Series::pie("storage", vec![46.0, 27.0, 14.0, 9.0])
                .rotation_deg(90.0)
                .circumference_deg(-180.0),
        );
    check("pie_half", &half);
}

#[test]
#[cfg_attr(miri, ignore = "full-canvas rasterization is too slow under Miri")]
fn hidden_series_legend() {
    // "South" is hidden: muted and struck through in the legend, not drawn,
    // and the remaining bars close the gap.
    check("legend_hidden_bars", &deploys(Theme::light()).hidden_series(&[1]));
    check("legend_hidden_bars_dark", &deploys(Theme::dark()).hidden_series(&[1]));
    // A hidden pie slice: the others share the circle and the percentages.
    let pie = Chart::new(360, 240)
        .glyph_outliner(font())
        .title("Storage by type")
        .legend(chart_flat::LegendMode::Show)
        .categories(["Video", "Images", "Docs", "Code", "Logs", "Other"])
        .series(Series::pie("storage", vec![46.0, 27.0, 14.0, 9.0, 3.0, 1.0]))
        .hidden_slices(&[0]);
    check("legend_hidden_slice", &pie);
}

#[test]
#[cfg_attr(miri, ignore = "full-canvas rasterization is too slow under Miri")]
fn tooltips() {
    // On a bar: right of it and above.
    let bars = deploys(Theme::light());
    let bar = bars.layout().unwrap().series[0].bars[1];
    check(
        "tooltip_bar",
        &bars.tooltip_at(Some(((bar.x0 + bar.x1) / 2.0, bar.y0 + 6.0))),
    );
    // Near the right edge: flipped to the left of the point.
    let lines = requests(Theme::dark());
    let p = *lines.layout().unwrap().series[0].points.last().unwrap();
    check("tooltip_line_right_edge_dark", &lines.tooltip_at(Some((p.x, p.y))));
    // At the top-left corner of the plot: right of the point and below it.
    let corners = Chart::new(360, 240)
        .glyph_outliner(font())
        .title("Corners")
        .x_axis(Axis::new().min(0.0).max(100.0))
        .y_axis(Axis::new().min(0.0).max(100.0))
        .series(
            Series::bubble("c", vec![100.0, 100.0, 0.0, 0.0], vec![4.0, 1.0, 1.0, 1.0])
                .with_x(vec![0.0, 100.0, 0.0, 100.0]),
        );
    let q = corners.layout().unwrap().series[0].points[0];
    check("tooltip_bubble_corner", &corners.tooltip_at(Some((q.x, q.y))));
    // A slice: category, value and share.
    let donut = hours(Theme::light());
    let anchor = donut.layout().unwrap().hit_test(180.0, 60.0).map(|h| h.anchor).unwrap();
    check("tooltip_donut", &donut.tooltip_at(Some((anchor.x, anchor.y))));
    // A tiny canvas: the padding shrinks and the text is shortened.
    let tiny = Chart::new(140, 90)
        .glyph_outliner(font())
        .categories(["A rather long category name"])
        .series(Series::bar("a series with a long name", vec![3.0]));
    let bar = tiny.layout().unwrap().series[0].bars[0];
    check(
        "tooltip_tiny",
        &tiny.tooltip_at(Some(((bar.x0 + bar.x1) / 2.0, bar.y0 + 2.0))),
    );
}

#[test]
#[cfg_attr(miri, ignore = "full-canvas rasterization is too slow under Miri")]
fn keyframes_legend_toggle() {
    // Hiding "North" (the tallest): it fades and narrows out of each group
    // while the others close the gap and the axis shrinks to fit them.
    let shown = deploys(Theme::light());
    let hidden = shown.clone().hidden_series(&[0]);
    let from = hidden.transition_from(&shown).expect("transition");
    check_keyframes("legend_toggle", &hidden, &from, Easing::CubicInOut);
}

#[test]
#[cfg_attr(miri, ignore = "full-canvas rasterization is too slow under Miri")]
fn hover_states() {
    // Index mode on lines: both series in one card, crosshair and halos.
    let lines = requests(Theme::light());
    let p = lines.layout().unwrap().series[0].points[3];
    check("hover_line_index", &lines.pointer_at(Some((p.x, p.y))));
    let dark = requests(Theme::dark());
    let p = dark.layout().unwrap().series[0].points[1];
    check("hover_line_index_dark", &dark.pointer_at(Some((p.x, p.y))));
    // Grouped bars: the hovered category's bars lighten, one card.
    let bars = deploys(Theme::light());
    let r = bars.layout().unwrap().series[1].bars[2];
    check(
        "hover_bars_index",
        &bars.pointer_at(Some(((r.x0 + r.x1) / 2.0, r.y0 + 4.0))),
    );
    // A donut slice pops out; the card stays off the center callout.
    let donut = hours(Theme::light());
    let anchor = donut.layout().unwrap().hit_test(180.0, 60.0).map(|h| h.anchor).unwrap();
    check("hover_donut_pop", &donut.pointer_at(Some((anchor.x, anchor.y))));
    // Overlapping bubbles: the hovered one gets a halo, nearest mode.
    let bubbles = traffic(Theme::light());
    let q = bubbles.layout().unwrap().series[0].points[3];
    check("hover_bubble", &bubbles.pointer_at(Some((q.x, q.y))));
}

#[test]
#[cfg_attr(miri, ignore = "full-canvas rasterization is too slow under Miri")]
fn keyframes_hover() {
    // Hover moving from one point to another: the old halo fades out as
    // the new one grows, the crosshair sliding between them, and the card
    // follows the more strongly hovered point (fading through the switch)
    // instead of showing the destination from the first frame.
    let chart = requests(Theme::light());
    let pts = chart.layout().unwrap().series[0].points.clone();
    let from = chart
        .clone()
        .hover_at(Some((pts[1].x, pts[1].y)))
        .state()
        .expect("state");
    let to_chart = chart.pointer_at(Some((pts[3].x, pts[3].y)));
    check_keyframes("hover_move", &to_chart, &from, Easing::CubicOut);
}

#[test]
#[cfg_attr(miri, ignore = "full-canvas rasterization is too slow under Miri")]
fn axes_and_labelling() {
    use chart_flat::{Align, AxisId, AxisPosition, LegendPosition, NumberFormat};
    // Dual axes: revenue in compact dollars on the left, margin in percent
    // on the right; dashed gridlines, tick marks, a border, a centered
    // title and subtitle, the legend at the bottom.
    let dual = Chart::new(420, 280)
        .glyph_outliner(font())
        .title("Revenue and margin")
        .subtitle("FY2026, by quarter")
        .title_align(Align::Center)
        .legend_position(LegendPosition::Bottom)
        .legend_align(Align::Center)
        .categories(["Q1", "Q2", "Q3", "Q4"])
        .y_axis(
            Axis::new()
                .format(NumberFormat::Currency('$'))
                .grid_dash(&[4.0, 3.0])
                .tick_marks(5.0, 1.0)
                .border(1.0, None, &[]),
        )
        .y2_axis(Axis::new().format(NumberFormat::Percent).suggested_max(0.3))
        .series(Series::bar("revenue", vec![120_000.0, 180_000.0, 150_000.0, 210_000.0]))
        .series(Series::line("margin", vec![0.12, 0.18, 0.15, 0.22]).y_axis(AxisId::Secondary));
    check("axes_dual", &dual);
    // The x axis on top, the y axis reversed and on the right, multiline
    // category labels, grace headroom, the legend on the right.
    let flipped = Chart::new(420, 280)
        .glyph_outliner(font())
        .title("Ranking (1 is best)")
        .legend_position(LegendPosition::Right)
        .categories(["Week\n1", "Week\n2", "Week\n3", "Week\n4", "Week\n5"])
        .x_axis(
            Axis::new()
                .kind(chart_flat::ScaleKind::Categorical)
                .position(AxisPosition::Top),
        )
        .y_axis(
            Axis::new()
                .reverse(true)
                .position(AxisPosition::Right)
                .min(1.0)
                .max(10.0),
        )
        .series(Series::line("team a", vec![5.0, 3.0, 2.0, 2.0, 1.0]))
        .series(Series::line("team b", vec![8.0, 7.0, 9.0, 6.0, 4.0]));
    check("axes_flipped", &flipped);
    // Compact numbers, grace and a suggested minimum.
    let compact = Chart::new(420, 260)
        .glyph_outliner(font())
        .title("Monthly active users")
        .y_axis(Axis::new().format(NumberFormat::Compact).grace(0.2).suggested_min(0.0))
        .series(Series::area("users", vec![1.2e6, 1.5e6, 1.4e6, 2.1e6, 2.6e6, 2.4e6]));
    check("axes_compact_grace", &compact);
}

#[test]
#[cfg_attr(miri, ignore = "full-canvas rasterization is too slow under Miri")]
fn time_axes() {
    use chart_flat::TimeUnit;
    // A year of weekly points in milliseconds: calendar month ticks.
    let jan = 1_704_067_200_000.0; // 2024-01-01
    let week = 7.0 * 86_400_000.0;
    let xs: Vec<f64> = (0..52).map(|i| jan + f64::from(i) * week).collect();
    let ys: Vec<f64> = (0..52).map(|i| 50.0 + 20.0 * (f64::from(i) / 8.0).sin()).collect();
    let time = Chart::new(420, 260)
        .glyph_outliner(font())
        .title("Weekly signups, 2024")
        .x_axis(Axis::time().time_unit(TimeUnit::Milliseconds))
        .series(Series::line("signups", ys).with_x(xs));
    check("time_months", &time);
    // Trading days with weekend gaps: a time series spaces them evenly.
    let day = 86_400.0;
    let start = 1_704_153_600.0; // 2024-01-02, a Tuesday
    let days: Vec<f64> = (0..30)
        .map(|i| start + f64::from(i) * day)
        .filter(|t| {
            let weekday = ((t / day).floor() as i64 + 4).rem_euclid(7); // 0 = Sunday
            weekday != 0 && weekday != 6
        })
        .collect();
    let prices: Vec<f64> = (0..days.len())
        .map(|i| 100.0 + (i as f64 * 0.7).sin() * 6.0 + i as f64 * 0.4)
        .collect();
    let series = Chart::new(420, 260)
        .glyph_outliner(font())
        .title("Closing price (trading days)")
        .x_axis(Axis::timeseries())
        .series(Series::line("close", prices).with_x(days));
    check("timeseries_trading_days", &series);
}

/// The design manual's radar example.
fn radar(theme: Theme) -> Chart {
    Chart::new(380, 300)
        .glyph_outliner(font())
        .theme(theme)
        .title("Car comparison")
        .categories(["Speed", "Power", "Range", "Comfort", "Safety", "Price"])
        .series(Series::radar("Model A", vec![65.0, 59.0, 90.0, 81.0, 56.0, 55.0]))
        .series(Series::radar("Model B", vec![28.0, 48.0, 40.0, 19.0, 96.0, 27.0]))
}

/// The design manual's polar area example.
fn wind(theme: Theme) -> Chart {
    Chart::new(380, 300)
        .glyph_outliner(font())
        .theme(theme)
        .title("Wind by direction")
        .categories(["N", "NE", "E", "SE", "S", "SW", "W", "NW"])
        .series(Series::polar_area(
            "hours",
            vec![11.0, 16.0, 7.0, 3.0, 14.0, 9.0, 12.0, 5.0],
        ))
}

#[test]
#[cfg_attr(miri, ignore = "full-canvas rasterization is too slow under Miri")]
fn radial_charts() {
    check("radar", &radar(Theme::light()));
    check("radar_dark", &radar(Theme::dark()));
    check("polar_area", &wind(Theme::light()));
    check("polar_area_dark", &wind(Theme::dark()));
    // Hover: a radar vertex grows in its halo with the nearest tooltip; a
    // polar slice grows outward.
    let r = radar(Theme::light());
    let p = r.layout().unwrap().series[0].points[2];
    check("radar_hover", &r.pointer_at(Some((p.x, p.y))));
    let pa = wind(Theme::light());
    let l = pa.layout().unwrap();
    let rg = l.radial.clone().unwrap();
    let s = &rg.slices[1];
    let mid = (s.start + s.end) / 2.0;
    let at = (
        rg.center.x + s.outer * 0.6 * mid.cos(),
        rg.center.y + s.outer * 0.6 * mid.sin(),
    );
    check("polar_area_hover", &pa.pointer_at(Some(at)));
}

#[test]
#[cfg_attr(miri, ignore = "full-canvas rasterization is too slow under Miri")]
fn keyframes_radar() {
    // Radar polygons grow out of the center.
    let chart = radar(Theme::light());
    let from = chart.entry_state().expect("entry");
    check_keyframes("radar", &chart, &from, Easing::CubicOut);
}

#[test]
#[cfg_attr(miri, ignore = "full-canvas rasterization is too slow under Miri")]
fn bar_label_modes() {
    use chart_flat::BarLabelMode;
    check(
        "bars_labels_all",
        &deploys(Theme::light()).bar_label_mode(BarLabelMode::All),
    );
    let stacked = Chart::new(360, 240)
        .glyph_outliner(font())
        .title("Net revenue (stacked)")
        .stacked(true)
        .bar_label_mode(BarLabelMode::All)
        .categories(quarters())
        .series(Series::bar("New", vec![8.0, 10.0, 12.0, 9.0]))
        .series(Series::bar("Expansion", vec![4.0, 5.0, 3.0, 6.0]))
        .series(Series::bar("Churn", vec![-3.0, -2.0, -4.0, -2.0]));
    check("bars_labels_stacked", &stacked);
}

#[test]
#[cfg_attr(miri, ignore = "rasterization is too slow under Miri")]
fn combo_with_reference_lines() {
    use chart_flat::ReferenceLine;
    use chart_flat::svg_flat::Color;
    let chart = Chart::new(480, 280)
        .glyph_outliner(font())
        .title("Deploys and their 3-day average")
        .categories(["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"])
        .series(Series::bar("Deploys", vec![3.0, 5.0, 2.0, 6.0, 4.0, 1.0, 2.0]))
        .series(Series::line("3-day avg", vec![3.0, 4.0, 3.3, 4.3, 4.0, 3.7, 2.3]))
        .reference_line(ReferenceLine::horizontal(7.0, "Budget 7"))
        .reference_line(
            ReferenceLine::vertical(2.5, "Release")
                .color(Color::rgb(0xe2, 0x51, 0x2a))
                .dash(&[]),
        );
    check("combo_reference_lines", &chart);
}

#[test]
#[cfg_attr(miri, ignore = "rasterization is too slow under Miri")]
fn extreme_scales() {
    // A 1e-14-wide axis at 1e-10 (distinct mantissas), and a log axis
    // with no power of ten inside.
    let tiny = Chart::new(360, 220)
        .glyph_outliner(font())
        .title("Femtoscale drift")
        .series(Series::line(
            "drift",
            vec![1.0001e-10, 1.000_15e-10, 1.0002e-10, 1.000_12e-10],
        ));
    check("extreme_tiny", &tiny);
    let log = Chart::new(360, 220)
        .glyph_outliner(font())
        .title("Ratio (log)")
        .y_axis(Axis::new().kind(chart_flat::ScaleKind::Log))
        .series(Series::line("ratio", vec![1.011, 1.014, 1.012, 1.019]));
    check("extreme_log_narrow", &log);
}

#[test]
#[cfg_attr(miri, ignore = "rasterization is too slow under Miri")]
fn horizontal_bars() {
    let grouped = Chart::new(480, 280)
        .glyph_outliner(font())
        .title("GitHub stars (k)")
        .horizontal(true)
        .categories(["Rust", "Go", "TypeScript", "Python", "Zig"])
        .series(Series::bar("2024", vec![98.0, 120.0, 100.0, 60.0, 34.0]))
        .series(Series::bar("2025", vec![110.0, 125.0, 104.0, 66.0, 41.0]));
    check("horizontal_bar_grouped", &grouped);
    let stacked = Chart::new(480, 280)
        .glyph_outliner(font())
        .title("Net revenue by quarter")
        .stacked(true)
        .bar_label_mode(chart_flat::BarLabelMode::All)
        .categories(quarters())
        .series(Series::horizontal_bar("New", vec![8.0, 10.0, 12.0, 9.0]))
        .series(Series::horizontal_bar("Expansion", vec![4.0, 5.0, 3.0, 6.0]))
        .series(Series::horizontal_bar("Churn", vec![-3.0, -2.0, -4.0, -2.0]));
    check("horizontal_bar_stacked", &stacked);
}

#[test]
#[cfg_attr(miri, ignore = "rasterization is too slow under Miri")]
fn intervals() {
    use chart_flat::NumberFormat;
    let band = Chart::new(480, 280)
        .glyph_outliner(font())
        .title("Request latency, p50 with p10\u{2013}p90")
        .y_axis(Axis::new().format(NumberFormat::Custom(Arc::new(|v| format!("{v:.0} ms")))))
        .series(
            Series::line("p50", vec![120.0, 132.0, 125.0, 150.0, 142.0, 170.0, 160.0]).confidence_band(
                vec![95.0, 105.0, 98.0, 118.0, 110.0, 130.0, 124.0],
                vec![150.0, 168.0, 160.0, 198.0, 182.0, 226.0, 210.0],
            ),
        );
    check("confidence_band", &band);
    let bars = Chart::new(480, 280)
        .glyph_outliner(font())
        .title("Build time by runner (mean, 1 sd)")
        .categories(["linux", "macos", "windows"])
        .series(Series::bar("debug", vec![4.2, 6.1, 7.4]).error_margins(vec![0.4, 0.9, 1.3]))
        .series(Series::bar("release", vec![7.9, 10.2, 12.8]).error_margins(vec![0.6, 1.1, 2.0]));
    check("error_bars", &bars);
}
