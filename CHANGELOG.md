# Changelog

All notable changes to this project are documented here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project
adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.2.1] - 2026-12-11

### Fixed

- Hidden pie and donut slices always keep a clickable legend entry
  ([#25](https://github.com/torocruzand/chart-flat/issues/25)). With
  `LegendMode::Auto` a pie whose slices are named by their labels showed
  no legend, so a hidden slice (no angle, no label) left nothing to click,
  and hiding every slice left no way back. `Auto` now shows the legend
  whenever a listed slice, or a series, is hidden, even when only one
  entry is listed; hidden entries stay muted and struck through, and a
  click shows the slice again. Unlabeled slices are still never listed,
  `LegendMode::Hide` still hides the legend, and charts with nothing
  hidden lay out exactly as before.
- CI: the Miri job finishes well inside its 60-minute timeout
  ([#26](https://github.com/torocruzand/chart-flat/issues/26)). Tests
  that only need "same output" compare scenes instead of rasterized
  pixmaps, and tests that take a minute or more under Miri are ignored
  there with a stated reason; they still run natively and under
  AddressSanitizer.
- CI: the Pages workflow builds and deploys in separate jobs and retries
  the deploy, which failed when `deploy-pages` listed the artifact before
  the listing caught up with the upload
  ([#29](https://github.com/torocruzand/chart-flat/issues/29)).

## [0.2.0] - 2026-12-06

### Added

- Pie and donut slice options ([#11](https://github.com/torocruzand/chart-flat/issues/11)):
  `SliceLabels` (`Auto`, the previous behaviour and default; `Inside`;
  `Outside`; `None`) with `Series::slice_labels`; with `Inside` and `None`
  no margin is kept for outside labels, so the ring fills the plot.
  `Series::unlabeled_slices` draws slices (in `Theme::grid` by default)
  that get no label, legend entry, hover or hit, such as the free part of
  a gauge. `Series::slice_colors` overrides slice colors in the ring,
  legend and tooltip.
- `Chart::describe` and `HitInfo` ([#12](https://github.com/torocruzand/chart-flat/issues/12)):
  the series name, category, slice or spoke name (`None` for scatter
  and bubble points and non-categorical x axes) and data value of a
  `HitResult`, resolved by data index against the current layout, so
  hidden slices do not shift it and hidden or forged marks give `None`.
- Keyboard focus ([#14](https://github.com/torocruzand/chart-flat/issues/14)):
  `Chart::focus_mark` emphasizes a mark and shows its tooltip exactly as
  a pointer over it would (carried in `ChartState::hover`, so it
  animates like hover), skipping hidden marks and keeping the cached
  layout; `Chart::focused_mark` reads it back. `Chart::mark_order` lists
  the visible marks in a deterministic reading order to step through.
  `Theme::focus` draws a 2 px focus ring (none by default).
- Base and hover overlay rendering ([#17](https://github.com/torocruzand/chart-flat/issues/17)):
  `Chart::render_base_into` draws a frame without hover emphasis, focus
  ring or tooltip, to cache; `Chart::render_overlay_into` draws only
  what hover adds (marks emphasized in place, redrawn inside a
  pixel-aligned clip around them, then the crosshair, halos, focus ring
  and tooltip); `Chart::overlay_bounds` gives the pixels it can paint.
  Over an opaque background, overlay over base equals
  `render_state_into`'s frame. The playground caches the base.
- `Chart::render_pixmap_scaled_into` ([#19](https://github.com/torocruzand/chart-flat/issues/19)):
  renders a frame at a HiDPI scale, laid out at the chart's logical size
  and rasterized with svg-flat's `RasterOptions::scale` into a
  `ceil(width × scale) × ceil(height × scale)` pixmap; invalid scales are
  errors.

### Changed

- chart-flat depends on svg-flat 0.1.3 (for `RasterOptions::scale`)
  ([#19](https://github.com/torocruzand/chart-flat/issues/19)).
- `Theme` has a new public field, `focus` ([#14](https://github.com/torocruzand/chart-flat/issues/14)).
  Code that builds a `Theme` with a struct literal listing every field
  must add it (`..Theme::default()` keeps working), so the next release
  needs a new minor version.

## [0.1.0] - 2026-12-04

The first public release. From this version on, breaking changes to the
public API need a new minor version (while the version starts with 0) and
a "Changed" entry.

### Added

- Crate skeleton on `svg-flat = "0.1"` as the only dependency,
  `#![forbid(unsafe_code)]`, strict rustc and clippy lints.
- `Chart` builder with layout caching, `render_into` / `render_state_into`
  for per-frame scene reuse, `to_scene`, `render_pixmap(_into)`, `to_png`
  and `to_svg`.
- Data sanitization: non-finite pairs dropped, mismatched lengths
  truncated, input caps, LTTB downsampling, per-series `SanitizeReport`.
- Linear, log, time (UTC) and categorical scales with nice-number ticks
  and bounded tick generation.
- Layout: content-sized margins, x label rotation and thinning without
  overlap, legend flow, annotations, text measured through the host
  `GlyphOutliner` (or a deterministic estimate).
- Marks: line, gradient area, grouped and stacked bars with rounded ends,
  scatter with circle or SVG icon markers.
- `ChartState`, `AnimationState` and `Easing` (cubic and spring).
- Uniform-grid hit testing (`Chart::hit_test`, `ChartLayout::hit_test`).
- Light and dark themes.
- `ChartLimits` and cooperative cancellation (`Chart::cancel_flag`).
- Gaps: line and area series split at missing values (`CleanSeries::breaks`,
  `SeriesGeometry::breaks` and `segments`); `Series::span_gaps` bridges them.
- Bubble series (`Series::bubble`) with area-proportional radii bounded by
  `Theme::bubble_min_radius` / `bubble_max_radius`, and circle hit testing.
- Pie and donut series (`Series::pie`, `Series::donut`): inner radius,
  pad angle, rounded corners, percentage labels inside or outside with
  leader lines and no overlap, a per-slice legend, sweep animation and
  polar hit testing (`ChartLayout::pie`).
- Sparklines (`Chart::sparkline`) and highlight dots for the minimum,
  maximum and last point (`Chart::highlights`, `Highlights`).
- Golden PNG regression tests (`tests/golden.rs`) and examples
  (`line_area`, `bars`, `donut`, `animated_transition`).
- Default look from the chart-flat design manual (`docs/DESIGN_SYSTEM.md`):
  validated 8-slot light and dark palettes (`theme::LIGHT_PALETTE`,
  `theme::DARK_PALETTE`) and chrome colors; scatter and bubble series
  capped to slots 1–3 (`Theme::point_palette_slots`); 14 / 12 / 11 px type
  scale, 22 px title row, 20 px legend rows and 8 px label gap.
- Direct labels (`Chart::direct_labels`, on by default): end dots and end
  values for up to four line or area series, and the tallest grouped bar's
  value at its tip.
- Legend swatches follow the mark (`layout::SwatchShape`).
- Bars at most 24 px wide with 2 px gaps; stacked segments separated by
  2 px with only the outer end rounded (`SeriesGeometry::bar_round`).
- Scatter points get a 2 px surface ring. Bubbles are drawn largest first
  (`ChartLayout::bubble_order`) with a translucent fill
  (`Theme::bubble_opacity`, 70%) and a 1.5 px border in the series color
  (`Theme::bubble_border_width`), so overlapping bubbles blend and the
  ones underneath stay readable, as in Chart.js.
- Pie and donut: exact slice outlines with per-corner arcs and a 2 px
  straight gap (`Theme::slice_gap`), apex rounding that shrinks with the
  slice angle, slices named outside on leader lines with percentages
  inside where they fit, no legend when every slice is named, and a donut
  center callout (`Series::center_text`).
- `SeriesGeometry::values` (drawn value per point or bar) and
  `HighlightDot::radius` / `ring`.
- The monoline vector test font (`tests/support/vector_font.rs`) replaces
  the 5 × 7 pixel font.
- Animation for every chart type (`tests/animation.rs`):
  - `ChartState::reveal` draws line and area series from left to right,
    ending on an interpolated point at the cut, with highlight dots
    following, and sweeps a pie by a share of a full turn;
    `ChartState::with_reveal`.
  - `ChartState::marker_scale` grows scatter points and bubbles from
    radius 0 with their ring or border intact
    (`ChartState::with_marker_scale`, `anim::MAX_MARKER_SCALE`).
  - `ChartState::xs` moves points along x.
  - `Chart::entry_state` is the default entry animation's start (values at
    the drawn baseline, markers at radius 0, pie slices at 0).
  - `Chart::transition_from` morphs one dataset into another without a
    jump: lines resampled along x when their length changes (gaps bridged),
    bars and markers matched by index (new ones grow in), pie weights
    rescaled so the pie stays a full circle.
  - `Easing::QuartOut` (Chart.js's `easeOutQuart`) and
    `ChartState::from_values`.
- `ChartLimits::max_canvas_pixels` (default and ceiling
  `svg_flat::raster::MAX_PIXELS`): hosts can refuse large canvases with
  `ChartError::InvalidSize`.
- `tests/parity.rs` (Chart.js behavioral parity per chart type) and
  `tests/destructive.rs` (every builder and output attacked with hostile
  numbers, canvases, limits, strings, sizes and timings).
- Keyframe goldens (`tests/golden/keyframes/`): line and area, stacked
  bars, bubbles and donut at progress 0, 0.25, 0.5, 0.75 and 1, the last
  frame checked equal to the static chart.
- `animation_showcase` example: frame strips of every chart type's entry
  and update animations; `animated_transition` now morphs into a longer
  dataset with `Chart::transition_from` and writes frame strips.
- Partial pie and donut arcs, Chart.js style: `Series::rotation_deg`
  (start angle, default −90°, 12 o'clock) and `Series::circumference_deg`
  (default 360°; negative runs counter-clockwise), both clamped to
  ±360°, with `rotation_degrees` / `circumference_degrees`,
  `data::DEFAULT_ROTATION` and `data::FULL_CIRCLE`. A partial arc is sized
  and centered by its own bounding box, so half donuts and gauges fill the
  plot.
- Interactive legend: `HitTarget` (`Mark` or `LegendItem`),
  `Chart::hit_target` and `ChartLayout::hit_target` (legend boxes on every
  row, then marks), `LegendEntry::bounds`, and `Chart::toggled` to flip
  the series or slice behind a legend click.
- Hidden series and slices: `Chart::hidden_series`, `Chart::hidden_slices`,
  `is_series_hidden`, `is_slice_hidden`, `hidden_series_list`,
  `hidden_slices_list`. A hidden series stays in the legend, muted
  (`layout::HIDDEN_LEGEND_OPACITY`) and struck through
  (`LegendEntry::hidden`), and is left out of the axis domains, bar groups,
  stacks, direct labels, highlight dots, marks and hit testing; hidden
  slices count as 0 and the others share the arc and the percentages.
- Animated legend toggles and layout changes: `ChartState::visibility`
  (a fading series narrows out of its bar group and its stacked segments
  shrink), `ChartState::y_domain` / `x_domain` and `ChartState::plot`,
  set by `Chart::state` and started from the previous chart by
  `Chart::transition_from`, so axes, gridlines, tick labels, margins and
  marks slide together instead of snapping.
- Tooltips: `Chart::tooltip_at` (keeps the cached layout, so it is cheap
  per pointer move), `Chart::tooltip`, the `tooltip` module (`Tooltip`,
  `TooltipMode`, `MIN_PADDING`, `EDGE_MARGIN`, `MAX_FIT_ROUNDS`) and
  `Theme::tooltip` (`TooltipStyle`). The card is compact and translucent
  (`rgba(24, 24, 27, 0.82)` light, `rgba(38, 38, 42, 0.86)` with a
  `rgba(255, 255, 255, 0.14)` border dark; 8 × 11 px padding, 6 px
  corners, 11 px type), lists one row per mark (swatch, name, value), and
  is placed 10 px from the mark away from the title, legend, donut callout
  and slice labels, clamped so it never leaves the canvas; drawn by
  `render_into`, `render_state_into`, PNG and SVG alike.
- `TooltipMode` and `Chart::tooltip_mode`: `Auto` (default) uses index
  mode on line, area and bar charts (every shown series at the hovered x
  in one card, Chart.js `mode: 'index'`) and nearest mode elsewhere.
- Hover emphasis: `Chart::hover_at`, `Chart::pointer_at`, the `hover`
  module, `Theme::hover` (`HoverStyle`), `Theme::crosshair` and
  `theme::lighten`. A hovered point grows from 4 to 6 px inside a 4 px
  halo at 22%, a bubble gets the halo, a bar lightens by 8% OKLCH
  lightness, a slice pops out 4 px, and a 1 px crosshair marks a hovered
  point's x. `ChartState::hover` (`Hover`, `anim::MAX_HOVER_MARKS`)
  carries it, so hover animates in and out.
- A fixed draw order on every chart type (`scene` module docs, "Layers"):
  surface, gridlines and zero baseline, area washes, bars and lines,
  scatter and bubbles, dots and plot labels, legend and title, hover,
  tooltip.
- Goldens for a half-donut gauge, a 270° donut, a counter-clockwise half
  pie, hidden series and slices in the legend, tooltips at edges, corners
  and on a tiny canvas, hover states (index mode on lines and bars, donut
  pop-out, bubble halo), and keyframes of a legend toggle and of hover
  moving between points; `animation_showcase` gains gauge, legend-toggle
  and hover strips.

- `examples/playground`, *Rust Charts — Chart Playground*: an interactive
  desktop showcase in its own unpublished crate and workspace. It has a
  catalog of every chart type and feature with variants, code snippets
  and descriptions, plus search, a light/dark switch, animated hover and
  tooltips, legend toggles, replay, and HiDPI resizing. Three backends sit
  behind features: `backend-cpu` (winit + softbuffer, the whole UI drawn
  by svg-flat), `backend-egui` and `backend-slint`. All three have a
  *Live tweak* sandbox (bar label mode, tooltip mode, begin at zero,
  reverse, dashed grid, scaled or shuffled data, re-rendered and animated
  at once, with the builder calls added to the code panel), the same
  syntax colors in the code panel, a renderer / window status label and a
  copyright footer.

- docs.rs builds the documentation for Linux, macOS, Windows and
  `wasm32-unknown-unknown` (`[package.metadata.docs.rs]`); the README
  documents the supported hosts (CPU, egui, Slint, GPU renderers, the
  web).

- Chart.js axis parity:
  - `Axis::reverse`, `begin_at_zero`, `suggested_min` / `suggested_max`,
    `grace` (fractional headroom), `position` (`AxisPosition`: x on
    top, y on the right), `tick_padding` and `rotation(min, max)`.
  - Styling: `grid_dash`, `border(width, color, dash)` and
    `tick_marks(length, width)`.
  - Multiline tick labels (`\n`, up to `layout::MAX_LABEL_LINES`).
  - `NumberFormat` (`Plain`, `Compact` 1.2k/3.4M, `Percent`,
    `Currency(char)`) for tick labels, direct labels and tooltip values.
- Dual y axes: `Series::y_axis(AxisId::Secondary)` and `Chart::y2_axis`.
  The secondary axis has its own domain, ticks, title, format and
  stacks, is drawn on the right, and appears in `ChartLayout::y2_scale`
  and `ChartState::y2_domain` (animated).
- Titles and legends: `Chart::subtitle`, `Chart::title_align`,
  `Chart::legend_position` (`LegendPosition::Top`, `Bottom`, `Left`,
  `Right`) and `Chart::legend_align` (`Align`).
- Time axes: `Axis::time()`, `Axis::timeseries()` (points evenly spaced
  in data order, so weekends and outages take no room) and
  `Axis::time_unit(TimeUnit::Milliseconds)`. `scale::time_ticks` steps
  through calendar months (1, 2, 3, 6) and years instead of 30- and
  365-day approximations.

- Radar and polar area charts: `Series::radar` (`Mark::Radar`) and
  `Series::polar_area` (`Mark::PolarArea`) on a radial linear scale (the
  `radial` module, `ChartLayout::radial`, `RadialGeometry`,
  `RadialSlice`). The scale takes its options from `Chart::y_axis`.
  Rings are polygons on a radar and circles on a polar area, with spokes
  and spoke names, and the start angle comes from `Series::rotation_deg`.
  Entry, toggle and data animations, hover (vertex halo, slice growth),
  tooltips, legend toggles and hit testing all work on them.

- Live edits: `Chart::map_series`, `Series::with_values`, and the
  getters `Chart::x_axis_settings`, `y_axis_settings`,
  `y2_axis_settings`, `bar_label_mode_setting` and
  `tooltip_mode_setting`.
- `BarLabelMode` (`PeakOnly`, the default; `All`; `None`) with
  `Chart::bar_label_mode` and a per-series override,
  `Series::bar_label_mode`. In `All` mode every grouped bar is labelled at
  its tip (negative values below the bar) and every stacked segment tall
  enough is labelled inside it; overlapping labels are left out.
  `ChartLayout::data_labels` is public.
- Reference (threshold) lines: `Chart::reference_line` with
  `ReferenceLine::horizontal` / `vertical`, `.secondary()`, `.color()`,
  `.dash()` and `.width()` (`ReferenceAxis`: `Y`, `Y2`, `X`). Their values
  join the axis domain; labels go to the first free spot inside the plot;
  `ChartLayout::references` (`layout::ReferenceGeometry`). They count with
  annotations against `ChartLimits::max_annotations`.
- A static website (`docs-site/`, published to
  <https://torocruzand.github.io/chart-flat/> by
  `.github/workflows/pages.yml` once the repository is public) with a
  light and dark theme, a gallery rendered by chart-flat
  (`examples/generate_site_svgs.rs`) with hover previews and copyable
  code, the core guarantees, the pipeline and a quickstart.
- Horizontal bar charts, grouped and stacked: `Chart::horizontal`,
  `Series::horizontal_bar`, `Chart::is_horizontal`,
  `ChartLayout::horizontal`, module `hbar`. Rows down the left, values
  along x from zero, signs apart in stacks, rounded outer ends, value
  labels in every `BarLabelMode`, entry animation, hover, index and
  nearest tooltips, legend toggles, reference lines and annotations.
- Error bars and confidence bands: `Series::error_bars`,
  `error_margins`, `confidence_band`, `intervals`, `interval_style`
  (`IntervalStyle`), `CleanSeries::intervals`,
  `SeriesGeometry::intervals` / `interval_style`, and the theme's
  `band_opacity`, `error_bar_width`, `error_bar_cap`. Intervals widen the
  domain, ride animations and show in tooltips.
- `NumberFormat::Custom` (`scale::ValueFormatter`), with its output cut
  to `scale::MAX_CUSTOM_CHARS` and control characters removed.
- One-call constructors: `Chart::line_chart`, `bar_chart`,
  `horizontal_bar_chart`, `pie_chart`, `donut_chart`, `radar_chart` and
  `scatter_chart` (at most `MAX_HELPER_SERIES` series read).
- Getters for every builder setter: `Chart::dimensions`, `title_text`,
  `subtitle_text`, `categories_list`, `title_alignment`,
  `legend_position_setting`, `legend_alignment`, `theme_setting`,
  `is_stacked`, `legend_mode`, `annotations_list`, `reference_lines`,
  `glyph_outliner_setting`, `cancel_flag_setting`, `is_sparkline`,
  `highlights_setting`, `direct_labels_setting`, `tooltip_position`,
  `hover_position`; `Series::is_horizontal`.
- `NumberFormat::Fixed(n)` (exactly `n` decimals, at most
  `scale::MAX_DECIMALS`).
- Bar + line combo charts are documented and tested (golden
  `combo_reference_lines`).

### Changed

- The crate package lists its files explicitly: the golden images stay
  in the repository (they would exceed the crates.io size cap) and
  `tests/golden.rs` skips its comparisons without them; the brand SVGs in
  `assets/` ship. `homepage` points at the website.
- The README's logo and showcase images use
  `raw.githubusercontent.com` URLs and its links are absolute, so they
  render on crates.io too.

- `Series` constructors, `with_values` and `with_x` take any
  `IntoIterator` of `f64` or `&f64` (slices, `Vec`, arrays, iterators),
  reading at most `data::MAX_INPUT_VALUES`; an untyped empty `vec![]`
  now needs a type (`Vec::<f64>::new()`).
- `NumberFormat` is `Clone` but no longer `Copy` (it can hold a
  closure); `NumberFormat::format` takes `&self`.

- Horizontal x tick labels need 16 px of clear space between neighbours
  (`layout::MIN_X_LABEL_CLEARANCE`) and may fill at most 72% of the tick
  spacing (`layout::MAX_X_LABEL_FILL`); denser labels, such as ISO dates,
  rotate 45° or thin out instead of nearly touching.

- `ChartState` has new public fields (`xs`, `marker_scale`, `reveal`,
  `visibility`, `y_domain`, `x_domain`, `plot`, `hover`) and a hand-written
  `Default` (`reveal` is 1); struct literals need
  `..ChartState::default()`.
- `Theme` has new public fields (`bubble_border_width`, `tooltip`,
  `hover`, `crosshair`), `TooltipStyle` splits `padding` into
  `padding_x` / `padding_y`, `Tooltip` lists `targets` and `swatches`,
  and `LegendEntry` has new fields (`hidden`, `bounds`); struct literals need the
  new fields (or `..Theme::light()`).
- `Chart::state` now lays the chart out (it fills the axis domains and
  the plot rectangle), so it reports layout errors such as
  `ChartError::InvalidSize` too.
- A transition from `Chart::transition_from` now starts on the previous
  chart's axis domains and plot rectangle instead of snapping to the new
  ones on the first frame; margins and tick values are still the
  target's, and ticks an animated domain moves off the plot are left out.
- Label widths measured through the outliner are cached per chart
  (`layout::MAX_CACHED_WIDTHS`), shared by the layout, animation frames
  and tooltips, and reset by every builder method; a pie animation frame
  reuses the data pass of the cached layout instead of repeating it.
- `SeriesGeometry::radii` now holds a radius for scatter points too.
- Animation frames reuse the chart's cached sanitized data instead of
  sanitizing the input again on every `render_state_into`; `Chart::state`
  reports `ChartError::LimitExceeded` past `max_series` like the layout,
  instead of ignoring the extra series.

- Labels are measured with svg-flat's `TextRequest::layout` and drawn with
  `VectorScene::push_text` instead of generating, escaping and parsing
  `<text>` SVG documents. Rendering is unchanged. svg-flat is pinned to
  the git commit that adds this API (svg-flat#25) until it is released on
  crates.io.
- X labels rotate only to 45°, then thin to strides 1, 2, 3, 4, 6, 8, 12,
  24 (`layout::THIN_STEPS`) instead of rotating to 90°.
- The y domain is rounded to the same nice step as its ticks, so the top
  gridline is always labeled; y ticks are denser (about every 26 px).
- The axis line sits at zero when the domain spans it.
- The x axis has no gridlines unless `Axis::grid(true)` is set
  (`Axis::grid_setting` replaces `Axis::has_grid`).
- Bubble radius is `r_max · √(size / size_max)` clamped to 4..=28 px.
- Donut inner radius is 60%; `Theme::bar_gap` is now a gap in pixels;
  `Theme::slice_pad_angle` is replaced by `Theme::slice_gap`;
  `polar::MIN_LABEL_FRACTION` is 2%; percentages are whole numbers.
- Bubble padding no longer moves axis bounds the caller fixed. Auto
  domains leave the largest radius, the full border and 2 px
  (`layout::BUBBLE_EDGE_GAP`) on every side; at a fixed end the plot keeps
  the exact range and the marks' clip (`ChartLayout::mark_area`) reaches
  past it, so edge bubbles are drawn whole.
- A hovered slice grows outward (outer radius + 4 px) instead of moving
  off-center, so its gaps stay even; a slice's tooltip sits outside the
  ring.
- The hover crosshair is drawn for line and area points only by default
  (`Axis::crosshair` overrides it); tooltips keep clear of it and of
  direct value labels and tick labels.
- During an animation frame the tooltip follows the most strongly hovered
  mark and fades with it, instead of showing the destination from the
  first frame.
- While an animated y domain reaches past the target's ticks, the
  target's gridlines continue there.
- The axis baseline is drawn under the marks (with the gridlines) and the
  title and legend over the plot's labels; a scatter series is drawn over
  every line and bar series instead of in series order.

### Fixed

- Short plots (a 960 × 110 chart, or the playground with the sandbox
  open): y tick labels keep at least a line height plus 4 px between them
  (`layout::MIN_Y_LABEL_GAP`; every k-th label is kept, counted from
  zero) instead of stacking; the largest bubble is capped to 22% of a plot
  side under 140 px, its whole room to a quarter (`layout::SHORT_PLOT`,
  `layout::MAX_BUBBLE_SHARE`), so bubble padding no longer turns
  `5 ..= 80` into `-200 ..= 300`; and `scale::nice_domain` refines a
  coarse step until the domain is within 1.5 times the data's span.

- Narrow axes no longer repeat tick labels: scientific labels get the
  mantissa digits the step needs (`1.00010e-10` instead of seven
  `1.00e-10`), each axis uses one notation (no more `900000000000000`
  next to `1.00e15`), `Compact` / `Currency` print the full number when
  three unit decimals are not enough (`1000.0012` instead of `1k`), and
  plain decimals go up to 15 (`scale::MAX_DECIMALS`) instead of 12.
- Zero on a scientific axis prints `0`, not `0.000000000000`.
- Direct end labels and tooltips use the axis's tick step: a value on a
  1e-7-wide axis prints `1.0000002`, not `1`; percent end labels drop
  trailing zeros like plain ones.
- A linear span is widened only below 1e-14 of its magnitude
  (`scale::MIN_RELATIVE_SPAN`; was 1e-12), so `1e15 ..= 1e15 + 1000` is
  drawn instead of flattened.
- Log axes with fewer than three decades get 2× and 5× ticks, and log
  axes with no power of ten inside get nice linear ticks instead of the
  two ends only.
- A radar with one spoke draws its vertex dot (it drew nothing), and
  crowded spoke names are thinned instead of overlapping
  (`radial::spoke_stride`).
- Bars are at least 1 px wide (`layout::MIN_BAR_WIDTH`), so a thousand
  categories no longer fade into sub-pixel stripes, and stay inside the
  x range.
- Annotations on a time-series x axis are placed at their time's rank.

- A hovered point on the plot's edge (at the domain's maximum, or at
  either x end) no longer has its halo and grown marker cut by the plot
  clip: `ChartLayout::mark_area` reaches past the plot by the hover room
  (grown marker, halo and 2 px) on every side.

- The plot no longer changes width while direct end-value labels animate
  (the label room came from the frame's value text, so every x position
  moved during a transition).
- Y tick labels no longer stack on top of each other when the plot is
  too short for all of them (a 120 × 80 canvas with a title and legend):
  labels closer than a line height to the previous one are left out.
- Bubble padding includes what is drawn outside the bubble (now the outer
  half of its border), so the largest bubble is no longer clipped at the
  edge of an auto-ranged plot.
- Overlapping bubbles no longer hide each other: the near-opaque fill and
  the surface ring knocked out the marks underneath.
- The animation keyframe goldens (`tests/golden/keyframes/`) are now
  committed: `.gitignore` re-included only `tests/golden/*.png`, so a fresh
  checkout failed every keyframe test.
- A hit test inside both a small bubble and the larger bubble under it
  returns the small one, which is drawn on top (it returned the lower
  series index).
- A pie or donut no longer changes radius, moves, or gains a legend
  while it sweeps or morphs: its frame comes from the data, and only the
  slices and their labels move.
- A stacked segment of zero height (a bar growing from 0, or a value
  morphing through 0) no longer takes the rounded cap from the visible
  segment below it.
- `Theme::easing` is documented as a suggestion the host passes to
  `AnimationState::new`; it was described as the default easing, but
  chart-flat never applied it.
- Documentation brought in line with the code: the scene stage (exact
  slice outlines, per-bubble surface rings, batched scatter rings, glyph
  runs instead of text documents), animation capabilities, hit-test ties,
  y label thinning, Miri scope and the new test suites.
- Governance and design documents, and CI (fmt, clippy, tests in debug and
  release, docs, wasm32, Miri, AddressSanitizer).

[Unreleased]: https://github.com/torocruzand/chart-flat/compare/v0.2.1...HEAD
[0.2.1]: https://github.com/torocruzand/chart-flat/compare/v0.2.0...v0.2.1
[0.2.0]: https://github.com/torocruzand/chart-flat/compare/v0.1.0...v0.2.0
[0.1.0]: https://github.com/torocruzand/chart-flat/releases/tag/v0.1.0
