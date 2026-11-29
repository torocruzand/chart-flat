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
| `tests/parity.rs` | Chart.js behavioral parity on known-convention datasets per chart type, axes and hit testing | every PR, debug and release |
| `tests/destructive.rs` | every builder and output attacked with hostile numbers, canvases, limits, strings, sizes and timings; every scene finite and inside the coordinate limit | every PR, debug and release |
| `tests/golden.rs` | golden PNGs of every chart type in both themes, and animation keyframes, text drawn with the vector font | every PR, debug and release (not under Miri) |
| Examples | `examples/*.rs` build with `--all-targets` | every PR |
| Doctests | examples in the API docs | every PR |
| rustdoc with `-D warnings` | broken links, missing docs | every PR |
| wasm32 build | `wasm32-unknown-unknown`, no threads or OS calls | every PR |
| Miri | undefined behaviour, leaks and data races in the interpreter, over the unit tests, `tests/api.rs` and `tests/animation.rs` | every push to `main` |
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
  bubble's edge hits while the bounding-box corner does not.

* Animation (`tests/animation.rs`): a rising line sits at
  `base + (target − base) · t`; a revealed line keeps every point left of
  the cut and ends on the crossing segment at the cut; bubble radii are
  `target · t` with each ring exactly 2 px wider; stacked bars keep their
  direction and only the outer segment is rounded at every `t`; a donut's
  swept angle is `t · 2π` from 12 o'clock; a pie morph stays a full turn;
  the pie's center, radius and legend never change during a transition.

## Golden pixel tests

`tests/golden.rs` renders a fixed set of charts, mostly the design
manual's own examples (line and area, line and area with gaps, grouped and
stacked bars, scatter with bubbles, a bubble chart, pie, donut with a
center callout, rotated and thinned x labels, three sparklines; line,
bars, bubbles and donut in both themes; keyframes at progress 0, 0.25,
0.5, 0.75 and 1 of the line and area entry, stacked bars growing, bubbles
growing and the donut sweep, whose last frame must equal the static
chart) and compares each with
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
50,000-character labels, hostile states, themes and series options, and
animation `dt` of −1, NaN and 1e9.

Add a case here for every new loop, allocation or input.

## Miri

```sh
rustup toolchain install nightly --component miri
cargo +nightly miri test --lib --test api --test animation
```

chart-flat has no `unsafe`, but Miri also checks svg-flat's code paths as
chart-flat drives them. The one-million-point test (in
`tests/sanitization.rs`) and the three full-canvas raster tests in
`tests/api.rs`, the frame-heavy tests in `tests/animation.rs` and every
golden test (`#[cfg_attr(miri, ignore)]`) are left out: rasterizing a
whole canvas, or laying out dozens of frames, takes tens of minutes in
the interpreter.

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
