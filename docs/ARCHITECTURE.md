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
  Constructors take any `IntoIterator` of `f64` (or `&f64`) and read at
  most `data::MAX_INPUT_VALUES` (2²⁴) of them, so an endless iterator is
  bounded; sanitization then reads at most `max_points_per_series`.
* Intervals (`Series::error_bars`, `error_margins`, `confidence_band`)
  are sanitized with their points: `CleanSeries::intervals` holds one
  `Option<(low, high)>` per kept point, looked up by the point's original
  index (so they survive LTTB), `None` where a bound is non-finite, and
  each pair ordered. `CleanSeries::y_extent` includes them, so every
  axis domain widens to show them. Only line, area, bar and scatter
  series keep them.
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
* Live edits go through the same path: `Series::with_values` replaces a
  series' y values, `Chart::map_series` rewrites every series, and both
  invalidate the cached layout, so the next frame re-sanitizes and
  re-lays out. The `*_setting` getters (`y_axis_settings`,
  `bar_label_mode_setting`, …) let a host change one option of a built
  chart without rebuilding it from scratch.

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
  labeling. When few ticks fit (a short plot) a coarse step can more than
  double the domain (`-40 ..= 230` → `-200 ..= 400`): `nice_domain` then
  refines the step (at most six times, 200 → 100 → 50 …) until the
  rounded domain is within 1.5 times the data's span. Tick loops are
  capped at `max_ticks` and stop when adding the step no longer changes
  the value (huge magnitude, tiny span).
* Labels never repeat on a narrow axis. Plain labels print the decimals
  the step needs (up to `MAX_DECIMALS`, 15), and each axis picks one
  notation for all its ticks: scientific when its largest end is at least
  1e15 or below 1e-9, with as many mantissa digits as the step needs
  (`1.00010e-10`, `1.00012e-10`; `0`, `2.0e14` … `1.0e15`), so plain and
  scientific labels never mix. `Compact` and `Currency` print the full
  number when three decimals of the unit cannot tell the ticks apart
  (`1000.0012`, not `1k`). `NumberFormat::Fixed(n)` prints exactly `n`
  decimals. Direct labels and tooltips use the axis's tick step (a tenth
  of it, trailing zeros dropped), so a value on a 1e-7-wide axis keeps
  its digits.
* Linear spans down to `MIN_RELATIVE_SPAN` (1e-14) of the magnitude are
  kept as they are; only narrower ones are widened around their value
  (a 1000-wide variation at 1e15 is drawn, not flattened).
* Log ticks fall on decades, thinned to `max_ticks`. With fewer than three
  decades in the domain the 2× and 5× multiples are added (`1 2 5 10 20
  50`); with no power of ten inside (`1.01 ..= 1.02`) the ticks are nice
  linear ones, so a narrow log axis is never labelled at its two ends
  only. Time ticks use a table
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
* **Y label collisions.** On a plot too short for every y tick label,
  only every k-th label is kept, k the smallest stride that puts labels
  a line height plus `MIN_Y_LABEL_GAP` (4 px) apart, counted from the
  zero tick when there is one (`-50, 0, 50, …, 250` on an 80 px plot
  keeps `-50, 100, 250` or the stride's equivalent); a label still closer
  than its height to the last one kept is left out. Gridlines stay.
* **Short plots and bubbles.** On a plot side under `SHORT_PLOT` (140 px)
  the largest bubble radius is capped at `MAX_BUBBLE_SHARE` (22%) of it,
  and so that the whole bubble room (radius, border, gap) is at most a
  quarter of it; the capped theme is the layout's, so the marks, hover
  rings and padding agree. A 28 px plot no longer pads `5 ..= 80` out to
  `-200 ..= 300`.
* **Direct labels.** With one to four line or area series, each line's
  last value is drawn beside an end dot (the right margin grows to fit
  it); labels are spread vertically so they never overlap. Bar labels
  follow each series' `BarLabelMode`: the tallest primary-axis bar of a
  grouped chart (`PeakOnly`, the default), every bar (`All`: at the tip,
  or centered in a stacked segment tall enough), or none. A bar label
  that would overlap one already placed is left out, and
  `ChartLayout::data_labels` lists every direct label for tooltips to
  avoid.
* **Legend.** Entries flow left to right under the title and wrap, up to
  `MAX_LEGEND_ROWS` rows. A series icon replaces its swatch. Each entry
  keeps a clickable box (`LegendEntry::bounds`: swatch and text, one row
  tall) for `hit_target`. A hidden series (`Chart::hidden_series`) or pie
  slice (`Chart::hidden_slices`) keeps its entry, muted to
  `HIDDEN_LEGEND_OPACITY`, with its text struck through.
* **Hidden series.** A hidden series keeps its palette slot and legend
  entry and nothing else: it is left out of both axis domains, the bar
  groups, the stacks, direct labels, highlight dots and the hit index,
  and gets empty geometry (so `ChartLayout::series` stays in series
  order). Hiding every series draws the empty axes.
* **Mark geometry.** Points are mapped through both scales; bars are
  placed in category bands (grouped slots or stacked accumulators, with
  separate positive and negative stacks; only the outer visible segment
  of each stack is rounded). Grouped bars take a slot in proportion to
  their series' presence (1 shown, 0 hidden, in between while a toggle
  animates). When a `ChartState` is drawn, its values, x values, marker
  scales, visibility and reveal replace the data's; margins and tick
  values still come from the data, and only the state's domains and plot
  rectangle (a transition between two charts) move the axes.
* **Gaps and bubbles.** Line and area geometry carries `breaks`, extended
  with points a log scale cannot show; `SeriesGeometry::segments` yields
  the runs. Bubble radii grow with the square root of size between the
  theme's minimum and maximum radius, with the largest size over all
  bubble series at the maximum; linear domains the caller did not fix are
  widened so the largest bubble and the outer half of its border fit
  inside the plot.
* **Sparklines.** `Chart::sparkline` skips the title, legend, ticks, axis
  titles and gridlines; the plot fills the canvas minus the highlight dot
  radius, and the y domain fits the data (zero only for bars).
  `Highlights` (min, max, last) add dots on line, area and bar series of
  any chart.
* **Axes.** Each axis's options shape its scale: suggested bounds and
  grace widen the domain, `reverse` swaps the range, and `position` moves
  the labels (x on top, y on the right). Styling adds dashed grid runs
  (`ChartLayout::grid_dash`, one per axis), tick marks and borders
  (decor strokes), and padding. Labels can be multiline (split at `\n`,
  at most `MAX_LABEL_LINES`) and use a `NumberFormat`.
  `solve_rotation_within` honours the rotation limits. Series on
  `AxisId::Secondary` get a second y scale (`ChartLayout::y2_scale`) on
  the right, with its own domain, ticks, title, format, baseline and
  stacks; the margins fit both axes and a right axis sits past the direct
  end labels.
* **Time.** `scale::time_ticks` steps through whole seconds, minutes,
  hours, days and weeks, then calendar months and years (Hinnant's civil
  date algorithms, both directions), in seconds or milliseconds. A
  time-series axis maps each point to its rank among the shown x values
  (interpolated between neighbours), so points are evenly spaced, and
  labels the ranks with their times.
* **Title, subtitle and legend.** `chrome` places the title and
  subtitle at their alignment and flows the legend for its position:
  rows across the top or bottom (each row aligned), or a column at the
  left or right (aligned vertically, at most a third of the width). It
  returns the insets the plot starts inside; pies and radial charts share
  it.
* **Horizontal bars (`src/hbar.rs`).** A chart with
  `Chart::horizontal(true)` or a `Series::horizontal_bar` (and no pie or
  radial series) is laid out with the axes swapped: category names
  right-aligned left of the plot (thinned to every k-th one when rows are
  shorter than a label), the value axis's ticks below it, vertical
  gridlines. `ChartLayout::y_scale` stays the value scale, now mapped
  across the plot's width, and `x_scale` the category band scale mapped
  down its height, so `ChartState::y_domain`, entry states, transitions,
  index-mode tooltips (same category), hover and legend toggles work
  unchanged. Grouping, stacking (signs apart), rounding of the outer end,
  the 1 px minimum and value labels mirror the vertical bars; labels go
  right of positive bars and left of negative ones, past any error bar.
  Margins reserve room for end labels on both sides. Only bar series are
  drawn; reference lines on y run down the plot, lines on x across a row.
  `ChartLayout::horizontal` tells the scene to round the left or right
  end.
* **Radar and polar area (`src/radial.rs`).** A chart with a radar or
  polar area series (and no pie) is laid out on a radial linear scale
  whose domain comes from the shown radial series and the y axis's
  options. A radar gets polygon rings, spokes and spoke names, and its
  series are closed polygons of vertices on the spokes. A polar area gets
  equal-angle slices with a radius by value on circular rings. Ring
  labels sit inside their ring beside the start spoke, thinned when
  crowded. Spoke names are thinned too: `radial::spoke_stride` finds the
  smallest stride at which every kept name clears its neighbours
  (wrapping around), checking only neighbours, so thirty names on a small
  chart become every third one instead of a pile. A radar with one or
  two spokes still draws its vertex dots (no polygon). The frame comes from the data, and `y_scale` is the radial
  scale, so animated domains move rings and marks together.
* **Pie and donut (`src/polar.rs`).** A chart with a pie series is laid
  out in polar coordinates: title and a per-slice legend on top, then the
  largest pie that fits. Slices share the series' arc
  (`Series::rotation_deg`, `Series::circumference_deg`; a full turn from
  12 o'clock by default, a negative arc counter-clockwise), and a partial
  arc is sized and centered by its own bounding box, so a half donut
  fills the plot. Each slice's percentage label goes inside when it
  fits the chord at the label radius; otherwise outside with a leader
  line, after reserving room only on the sides that need it. Outside
  labels are spread vertically per side (sorted, pushed down, then back
  up from the bottom) and dropped if they cannot fit. Animation sweeps:
  drawn values are divided by the data's total, and `ChartState::reveal`
  scales every angle. The frame (legend, radius, center, label sides)
  always comes from a pass over the data, so frames never resize or move
  the pie; the cached layout keeps it (`pie_frame`), so a frame lays the
  pie out once instead of two or three times. Hidden slices count as 0.
* **Hit index.** Every mark is registered in a uniform grid of at most
  64 × 64 cells over the plot (`src/hit.rs`). Queries visit the cells
  within the hit radius and measures each mark by its exact shape:
  rectangle, circle (bubbles) or annular sector (slices, in polar
  coordinates); ties go to the smaller bubble (drawn on top), then the
  lowest series, then point index.
  Past `MAX_ENTRIES` entries the index answers by linear scan.
* **Legend and tooltip targets.** `ChartLayout::hit_target` checks the
  legend boxes first, then the hit index; `Chart::toggled` flips the
  series or slice behind a legend target.
* **Pointer, hover and tooltip (`src/hover.rs`, `src/tooltip.rs`).** A
  pointer resolves to marks with the chart's `TooltipMode`: the nearest
  hit, plus (index mode) the matching-x item of every other shown line,
  area and bar series, found in one pass over the hit items. Both the
  hover emphasis and the tooltip are computed from the cached layout at
  emission time, so pointer moves never re-lay the chart out. The card
  tries places around the mark (on a pie first outside the ring, around
  it in 20° steps), each clamped inside the canvas, and keeps the first
  that covers no obstacle: the mark, the ring (an exact disc test), the
  callout, the crosshair, the header, direct value labels, slice and tick
  labels, else the least-covering one; padding, rows and text shrink to
  fit or the card is left out. `Chart::state` carries the pointer's hover
  at full strength (`ChartState::hover`), so animations fade emphasis in
  and out; during a frame the card follows the most strongly hovered mark
  and fades with it.
* **Marks' clip.** `ChartLayout::mark_area` is the plot grown by the
  hover room (the grown marker, the halo and 2 px), so points on the
  plot's edge keep their marker, halo and line caps.
* **Crosshair.** Drawn for hovered line and area points (the x axis's
  `Axis::crosshair` setting overrides that for every mark).
* **Bubble edges.** Auto domains are widened so the largest radius, the
  full border and `BUBBLE_EDGE_GAP` fit inside the plot on every side
  (capped at 40% of a short plot). At an axis end the caller fixed the
  plot keeps the exact range; the margin to the canvas (or, at the top,
  to the header) grows to that room and `ChartLayout::mark_area`, the
  marks' clip, reaches past the plot by it.
* **Text widths.** Widths measured through the outliner are cached per
  chart (`MAX_CACHED_WIDTHS`), shared by the layout, every animation
  frame and the tooltip, and reset by every builder method.
* **Labels for drawing.** The layout keeps each placed label's text,
  anchor point, size, weight, rotation, anchor and color; the emitter
  draws them directly (stage 5).

## 4. Animation and state interpolation (`src/anim.rs`)

* `ChartState` holds per drawn point a y value, an x value and a marker
  scale, per series an opacity and a visibility, a global `reveal`, and
  optionally the axis domains and the plot rectangle. A missing, wrongly
  sized or invalid entry draws the chart's own. `Chart::state()` is the
  target (hidden series at visibility 0, hidden slices at 0).
* Entry starts: `Chart::entry_state()` (values at the drawn baseline,
  markers at radius 0, pie slices at 0), `with_baseline`, `with_reveal`
  and `with_marker_scale`.
* `Chart::transition_from(previous)` builds a start in the new chart's
  shape: lines resampled along x by binary search (previous gaps bridged,
  held flat past the ends; unsorted x matched by index), bars and markers
  matched by index with new ones growing in, pie values rescaled to the
  new total so the pie keeps its arc. Visibility, axis domains (same
  linear, log or time scale) and the plot rectangle (same canvas) start
  at the previous chart's, so a legend toggle fades the series, narrows
  or shrinks its bars and slides the axes and margins together. Linear in
  the drawn points plus a logarithmic search per resampled point.
* The layout applies `reveal` by cutting lines and areas at
  `plot.x0 + reveal × width` on an interpolated point (unsorted x is cut
  at every crossing) and leaving out markers and bars right of the cut;
  highlight dots are computed from the cut geometry. Marker scales
  multiply scatter and bubble radii; a marker at 0 is neither drawn nor
  hit, any other keeps its full surface ring or border. Ticks an animated
  domain moves off the plot are left out, and where it reaches past the
  target's ticks the target's step continues (labelled where the margin
  fits), so no part of the plot loses its gridlines mid-transition.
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
  its capacity within `retained_commands`) and refills it in nine fixed
  layers: the surface; one stroke for all gridlines and the zero
  baseline; a clip layer around the marks with every area wash, then bars
  and line strokes (a hovered bar redrawn lighter), then scatter points,
  then bubbles; the pie (a hovered slice translated out); dots,
  annotation markers and the plot's labels via `VectorScene::push_text`
  (translated to the anchor point and rotated about it; one fill per
  shaped run); the legend (muted for hidden series, with a strike line
  through the text) and the title; the crosshair and hover halos (even-odd
  rings, so they never tint the mark); and last the tooltip card: a
  translucent rounded fill, its border stroked inside the card, one
  swatch and label per row.
* Intervals are placed with their marks: one `Option<(Point, Point)>`
  per drawn point or bar in `SeriesGeometry::intervals`, from the low to
  the high end, kept aligned through the left-to-right reveal cut. The
  ends ride the drawn value (offsets from the data value kept), so an
  animated bar or point carries its whisker without jumps. The scene
  fills `IntervalStyle::Band` intervals of line and area series as one
  polygon per run (highs forward, lows back; split at gaps and missing
  intervals) under every line and bar, and strokes the others as
  whiskers with caps across each end (`Theme::error_bar_cap`, at most 60%
  of the bar) in the primary ink, over the marks. Bar labels move past
  the whisker's end; tooltips append `(low – high)`.
* `NumberFormat::Custom` holds an `Arc<dyn Fn(f64) -> String + Send +
  Sync>`; `NumberFormat` is therefore `Clone`, not `Copy`, with `Debug`,
  `PartialEq` (same `Arc`) and `Hash` written by hand. Its output is cut to
  `scale::MAX_CUSTOM_CHARS` characters and stripped of control characters
  other than `\n` before the layout's own `max_label_chars` cut, and a
  panicking closure prints an empty label (`catch_unwind`, where unwinding
  exists).
* Reference lines (`Chart::reference_line`) are laid out after the
  annotations: a horizontal line across the plot at a y (or y2) value, a
  vertical one at an x value (its rank on a time-series axis, like
  annotations). Their values join the axis domain, so a threshold is
  never off the chart. Each label tries a few spots (the line's right
  end above, then below, then the left end; beside the top of a vertical
  line, right then left, a line lower each round) and takes the first
  inside the plot and clear of every label placed so far; with none it
  is left out and the line stays. They are stroked over the marks, before
  the plot's labels, and count with annotations against
  `ChartLimits::max_annotations`.
* Bars are never narrower than `layout::MIN_BAR_WIDTH` (1 px, unless the
  theme's maximum is smaller): with hundreds of categories on a small
  chart neighbours may touch, but no bar fades into anti-aliasing, and
  every bar is kept inside the x range.
* Gaps: a line with breaks is one stroke with one subpath per run, its
  area one fill with each run closed to the baseline; single-point runs
  become dots.
* Bubbles: largest first, each a translucent fill (`Theme::bubble_opacity`,
  70%) and a stroke of `Theme::bubble_border_width` (1.5 px) in the series
  color, so overlapping bubbles blend and the ones underneath stay
  visible.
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
