//! A donut and a pie: rounded, padded slices, percentage labels inside or
//! outside the ring with leader lines, and polar hit testing.
//!
//! ```sh
//! cargo run --example donut -- [output directory]
//! ```

#![expect(clippy::print_stdout, reason = "the example reports where it wrote its files")]

#[path = "../tests/support/pixel_font.rs"]
mod pixel_font;

use std::error::Error;
use std::path::PathBuf;
use std::sync::Arc;

use chart_flat::{Chart, Series, Theme};

fn main() -> Result<(), Box<dyn Error>> {
    let out = std::env::args_os()
        .nth(1)
        .map_or_else(std::env::temp_dir, PathBuf::from);
    let font = Arc::new(pixel_font::PixelFont);

    let donut = Chart::new(420, 320)
        .glyph_outliner(font.clone())
        .title("Time spent")
        .categories(["Build", "Test", "Review", "Deploy", "Docs"])
        .series(Series::donut("hours", vec![38.0, 24.0, 17.0, 6.0, 2.5]).corner_radius(4.0));

    let pie = Chart::new(420, 320)
        .glyph_outliner(font)
        .theme(Theme::dark())
        .title("Traffic sources")
        .categories(["Search", "Direct", "Social", "Email", "Ads", "Other"])
        .series(Series::pie("visits", vec![52.0, 23.0, 11.0, 6.0, 2.0, 1.0]).pad_angle(1.5));

    for (name, chart) in [("donut", &donut), ("pie", &pie)] {
        let path = out.join(format!("chart-flat-{name}.png"));
        std::fs::write(&path, chart.to_png()?)?;
        println!("wrote {}", path.display());
    }

    // Polar hit testing: the slice under the middle of the ring at 3 o'clock.
    let layout = donut.layout()?;
    if let Some(p) = &layout.pie {
        let r = (p.inner + p.outer) / 2.0;
        if let Some(hit) = donut.hit_test(p.center.x + r, p.center.y) {
            println!("slice {} = {} hours", hit.index, hit.y);
        }
    }
    Ok(())
}
