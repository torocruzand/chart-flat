# AGENTS.md — rules for AI coding agents (and humans) working on chart-flat

This file is the canonical instruction set for automated contributors
(Claude Code, Copilot, Cursor, Codex, Aider, …). `CLAUDE.md` and
`.github/copilot-instructions.md` point here. Read it fully before changing
anything.

## What this project is

`chart-flat` is a `#![forbid(unsafe_code)]` Rust charting library built on
[svg-flat](https://github.com/torocruzand/svg-flat). It sanitizes data,
computes scales, ticks and a collision-free layout, interpolates animation
states, and emits an `svg_flat::VectorScene`. From that one draw list a
host gets RGBA8 or PNG (svg-flat's CPU rasterizer), a GPU draw list, or an
SVG string. Chart data must be assumed hostile: it can come from users,
sensors or the network.

## Priority order (non-negotiable)

When goals conflict, decide in this order:

1. **Correctness and safety.** No panics on any data (`NaN`, infinities,
   empty series, mismatched lengths, extreme magnitudes, hostile labels and
   themes). CPU and memory bounded by `ChartLimits` and documented module
   constants. Cooperative cancellation through `Chart::cancel_flag`.
2. **Visual craft and layout determinism.** No overlapping labels. The same
   chart produces the same scene, command for command, on every platform
   and backend; outputs differ only in each backend's anti-aliasing.
3. **Frame performance.** A 60–120 FPS budget for interactive hosts:
   reuse `VectorScene` and `Pixmap` buffers, keep per-frame allocation near
   zero, downsample long series with LTTB, keep `PathId`/`GradientId`
   identities stable where svg-flat allows it.
4. **An ergonomic builder API.**

A nicer API or a faster frame that weakens 1 or 2 is rejected.

## Hard rules

- **One runtime dependency.** `[dependencies]` is `svg-flat = "0.1.3"` and
  nothing else; `[dev-dependencies]` stays empty. Do not add crates, build
  scripts, proc macros or git submodules without a maintainer's approval
  in the current conversation.
- **No `unsafe`.** It is forbidden at the crate level; never relax this.
- **No panics on data.** `unwrap`, `expect`, `panic!`, `unreachable!`,
  `todo!` and `unimplemented!` are denied in library code, and
  `clippy::indexing_slicing` is on: use `get`, iterators and pattern
  matching. Guard divisions, clamp before `as` casts from floats (NaN must
  be handled), and use `saturating_*` / `checked_*` for counts derived
  from data. `f32::clamp` and `f64::clamp` panic on NaN bounds, so
  `clippy.toml` bans them: use `crate::num::clamp_f32` / `clamp_f64`.
- **Every loop, recursion and allocation driven by data is bounded** by a
  `ChartLimits` field or a documented module constant (see "Resource
  limits"). No recursion over data.
- **Long work polls the cancel flag** (`data::is_cancelled`): per series,
  and every `data::CANCEL_POLL_POINTS` points in point loops.
- **Determinism.** No hash-order iteration in output paths, no time,
  locale or environment lookups, no thread-count-dependent results.
  Tie-breaks are by series index, then point index.
- **Use only real svg-flat APIs.** Check names against the svg-flat source
  or docs.rs before using them. If chart-flat needs something svg-flat
  does not expose, record it as a proposed svg-flat change; do not work
  around it with copies of svg-flat internals.
- **wasm32-unknown-unknown must build.** No threads, file system, clocks
  or processes in the library.
- **No breaking changes to the public API** without a `CHANGELOG.md` entry
  under "Changed" and a semver-appropriate version bump.
- **Toolchain:** Rust 1.100 (`rust-toolchain.toml`), edition 2024. Use
  `#[expect(…, reason = "…")]` instead of `#[allow]`.

## Workflow

- **Conventional Commits** (`feat:`, `fix:`, `docs:`, `test:`, `perf:`,
  `refactor:`, `ci:`, `chore:`), imperative subject, body explaining why.
- **The workflow depends on the repository's visibility.** Check it with
  `gh repo view torocruzand/chart-flat --json visibility` when unsure.
  - **While the repository is private:** work directly on `main` in
    clean, atomic Conventional Commits. Before every commit, run the local
    verification suite: `cargo fmt --all -- --check`,
    `cargo clippy --all-targets -- -D warnings`,
    `cargo test --all-targets`,
    `RUSTDOCFLAGS="-D warnings" cargo doc --no-deps` and
    `cargo build --target wasm32-unknown-unknown` (the full
    [Definition of done](#definition-of-done) still applies). GitHub
    issues, `issue-<N>` branches and pull requests are not required.
  - **Once the repository is public:** one issue, one branch, one pull
    request, strictly. Every bug fix and feature starts with a GitHub
    issue on `torocruzand/chart-flat`; the work happens on an `issue-<N>`
    branch cut from an up-to-date `main`; it lands through a pull request
    whose description says `Closes #<N>`. Never commit directly to
    `main`; `main` moves only by merging a reviewed pull request, and
    only a maintainer merges.
- **Releases.** Changelog entries go under **Unreleased**. Version bumps,
  release sections in `CHANGELOG.md`, tags and `cargo publish` happen only
  when a maintainer asks for a release, following `RELEASING.md`. From
  0.1.0 on, a breaking change to the public API needs a new minor version
  (while the version starts with 0) and a "Changed" entry.
- Never push, tag, publish to crates.io or change GitHub settings unless a
  maintainer explicitly asks in the current conversation. That holds in
  both phases: pushing `main` while private, or an `issue-<N>` branch and
  its pull request once public, still needs that request.

## Repository map

| Path | Purpose |
|---|---|
| `src/lib.rs` | `Chart` builder and outputs, hidden series and legend toggles, `ChartError`, `ChartLimits`, `LegendMode`, `Annotation` |
| `src/data.rs` | Stage 1: `Series`, `Mark`, sanitization, LTTB downsampling |
| `src/scale.rs` | Stage 2: `Axis`, `Scale`, nice numbers, linear / log / time / categorical ticks |
| `src/layout.rs` | Stage 3: text measurement (with the per-chart width cache), margins, x label rotation, legend, mark geometry, `ChartLayout`, `hit_target` |
| `src/anim.rs` | Stage 4: `Easing`, `ChartState` (values, x, marker scale, opacity, visibility, reveal, domains, plot), `AnimationState`, morph alignment |
| `src/scene.rs` | Stage 5: `VectorScene` emission and the SVG serializer |
| `src/polar.rs` | Pie and donut layout: shares, arcs (rotation, circumference), label placement, slice outlines |
| `src/radial.rs` | Radar and polar area layout on a radial linear scale: rings, spokes, spoke names, slices |
| `src/hit.rs` | Uniform-grid hit-test index (rectangles, circles, sectors), `HitResult`, `HitTarget` |
| `src/hover.rs` | Pointer targets (nearest and index mode) and hover emphasis: halos, lighter bars, slice pop-out, crosshair |
| `src/tooltip.rs` | The tooltip card: `TooltipMode`, rows, placement inside the canvas, `Tooltip` |
| `src/theme.rs` | `Theme`, `TooltipStyle`, `HoverStyle`, `lighten`: palettes, typography, spacing, proportions |
| `src/num.rs` | Panic-free numeric helpers |
| `tests/sanitization.rs` | Hostile data: NaN, infinities, empty, mismatched, extreme, 1M points |
| `tests/api.rs` | Scene emission, PNG / SVG outputs, hit testing, animation, text, icons, gaps, pie, bubble, sparkline |
| `tests/animation.rs` | Every chart type's entry and update transitions, checked at many progress values |
| `tests/parity.rs` | Chart.js behavioral parity per chart type, legend interaction, tooltips, hover, layer order |
| `tests/destructive.rs` | Every builder and output attacked with hostile input |
| `tests/golden.rs`, `tests/golden/` | Golden PNG regression images, animation keyframes under `keyframes/` (`CHART_FLAT_BLESS=1` regenerates) |
| `tests/support/vector_font.rs` | Deterministic monoline vector `GlyphOutliner` for golden tests and examples |
| `examples/` | Runnable examples: line / area, bars, donut, animated transition, animation showcase (`support/frames.rs` writes frame strips) |
| `examples/playground/` | The interactive Chart Playground: a standalone crate (own workspace, not published) with `backend-cpu` (winit + softbuffer), `backend-egui` and `backend-slint` features; its GUI dependencies never reach chart-flat |
| `docs/ARCHITECTURE.md` | The five-stage pipeline and its invariants |
| `docs/DESIGN_SYSTEM.md` | Palettes, themes, typography, grid contrast, easing, proportions |
| `docs/verification.md` | Test strategy, Miri, wasm32 and what each check covers |

## Resource limits (where the bounds live)

| Concern | Bound |
|---|---|
| Canvas | `ChartLimits::max_canvas_pixels`, at most `svg_flat::raster::MAX_PIXELS` (error past it) |
| Series per chart | `ChartLimits::max_series` (error past it) |
| Input points read per series | `ChartLimits::max_points_per_series` (rest ignored, counted) |
| Drawn points per line / area / scatter series | `ChartLimits::max_render_points` (LTTB) |
| Bars per series, categories, pie slices | `ChartLimits::max_categories` |
| Radial charts | spokes and slices capped by `ChartLimits::max_categories`; rings by `max_ticks` |
| Axis styling | dash patterns at most `scale::MAX_DASH` entries with a period of at least `scale::MIN_DASH_PERIOD`; multiline labels at most `layout::MAX_LABEL_LINES` lines |
| Pie labels | slices under `polar::MIN_LABEL_FRACTION` get none; outside labels limited to what fits the plot height |
| Slice corner rounding | at most eight halvings of the radius per slice |
| Bubble radius | `Theme::bubble_min_radius` ..= `Theme::bubble_max_radius` |
| Ticks per axis | `ChartLimits::max_ticks`; tick loops also stop when the step no longer advances |
| Label length | `ChartLimits::max_label_chars`; rotated x labels also capped by `layout::MAX_X_LABEL_SHARE` |
| Annotations | `ChartLimits::max_annotations` (error past it) |
| Legend | `layout::MAX_LEGEND_ROWS` rows |
| Hidden series / slices | at most `ChartLimits::max_series` / `max_categories` indices read |
| Pie arcs | rotation and circumference clamped to ±360°; the arc's unit box at least `polar` `MIN_ARC_BOX` on each side |
| Tooltip | one hit-test query plus one pass over the hit items (index mode); at most one row per series; text truncated to `max_label_chars`, shortened in at most `tooltip::MAX_FIT_ROUNDS` measurements per line |
| Hover | at most `anim::MAX_HOVER_MARKS` entries per state (and per lerp side); each looked up linearly in the hit items |
| Text measurements | bounded by the label counts above; widths cache `layout::MAX_CACHED_WIDTHS` per chart, shared by frames and tooltips |
| Animation | per-frame work bounded by the drawn points above; morph alignment linear in them (plus a binary search per resampled point); marker scales clamped to `anim::MAX_MARKER_SCALE` |
| Icon markers | `layout::MAX_ICON_MARKERS` per series (circles beyond) |
| Hit index | `hit::MAX_GRID`² cells, `hit::MAX_ENTRIES` entries, then linear scan |
| Scene commands | `ChartLimits::max_scene_commands` for scenes chart-flat creates; the host scene's own `RenderLimits` otherwise |
| SVG output | `ChartLimits::max_svg_bytes` |
| Coordinates | scales pin pixel positions to ±1e6; domains to ±`scale::MAX_DOMAIN` |
| Wall-clock time | `Chart::cancel_flag` (`AtomicBool`), polled in sanitization, layout, emission and rasterization |

A new feature that iterates over data **must** hook into one of these, or
add a new documented limit with a test.

## Definition of done

Run all of the following; every one must pass with zero warnings:

```sh
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
cargo test --all-targets
cargo test --release --all-targets
cargo test --doc
RUSTDOCFLAGS="-D warnings" cargo doc --no-deps
cargo build --target wasm32-unknown-unknown
```

Also:

- **Attack your change.** For each new loop, allocation or recursion,
  add a hostile case to `tests/sanitization.rs` or `tests/destructive.rs`
  (NaN, ±∞, empty, huge counts, `f64::MAX`, mismatched lengths, hostile
  strings). Animation changes need a case in `tests/animation.rs` checked
  at several progress values. Size inputs to
  run in well under a second locally.
- **Layout changes** need an analytic test: compute the expected positions
  from the geometry (tick spacing, label widths, rotation) rather than
  recording current output.
- **Rendering changes** need a pixel test with values derived from
  geometry. Golden images (`tests/golden.rs`) are for regression only:
  regenerate them with `CHART_FLAT_BLESS=1 cargo test --test golden` only
  for an intended change you have looked at, and say so in the PR.
- **Docs:** update `CHANGELOG.md` (Unreleased), the README tables if
  user-visible, and `docs/DESIGN_SYSTEM.md` with any change to `Theme`
  defaults. Public items need doc comments (`missing_docs` is denied).

## Style

- Comments explain *why* (invariants, bounds, design reasoning).
- Small functions; extract helpers rather than nesting deeply.
- `f64` for data and scales, `f32` for pixel geometry (what svg-flat uses).
- Plain, factual prose in docs and commit messages.

## Things agents must not do

- Do not push, tag, publish or edit GitHub settings without a maintainer's
  explicit request in the current conversation.
- Do not commit to `main` while private without the local verification
  suite passing. Once the repository is public, do not commit to `main`
  at all, or start code changes without an issue and its `issue-<N>`
  branch.
- Do not release (version bump, release changelog section, tag or
  `cargo publish`) unless a maintainer asks for a release.
- Do not weaken, delete or "fix" tests to make them pass.
- Do not raise default limits to make a hostile test pass.
- Do not add telemetry, network access, file-system access, threads or
  `std::process` use to the library.
- Do not run cargo-mutants or any other open-ended, unbounded-memory tool
  on a developer machine.
