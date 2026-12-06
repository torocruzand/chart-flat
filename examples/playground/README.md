# chart-flat — Chart Playground

An interactive desktop showcase for [chart-flat](../../README.md) and
[svg-flat](https://github.com/torocruzand/svg-flat): every chart type and
feature, with switchable variants, live hover, tooltips, clickable legends
and animations, on three GUI backends.

It is a standalone crate with its own workspace. Its GUI dependencies
never reach chart-flat, which keeps its single dependency.

## Run it

From this directory (`examples/playground/`):

```sh
# CPU backend (default): winit + softbuffer, the whole UI drawn by svg-flat
cargo run --release

# egui backend: eframe, native egui chrome, the chart as an egui texture
cargo run --release --no-default-features --features backend-egui

# Slint backend: a native Slint window presenting the chart frame
cargo run --release --no-default-features --features backend-slint
```

With several backends compiled in, choose one at run time:

```sh
cargo run --release --features backend-egui,backend-slint -- --backend slint
```

| Feature | Backend | What draws the chrome |
|---|---|---|
| `backend-cpu` (default) | `winit` 0.30 + `softbuffer` 0.4 | svg-flat: a `VectorScene` rasterized into a `Pixmap`, text in the vector font, presented with softbuffer. No UI toolkit. |
| `backend-egui` | `eframe` / `egui` 0.37 | egui widgets; the chart frame is uploaded as a texture each time it changes |
| `backend-slint` | `slint` 1.19 | a `slint!` window; the chart frame is shown as an `Image` |

All three share `src/app.rs` (the state machine, sandbox included),
`src/catalog.rs` (the examples) and `src/code.rs` (the code panel's
tokenizer and syntax colors, used by all three), so they behave and look
the same way. The sidebar names the renderer and the window layer
(`Renderer: CPU (svg-flat) · Window: winit`, `Renderer: egui (glow) ·
Window: eframe (winit)`, `Renderer: Slint (femtovg) · Window: winit`),
and a footer with the copyright sits in the bottom-right corner, under
the about panel.

`App::frame` draws hover and focus frames over a cached base: the base
(`Chart::render_base_into`) is rasterized again only when its scene
changes, and each pointer move rasterizes only the hover overlay
(`Chart::render_overlay_into`) and blends it inside
`Chart::overlay_bounds`. Charts without an opaque background are drawn
whole.

## Branding, icons and layout

The chart-flat logo (`assets/chart-flat-horizontal-dark.svg`, and the
square mark on the collapsed sidebar) and every icon (search, sun/moon,
chevrons, replay, code, info, checks, one per example) are SVG documents
rendered by svg-flat in all three backends: drawn into the scene on the
CPU backend, rasterized into textures for egui and images for Slint. No
emoji or font glyphs are involved, so nothing draws as a missing box, and
the playground doubles as an svg-flat integration test.

The layout is responsive down to 640 × 420 (the minimum window size):
* under 900 px of width the sidebar becomes an icon rail;
* under 760 px of height the code and about panels shrink;
* under 640 px of height they give way to the chart;
* variant pills wrap onto more rows (CPU and egui), sandbox pills on all
  three backends;
* the chart keeps at least 240 px of height whenever the window has
  them: the bottom panels shrink, then give way, as the sandbox rows
  grow (all three backends);
* the chart viewport follows every resize.

## What to try

* **Sidebar:**
  - **Chart types:** Line, Bar, Horizontal Bars (grouped, stacked, all
    labels, error bars), Pie & Doughnut, Radar, Polar Area, Scatter,
    Bubble, Area and Sparklines.
  - **Features:** Axes & Scales, Multi-Axis, Time Series, Axis Styling,
    Interactive Legends, Tooltips & Hover, Direct Data Labels, Intervals
    & Formats (confidence band, error bars, scatter errors, a custom
    MiB / GiB format), Animations and Stress Test 50k LTTB.
* **Search:** filters the sidebar by title, variant, description or
  feature.
* **Light or dark:** the toggle in the top bar switches chart-flat's theme
  and the chrome.
* **Variant pills:** for example Default, Area Fill, With Gaps and Span
  Gaps for lines; Pie, Donut, Half Donut Gauge and 270° Arc for pies.
* **Hover:** `Chart::pointer_at` shows the translucent tooltip (index
  mode on lines and bars, nearest mode elsewhere), the halo, the crosshair
  on lines, lighter bars and growing slices. The emphasis is animated by
  retargeting an `AnimationState`.
* **Keyboard focus:** the arrow keys step through `Chart::mark_order`
  with `Chart::focus_mark` (emphasis and tooltip as for hover, plus a
  `Theme::focus` ring); Escape clears it. In the Slint backend, click
  the chart first to give it keyboard focus.
* **Legend clicks:** `Chart::hit_target` and `Chart::toggled` hide or show
  a series or slice, animated with `Chart::transition_from`.
* **Replay:** reruns the variant's entry animation (rise, left-to-right
  reveal, dataset morph or spring).
* **Live tweak (sandbox):** the outlined *Live tweak* pill opens a row of
  controls applied on top of the variant: bar label mode (`PeakOnly`,
  `All`, `None`), tooltip mode (`Index`, `Nearest`), begin at zero,
  reverse y, dashed grid, horizontal bars, the data scaled (×1.5, ×2, ×0.5) or shuffled
  (±35%), and reset. Every click rebuilds the chart (`Chart::map_series`,
  `Series::with_values`, the axis settings getters) and animates to it
  with `Chart::transition_from`; the code panel lists the calls.
* **Resize and HiDPI:** the chart is rebuilt at the viewport's physical
  size, with every theme size multiplied by the scale factor.

## Headless checks

The CPU backend can render the whole window to a PNG without opening one,
as a 1280 × 860 window at 2×:

```sh
cargo run --release -- --snapshot out.png <example> <variant> [light|dark] [x y]
```

Here `<example>` and `<variant>` are indices in sidebar and pill order,
and `x y` is an optional pointer position in logical pixels. The egui and
Slint backends save a screenshot about 1.5 s after start, then quit, when
`PLAYGROUND_SCREENSHOT=<png>` is set. `PLAYGROUND_SIZE=<w>x<h>` sets the
window size (logical pixels) for every backend and for `--snapshot`, and
`PLAYGROUND_SANDBOX=1` opens with the sandbox on, and
`PLAYGROUND_EXAMPLE=<example>[:<variant>]` opens another example (sidebar
and pill indices) on every backend.

Sidebar rows shrink to fit every example above the renderer label on all
three backends.

Text in all three charts uses the deterministic monoline font from
chart-flat's test suite (`tests/support/vector_font.rs`). A real
application passes its own `GlyphOutliner`, for example one built on
cosmic-text or rustybuzz.
