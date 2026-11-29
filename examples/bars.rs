//! Grouped and stacked bar charts, plus a row of sparklines, in the light
//! and dark themes.
//!
//! ```sh
//! cargo run --example bars -- [output directory]
//! ```

#![expect(clippy::print_stdout, reason = "the example reports where it wrote its files")]

#[path = "../tests/support/vector_font.rs"]
mod vector_font;

use std::error::Error;
use std::path::PathBuf;
use std::sync::Arc;

use chart_flat::{Chart, Highlights, Series, Theme};

fn main() -> Result<(), Box<dyn Error>> {
    let out = std::env::args_os()
        .nth(1)
        .map_or_else(std::env::temp_dir, PathBuf::from);
    let font = Arc::new(vector_font::VectorFont::new());
    let quarters = ["Q1", "Q2", "Q3", "Q4"];

    let grouped = Chart::new(560, 320)
        .glyph_outliner(font)
        .title("Revenue by region")
        .categories(quarters)
        .series(Series::bar("Americas", vec![42.0, 48.0, 51.0, 60.0]))
        .series(Series::bar("EMEA", vec![30.0, 33.0, 35.0, 41.0]))
        .series(Series::bar("APAC", vec![18.0, 24.0, 29.0, 33.0]));

    let stacked = grouped
        .clone()
        .stacked(true)
        .theme(Theme::dark())
        .title("Revenue, stacked");

    let spark = Chart::sparkline(140, 32)
        .highlights(Highlights::ALL)
        .series(Series::bar(
            "orders",
            vec![5.0, 7.0, 6.0, 9.0, 12.0, 8.0, 10.0, 14.0, 11.0],
        ));

    for (name, chart) in [("grouped", &grouped), ("stacked", &stacked), ("sparkline", &spark)] {
        let path = out.join(format!("chart-flat-bars-{name}.png"));
        std::fs::write(&path, chart.to_png()?)?;
        println!("wrote {}", path.display());
    }

    // Hover: the bar under a pointer position.
    let layout = grouped.layout()?;
    let bar = layout.series.get(1).and_then(|s| s.bars.get(2));
    if let Some(hit) = bar.and_then(|b| grouped.hit_test((b.x0 + b.x1) / 2.0, b.y0 + 2.0)) {
        println!("hover: series {} category {} value {}", hit.series, hit.index, hit.y);
    }
    Ok(())
}
