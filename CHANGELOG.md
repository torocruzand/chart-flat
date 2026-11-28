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
- Light and dark OKLCh themes.
- `ChartLimits` and cooperative cancellation (`Chart::cancel_flag`).
- Governance and design documents, and CI (fmt, clippy, tests in debug and
  release, docs, wasm32, Miri, AddressSanitizer).
