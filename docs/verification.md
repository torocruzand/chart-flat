# Verification

chart-flat takes untrusted data and must give the same picture on every
backend. This page lists the checks, what each covers and where it runs.
The library has one dependency (svg-flat) and no dev-dependencies; any
heavier tool runs in CI or in a standalone, unpublished crate.

| Check | Scope | Where |
|---|---|---|
| Unit tests (`src/**`) | numeric helpers, nice numbers, tick generators, time formatting, LTTB, easing curves, hit index, rotation solver, SVG serializer pieces | every PR (`ci.yml`), debug and release |
| `tests/sanitization.rs` | hostile data through the whole pipeline (see below) | every PR, debug and release |
| `tests/api.rs` | scene emission, PNG / RGBA8 / SVG outputs, frame reuse, hit testing, stacking, animation, text through a mock outliner, icons, limits, cancellation | every PR, debug and release |
| Doctests | examples in the API docs | every PR |
| rustdoc with `-D warnings` | broken links, missing docs | every PR |
| wasm32 build | `wasm32-unknown-unknown`, no threads or OS calls | every PR |
| Miri | undefined behaviour, leaks and data races in the interpreter, over the unit tests and `tests/api.rs` | every push to `main` |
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

## Golden pixel tests (planned)

Golden PNGs of a fixed set of charts (each chart type, both themes, with
a deterministic mock outliner) will live under `tests/golden/`. They
guard against unintended changes; regenerating them requires a visually
verified, intentional rendering change called out in the PR.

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

Add a case here for every new loop, allocation or input.

## Miri

```sh
rustup toolchain install nightly --component miri
cargo +nightly miri test --lib --test api
```

chart-flat has no `unsafe`, but Miri also checks svg-flat's code paths as
chart-flat drives them. The one-million-point test (in
`tests/sanitization.rs`) and the three full-canvas raster tests in
`tests/api.rs` (`#[cfg_attr(miri, ignore)]`) are left out: rasterizing a
whole canvas takes tens of minutes in the interpreter.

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
