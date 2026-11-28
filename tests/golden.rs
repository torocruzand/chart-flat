//! Golden pixel tests: each chart below is rendered and compared with a
//! reviewed PNG under `tests/golden/`.
//!
//! Text is drawn with the deterministic pixel font in
//! `tests/support/pixel_font.rs`, so the images cover labels too. The
//! comparison allows small anti-aliasing differences (std's `sin` / `cos`
//! can differ in the last bit between platforms), not changed geometry.
//!
//! To regenerate after an intentional, visually checked rendering change:
//!
//! ```sh
//! CHART_FLAT_BLESS=1 cargo test --test golden
//! ```

#[path = "support/pixel_font.rs"]
mod pixel_font;

use std::path::PathBuf;
use std::sync::Arc;

use chart_flat::svg_flat::image::decode_png;
use chart_flat::{Annotation, Axis, Chart, Highlights, Series, Theme};
use pixel_font::PixelFont;

/// Largest per-channel difference that counts as anti-aliasing noise.
const CHANNEL_TOLERANCE: u8 = 24;

/// Most pixels (per million) allowed past the channel tolerance.
const MAX_BAD_PPM: usize = 500;

fn font() -> Arc<PixelFont> {
    Arc::new(PixelFont)
}

/// Renders `chart` and compares it with `tests/golden/<name>.png`.
fn check(name: &str, chart: &Chart) {
    let png = chart.to_png().expect("render");
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/golden")
        .join(format!("{name}.png"));
    if std::env::var_os("CHART_FLAT_BLESS").is_some() {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, &png).unwrap();
        return;
    }
    let expected = std::fs::read(&path)
        .unwrap_or_else(|e| panic!("{}: {e}; run with CHART_FLAT_BLESS=1 to create it", path.display()));
    let want = decode_png(&expected).expect("golden PNG decodes");
    let got = decode_png(&png).expect("rendered PNG decodes");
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

fn months() -> Vec<&'static str> {
    vec!["Jan", "Feb", "Mar", "Apr", "May", "Jun"]
}

#[test]
#[cfg_attr(miri, ignore = "full-canvas rasterization is too slow under Miri")]
fn line_area_with_gaps() {
    let nan = f64::NAN;
    let chart = Chart::new(360, 220)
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
    let chart = Chart::new(360, 220)
        .glyph_outliner(font())
        .title("Signups by month")
        .categories(months())
        .series(Series::bar("web", vec![12.0, 15.0, 9.0, 18.0, 21.0, 17.0]))
        .series(Series::bar("ios", vec![8.0, 9.0, 11.0, 10.0, 14.0, 16.0]))
        .series(Series::bar("android", vec![5.0, 7.0, 6.0, 9.0, 8.0, 12.0]));
    check("bars_grouped", &chart);
}

#[test]
#[cfg_attr(miri, ignore = "full-canvas rasterization is too slow under Miri")]
fn stacked_bars_with_negatives() {
    let chart = Chart::new(360, 220)
        .glyph_outliner(font())
        .title("Net flow")
        .stacked(true)
        .categories(months())
        .series(Series::bar("in", vec![12.0, 15.0, 9.0, 18.0, 21.0, 17.0]))
        .series(Series::bar("refunds", vec![-3.0, -2.0, -5.0, -1.0, -4.0, -2.0]))
        .series(Series::bar("upgrades", vec![4.0, 6.0, 3.0, 5.0, 7.0, 6.0]));
    check("bars_stacked", &chart);
}

#[test]
#[cfg_attr(miri, ignore = "full-canvas rasterization is too slow under Miri")]
fn scatter_and_bubbles() {
    let xs: Vec<f64> = (0..12).map(f64::from).collect();
    let chart = Chart::new(360, 220)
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
}

#[test]
#[cfg_attr(miri, ignore = "full-canvas rasterization is too slow under Miri")]
fn pie_with_outside_labels() {
    let chart = Chart::new(360, 240)
        .glyph_outliner(font())
        .title("Browser share")
        .categories(["Chrome", "Safari", "Edge", "Firefox", "Opera", "Other"])
        .series(Series::pie("share", vec![64.0, 19.0, 5.0, 3.0, 1.5, 7.5]));
    check("pie", &chart);
}

#[test]
#[cfg_attr(miri, ignore = "full-canvas rasterization is too slow under Miri")]
fn donut_dark() {
    let chart = Chart::new(360, 240)
        .glyph_outliner(font())
        .theme(Theme::dark())
        .title("Storage")
        .categories(["Photos", "Video", "Apps", "Docs"])
        .series(Series::donut("used", vec![42.0, 28.0, 18.0, 12.0]));
    check("donut_dark", &chart);
}

#[test]
#[cfg_attr(miri, ignore = "full-canvas rasterization is too slow under Miri")]
fn line_dark() {
    let chart = Chart::new(360, 220)
        .glyph_outliner(font())
        .theme(Theme::dark())
        .title("Throughput")
        .y_axis(Axis::new().title("req/s"))
        .series(Series::line(
            "api",
            vec![120.0, 180.0, 150.0, 210.0, 260.0, 240.0, 300.0],
        ))
        .series(Series::area(
            "cache",
            vec![80.0, 95.0, 90.0, 120.0, 140.0, 130.0, 160.0],
        ));
    check("line_dark", &chart);
}

#[test]
#[cfg_attr(miri, ignore = "full-canvas rasterization is too slow under Miri")]
fn sparklines() {
    let data = vec![4.0, 6.0, 5.0, 9.0, 7.0, 3.0, 8.0, 10.0, 6.0, 7.5, 9.0, 8.0];
    check(
        "sparkline_line",
        &Chart::sparkline(160, 36)
            .highlights(Highlights::ALL)
            .series(Series::line("cpu", data.clone())),
    );
    check(
        "sparkline_area",
        &Chart::sparkline(160, 36).series(Series::area("mem", data.clone())),
    );
    check(
        "sparkline_bar_dark",
        &Chart::sparkline(160, 36)
            .theme(Theme::dark())
            .highlights(Highlights {
                max: true,
                ..Highlights::NONE
            })
            .series(Series::bar("req", data)),
    );
}
