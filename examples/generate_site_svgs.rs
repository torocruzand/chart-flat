//! Renders the website's chart gallery with chart-flat itself: every chart
//! as a standalone SVG, in the light and dark themes, at rest and with the
//! pointer on one mark (hover emphasis and tooltip).
//!
//! ```sh
//! cargo run --release --example generate_site_svgs -- [output directory]
//! ```
//!
//! The default directory is `docs-site/gallery`. The output is
//! deterministic: the same chart-flat build writes the same files.

#![expect(clippy::print_stdout, reason = "the example reports what it wrote")]

#[path = "../tests/support/vector_font.rs"]
mod vector_font;

use std::error::Error;
use std::path::PathBuf;
use std::sync::Arc;

use chart_flat::svg_flat::Point;
use chart_flat::{Axis, AxisId, Chart, ChartLayout, NumberFormat, ReferenceLine, Series, Theme, TimeUnit};

/// Builds one gallery chart: size, data and options (the theme and font
/// are added by `main`).
type Build = fn() -> Chart;

/// Gallery charts: file stem and builder.
const CHARTS: &[(&str, Build)] = &[
    ("line", line),
    ("area", area),
    ("bars-grouped", bars_grouped),
    ("bars-stacked", bars_stacked),
    ("bars-horizontal", bars_horizontal),
    ("donut", donut),
    ("gauge", gauge),
    ("radar", radar),
    ("polar-area", polar_area),
    ("scatter", scatter),
    ("bubble", bubble),
    ("dual-axis", dual_axis),
    ("time-series", time_series),
    ("confidence-band", confidence_band),
];

fn line() -> Chart {
    Chart::line_chart(
        560,
        320,
        ["Jan", "Feb", "Mar", "Apr", "May", "Jun"],
        [
            ("Dataset A", [33.0, 48.0, 41.0, 55.0, 57.0, 69.0]),
            ("Dataset B", [21.0, 33.0, 27.0, 38.0, 46.0, 55.0]),
        ],
    )
    .title("Revenue by region")
}

fn area() -> Chart {
    Chart::new(560, 320)
        .title("Requests per hour")
        .x_axis(Axis::new().title("hour"))
        .series(Series::area("api", [3.0, 5.0, 4.0, 8.0, 6.0, 9.0, 7.0, 11.0]))
        .series(Series::area("web", [2.0, 3.0, 3.5, 4.0, 5.0, 4.5, 6.0, 6.5]))
}

fn bars_grouped() -> Chart {
    Chart::bar_chart(
        560,
        320,
        ["Q1", "Q2", "Q3", "Q4"],
        [
            ("North", [12.0, 18.0, 15.0, 22.0]),
            ("South", [9.0, 14.0, 17.0, 19.0]),
            ("West", [6.0, 8.0, 11.0, 13.0]),
        ],
    )
    .title("Deploys per quarter")
    .reference_line(ReferenceLine::horizontal(20.0, "Target 20"))
}

fn bars_stacked() -> Chart {
    Chart::new(560, 320)
        .title("Net revenue (stacked)")
        .stacked(true)
        .bar_label_mode(chart_flat::BarLabelMode::All)
        .categories(["Q1", "Q2", "Q3", "Q4"])
        .series(Series::bar("New", [8.0, 10.0, 12.0, 9.0]))
        .series(Series::bar("Expansion", [4.0, 5.0, 3.0, 6.0]))
        .series(Series::bar("Churn", [-3.0, -2.0, -4.0, -2.0]))
}

fn bars_horizontal() -> Chart {
    Chart::horizontal_bar_chart(
        560,
        320,
        ["Rust", "Go", "TypeScript", "Python", "Zig"],
        [
            ("2024", [98.0, 120.0, 100.0, 60.0, 34.0]),
            ("2025", [110.0, 125.0, 104.0, 66.0, 41.0]),
        ],
    )
    .title("GitHub stars (k)")
}

fn donut() -> Chart {
    Chart::new(560, 320)
        .title("Time spent")
        .categories(["Build", "Test", "Review", "Deploy", "Docs"])
        .series(Series::donut("hours", [38.0, 24.0, 17.0, 6.0, 2.5]).center_text("87.5", "hours"))
}

fn gauge() -> Chart {
    Chart::new(560, 320)
        .title("Error budget used")
        .categories(["Used", "Left"])
        .series(
            Series::donut("budget", [62.0, 38.0])
                .rotation_deg(180.0)
                .circumference_deg(180.0)
                .center_text("62%", "of budget"),
        )
}

fn radar() -> Chart {
    Chart::radar_chart(
        560,
        320,
        ["Speed", "Power", "Range", "Comfort", "Price"],
        [
            ("Model A", [65.0, 59.0, 90.0, 81.0, 56.0]),
            ("Model B", [28.0, 48.0, 40.0, 19.0, 96.0]),
        ],
    )
    .title("Two models")
}

fn polar_area() -> Chart {
    Chart::new(560, 320)
        .title("Wind by direction")
        .categories(["N", "NE", "E", "SE", "S", "SW", "W", "NW"])
        .series(Series::polar_area(
            "hours",
            [11.0, 16.0, 7.0, 3.0, 14.0, 9.0, 12.0, 5.0],
        ))
}

fn scatter() -> Chart {
    Chart::scatter_chart(
        560,
        320,
        [
            (
                "trial",
                vec![(1.0, 2.1), (2.0, 3.9), (3.0, 6.2), (4.0, 7.8), (5.0, 10.1), (6.0, 11.7)],
            ),
            (
                "control",
                vec![(1.0, 1.8), (2.0, 2.4), (3.0, 3.1), (4.0, 3.3), (5.0, 4.2), (6.0, 4.4)],
            ),
        ],
    )
    .title("Response vs. dose")
}

fn bubble() -> Chart {
    Chart::new(560, 320)
        .title("Cost vs. latency, sized by traffic")
        .x_axis(Axis::new().title("p95 latency (ms)"))
        .series(
            Series::bubble(
                "Services",
                [30.0, 54.0, 14.0, 82.0, 22.0],
                [60.0, 30.0, 12.0, 90.0, 8.0],
            )
            .with_x([28.0, 27.0, 32.0, 60.0, 63.0]),
        )
        .series(
            Series::bubble("Jobs", [68.0, 32.0, 84.0, 18.0, 65.0], [40.0, 45.0, 50.0, 6.0, 3.0])
                .with_x([48.0, 50.0, 70.0, 85.0, 87.0]),
        )
}

fn dual_axis() -> Chart {
    Chart::new(560, 320)
        .title("Revenue and margin")
        .categories(["Q1", "Q2", "Q3", "Q4"])
        .y_axis(Axis::new().format(NumberFormat::Currency('$')))
        .y2_axis(Axis::new().format(NumberFormat::Percent))
        .series(Series::bar("Revenue", [120_000.0, 135_000.0, 150_000.0, 172_000.0]))
        .series(Series::line("Margin", [0.18, 0.21, 0.19, 0.24]).y_axis(AxisId::Secondary))
}

fn time_series() -> Chart {
    // Trading days in milliseconds: weekends take no room.
    let day = 86_400_000.0;
    let start = 1_704_153_600_000.0; // 2024-01-02
    let days: Vec<f64> = (0..42)
        .map(f64::from)
        .filter(|d| (*d as i64 + 2) % 7 < 5)
        .map(|d| start + d * day)
        .collect();
    let prices: Vec<f64> = (0..days.len())
        .map(|i| 100.0 + (i as f64 * 0.45).sin() * 6.0 + i as f64 * 0.35)
        .collect();
    Chart::new(560, 320)
        .title("Closing price (trading days)")
        .x_axis(Axis::timeseries().time_unit(TimeUnit::Milliseconds))
        .series(Series::line("close", prices).with_x(days))
}

fn confidence_band() -> Chart {
    Chart::new(560, 320)
        .title("Request latency, p50 with p10-p90")
        .y_axis(Axis::new().format(NumberFormat::Custom(Arc::new(|v| format!("{v:.0} ms")))))
        .series(
            Series::line("p50", [120.0, 132.0, 125.0, 150.0, 142.0, 170.0, 160.0, 175.0]).confidence_band(
                [95.0, 105.0, 98.0, 118.0, 110.0, 130.0, 124.0, 138.0],
                [150.0, 168.0, 160.0, 198.0, 182.0, 226.0, 210.0, 232.0],
            ),
        )
}

/// A pointer position on one of `l`'s marks, for the hover preview: the
/// middle point or bar of the first drawn series, or the middle slice.
fn hover_point(l: &ChartLayout) -> Option<(f32, f32)> {
    let at = |center: Point, r: f32, a: f32| (center.x + r * a.cos(), center.y + r * a.sin());
    if let Some(p) = &l.pie {
        let s = p.slices.get(p.slices.len() / 2)?;
        return Some(at(p.center, (p.inner + p.outer) / 2.0, (s.start + s.end) / 2.0));
    }
    if let Some(r) = l.radial.as_ref().filter(|r| r.polar_series.is_some()) {
        let s = r.slices.get(1)?;
        return Some(at(r.center, s.outer * 0.6, (s.start + s.end) / 2.0));
    }
    let g = l.series.iter().find(|g| !g.points.is_empty() || !g.bars.is_empty())?;
    if let Some(b) = g.bars.get(g.bars.len() / 2) {
        return Some(((b.x0 + b.x1) / 2.0, (b.y0 + b.y1) / 2.0));
    }
    let p = g.points.get(g.points.len() / 2)?;
    Some((p.x, p.y))
}

fn main() -> Result<(), Box<dyn Error>> {
    let out = std::env::args_os()
        .nth(1)
        .map_or_else(|| PathBuf::from("docs-site/gallery"), PathBuf::from);
    std::fs::create_dir_all(&out)?;
    let font = Arc::new(vector_font::VectorFont::new());
    let mut written = 0;
    for (name, build) in CHARTS {
        for (tag, theme) in [("light", Theme::light()), ("dark", Theme::dark())] {
            let chart = build().theme(theme).glyph_outliner(font.clone());
            std::fs::write(out.join(format!("{name}-{tag}.svg")), chart.to_svg()?)?;
            let hover = chart.clone().pointer_at(hover_point(&*chart.layout()?));
            std::fs::write(out.join(format!("{name}-{tag}-hover.svg")), hover.to_svg()?)?;
            written += 2;
        }
    }
    println!("wrote {written} SVG files to {}", out.display());
    Ok(())
}
