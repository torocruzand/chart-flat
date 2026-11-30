# Security policy

chart-flat is designed to chart **untrusted data**: values, labels, icons
and themes may come from users, files or the network. Any input that makes
it panic, hang, use unbounded memory, or draw outside the canvas through a
non-finite coordinate is a security bug.

## Supported versions

Only the latest released version receives security fixes until 1.0.

## Reporting a vulnerability

Please report privately through GitHub's
[private vulnerability reporting](https://github.com/torocruzand/chart-flat/security/advisories/new).
Include:

- the data (or a generator script) and the chart configuration that
  trigger the issue, including `ChartLimits` and canvas size;
- the call that failed (`layout`, `to_png`, `to_svg`, `render_into`, …);
- observed behaviour (panic message, time, peak memory).

You will get an acknowledgement within 7 days. Please allow up to 90 days
for a fix before public disclosure; we will credit you unless you prefer
otherwise.

Bugs in SVG parsing or rasterization belong to
[svg-flat](https://github.com/torocruzand/svg-flat/security); report them
there (or here, and we will forward them).

## Threat model

| Threat | Mitigation |
|---|---|
| `NaN` / infinite values | Dropped during sanitization; never reach scales, casts or the scene |
| Mismatched x / y lengths | Truncated to the shorter vector, counted in `SanitizeReport` |
| Huge series | `max_points_per_series` input cap, LTTB to `max_render_points`, `max_categories` for bars |
| Extreme magnitudes (`f64::MAX`, 1e300 spans) | Domains repaired and capped at `MAX_DOMAIN`; pixel positions pinned to ±1e6 |
| Tick explosion (tiny span at huge magnitude) | `max_ticks`, and tick loops stop when the step no longer advances |
| Hostile labels (markup, control characters, long strings) | XML-escaped, invalid characters replaced, truncated to `max_label_chars` |
| Hostile themes (`NaN` sizes, empty palette, hostile tooltip style) | `Theme::sanitized` and `TooltipStyle::sanitized` replace invalid values before layout |
| Hostile animation input (`NaN`, negative or huge dt; non-finite values, x values, marker scales, opacities, visibility or reveal; empty, inverted or non-finite domains and plot rectangles; wrongly sized states) | Ignored or replaced by target or data values; easing output, marker scales, visibility and reveal clamped; a domain or plot rectangle that is invalid (or not inside the canvas) is replaced by the chart's own |
| Hostile pie arcs (`NaN`, infinite, huge rotation or circumference) | Clamped to ±360° or replaced by the defaults; a sliver of an arc cannot ask for an unbounded radius (`polar` caps its bounding box) |
| Hostile axis options (NaN bounds, grace, dashes, widths, rotations) | Non-finite values ignored or defaulted, sizes clamped, dash patterns bounded (`MAX_DASH`, `MIN_DASH_PERIOD`) |
| Huge hidden-series or hidden-slice sets | At most `max_series` or `max_categories` indices read, sorted and deduplicated |
| Tooltips and hover (hostile pointer positions, huge labels, tiny canvases, hostile hover entries) | Non-finite pointers hit nothing; text truncated to `max_label_chars` and shortened in at most `tooltip::MAX_FIT_ROUNDS` measurements; the card is clamped inside the canvas or left out; hover entries capped at `anim::MAX_HOVER_MARKS`, amounts clamped to `0..=1`, unknown marks ignored; `HoverStyle::sanitized` bounds every size |
| Hit-test blow-up | Grid capped at 64 × 64 cells and `MAX_ENTRIES` entries, linear fallback bounded by drawn marks |
| Scene amplification (icons, many marks) | Host scene's `max_scene_commands`, `max_scene_commands` for scenes chart-flat creates, `MAX_ICON_MARKERS` |
| Unbounded SVG output | `max_svg_bytes` |
| Unbounded time | `Chart::cancel_flag`, polled during sanitization, layout, emission and rasterization |
| Memory-safety bugs | `#![forbid(unsafe_code)]`; one dependency, itself `forbid(unsafe_code)` and zero-dependency |

## Hardening guidance for integrators

- Lower `ChartLimits` to match your data (dashboards rarely need more than
  a few hundred thousand points per series).
- Choose the canvas size yourself; do not take it from untrusted input
  unchecked (sizes above `ChartLimits::max_canvas_pixels`, at most
  svg-flat's `MAX_PIXELS`, are rejected; lower it for your host).
- Render on a worker thread and set the cancel flag from a timer to bound
  wall-clock time.
- `GlyphOutliner` implementations and icon documents are trusted host
  code and assets: chart-flat bounds how often it calls the outliner and
  how many icons it draws, not the work inside them. Parse untrusted icons
  with svg-flat's `ParseOptions` limits lowered.
