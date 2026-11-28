# Design system

The defaults chart-flat draws with, and why. `src/theme.rs` implements
this page: change both together, and add the change to `CHANGELOG.md`.
Every value is in CSS pixels at 1× scale.

## Color

### Categorical palette

Series colors are generated in OKLCh (`svg_flat::Color::oklch`), so equal
lightness and chroma give equal visual weight: no series dominates because
its hue happens to be brighter in sRGB.

| Theme | Lightness | Chroma |
|---|---|---|
| Light | 0.62 | 0.15 |
| Dark | 0.72 | 0.14 |

Hues, in order (`theme::PALETTE_HUES`): 255 (blue), 45 (orange), 150
(green), 330 (magenta), 85 (yellow-olive), 200 (teal), 290 (violet),
20 (red). Adjacent entries are far apart on the hue circle, so the first
two or three series are easy to tell apart, including for the common
red-green deficiencies (blue and orange lead). Colors outside sRGB are
clipped per channel by svg-flat. The palette repeats after eight series;
use `Series::color` for more distinct series or for meaning-bearing colors.

### Neutrals

| Role | Light | Dark |
|---|---|---|
| Background | white | oklch(0.18 0.01 260) |
| Text | oklch(0.25 0.01 260) | oklch(0.93 0.01 260) |
| Muted text (ticks, axis titles) | oklch(0.50 0.01 260) | oklch(0.70 0.01 260) |
| Gridlines | oklch(0.92 0.005 260) | oklch(0.27 0.01 260) |
| Axis baseline | oklch(0.75 0.01 260) | oklch(0.42 0.01 260) |

Neutrals carry a slight blue tint (hue 260) so they sit with the palette
rather than looking grey-green next to it.

### Gridline contrast

Gridlines are reference marks, not data. They stay at a lightness
difference of about 0.08–0.09 from the background, enough to read values
across the plot, well below the data marks (about 0.38 in the light theme).
The axis baseline is darker than the grid so the zero or bottom edge reads
as an edge. Text contrast against the background meets WCAG AA for the
muted tick labels in both themes.

## Typography

| Role | Size | Weight |
|---|---|---|
| Title | 16 | 600 |
| Axis titles | 12 | 500 |
| Legend | 12 | 400 |
| Tick labels | 11 | 400 |
| Annotation labels | 11 | 500 |

* Default family: `Inter, system-ui, sans-serif`, passed verbatim to the
  host's `GlyphOutliner`.
* Line height is 1.2 em for every label; baselines sit at 0.8 em below a
  label's top. These are layout constants, independent of the font, so a
  font change moves widths only.
* Gaps: 16 outer padding, 6 between a tick label and the plot, the legend
  separated from the plot by two gaps.
* X labels rotate to −45° or −90° only when horizontal labels would
  collide, and take at most 35% of the canvas height.

## Marks

| Mark | Default |
|---|---|
| Line | 2 px, round joins and caps |
| Area | the line plus a vertical gradient: series color at 28% (dark: 35%) opacity at the top of the data, 0% at the baseline |
| Bar | rounded corners of 3 px on the end away from the baseline (capped at half the bar's width and height); square at the baseline |
| Bar grouping | 20% of each category band left empty between groups, 10% of each bar's slot between bars |
| Scatter | 3.5 px radius circles, or the series icon fitted to 14 × 14 px |
| Gridlines | 1 px, snapped to pixel centers so they render crisp |
| Legend swatch | 10 × 10 px, 2 px corner radius |
| Bubble | radius 3–24 px, area proportional to size; fill at 60% (dark: 55%) opacity with a 1 px opaque outline |
| Pie / donut slice | palette color by slice; 1° gap at the outer radius, kept at constant width; 3 px rounded corners; donut inner radius 55% |
| Pie labels | 12 px, 600 inside the slice (white on darker fills, near-black on lighter ones), 500 outside in the text color with a 1 px leader in the axis color; no label under 0.5% |
| Sparkline | 1.5 px line, no background or chrome, plot inset by the dot radius |
| Highlight dots | 2.5 px radius with a 1 px ring in the background color; min oklch(0.60 0.19 25), max oklch(0.62 0.15 150) (dark: 0.72 / 0.76), last in the series color |
| Gaps | a missing value ends the line and the area; an isolated point is drawn as a dot |

Bars and areas always include zero in the y domain (linear scales), so
bar lengths stay proportional to values. Sparklines fit their data
instead, except bars. Line and scatter charts fit the
data, expanded to nice tick steps.

## Motion

| Use | Easing | Duration |
|---|---|---|
| Data update | cubic in-out (theme default) | 250–400 ms |
| Entry (from baseline) | cubic out, or `Easing::SPRING` | 400–600 ms |
| Hover highlight | cubic out | 120–150 ms |

`Easing::SPRING` is 1.2 oscillations over the duration with a damping
ratio of 0.55: one small overshoot, settled by the end. Axes do not
animate: transitions keep the scales of the target data, so only marks
move. Hosts that respect a reduced-motion preference should pass a
duration of zero, which jumps to the target.

## Interaction

* Hit radius: 8 px around points; bars, bubbles and pie slices hit
  anywhere inside their exact shape, plus the radius.
* Ties go to the lowest series index, then the lowest point index, so
  hover results never flicker between equal candidates.
