//! A frame loop: an area chart morphs into a longer dataset at 120 FPS
//! with `render_state_into`, reusing one scene, one rasterizer and one
//! pixmap for every frame; then a donut sweeps open at 60 FPS.
//!
//! ```sh
//! cargo run --release --example animated_transition -- [output directory]
//! ```
//!
//! Writes a frame strip of each transition (progress 0, 0.25, 0.5, 0.75
//! and 1) and the final frame of the morph.

#![expect(clippy::print_stdout, reason = "the example reports timings and files")]

#[path = "../tests/support/vector_font.rs"]
mod vector_font;

#[path = "support/frames.rs"]
#[expect(dead_code, reason = "this example uses some of the shared helpers")]
mod frames;

use std::error::Error;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use chart_flat::{AnimationState, Chart, ChartState, Easing, Series};
use frames::{Frames, strip};

/// Plays `from → chart.state()` on `chart` at `fps` with `easing`,
/// rendering every frame into reused buffers, and writes the transition's
/// frame strip to `strip_path`. Returns the number of frames played.
fn play(
    chart: &Chart,
    from: &ChartState,
    duration: f32,
    easing: Easing,
    fps: f32,
    strip_path: &Path,
) -> Result<usize, Box<dyn Error>> {
    let to = chart.state()?;
    let mut frames = Frames::new();
    let mut anim = AnimationState::new(from.clone(), to.clone(), duration, easing);
    let mut count = 0;
    let start = Instant::now();
    loop {
        let running = anim.advance(1.0 / fps);
        // Layout, emission and rasterization; the buffers keep their memory.
        frames.draw(chart, anim.state())?;
        count += 1;
        if !running {
            break;
        }
    }
    let per_frame = start.elapsed().as_secs_f64() * 1000.0 / count as f64;
    println!("{count} frames, {per_frame:.2} ms per frame (CPU raster included)");
    let keyframes = frames.keyframes(chart, from, &to, easing)?;
    std::fs::write(strip_path, strip(&keyframes).ok_or("frame sizes differ")?.encode_png())?;
    Ok(count)
}

fn main() -> Result<(), Box<dyn Error>> {
    let out = std::env::args_os()
        .nth(1)
        .map_or_else(std::env::temp_dir, PathBuf::from);
    let font = Arc::new(vector_font::VectorFont::new());

    // A week of data becomes ten days with a missing day; the axes come
    // from the new data, and the old curve is resampled at the new x
    // values, so nothing jumps.
    let before = Chart::new(480, 280)
        .glyph_outliner(font.clone())
        .title("Daily active users")
        .series(Series::area("users", vec![12.0, 18.0, 15.0, 22.0, 19.0, 25.0, 21.0]));
    let after = Chart::new(480, 280)
        .glyph_outliner(font.clone())
        .title("Daily active users")
        .series(Series::area(
            "users",
            vec![20.0, 14.0, 24.0, 17.0, 28.0, f64::NAN, 23.0, 30.0, 26.0, 31.0],
        ));
    play(
        &after,
        &after.transition_from(&before)?,
        0.3,
        Easing::SPRING,
        120.0,
        &out.join("chart-flat-transition-strip.png"),
    )?;
    std::fs::write(out.join("chart-flat-transition-end.png"), after.to_png()?)?;

    // A donut sweeping open clockwise from 12 o'clock.
    let donut = Chart::new(320, 280)
        .glyph_outliner(font)
        .categories(["A", "B", "C", "D"])
        .series(Series::donut("share", vec![40.0, 30.0, 20.0, 10.0]));
    play(
        &donut,
        &donut.entry_state()?,
        0.6,
        Easing::CubicOut,
        60.0,
        &out.join("chart-flat-donut-sweep-strip.png"),
    )?;
    println!("wrote frame strips to {}", out.display());
    Ok(())
}
