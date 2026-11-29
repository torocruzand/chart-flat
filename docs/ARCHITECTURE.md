# Architecture

```text
Chart ──► 1. data ──► 2. scale ──► 3. layout ──► 4. anim ──► 5. scene ──► VectorScene ──► Pixmap / PNG, GPU, SVG
          sanitize,    domains,     margins,      ChartState   commands,
          LTTB         ticks        labels,       tweening     glyph runs,
                                    legend, hits               serializer
```

A `Chart` is plain data (series, axes, theme, limits). Laying it out is a
pure function of that data, cached in the chart until a builder method
changes it; the sanitized series are cached too, so animation frames lay
out from them without re-reading the input. Emission writes the layout into a `VectorScene` the host owns.
Every stage is bounded by `ChartLimits` or a module constant, and the
stages that loop over points poll the chart's cancel flag.

## 1. Data ingestion and sanitization (`src/data.rs`)

* A `Series` stores its values as given; construction never fails.
* Gaps: when a non-finite value is dropped from a line or area series,
  the original index of the next kept point is recorded. After
  downsampling, `CleanSeries::breaks` lists the kept points that follow a
  gap, found in one linear pass over both lists, so breaks survive LTTB.
  `Series::span_gaps(true)` records none and the line bridges the gap.
* Bubble sizes are a third vector: the shortest of x, y and sizes sets
  the length, and a negative or non-finite size drops the point. Pie
  values must be positive; zero and negative ones are counted in
  `SanitizeReport::non_positive`. Pie slices, like bars, are capped at
  `max_categories` and never downsampled.
* `sanitize` reads at most `max_points_per_series` pairs (bars:
  `max_categories`), truncates mismatched x / y vectors to the shorter
  one, and drops every pair with a non-finite x or y. A `SanitizeReport`
  counts what was removed, so hosts can surface it.
* Each `DataPoint` keeps its original index; hit results refer to the
  caller's vectors after filtering and downsampling.
* Line, area and scatter series longer than `max_render_points` are
  reduced with Largest-Triangle-Three-Buckets (linear time, keeps the
  first, last and visually dominant points). Bars are never downsampled:
  every bar is drawn, so they are capped instead.
* Averages are computed with pre-divided terms so `f64::MAX` inputs cannot
  overflow.

## 2. Scales and ticks (`src/scale.rs`)

* `Scale::new` repairs any domain: non-finite bounds, inverted bounds,
  zero spans and magnitudes past `MAX_DOMAIN` (1e300) are fixed before
  mapping, so `max - min` is always finite and non-zero.
* `Scale::map` pins pixel positions to ±1e6, the coordinate limit for
  everything chart-flat emits. Log scales return `None` for values ≤ 0.
* Powers of ten come from Rust's correctly rounded float parser
  (`num::pow10`, and `num::floor_log10` corrected against it) rather than
  `powf` / `log10`, whose results can differ in the last bit between
  platforms; Miri's float model
  exposed the difference as `20.000000000000007` ticks.
* Linear ticks use Heckbert's nice numbers (1, 2, 5 × 10ⁿ), with the step
  taken from the raw span divided by the tick count (rounding the span
  up first, as Heckbert does, can double the step on small charts). The y domain
  is expanded to whole steps, the simple case of Wilkinson's extended
  labeling. Tick loops are capped at `max_ticks` and stop when adding the
  step no longer changes the value (huge magnitude, tiny span).
* Log ticks fall on decades, thinned to `max_ticks`. Time ticks use a table
  of calendar steps (seconds to years) and format dates in UTC with a
  civil-from-days conversion: no clock, time zone or locale is read.
  Categorical scales place one band per category; bar charts select them
  automatically.

## 3. Layout and collision solving (`src/layout.rs`)

* **Text measurement.** A label is laid out with svg-flat's
  `TextRequest::new(..).weight(..).layout(outliner, TextAnchor::Start)`,
  the same layout a `<text>` element gets, and its width is the right edge
  of the outline's ink bounds. No document is built or parsed. Widths are
  cached per layout. Without an outliner a fixed per-character estimate is
  used.
  Line height is always 1.2 em, so margins depend only on widths.
* **Margins.** Top: padding, title, legend rows. Left: the widest y tick
  label and the y title. Bottom: x labels at their final rotation and the
  x title. Right: padding, half the last unrotated x label, or the room
  for direct end-value labels (sized from the data and the domain's ends,
  never from an animation frame, so the plot does not move). Y tick
  values depend only on the domain, so the layout is one deterministic
  pass with no iteration to a fixed point.
* **X label collisions.** Labels stay horizontal when the widest fits the
  tick spacing with the 8 px label gap to spare. Otherwise they rotate
  45° when that separates them: rotated labels are parallel, so two
  labels `d` pixels apart do not overlap when `d · sin 45° ≥ line height
  + gap`. Otherwise every k-th label is kept, horizontal, k from
  `THIN_STEPS` (1, 2, 3, 4, 6, 8, 12, 24, then the smallest stride that
  fits). Rotated labels longer than the bottom margin cap (35% of the
  canvas height) are shortened with an ellipsis, and the left margin
  grows so the first one stays on the canvas.
* **Y label collisions.** On a plot too short for every y tick label, a
  label closer than a line height to the previous one is left out; its
  gridline stays.
* **Direct labels.** With one to four line or area series, each line's
  last value is drawn beside an end dot (the right margin grows to fit
  it); labels are spread vertically so they never overlap. A grouped bar
  chart labels its tallest bar at the tip.
* **Legend.** Entries flow left to right under the title and wrap, up to
  `MAX_LEGEND_ROWS` rows. A series icon replaces its swatch.
* **Mark geometry.** Points are mapped through both scales; bars are
  placed in category bands (grouped slots or stacked accumulators, with
  separate positive and negative stacks; only the outer visible segment
  of each stack is rounded). When a `ChartState` is drawn, its values, x
  values, marker scales and reveal replace the data's but the scales are
  still built from the data, so axes stay still during transitions.
* **Gaps and bubbles.** Line and area geometry carries `breaks`, extended
  with points a log scale cannot show; `SeriesGeometry::segments` yields
  the runs. Bubble radii grow with the square root of size between the
  theme's minimum and maximum radius, with the largest size over all
  bubble series at the maximum; linear domains the caller did not fix are
  widened so the largest bubble and its surface ring fit inside the plot.
* **Sparklines.** `Chart::sparkline` skips the title, legend, ticks, axis
  titles and gridlines; the plot fills the canvas minus the highlight dot
  radius, and the y domain fits the data (zero only for bars).
  `Highlights` (min, max, last) add dots on line, area and bar series of
  any chart.
* **Pie and donut (`src/polar.rs`).** A chart with a pie series is laid
  out in polar coordinates: title and a per-slice legend on top, then the
  largest pie that fits. Each slice's percentage label goes inside when it
  fits the chord at the label radius; otherwise outside with a leader
  line, after reserving room only on the sides that need it. Outside
  labels are spread vertically per side (sorted, pushed down, then back
  up from the bottom) and dropped if they cannot fit. Animation sweeps:
  drawn values are divided by the data's total, and `ChartState::reveal`
  scales every angle. The frame (legend, radius, center, label sides)
  always comes from a pass over the data, so frames never resize or move
  the pie.
* **Hit index.** Every mark is registered in a uniform grid of at most
  64 × 64 cells over the plot (`src/hit.rs`). Queries visit the cells
  within the hit radius and measures each mark by its exact shape:
  rectangle, circle (bubbles) or annular sector (slices, in polar
  coordinates); ties go to the smaller bubble (drawn on top), then the
  lowest series, then point index.
  Past `MAX_ENTRIES` entries the index answers by linear scan.
* **Labels for drawing.** The layout keeps each placed label's text,
  anchor point, size, weight, rotation, anchor and color; the emitter
  draws them directly (stage 5).

## 4. Animation and state interpolation (`src/anim.rs`)

* `ChartState` holds per drawn point a y value, an x value and a marker
  scale, per series an opacity, and a global `reveal`. A missing or
  wrongly sized entry draws the data. `Chart::state()` is the target.
* Entry starts: `Chart::entry_state()` (values at the drawn baseline,
  markers at radius 0, pie slices at 0), `with_baseline`, `with_reveal`
  and `with_marker_scale`.
* `Chart::transition_from(previous)` builds a start in the new chart's
  shape: lines resampled along x by binary search (previous gaps bridged,
  held flat past the ends; unsorted x matched by index), bars and markers
  matched by index with new ones growing in, pie values rescaled to the
  new total so the pie stays full. Linear in the drawn points plus a
  logarithmic search per resampled point.
* The layout applies `reveal` by cutting lines and areas at
  `plot.x0 + reveal × width` on an interpolated point (unsorted x is cut
  at every crossing) and leaving out markers and bars right of the cut;
  highlight dots are computed from the cut geometry. Marker scales
  multiply scatter and bubble radii; a marker at 0 is neither drawn nor
  hit, any other keeps its full surface ring.
* `AnimationState::advance(dt)` interpolates into a snapshot it owns,
  reusing its buffers: in steady state the animation itself allocates
  nothing (`tests/animation.rs` checks that the buffers never move).
* Easing: linear, cubic in / out / in-out, quartic out, and a damped
  spring (closed-form step response, corrected to land exactly on 1 at
  the end). Outputs are finite and clamped to −1..=2; non-finite or
  negative frame times are ignored and huge ones finish the transition.
* `retarget` starts a new transition from the current values, for data
  that changes mid-animation.

## 5. Scene emission and output (`src/scene.rs`)

* `Chart::render_into(&mut VectorScene)` clears the scene (svg-flat keeps
  its capacity within `retained_commands`) and refills it: background,
  one stroke for all gridlines, a clip layer around the marks, the axis,
  legend swatches or icons, annotations, and every label via
  `VectorScene::push_text` (translated to its anchor point and rotated
  about it; one fill per shaped run).
* Gaps: a line with breaks is one stroke with one subpath per run, its
  area one fill with each run closed to the baseline; single-point runs
  become dots.
* Bubbles: largest first, each a surface-colored ring 2 px wider than the
  bubble, then the translucent bubble fill.
* Slices: each slice is one exact outline (`polar::slice_outline`):
  straight edges moved in by half the gap so gaps keep a constant width,
  every corner a circular arc, and the apex of narrow wedges rounded in
  proportion to the angle. A slice that is the whole pie is one even-odd
  ring of two full circles, with no degenerate arcs. A translucent pie
  (during a fade) is drawn in a group layer.
* Marks: an area is a fill with a vertical `LinearGradient` fading to the
  baseline, then a round-joined stroke; each bar series is one fill of
  rounded-end bars; each scatter point is a surface ring and a fill
  (series past `MAX_RINGED_MARKERS` points batch their rings and dots into
  two fills), or one `push_document` per point for icon markers (up to
  `MAX_ICON_MARKERS`).
* CPU output: `Rasterizer::render_into` with a reused `Pixmap`
  (`Chart::render_pixmap_into`), then `Pixmap::encode_png`. GPU hosts walk
  `VectorScene::commands()` and can key caches by `PathId` / `GradientId`
  for shared geometry (svg-flat's icon documents keep stable ids;
  chart-flat's own marks are rebuilt each layout).
* SVG output: `scene::to_svg` serializes the same commands (paths,
  gradients, layers with opacity and clips, PNG images), bounded by
  `max_svg_bytes`.

## Proposed svg-flat additions

Recorded here rather than worked around:

* A way to keep a document's built commands between frames
  (`push_document` rebuilds them on every call).
