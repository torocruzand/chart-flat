# Changelog

All notable changes to this project are documented here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project
adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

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
- Scatter points and bubbles get a 2 px surface ring; bubbles are drawn
  largest first (`ChartLayout::bubble_order`) at 78% opacity.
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
    radius 0 with their 2 px ring intact (`ChartState::with_marker_scale`,
    `anim::MAX_MARKER_SCALE`).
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

### Changed

- `ChartState` has new public fields (`xs`, `marker_scale`, `reveal`) and
  a hand-written `Default` (`reveal` is 1); struct literals need
  `..ChartState::default()`.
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
- Bubble padding no longer moves axis bounds the caller fixed.

### Fixed

- The plot no longer changes width while direct end-value labels animate
  (the label room came from the frame's value text, so every x position
  moved during a transition).
- Y tick labels no longer stack on top of each other when the plot is
  too short for all of them (a 120 × 80 canvas with a title and legend):
  labels closer than a line height to the previous one are left out.
- Bubble padding includes the 2 px surface ring, so the largest bubble's
  ring is no longer clipped at the edge of an auto-ranged plot.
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
