# Verification

chart-flat takes untrusted data and must give the same picture on every
backend. This page lists the checks, what each covers and where it runs.
The library has one dependency (svg-flat) and no dev-dependencies; any
heavier tool runs in CI or in a standalone, unpublished crate.

| Check | Scope | Where |
|---|---|---|
| Unit tests (`src/**`) | numeric helpers, nice numbers, tick generators, time formatting, LTTB, easing curves, hit index, rotation solver, SVG serializer pieces | every PR (`ci.yml`), debug and release |
| `tests/sanitization.rs` | hostile data through the whole pipeline (see below) | every PR, debug and release |
| `tests/api.rs` | scene emission, PNG / RGBA8 / SVG outputs, frame reuse, hit testing, stacking, animation, text through a mock outliner, icons, limits, cancellation, gaps, bubbles, pie geometry and labels, sparklines | every PR, debug and release |
| `tests/animation.rs` | every chart type's entry and update transitions at many progress values, against geometry derived from the target layout; buffer reuse; hostile timing and states | every PR, debug and release |
| `tests/parity.rs` | Chart.js behavioral parity on known-convention datasets per chart type, axes, hit testing, bubble translucency, partial pie arcs, legend hit targets and hidden series, legend-toggle animation, tooltips (index and nearest mode, translucency, placement off the header and donut callout), hover emphasis and its animation, layer order, fixed-axis bubble insets | every PR, debug and release |
| `tests/destructive.rs` | every builder and output attacked with hostile numbers, canvases, limits, strings, sizes, timings, arcs, hidden sets, tooltip positions and styles, hover on degenerate charts and hostile hover entries; every scene finite and inside the coordinate limit, every tooltip card inside the canvas | every PR, debug and release |
| `tests/golden.rs` | golden PNGs of every chart type in both themes, partial arcs, hidden series in the legend, tooltips at edges and corners, hover states (index mode on lines and bars, donut pop-out, bubble halo), and animation keyframes, text drawn with the vector font | every PR, debug and release (not under Miri) |
| Examples | `examples/*.rs` build with `--all-targets` | every PR |
| Doctests | examples in the API docs | every PR |
| rustdoc with `-D warnings` | broken links, missing docs | every PR |
| wasm32 build | `wasm32-unknown-unknown`, no threads or OS calls | every PR |
| Miri | undefined behaviour, leaks and data races in the interpreter, over the unit tests, `tests/api.rs`, `tests/animation.rs`, `tests/parity.rs`, `tests/destructive.rs` and `tests/sanitization.rs` (heavy tests skipped, see below) | every push to `main` |
| AddressSanitizer | the full test suite with std rebuilt instrumented | every push to `main` |

## Analytic geometry and layout tests

Expected values are derived from the geometry, never recorded from
current output:

* Ticks: `0..97` with six ticks gives `0, 20, 40, 60, 80`; log ticks fall
  on each decade; time labels match known dates (`2000-02-29`).
* Rotation solver: given tick spacing, label width and line height, the
  chosen angle and stride follow from the inequalities in
  `docs/ARCHITECTURE.md`; the layout test checks that every pair of
  rotated labels satisfies `d · sin θ ≥ line height`.
* Text: with a mock outliner whose glyphs have known widths, the measured
  title width equals the computed ink extent.
* Bars: stacked bars share edges exactly; hit tests at a bar's center
  return that bar at distance 0.
* SVG round trip: the SVG string, parsed and rendered by svg-flat,
  matches the direct render within anti-aliasing rounding.

* Gaps: leading, trailing, consecutive and single interior `NaN` values
  give the expected runs, in sanitization and in the layout's segments.
* Pie: slice angles add up to a full turn starting at 12 o'clock, every
  angle is proportional to its value, every slice of at least 2% is named
  outside (so no legend is shown), outside labels keep 16 px between
  neighbours, and a hit test at a slice's label anchor returns that slice.
* Slice outlines: every flattened point of pie and donut slices of many
  widths (6° to nearly a full turn) lies inside its sector, the rim
  reaches the outer radius, and a 6° wedge's tip stays within a corner
  radius of the gap's apex (`src/polar.rs`).
* Bars: grouped bars are at most 24 px wide; stacked segments are 2 px
  apart and only the outer one is rounded.
* X labels: eight long category labels rotate 45° and stay apart; 48
  dense labels stay horizontal at a stride from `THIN_STEPS`, at least
  8 px apart.
* Bubbles: radii follow `r_max · √(size / size_max)` clamped to the theme
  range, bubbles are ordered largest first, and a hit just inside a large
  bubble's edge hits while the bounding-box corner does not. Each bubble
  is a fill at the theme's 70% opacity and a 1.5 px series-colored
  border, with no surface fill; the pixel at a small bubble over a large
  one shows the large one through it (its red channel drops by the
  computed blend), and the pointer reaches the large bubble around the
  small one.
* Arcs: a default pie spans `2π` from `−π/2`; 90°, 180°, 270° and −180°
  arcs sweep exactly that angle; a negative arc ends its first slice at
  the start angle; NaN, infinite and out-of-range angles clamp or fall
  back to the defaults; a 0° arc draws and hits nothing; a half donut on a
  wide canvas is drawn more than 1.3 times larger than the full circle
  and stays inside the plot.
* Legend and hidden series: the center of every legend box, on every row
  of a wrapped legend, is that series' `HitTarget::LegendItem`; a hidden
  series leaves the y domain, the bar group (the others land exactly where
  a chart without it puts them), the stacks and the hit index, and keeps a
  muted legend entry; hiding every series draws the empty axes; a toggle
  animates both ways with no bar moving more than 6 px between 1/40 steps,
  starting exactly on the old layout and ending exactly on the new one.
* Tooltips: the title and body name the mark (`Q1` / `North: 12.5`,
  `Docs` / `storage: 1 (25%)`); at each corner of the plot the card goes
  right unless that would leave the canvas and above unless that would,
  and every label stays inside it; 50,000-character names are bounded and
  shortened with an ellipsis; without a font the card adds exactly three
  commands (fill, border, swatch); the SVG and PNG outputs carry the card
  (its pixel over white is the 82% blend of `rgba(24, 24, 27)`), and
  setting the pointer keeps the cached layout. Index mode lists every
  shown series at the hovered x in series order (`North: 18`,
  `South: 14`, `West: 8`), drops hidden series and series with a gap
  there, and falls back to one row on scatter and pie charts; for every
  slice of a donut the card avoids the callout and the title, and a point
  under the legend gets a card that covers no legend entry.
* Hover: a hovered scatter point is a 6 px dot directly after its 4 px
  halo at 22% opacity, with a 1 px crosshair at its x the full plot tall;
  a hovered bar is redrawn at exactly `lighten(color, 0.08)` with no
  crosshair; a hovered slice is the only fill with a transform, `4 px`
  along its middle angle; hidden series are never hovered; a hover moving
  between points is at 0.5 on both at mid-transition and fades out
  completely when the pointer leaves.
* Layers: grid < baseline < area wash < line < scatter dot < bubble <
  legend swatch < crosshair < tooltip card in the command list, and only
  the card's own parts follow it.
* Bubble edges: bubbles at the corners of fixed `0..=100` axes keep the
  caller's domains, the zero line is the plot's bottom edge, and every
  bubble lies whole inside `mark_area`, which the scene clips to; auto
  domains leave radius, border and 2 px inside the plot on every side at
  360 × 240, 320 × 200 and 240 × 160.
* Edge points: points at the domain's maximum and at both x ends keep
  their grown marker and halo inside `mark_area`, which the scene clips
  to.
* Round 4 interaction: crosshairs appear for hovered areas and lines
  only, unless `Axis::crosshair` says otherwise or `Theme::crosshair` is
  `None`; the tooltip keeps clear of the crosshair; every donut slice's
  card lies outside the grown ring; no bar's card covers the peak value
  label; a hovered slice reaches exactly 4 px further, the others not at
  all; a hidden-series transition still has a gridline within one step of
  the plot top at a quarter of the way; a frame's card belongs to the
  more strongly hovered point and fades with it.

* Animation (`tests/animation.rs`): a rising line sits at
  `base + (target − base) · t`; a revealed line keeps every point left of
  the cut and ends on the crossing segment at the cut; bubble radii are
  `target · t`, each body followed by its 1.5 px border on the same
  circle; stacked bars keep their
  direction and only the outer segment is rounded at every `t`; a donut's
  swept angle is `t · 2π` from 12 o'clock; a pie morph stays a full turn;
  the pie's center, radius and legend never change during a transition; a
  morph between two charts starts on the old axis domains and ends
  exactly on the new layout.

* Axes (`tests/parity.rs`):
  - number formats in tick labels, end labels and tooltips (`2.5M`,
    `12.5%`, `-$1.5k`);
  - suggested bounds and grace widen the domain, data past them still
    counts, and NaN options are ignored;
  - reversed and repositioned axes put labels on the chosen side, with
    reversed bars rounded at the far end;
  - dual axes measure each series on its own scale, keep the secondary
    axis when its series is hidden, and drop it with no secondary series;
  - dashed grids and borders are dashed strokes;
  - tick padding offsets labels exactly;
  - rotation limits are honoured (thinning instead when the maximum is
    0);
  - subtitles and every legend position stay clear of the plot and stay
    clickable;
  - millisecond time axes tick on calendar months, and time series space
    points evenly.
* Extreme domains and labels:
  - no axis repeats a tick label on a 1e-7-wide axis at 1, a 1e-14-wide
    one at 1e-10, 0 ..= 1e15, a 1000-wide span at 1e15 (drawn, not
    flattened), subnormals, and narrow `Compact`, `Percent` and
    `Currency` axes; scientific and plain labels never mix on one axis;
  - end labels and tooltips keep the narrow axis's digits
    (`1.0000002`, `a: 1.00000015`);
  - log axes over `1.01 ..= 1.02`, `1 ..= 50` and twelve decades get
    distinct ticks (2× and 5× multiples when few decades show);
  - `NumberFormat::Fixed` prints exact, capped decimals.
* Horizontal bars:
  - bars start at zero and end at their value (negatives to the left),
    grouped bars stack down each row, rows run top to bottom, names sit
    right-aligned left of the plot, ticks below it, gridlines vertical,
    and the peak label right of the longest bar;
  - the entry animation grows bars from zero (half width at half time),
    hover redraws the bar lighter, an index tooltip lists both series of
    the row, nearest mode one, a legend click empties a series and
    transitions, and a reversed value axis grows bars to the left;
  - stacks keep signs apart, round only the outer segment and label
    inside wide segments.
* Intervals and formats:
  - error bars stand on bar centers, swap reversed pairs, skip NaN pairs,
    widen the domain and show `(low – high)` in tooltips; symmetric
    margins skip negative ones;
  - a band fills under its line, splits at gaps, and moves with the entry
    animation; horizontal bars get horizontal whiskers;
  - `NumberFormat::Custom` labels ticks, end labels and tooltips,
    compares by `Arc`, and debugs without its closure.
* Short canvases: 960 × 110 bubble, line, grouped bar and seven-tick
  charts keep their y tick labels at least 4 px apart; bubbles stay
  within 22% of the short plot's side and the bubble domain within three
  times the data span; a short line's domain stays within 1.5 times its
  span; a full-size bubble chart keeps the theme's radius.
* Ergonomics: constructors take slices, references, arrays and
  iterators; every one-call constructor builds the expected chart; every
  getter returns what its setter set.
* Combo and reference lines:
  - a line over bars passes through the band centers, is not stacked
    with stacked bars, and is hit-tested;
  - reference lines on y, y2 (and its primary fallback) and x sit at
    their mapped value across the plot, widen the domain to show the
    threshold, and their labels stay inside the plot and clear of each
    other, even when two compete for one corner.
* Radial charts:
  - one- and two-spoke radars draw their vertex dots and hit-test them;
  - thirty spoke names on a small radar are thinned so none overlap,
    the first spoke keeping its name, while five keep all;
  - radar vertices lie on their spokes at the distance their value maps
    to, with names outside the outer ring;
  - polar area slices share the circle equally with radius by value, and
    hidden slices shrink to 0;
  - radars grow out of the center and land exactly on the static
    layout;
  - toggles start on the old radial domain;
  - hovered vertices get no crosshair.

## Golden pixel tests

`tests/golden.rs` renders a fixed set of charts, mostly the design
manual's own examples (line and area, line and area with gaps, grouped and
stacked bars, scatter with bubbles, a bubble chart, pie, donut with a
center callout, rotated and thinned x labels, three sparklines; line,
bars, bubbles and donut in both themes; a half-donut gauge, a 270° donut
and a counter-clockwise half pie; grouped bars with a hidden series (both
themes) and a pie with a hidden slice; tooltips on a bar, at the right
edge (dark), at the plot's top-left corner, on a donut slice and on a
140 × 90 canvas; keyframes at progress 0, 0.25, 0.5, 0.75 and 1 of the
line and area entry, stacked bars growing, bubbles growing, the donut
sweep, a legend toggle hiding the tallest bar series, radar polygons
growing out of the center, and hover moving
between two points, whose last frame must equal the static chart; hover
states on lines in both themes, grouped bars, a donut and bubbles; dual
axes with formats, dashes, ticks and a border, reversed and repositioned
axes with multiline labels, compact numbers with grace, a millisecond
time axis and a trading-day time series; radar and polar area in both
themes, with hover; a bar and line combo with a budget line and a
release line; a 1e-14-wide axis at 1e-10 and a log axis with no power
of ten inside; grouped and stacked horizontal bars; a confidence band
with a custom millisecond format and grouped bars with error bars) and
compares each with
`tests/golden/<name>.png` (keyframes under `tests/golden/keyframes/`). Text is drawn with the monoline vector font in
`tests/support/vector_font.rs`, which needs no font files and gives the
same outlines everywhere.

The comparison tolerates anti-aliasing noise: std's `sin` and `cos` may
differ in the last bit between platforms, which can move an edge pixel's
coverage. A pixel counts as different when a channel differs by more
than 16 (gridlines differ from the surface by 23 or more, so a missing or
moved gridline is caught); the test fails when more than 500 per million
pixels differ.

The images guard against unintended changes. Regenerate them only for an
intended change you have looked at, and call it out in the PR:

```sh
CHART_FLAT_BLESS=1 cargo test --test golden
```

## Adversarial datasets

`tests/sanitization.rs` runs each of these through layout, scene, PNG and
SVG, and asserts that every emitted coordinate is finite:

* `NaN`, `+∞`, `−∞` in x and y, alone and mixed with valid values;
* empty series, all-`NaN` series, charts with no series;
* x and y vectors of different lengths;
* `f64::MAX`, `−f64::MAX`, `f64::MIN_POSITIVE`, constant series, tiny spans
  at 1e15 and 1e300, log axes over zero and negative values;
* non-finite and inverted fixed axis bounds; non-finite animation values
  and opacities;
* canvases of 0, 1 × 1 and `u32::MAX` pixels;
* one million points (LTTB to 4,096, under a generous 30 s bound for slow
  CI runners);
* per-series input caps and category caps;
* labels with markup, quotes, control characters, U+FFFF and 10,000
  characters.

`tests/destructive.rs` extends this to every public builder and output:
subnormals and `f64::MIN`, 100,000 × 100,000 canvases (a clean
`InvalidSize`), zero and `usize::MAX` limits, a million points per mark,
50,000-character labels, hostile states (including visibility, domains
and plot rectangles), themes and series options, animation `dt` of −1,
NaN and 1e9, every rotation and circumference from the hostile set and
the edge angles, a million hidden-series and hidden-slice indices, and
tooltips at a grid of points over canvases from 1 × 1 to 300 × 200, with
and without a font, 50,000-character names and a hostile tooltip style.
Every attacked chart also hit-tests and hovers its legend boxes, plot
corners and marks, and animates a legend toggle both ways. Hover and
every tooltip mode run over a 7 × 7 grid of pointers on empty, all-NaN,
zero-slice, single-slice, 0° arc, zero-span and 3 × 3 charts, animated in
and out; a state with a thousand hostile hover entries and a hostile
hover style render finite scenes.

Hundreds to thousands of bars (200, 1000, 5000 on 480 px) keep at least
1 px each inside the plot; stacked columns mix positive, negative, zero
and NaN segments (and negative-only stacks top out at zero); lines and
areas keep each lone valid point between NaNs as its own segment; pies,
donuts and polar areas with a 99.999% slice beside five 0.0002% ones, all
zeros or `f64::MAX` slices stay finite; radars with 1, 2, 40 spokes,
negative and non-finite values render; reference lines at every hostile
value, on every axis, with 10,000-character labels, invalid dashes and
NaN widths stay finite, log axes ignore non-positive ones, and they
count against the annotation limit; every `NumberFormat` stays short and
free of `NaN` / `inf` for every hostile value and step.

Horizontal bars: 500 rows on canvases from 1 × 1 to 480 × 300 (each bar
at least 1 px and inside the plot), negative-only stacks, every hostile
value grouped and stacked on linear and log axes with error bars, a
line series mixed in. Intervals: hostile lows and highs (NaN, ±∞,
±`f64::MAX`, subnormals), mismatched lengths and empty vectors on every
mark, as bars and bands, stacked; a million intervals downsampled with
their points. Custom formatters returning 1.7 MB of escape codes, ones
that panic, and every hostile value; labels stay under the limits. An
endless iterator reads exactly `MAX_INPUT_VALUES` values, and an endless
series list stops at `MAX_HELPER_SERIES` and fails the series limit
cleanly.

Canvases 960 px wide and 110, 60, 40, 24, 12 and 2 px tall, with a
title and twelve requested ticks, attack bubble, line (with a gap), bar,
scatter with error bars and horizontal bar charts; the y labels never
overlap.

## Packaging

`cargo package --list` ships the sources, the tests without the golden
images (`tests/golden.rs` skips its comparisons when `tests/golden/` is
absent), the examples, the brand SVGs, the README, changelog, security
policy and licenses: 48 files, about 230 KiB compressed, under the
10 MB crates.io cap. Until `svg-flat 0.1.2` is on crates.io the full
`cargo publish --dry-run` cannot verify (the published svg-flat 0.1.0 lacks
the text API), so the release check packages with `--no-verify` and
builds and tests the extracted tarball with
`--config 'patch.crates-io.svg-flat.git=…'` pointing at the pinned
commit.

## Website

`examples/generate_site_svgs.rs` renders the website's gallery with
chart-flat (14 charts × light and dark × at rest and hovered, through
`Chart::to_svg`); `.github/workflows/pages.yml` runs it and publishes
`docs-site/` to GitHub Pages once the repository is public.

Add a case here for every new loop, allocation or input.

## Miri

```sh
rustup toolchain install nightly --component miri
cargo +nightly miri test --lib --test api --test animation --test parity --test destructive --test sanitization
```

chart-flat has no `unsafe`, but Miri also checks svg-flat's code paths as
chart-flat drives them. Some tests are left out with
`#[cfg_attr(miri, ignore)]`, because rasterizing a whole canvas or laying
out hundreds of charts and frames takes tens of minutes in the
interpreter:
* the one-million-point test in `tests/sanitization.rs`, whose other
  tests check every scene there but skip encoding it to PNG;
* the three full-canvas raster tests in `tests/api.rs`;
* the frame-heavy tests in `tests/animation.rs`;
* the parity tests that rasterize (`to_png`, `render_pixmap`);
* the destructive tests that attack hundreds of charts;
* every golden test.

## wasm32

```sh
rustup target add wasm32-unknown-unknown
cargo build --target wasm32-unknown-unknown
```

The library uses no threads, clocks, file system or processes;
svg-flat's rasterizer stays single-threaded on this target.

## Not run locally

Mutation testing and other open-ended tools with unbounded memory run
only in CI, never on a developer machine (see AGENTS.md).
