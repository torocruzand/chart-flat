//! A line and an area chart with the default light theme, labels drawn by
//! a custom `GlyphOutliner`, and a gap where data is missing.
//!
//! ```sh
//! cargo run --example line_area -- [output directory]
//! ```

#![expect(clippy::print_stdout, reason = "the example reports where it wrote its files")]

#[path = "../tests/support/vector_font.rs"]
mod vector_font;

use std::error::Error;
use std::path::PathBuf;
use std::sync::Arc;

use chart_flat::{Annotation, Axis, Chart, Series};

fn main() -> Result<(), Box<dyn Error>> {
    let out = std::env::args_os()
        .nth(1)
        .map_or_else(std::env::temp_dir, PathBuf::from);
    let nan = f64::NAN;
    let chart = Chart::new(640, 360)
        // Any `GlyphOutliner` works here; a real app passes its font
        // shaper. Without one, labels still get room but are not drawn.
        .glyph_outliner(Arc::new(vector_font::VectorFont::new()))
        .title("Response time")
        .x_axis(Axis::new().title("hour"))
        .y_axis(Axis::new().title("ms"))
        .series(Series::area(
            "median",
            vec![42.0, 40.0, 38.0, 45.0, 51.0, 49.0, nan, nan, 47.0, 44.0, 40.0, 39.0],
        ))
        .series(Series::line(
            "p99",
            vec![
                120.0, 118.0, 131.0, 150.0, 162.0, 158.0, nan, nan, 149.0, 140.0, 128.0, 122.0,
            ],
        ))
        .annotation(Annotation::new(6.5, 160.0, "deploy"));

    let png = out.join("chart-flat-line-area.png");
    std::fs::write(&png, chart.to_png()?)?;
    let svg = out.join("chart-flat-line-area.svg");
    std::fs::write(&svg, chart.to_svg()?)?;
    println!("wrote {} and {}", png.display(), svg.display());
    Ok(())
}
