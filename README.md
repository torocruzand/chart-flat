<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/torocruzand/chart-flat/main/assets/chart-flat-horizontal-dark.svg">
    <source media="(prefers-color-scheme: light)" srcset="https://raw.githubusercontent.com/torocruzand/chart-flat/main/assets/chart-flat-horizontal.svg">
    <img alt="chart-flat" src="https://raw.githubusercontent.com/torocruzand/chart-flat/main/assets/chart-flat-horizontal.svg" width="420">
  </picture>
</p>

# Renderer-agnostic, zero-unsafe charts for Rust

Renderer-agnostic charts for Rust, built on
[svg-flat](https://github.com/torocruzand/svg-flat). chart-flat sanitizes
data, computes scales and a collision-free layout, interpolates animation
states and emits one `svg_flat::VectorScene`. The same draw list becomes
RGBA8 or PNG through svg-flat's CPU rasterizer, a GPU draw list for any
Rust GUI host, or a standalone SVG string.

- `#![forbid(unsafe_code)]`; one runtime dependency, `svg-flat`.
- No panics on hostile data: `NaN`, infinities, empty series, mismatched
  lengths and extreme magnitudes are sanitized, not trusted.
- CPU and memory bounded by `ChartLimits`, with cooperative cancellation.
- Deterministic layout: the same chart gives the same scene on every
  platform, including `wasm32-unknown-unknown`.

Website and gallery: <https://torocruzand.github.io/chart-flat/>.

<p align="center">
  <img alt="Grouped horizontal bars" src="https://raw.githubusercontent.com/torocruzand/chart-flat/main/tests/golden/horizontal_bar_grouped.png" width="32%">
  <img alt="Bars and a line with a budget line" src="https://raw.githubusercontent.com/torocruzand/chart-flat/main/tests/golden/combo_reference_lines.png" width="32%">
  <img alt="A confidence band around a median line" src="https://raw.githubusercontent.com/torocruzand/chart-flat/main/tests/golden/confidence_band.png" width="32%">
</p>
<p align="center">
  <img alt="A donut with a center callout" src="https://raw.githubusercontent.com/torocruzand/chart-flat/main/tests/golden/donut.png" width="32%">
  <img alt="Radar chart" src="https://raw.githubusercontent.com/torocruzand/chart-flat/main/tests/golden/radar.png" width="32%">
  <img alt="Bubble chart" src="https://raw.githubusercontent.com/torocruzand/chart-flat/main/tests/golden/bubble_traffic.png" width="32%">
</p>

## Runs everywhere, draws into anything

chart-flat is plain safe Rust with no platform code: no threads, clocks,
files, GPU APIs or system fonts. It builds for every Rust target, and
docs.rs documents it for Linux (`x86_64-unknown-linux-gnu`), macOS
(`aarch64-apple-darwin`), Windows (`x86_64-pc-windows-msvc`) and the web
(`wasm32-unknown-unknown`). Its output is data, so any host can draw it:

| Host | How |
|---|---|
| CPU, headless or `winit` + `softbuffer` | `Chart::render_pixmap_into` into a reused `Pixmap`; `to_png` for files |
| egui / eframe | upload the `Pixmap` as a texture each time it changes |
| Slint | show the `Pixmap` as an `Image` (`SharedPixelBuffer`) |
| GPU renderers (wgpu, Vello, femtovg, …) | walk `VectorScene::commands()`: fills, strokes, gradients, clip layers |
| Web / WASM | a `Pixmap` on a canvas (`putImageData`), or the SVG string in the DOM |
| Documents and servers | `to_svg` or `to_png` |

The [playground](https://github.com/torocruzand/chart-flat/blob/main/examples/playground/README.md) runs the same charts on
the CPU, egui and Slint backends.

Status: 0.1.0 in development. The API below works today; see the chart
type table for what is implemented.

## What it does / what it does not

| Does | Does not |
|---|---|
| Lays out axes, ticks, titles, legends and annotations with automatic margins | Bundle fonts or shape text: labels go through the host's `svg_flat::GlyphOutliner` |
| Rotates or thins x labels so they never overlap | Open windows or own an event loop |
| Draws line and area (split at gaps), bar (grouped and stacked), bar + line combos, scatter, bubble, pie / donut, radar, polar area and sparklines, with reference (threshold) lines | Fetch data, read files or use the network |
| Emits a `VectorScene` for CPU, GPU and SVG output | Depend on a GPU API: the host renders the scene |
| Exports PNG (`Pixmap::encode_png`) and SVG strings | Draw labels when no font is provided (they are still laid out) |
| Animates every chart type: rise, left-to-right reveal, marker growth, pie sweep, and morphs between datasets of different lengths | Run timers: the host calls `AnimationState::advance` per frame |
| Hit-tests marks and legend items, draws Chart.js-style hover emphasis and translucent tooltips (nearest or index mode), toggles series from the legend | Use threads, so it runs unchanged on wasm32 |
| Embeds `SvgDocument` icons in legends, markers and annotations | Accept unbounded input: every loop has a limit |

## Pipeline

```text
Data ──► sanitize ──► scales + ticks ──► ChartLayout ──► svg_flat::VectorScene ──┬──► CPU: Rasterizer → Pixmap → RGBA8 / PNG
         (NaN/∞,      (nice numbers,     (margins,         (fills, strokes,       ├──► GPU: host walks the commands
          LTTB)        log, time,         labels, legend,   gradients, layers,     └──► SVG string
                       categories)        hit index)        glyph outlines)
                                ▲
                  ChartState ───┘ (animation frames reuse the scales)
```

Details: [docs/ARCHITECTURE.md](https://github.com/torocruzand/chart-flat/blob/main/docs/ARCHITECTURE.md).

## Quick start

```toml
[dependencies]
chart-flat = "0.1"
```

```rust
use chart_flat::{Axis, Chart, Series};

let chart = Chart::new(640, 360)
    .title("Requests")
    .x_axis(Axis::new().title("hour"))
    .series(Series::area("api", vec![3.0, 5.0, 4.0, 8.0, 6.0]))
    .series(Series::line("web", vec![2.0, f64::NAN, 3.5, 4.0, 7.0]));

let png: Vec<u8> = chart.to_png()?;   // headless PNG
let svg: String = chart.to_svg()?;    // clean SVG string

// Interactive hosts: refill one scene per frame and hit-test the pointer.
let mut scene = chart_flat::svg_flat::VectorScene::default();
chart.render_into(&mut scene)?;
if let Some(hit) = chart.hit_test(320.0, 180.0) {
    println!("series {} point {} = {}", hit.series, hit.index, hit.y);
}

// Hover: the marks under the pointer grow inside a halo (bars lighten,
// slices grow outward, a crosshair follows lines) and a translucent tooltip lists
// every series at that x (index mode) or the nearest mark, kept inside
// the canvas and off the title, legend and donut callout. The cached
// layout is kept, so this is cheap per pointer move; animate the emphasis
// by retargeting to `hovered.state()?`.
let hovered = chart.clone().pointer_at(Some((320.0, 180.0)));
hovered.render_into(&mut scene)?;

// Click: legend items are hit targets; toggling hides or shows a series
// (muted and struck through in the legend), animated from the old chart.
if let Some(target @ chart_flat::HitTarget::LegendItem { .. }) = chart.hit_target(40.0, 30.0) {
    let next = chart.toggled(&target);
    let anim = chart_flat::AnimationState::new(next.transition_from(&chart)?, next.state()?, 0.4, chart_flat::Easing::QuartOut);
}
```

Labels are drawn when the chart has a text shaper:
`Chart::glyph_outliner(Arc<dyn GlyphOutliner + Send + Sync>)`, the same
trait svg-flat uses for `<text>` (see svg-flat's integration guide for
cosmic-text and rustybuzz examples).

Animation: the host advances an `AnimationState` once per frame and draws
its snapshot. Margins and tick values come from the target chart; a
transition between two charts also slides the axis ranges and the plot
rectangle, so nothing snaps. A frame reuses the scene, the chart's cached
sanitized data and its measured label widths.

```rust
use chart_flat::{AnimationState, Easing};

// Entry: values rise from the baseline, markers grow from radius 0, pies
// sweep open from their start angle (12 o'clock by default);
// `with_reveal(0.0)` also draws lines and areas from left to right.
let target = chart.state()?;
let from = chart.entry_state()?.with_reveal(0.0);
let mut anim = AnimationState::new(from, target, 0.5, Easing::QuartOut);
while anim.advance(1.0 / 120.0) {
    chart.render_state_into(anim.state(), &mut scene)?;
    // hand `scene` to the renderer
}

// Data update: morph from the previous chart, even when series change
// length (lines are resampled along x, new bars and markers grow in, pie
// weights re-balance over the pie's arc).
let next = chart.clone().series(Series::line("extra", vec![1.0, 2.0]));
let anim = AnimationState::new(next.transition_from(&chart)?, next.state()?, 0.3, Easing::CubicInOut);
```

Hover-only frames need not redraw the chart: draw the base once and
only the hover overlay (emphasized marks, crosshair, focus ring and
tooltip) over it. Over an opaque background the composite equals the
whole frame.

```rust
chart.render_base_into(&state, &mut base_scene)?; // when the data or state change
chart.render_overlay_into(&state, &mut overlay_scene)?; // on every pointer move
let dirty = chart.overlay_bounds(&state)?; // the pixels it can paint
```

On HiDPI screens keep the chart in logical pixels (pointer coordinates,
hit testing and theme sizes) and rasterize at the device scale:

```rust
chart.render_pixmap_scaled_into(&state, 2.0, &mut pixmap)?; // 2× the logical size
```

| Chart | Entry | Update |
|---|---|---|
| Line, area | rise from the baseline; left-to-right reveal | points morph, resampled along x |
| Bars | grow from the baseline, stacks in both directions | values morph; new bars grow |
| Scatter, bubble | radii grow from 0, rings and borders intact | positions morph; new points grow |
| Pie, donut | sweep from the start angle (12 o'clock by default) | slice weights morph |
| Sparkline | as its marks, highlight dots following | as its marks |
| Legend toggle | | the series fades; bars narrow or widen in their group, stacks shrink or grow; hidden slices shrink away; axes and margins slide |

Easings: linear, cubic in / out / in-out, quartic out (Chart.js's
default) and a damped spring.

## Chart types for v0.1

| Type | Builder | Notes |
|---|---|---|
| Line and area (gradient fill) | `Series::line`, `Series::area` | split at missing values; `.span_gaps(true)` bridges them |
| Bar, grouped and stacked, rounded caps | `Series::bar`, `Chart::stacked` | separate positive and negative stacks |
| Scatter (circles or SVG icon markers) | `Series::scatter` | |
| Bubble (size channel) | `Series::bubble(name, ys, sizes)` | area proportional to size, radius bounded by the theme; translucent fill and a series-colored border, so overlaps stay readable |
| Pie and donut | `Series::pie`, `Series::donut` | full circle by default; half donuts and gauges with `.rotation_deg()` / `.circumference_deg()`; inner radius, pad angle, rounded corners, labels inside or outside without overlap (`SliceLabels`), unlabeled slices for gauges and per-slice colors, sweep and weight-morph animation, polar hit testing |
| Radar | `Series::radar` | radial linear scale, polygon rings, spokes and spoke names; grows from the center; vertex hover |
| Polar area | `Series::polar_area` | equal-angle slices, radius by value from zero; slice growth on hover, slice toggles |
| Sparklines | `Chart::sparkline(w, h)` | no chrome; min / max / last highlight dots (`Highlights`) |
| Horizontal bars, grouped and stacked | `Chart::horizontal(true)`, `Series::horizontal_bar`, `Chart::horizontal_bar_chart` | rows down the left, values along x from zero (negatives to the left); labels, hover, tooltips, legend toggles and the entry animation as for vertical bars; the value axis is still configured with `Chart::y_axis` |
| Error bars and confidence bands | `.error_bars(lows, highs)`, `.error_margins(margins)`, `.confidence_band(lows, highs)` | on line, area, bar (vertical or horizontal) and scatter series; intervals widen the axis, follow the animation and show in tooltips |
| Combo (bar + line) | `Series::bar` and `Series::line` in one chart | Chart.js mixed charts: lines through the band centers, over the bars; stacking stacks the bars only |
| Reference lines | `Chart::reference_line(ReferenceLine::horizontal(y, "SLA"))`, `ReferenceLine::vertical(x, "Release")` | targets, budgets and events on y, y2 or x; always inside the domain; dashed by default, labelled without overlap |

Axes follow Chart.js:
- **Scale and bounds:** `Axis::reverse`, `begin_at_zero`,
  `suggested_min` / `suggested_max` and `grace`.
- **Placement:** `position`, putting the x axis on top or the y axis on
  the right.
- **Styling:** `grid_dash`, `border`, `tick_marks`, `tick_padding` and
  `rotation(min, max)`.
- **Labels:** multiline tick labels (`\n`) and `NumberFormat` (`Compact`
  1.2k, `Percent`, `Currency('$')`, `Fixed(n)`, and
  `Custom(Arc::new(|v| format!("{v:.0} ms")))`, whose output is cut to
  200 characters and stripped of control characters). Narrow axes never repeat
  a label (`1.00000010`, `1.00000012`, … or `1.00010e-10`, …), and log
  axes get 2× / 5× ticks when few decades show.
- **Dual y axes:** `Series::y_axis(AxisId::Secondary)` with
  `Chart::y2_axis`.
- **Time:** `Axis::time()` for calendar ticks from seconds or
  milliseconds, and `Axis::timeseries()`, which spaces points evenly.
- **Titles and legends:** `Chart::subtitle` and `title_align`, and
  `legend_position` / `legend_align` to place the legend on any side.

One-call constructors cover the common charts, and every `Series`
constructor takes a slice, a `Vec`, an array or any iterator of `f64`
(at most `data::MAX_INPUT_VALUES` values are read):

```rust
use chart_flat::Chart;

let bars = Chart::bar_chart(480, 280, ["Q1", "Q2", "Q3"], [("North", [12.0, 18.0, 15.0])]);
let rows = Chart::horizontal_bar_chart(480, 280, ["Rust", "Go"], [("stars", [98.0, 120.0])]);
let line = Chart::line_chart(480, 280, ["Mon", "Tue"], [("p50", (1..=2).map(f64::from))]);
let pie = Chart::pie_chart(320, 240, ["Build", "Test"], [38.0, 24.0]);
```

Every builder setter has a getter (`Chart::title_text`, `is_stacked`,
`is_horizontal`, `reference_lines`, `Axis::number_format`, …), so a host
can inspect a chart's configuration.

A combo chart with a threshold:

```rust
use chart_flat::{Chart, ReferenceLine, Series};

let chart = Chart::new(480, 280)
    .categories(["Mon", "Tue", "Wed", "Thu", "Fri"])
    .series(Series::bar("Deploys", vec![3.0, 5.0, 2.0, 6.0, 4.0]))
    .series(Series::line("Average", vec![3.0, 4.0, 3.3, 4.3, 4.0]))
    .reference_line(ReferenceLine::horizontal(7.0, "Budget 7"));
```

More sparkline and pie examples:

```rust
use chart_flat::{Chart, Highlights, Series};

let spark = Chart::sparkline(120, 28)
    .highlights(Highlights::ALL)
    .series(Series::line("cpu", vec![3.0, 5.0, 4.0, 8.0, 6.0]));
let donut = Chart::new(320, 240)
    .categories(["Build", "Test", "Docs"])
    .series(Series::donut("hours", vec![38.0, 24.0, 6.0]).center_text("68", "hours"));
```

Runnable examples, which write PNG files to a directory you pass (or the
system temp directory):

```sh
cargo run --example line_area
cargo run --example bars
cargo run --example donut
cargo run --release --example animated_transition
cargo run --release --example animation_showcase
```

The two animation examples also write frame strips (progress 0, 0.25,
0.5, 0.75 and 1 side by side) for visual inspection.

### Interactive playground

[`examples/playground`](https://github.com/torocruzand/chart-flat/blob/main/examples/playground/README.md) is a desktop app,
*chart-flat — Chart Playground*. It has every chart type and feature
with switchable variants, a search box, a light/dark switch, live hover
and tooltips, clickable legends, a replay button, a *Live tweak* sandbox
(bar label mode, tooltip mode, begin at zero, reverse, dashed grid and
the data itself, re-rendered at once), and a code snippet and
description for each example. It runs on three GUI backends:

```sh
cd examples/playground
cargo run --release                                                   # winit + softbuffer, UI drawn by svg-flat
cargo run --release --no-default-features --features backend-egui     # eframe / egui
cargo run --release --no-default-features --features backend-slint    # Slint
```

It is a standalone crate with its own workspace, so its GUI dependencies
never reach chart-flat.

They draw text with `tests/support/vector_font.rs`, a small monoline
sans-serif `GlyphOutliner` (stroked Bézier centerlines, no font files)
written for tests and demos; real apps pass their own font shaper.

The default look (palette, type scale, spacing and mark geometry) is
documented in [docs/DESIGN_SYSTEM.md](https://github.com/torocruzand/chart-flat/blob/main/docs/DESIGN_SYSTEM.md).

## Limits

`ChartLimits::default()` reads up to 10 million points per series, draws at
most 4,096 points per line, area or scatter series (LTTB keeps the visual
extremes), and caps series (64), categories (10,000), ticks (64), label
length (200 characters), annotations (256), scene commands (100,000) and
SVG output (64 MiB), and refuses canvases larger than svg-flat's
`raster::MAX_PIXELS` (8192 × 8192 pixels; `max_canvas_pixels` lowers it).
Lower them for constrained hosts. See
[SECURITY.md](https://github.com/torocruzand/chart-flat/blob/main/SECURITY.md) for the threat model.

## License

Dual-licensed under either of

- Apache License, Version 2.0 ([LICENSE-APACHE](https://github.com/torocruzand/chart-flat/blob/main/LICENSE-APACHE))
- MIT license ([LICENSE-MIT](https://github.com/torocruzand/chart-flat/blob/main/LICENSE-MIT))

at your option. Unless you explicitly state otherwise, any contribution
you submit for inclusion is dual-licensed as above, without additional
terms or conditions.
