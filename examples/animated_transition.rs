//! A frame loop: the chart animates from one dataset to another at 120 FPS
//! with `render_state_into`, reusing one scene, one rasterizer and one
//! pixmap for every frame, then a donut sweeps open.
//!
//! ```sh
//! cargo run --release --example animated_transition -- [output directory]
//! ```

#![expect(clippy::print_stdout, reason = "the example reports timings and files")]

#[path = "../tests/support/vector_font.rs"]
mod vector_font;

use std::error::Error;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use chart_flat::svg_flat::{Pixmap, RasterOptions, Rasterizer, VectorScene};
use chart_flat::{AnimationState, Chart, ChartState, Easing, Series};

/// Plays `anim` on `chart` at `fps`, rendering every frame into reused
/// buffers; returns the number of frames and writes the middle frame.
fn play(chart: &Chart, mut anim: AnimationState, fps: f32, middle: &std::path::Path) -> Result<usize, Box<dyn Error>> {
    let mut scene = VectorScene::default();
    let mut rasterizer = Rasterizer::new();
    let mut pixmap = Pixmap::empty();
    let mut frames = 0;
    let mut wrote = false;
    let start = Instant::now();
    loop {
        let running = anim.advance(1.0 / fps);
        // Layout, emission and rasterization; the buffers keep their memory.
        chart.render_state_into(anim.state(), &mut scene)?;
        rasterizer.render_into(&scene, &mut pixmap, &RasterOptions::default())?;
        frames += 1;
        if !wrote && anim.progress() >= 0.5 {
            std::fs::write(middle, pixmap.encode_png())?;
            wrote = true;
        }
        if !running {
            break;
        }
    }
    let per_frame = start.elapsed().as_secs_f64() * 1000.0 / frames as f64;
    println!("{frames} frames, {per_frame:.2} ms per frame (CPU raster included)");
    Ok(frames)
}

fn main() -> Result<(), Box<dyn Error>> {
    let out = std::env::args_os()
        .nth(1)
        .map_or_else(std::env::temp_dir, PathBuf::from);
    let font = Arc::new(vector_font::VectorFont::new());

    // Data changes from `before` to `after`; the axes come from `after`.
    let before = vec![12.0, 18.0, 15.0, 22.0, 19.0, 25.0, 21.0];
    let after = vec![20.0, 14.0, 24.0, 17.0, 28.0, 23.0, 30.0];
    let chart = Chart::new(480, 280)
        .glyph_outliner(font.clone())
        .title("Weekly active users")
        .series(Series::area("users", after));
    let from = ChartState {
        values: vec![before],
        opacity: vec![1.0],
        ..ChartState::default()
    };
    let anim = AnimationState::new(from, chart.state()?, 0.3, Easing::SPRING);
    play(&chart, anim, 120.0, &out.join("chart-flat-transition-mid.png"))?;
    std::fs::write(out.join("chart-flat-transition-end.png"), chart.to_png()?)?;

    // A donut sweeping open: every value grows from 0 against the data's
    // total, so the ring fills clockwise from 12 o'clock.
    let donut = Chart::new(320, 280)
        .glyph_outliner(font)
        .categories(["A", "B", "C", "D"])
        .series(Series::donut("share", vec![40.0, 30.0, 20.0, 10.0]));
    let target = donut.state()?;
    let anim = AnimationState::new(target.with_baseline(0.0), target, 0.6, Easing::CubicOut);
    play(&donut, anim, 60.0, &out.join("chart-flat-donut-sweep-mid.png"))?;
    println!("wrote frames to {}", out.display());
    Ok(())
}
