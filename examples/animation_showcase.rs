//! Every chart type's animations, rendered as frame strips: each row shows
//! one transition at progress 0, 0.25, 0.5, 0.75 and 1.
//!
//! * line and area drawing themselves left to right while rising;
//! * grouped bars growing from zero (`Easing::QuartOut`);
//! * stacked bars with a negative series growing both ways;
//! * bubbles growing from radius 0, then moving to new data;
//! * a donut sweeping open from 12 o'clock, then re-weighting its slices;
//! * a half-donut gauge sweeping open from 9 o'clock;
//! * a line morphing into a longer dataset with a gap;
//! * a legend click hiding a bar series, its bars narrowing out while the
//!   axis shrinks to fit the others;
//! * a sparkline drawing itself with its highlight dots;
//! * hover: moving between points of two lines (index-mode tooltip,
//!   crosshair and halos), a donut slice popping out, a bubble's halo over
//!   translucent overlapping bubbles.
//!
//! ```sh
//! cargo run --release --example animation_showcase -- [output directory]
//! ```
//!
//! Writes `chart-flat-showcase-<row>.png` per row and
//! `chart-flat-showcase.png` with every row.

#![expect(clippy::print_stdout, reason = "the example reports the files it writes")]

#[path = "../tests/support/vector_font.rs"]
mod vector_font;

#[path = "support/frames.rs"]
mod frames;

use std::error::Error;
use std::path::PathBuf;
use std::sync::Arc;

use chart_flat::svg_flat::Pixmap;
use chart_flat::{Axis, Chart, Easing, Highlights, Series, SharedOutliner};
use frames::{Frames, sheet, strip};

/// Canvas of every chart in the showcase.
const W: u32 = 320;
const H: u32 = 200;

fn main() -> Result<(), Box<dyn Error>> {
    let out = std::env::args_os()
        .nth(1)
        .map_or_else(std::env::temp_dir, PathBuf::from);
    let font: SharedOutliner = Arc::new(vector_font::VectorFont::new());
    let mut frames = Frames::new();
    let mut rows: Vec<(&str, Pixmap)> = Vec::new();
    let mut add = |name, keyframes: Vec<Pixmap>| -> Result<(), Box<dyn Error>> {
        rows.push((name, strip(&keyframes).ok_or("frame sizes differ")?));
        Ok(())
    };

    // Line and area: rise from the baseline while drawing left to right.
    let lines = Chart::new(W, H)
        .glyph_outliner(font.clone())
        .title("Requests")
        .series(Series::area("api", vec![3.0, 5.0, 4.0, 8.0, 6.0, 9.0, 7.0]))
        .series(Series::line("web", vec![2.0, 3.0, f64::NAN, 4.0, 5.5, 5.0, 6.5]));
    let to = lines.state()?;
    let from = lines.entry_state()?.with_reveal(0.0);
    add("line-area", frames.keyframes(&lines, &from, &to, Easing::CubicOut)?)?;

    // Grouped bars growing from zero.
    let grouped = Chart::new(W, H)
        .glyph_outliner(font.clone())
        .title("Deploys per quarter")
        .categories(["Q1", "Q2", "Q3", "Q4"])
        .series(Series::bar("North", vec![12.0, 18.0, 15.0, 22.0]))
        .series(Series::bar("South", vec![9.0, 14.0, 17.0, 19.0]));
    let to = grouped.state()?;
    add(
        "bars-grouped",
        frames.keyframes(&grouped, &grouped.entry_state()?, &to, Easing::QuartOut)?,
    )?;

    // Stacked bars: positive stacks grow up, the negative one down.
    let stacked = Chart::new(W, H)
        .glyph_outliner(font.clone())
        .title("Net revenue")
        .stacked(true)
        .categories(["Q1", "Q2", "Q3", "Q4"])
        .series(Series::bar("New", vec![8.0, 10.0, 12.0, 9.0]))
        .series(Series::bar("Expansion", vec![4.0, 5.0, 3.0, 6.0]))
        .series(Series::bar("Churn", vec![-3.0, -2.0, -4.0, -2.0]));
    let to = stacked.state()?;
    add(
        "bars-stacked",
        frames.keyframes(&stacked, &stacked.entry_state()?, &to, Easing::QuartOut)?,
    )?;

    // Bubbles: grow from radius 0, then move to new data.
    let bubbles = |cost: Vec<f64>, latency: Vec<f64>, traffic: Vec<f64>| {
        Chart::new(W, H)
            .glyph_outliner(font.clone())
            .title("Cost vs. latency")
            .x_axis(Axis::new().min(0.0).max(100.0))
            .y_axis(Axis::new().min(0.0).max(100.0))
            .series(Series::bubble("services", cost, traffic).with_x(latency))
    };
    let before = bubbles(
        vec![54.0, 29.0, 13.0, 54.0, 83.0],
        vec![27.0, 29.0, 32.0, 54.0, 60.0],
        vec![30.0, 90.0, 12.0, 45.0, 100.0],
    );
    let after = bubbles(
        vec![40.0, 35.0, 25.0, 60.0, 70.0, 20.0],
        vec![20.0, 45.0, 38.0, 70.0, 55.0, 85.0],
        vec![60.0, 40.0, 30.0, 45.0, 100.0, 20.0],
    );
    let to = before.state()?;
    add(
        "bubbles-grow",
        frames.keyframes(&before, &before.entry_state()?, &to, Easing::CubicOut)?,
    )?;
    let to = after.state()?;
    add(
        "bubbles-move",
        frames.keyframes(&after, &after.transition_from(&before)?, &to, Easing::CubicInOut)?,
    )?;

    // Donut: sweep open, then re-weight to new values (new slice included).
    let donut = |values: Vec<f64>| {
        Chart::new(W, H)
            .glyph_outliner(font.clone())
            .title("Hours by activity")
            .categories(["Build", "Test", "Docs", "Review"])
            .series(Series::donut("hours", values).center_text("68", "hours"))
    };
    let (d0, d1) = (donut(vec![38.0, 24.0, 6.0]), donut(vec![20.0, 22.0, 12.0, 14.0]));
    let to = d0.state()?;
    add(
        "donut-sweep",
        frames.keyframes(&d0, &d0.entry_state()?, &to, Easing::CubicOut)?,
    )?;
    let to = d1.state()?;
    add(
        "donut-morph",
        frames.keyframes(&d1, &d1.transition_from(&d0)?, &to, Easing::CubicInOut)?,
    )?;

    // A gauge: half a donut over the top, sweeping open from 9 o'clock.
    let gauge = Chart::new(W, H)
        .glyph_outliner(font.clone())
        .title("Disk used")
        .categories(["Used", "Free"])
        .series(
            Series::donut("disk", vec![72.0, 28.0])
                .rotation_deg(-180.0)
                .circumference_deg(180.0)
                .center_text("72%", ""),
        );
    let to = gauge.state()?;
    add(
        "gauge-sweep",
        frames.keyframes(&gauge, &gauge.entry_state()?, &to, Easing::CubicOut)?,
    )?;

    // A line morphing into a longer dataset with a gap: resampled, no jump.
    let short = Chart::new(W, H)
        .glyph_outliner(font.clone())
        .title("Latency")
        .series(Series::line("p95", vec![30.0, 50.0, 40.0]));
    let long = Chart::new(W, H)
        .glyph_outliner(font.clone())
        .title("Latency")
        .series(Series::line(
            "p95",
            vec![28.0, 35.0, 52.0, f64::NAN, 47.0, 38.0, 44.0, 41.0],
        ));
    let to = long.state()?;
    add(
        "line-morph",
        frames.keyframes(&long, &long.transition_from(&short)?, &to, Easing::CubicInOut)?,
    )?;

    // A legend click on "North": the toggle hides it, animated from the
    // chart before the click.
    let legend = grouped.layout()?.legend.first().ok_or("no legend")?.bounds;
    let click = ((legend.x0 + legend.x1) / 2.0, (legend.y0 + legend.y1) / 2.0);
    let target = grouped.hit_target(click.0, click.1).ok_or("no legend item")?;
    let toggled = grouped.toggled(&target);
    let to = toggled.state()?;
    add(
        "legend-toggle",
        frames.keyframes(&toggled, &toggled.transition_from(&grouped)?, &to, Easing::CubicInOut)?,
    )?;

    // A sparkline drawing itself, its highlight dots following.
    let spark = Chart::sparkline(W, 48).highlights(Highlights::ALL).series(Series::area(
        "cpu",
        vec![4.0, 6.0, 5.0, 9.0, 7.0, 3.0, 8.0, 10.0, 6.0, 7.5],
    ));
    let to = spark.state()?;
    add(
        "sparkline",
        frames.keyframes(&spark, &to.with_reveal(0.0), &to, Easing::Linear)?,
    )?;

    // Hover moving from the second to the fourth point: both series in one
    // translucent card, the crosshair sliding, the halos trading places.
    let layout = lines.layout()?;
    let pts = &layout.series.first().ok_or("no series")?.points;
    let (a, b) = (*pts.get(1).ok_or("no point")?, *pts.get(3).ok_or("no point")?);
    let from = lines.clone().hover_at(Some((a.x, a.y))).state()?;
    let hovered = lines.clone().pointer_at(Some((b.x, b.y)));
    let to = hovered.state()?;
    add("hover-lines", frames.keyframes(&hovered, &from, &to, Easing::CubicOut)?)?;

    // A donut slice popping out under the pointer.
    let d = donut(vec![38.0, 24.0, 6.0]);
    let pie = d.layout()?.pie.clone().ok_or("no pie")?;
    let first = pie.slices.first().ok_or("no slice")?;
    let (mid, rm) = ((first.start + first.end) / 2.0, (pie.inner + pie.outer) / 2.0);
    let anchor = (pie.center.x + rm * mid.cos(), pie.center.y + rm * mid.sin());
    let hovered = d.clone().pointer_at(Some(anchor));
    let to = hovered.state()?;
    add(
        "hover-donut",
        frames.keyframes(&hovered, &d.state()?, &to, Easing::CubicOut)?,
    )?;

    // A bubble's halo among translucent, overlapping bubbles.
    let layout = after.layout()?;
    let q = *layout.series.first().and_then(|g| g.points.get(3)).ok_or("no bubble")?;
    let hovered = after.clone().pointer_at(Some((q.x, q.y)));
    let to = hovered.state()?;
    add(
        "hover-bubbles",
        frames.keyframes(&hovered, &after.state()?, &to, Easing::CubicOut)?,
    )?;

    for (name, row) in &rows {
        std::fs::write(out.join(format!("chart-flat-showcase-{name}.png")), row.encode_png())?;
    }
    let all: Vec<Pixmap> = rows.into_iter().map(|(_, r)| r).collect();
    let path = out.join("chart-flat-showcase.png");
    std::fs::write(&path, sheet(&all).ok_or("rows differ in width")?.encode_png())?;
    println!("wrote {} and one strip per row", path.display());
    Ok(())
}
