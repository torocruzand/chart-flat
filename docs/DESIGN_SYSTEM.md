# Design system

The defaults chart-flat draws with, and why. They follow the chart-flat
design manual; `src/theme.rs` and the layout constants implement this
page. Change code and page together, and add the change to
`CHANGELOG.md`. Every value is in CSS pixels at 1× scale. The golden PNGs
in `tests/golden/` are the regression reference for what these values
look like.

## Color

### Categorical palette

Series take palette slots in order. The order is a colour-blind safety
mechanism, not decoration: the values were checked with a palette
validator, and adjacent pairs keep a colour-blind ΔE of at least 8 (worst
11.8 light, 10.1 dark) and a normal-vision ΔE of at least 15 (worst 20.5
light, 21.1 dark). The palette repeats after eight series; use
`Series::color` for meaning-bearing colors.

| Slot | Hue | Light surface (`#ffffff`) | Dark surface (`#191919`) |
|---|---|---|---|
| 1 | blue | `#257de0` | `#338ced` |
| 2 | orange | `#f47230` | `#e76624` |
| 3 | aqua | `#00b894` | `#00a888` |
| 4 | yellow | `#f2a600` | `#d28e05` |
| 5 | magenta | `#ee7fac` | `#e24d8b` |
| 6 | green | `#008a17` | `#0aac23` |
| 7 | violet | `#6a4ce2` | `#9887ef` |
| 8 | red | `#ec4647` | `#eb6263` |

`theme::LIGHT_PALETTE` and `theme::DARK_PALETTE` hold these values.

* On white, orange, aqua, yellow and magenta are under 3:1 contrast, so
  those series should carry a direct label or have a table view. On the
  dark surface all eight clear 3:1.
* **Scatter and bubble use slots 1–3 only** (`Theme::point_palette_slots`,
  default `theme::POINT_PALETTE_SLOTS = 3`). Points of every series
  overlap, so every pair must pass, not only neighbours: slots 1–3 have a
  worst colour-blind ΔE of 12.6 light and 12.8 dark. A fourth point series
  would put orange beside yellow, which fails, so point series past the
  third are drawn in the secondary ink; fold them into "Other" or facet.

### Chrome

| Role | Light | Dark |
|---|---|---|
| Chart surface | `#ffffff` | `#191919` |
| Primary ink (title, data labels, outside slice labels) | `#191919` | `#efefef` |
| Secondary ink (ticks, axis titles, legend) | `#666666` | `#9c9c9c` |
| Gridline | `#e7e7e7` | `#303030` |
| Axis / zero line, leader lines | `#c2c2c2` | `#474747` |

Gridlines sit one step off the surface: enough to read values across the
plot, far quieter than the data. The axis line is one step darker so the
zero line reads as an edge.

## Typography

chart-flat bundles no font. These sizes are what the layout measures; the
face is whatever the host's `GlyphOutliner` shapes. The reference face is
Inter, with tabular figures for tick labels.

| Role | Size | Weight | Ink |
|---|---|---|---|
| Chart title | 14 | 600 | primary |
| Axis title | 12 | 500 | secondary |
| Legend | 12 | 400 | secondary |
| Tick label | 11 | 400 | secondary |
| Data label (end values, bar tip, slice percentage) | 11 | 600 | primary (white or `#191919` inside a slice) |
| Outside slice label | 12 | 400 | primary |
| Donut center title | 24 | 600 | primary |
| Donut center subtitle | 12 | 400 | secondary |
| Annotation label | 11 | 500 | primary |

* Default family: `Inter, system-ui, sans-serif`, passed verbatim to the
  host's `GlyphOutliner`.
* Line height is 1.2 em for every label. These are layout constants,
  independent of the font, so a font change moves widths only.

## Spacing

| Space | Value | Where |
|---|---|---|
| Outer padding | 16 | `Theme::padding` |
| Tick label to plot | 8 | `Theme::label_gap` |
| Title row | 22 | `Theme::title_row` |
| Legend row | 20 | `Theme::legend_row` |
| Legend swatch to text | 6 | `layout::LEGEND_SWATCH_GAP` |
| Legend item gap | 16 | `layout::LEGEND_ITEM_GAP` |
| Bar and stack gap | 2 | `Theme::bar_gap` |
| Marker ring | 2 | `Theme::marker_ring` |
| Bubble border | 1.5 | `Theme::bubble_border_width` |
| Tooltip padding (vertical × horizontal) / corner / border | 8 × 11 / 6 / 1 | `TooltipStyle::padding_y`, `padding_x`, `corner_radius`, `border_width` |
| Tooltip offset from the mark | 10 | `TooltipStyle::offset` |
| Hover point growth / halo | 2 (4 → 6 px) / 4 at 22% | `HoverStyle::point_grow`, `halo`, `halo_opacity` |
| Hover slice growth (outer radius) | 4 | `HoverStyle::slice_offset` |
| Bubble room at each plot edge | largest radius + border + 2 | `layout::BUBBLE_EDGE_GAP` |

## Layout

Layout is computed, never fixed:

1. Every label is measured with the host's glyph outliner (a fixed
   per-character estimate without one).
2. Margins: the widest y tick label plus 8 px on the left; the title row
   (22 px) and each legend row (20 px) on top, then 8 px before the plot;
   room for end-value labels on the right when a chart has them.
3. X labels stay horizontal when the widest keeps 16 px of clear space
   to its neighbours (`layout::MIN_X_LABEL_CLEARANCE`) and fills at most
   72% of the tick spacing (`layout::MAX_X_LABEL_FILL`), so dense dates
   tilt instead of crowding; else they rotate 45° (taking at most
   `layout::MAX_X_LABEL_SHARE` of the canvas height, shortened with an
   ellipsis past it); else every k-th label is kept, horizontal, k from
   `layout::THIN_STEPS` = 1, 2, 3, 4, 6, 8, 12, 24.
4. The legend sits under the title and wraps by row, up to
   `layout::MAX_LEGEND_ROWS`. Swatches follow the mark: a short line for
   lines and areas, a dot for scatter and bubble, a rounded square for bars
   and slices. With the default `LegendMode::Auto` it appears for two or
   more series, and on a pie only when some slice is left unnamed. A
   hidden series or slice keeps its entry at 45% opacity
   (`layout::HIDDEN_LEGEND_OPACITY`), its text struck through, so a click
   brings it back.

Y ticks use nice steps (1, 2, 5 × 10ⁿ) about every 26 px of plot height;
the domain is rounded to the same step, so the top and bottom gridlines
are labeled. The y axis has gridlines and the x axis does not, unless
`Axis::grid` says otherwise.

## Marks

| Mark | Default |
|---|---|
| Line | 2 px, round joins and caps |
| End value | charts with one to four line or area series: a dot of radius 4 with a 2 px surface ring on the last point, the value beside it in the data label style; labels are spread so they never overlap (`Chart::direct_labels(false)` turns them off) |
| Area | the line over a vertical gradient: series hue at 28% opacity at the highest point, 2% at the baseline |
| Gaps | a missing value ends the line and the area; a point isolated between gaps is drawn as a dot; `.span_gaps(true)` bridges them |
| Bar | at most 24 px wide and at least 1 px (dense bars may touch rather than fade), leftover band space left empty; 4 px rounded data end, square at the baseline; no border strokes |
| Horizontal bar | the vertical bar's rules turned 90°: at most 24 px thick, at least 1 px, 2 px gaps between grouped bars, 4 px rounded data end (right, or left for negatives), square at zero; category names 11 px right-aligned 8 px left of the plot, every k-th one when rows are shorter than a line; value ticks 8 px below; vertical gridlines; value labels 4 px past the bar end (or its error bar), inside stacked segments wide enough |
| Error bars | 1.5 px in the primary ink at 75% opacity, an 8 px cap across each end (at most 60% of the bar's width); drawn over the marks; a bar's value label moves past the whisker |
| Confidence band | the series color at 18% opacity between the lows and highs, under every line and bar; split at gaps and missing intervals |
| Combo (bar + line) | bars and lines in one chart share the category axis; lines pass through the band centers and are drawn over the bars; stacking stacks the bars only |
| Reference line | 1.5 px, dashed 4 / 4, in the secondary ink (`ReferenceLine::color`, `dash`, `width` change it); drawn over the marks; its label 11 px, weight 500, in the line's color, 4 px from the line inside the plot (right end above the line by default, beside the top of a vertical line), moved to a free spot or left out rather than overlapping another label |
| Grouped bars | 2 px surface gap between adjacent bars; 20% of each band left around the group; the tallest bar's value at its tip (`BarLabelMode::PeakOnly`, the default) |
| Bar labels | `Chart::bar_label_mode` / `Series::bar_label_mode`: `PeakOnly` (tallest grouped bar), `All` (every bar at its tip, negative values below the bar; inside each stacked segment tall enough, in white or near-black for contrast), `None`; overlapping labels are left out |
| Stacked bars | positive and negative stacks kept apart on either side of zero; 2 px surface gap between segments; only the outer end of each stack rounded |
| Scatter | circles of radius 4 (8 px across) with a 2 px surface ring; an icon marker fits a 10 px box with the same ring |
| Bubble | `r = r_max · √(size / size_max)` clamped to 4..=28 px, so area is proportional to size; 70% fill opacity and a 1.5 px border in the series color (no surface ring), so overlapping bubbles blend and stay readable; drawn largest first, ties by series then point; auto domains leave the largest radius, the full border and 2 px on every side, so nothing is clipped; on a plot side under 140 px the largest radius is at most 22% of it (and its whole room a quarter), so short charts keep their scale; fixed axes are kept exactly (the zero line at the plot's edge) and edge bubbles are drawn whole into the margin, under the tick labels and below the header |
| Pie / donut | a full circle from 12 o'clock, clockwise in data order; `Series::rotation_deg` and `circumference_deg` give half donuts and gauges (a partial arc is sized by its own bounds); 2 px straight gap between slices (constant width, not an angle); 3 px corner radius; donut inner radius 60% |
| Gridlines | 1 px, snapped to pixel centers so they render crisp |
| Axis line | 1 px in the axis tone, at zero when the domain spans it, else along the bottom |
| Sparkline | 1.5 px line; no title, axes, gridlines, legend or background; y fits the data (bars include zero) |
| Highlight dots | sparklines: 5 px across (radius 2.5) with a 1 px surface ring; min and max in the secondary ink, last point in the series color; the plot is inset by radius plus ring so no dot is clipped |

When the surface is transparent, rings and surface gaps between touching
marks are left out (there is no surface color to cut with).

### Axes, titles and legends

- **Y label spacing:** y tick labels keep at least 4 px between them;
  on a short plot every k-th one is labelled (gridlines stay).
- **Ticks and labels:** tick labels sit 8 px from the plot
  (`Axis::tick_padding`), plus any tick marks (6 × 1 px by default when
  `Axis::tick_marks` is on). Multiline labels stack at the tick line
  height.
- **Formats:** `NumberFormat::Compact` prints 1.2k / 3.4M / 5B / 2T,
  `Percent` multiplies by 100 and adds `%`, `Currency(c)` puts the
  symbol before a compact amount (`-$1.5k`), and `Fixed(n)` prints
  exactly `n` decimals. Ticks never repeat: a narrow axis gets the
  decimals (or scientific mantissa digits) its step needs, and one axis
  never mixes plain and scientific labels. `Custom` prints the caller's
  closure, at most 200 characters, control characters dropped.
- **Log axes:** decades; the 2× and 5× multiples too when fewer than
  three decades show; nice linear ticks when no power of ten does.
- **Gridlines:** dashed with `Axis::grid_dash`. The secondary y axis
  draws none unless `Axis::grid` asks for them.
- **Subtitle:** 12 px in the secondary ink under the title, aligned with
  it.
- **Legend:** top (default), bottom, left or right. Rows are aligned as
  a whole; a side legend is one column, at most a third of the width.

### Radar and polar area

- **Rings:** polygons through the spokes on a radar, circles on a polar
  area. Rings and spokes are 1 px in the grid tone.
- **Ring labels:** 11 px, just inside each ring beside the start spoke.
- **Spoke names:** 12 px, 10 px outside the outer ring; every k-th name
  when they would overlap (the first spoke always named).
- **Degenerate radars:** one or two spokes show their vertex dots without
  a polygon.
- **Radar series:** each is its line color at 2 px with the area wash
  (28%) inside, and 3 px dots at the vertices.
- **Polar area slices:** palette colors at the bubble fill opacity
  (70%), with the 2 px slice gap and 3 px corners.
- **Start:** 12 o'clock, clockwise (`Series::rotation_deg`).

### Tooltip

A compact, translucent card over the hovered mark (`Chart::tooltip_at`):
the title (category, x value or slice name) at 11 px / 600, then one row
per mark, a 9 px swatch in the series color and `Series: value` at 11 px
(slices add their share), 3 px between lines, 8 × 11 px padding, 6 px
corners. The light theme's card is `rgba(24, 24, 27, 0.82)` with a faint
`rgba(255, 255, 255, 0.10)` border, the dark theme's
`rgba(38, 38, 42, 0.86)` with a `rgba(255, 255, 255, 0.14)` border, both
with light text: the data under the card stays faintly visible.

* **Modes.** `TooltipMode::Auto` (the default) lists every shown line,
  area and bar series at the hovered x in one card on line, area and bar
  charts (Chart.js `mode: 'index'`), and the nearest mark on scatter,
  bubble, pie and mixed charts (`mode: 'nearest'`); `Chart::tooltip_mode`
  forces either.
* **Placement.** On a pie or donut, just outside the ring on the hovered
  slice's side, swinging around the ring in 20° steps when that is taken;
  elsewhere 10 px right of and above the mark first, then left, below,
  beside and centered. The first place that covers none of the mark, the
  ring, a donut's center callout, the crosshair, the title and legend
  rows, direct value labels (end values, the peak bar's value), slice
  labels and tick labels wins, else the one covering least. The card is
  drawn over the crosshair and clamped
  2 px inside the canvas; on small canvases the padding shrinks to 4 px,
  rows that do not fit are dropped (the hovered one stays) and long text
  is shortened with an ellipsis.

### Hover

`Chart::hover_at` (or `Chart::pointer_at`, with the tooltip) emphasizes
the marks the pointer selects, in the same mode as the tooltip:

| Mark | Hovered |
|---|---|
| Line, area, scatter point | grows from 4 to 6 px inside a 4 px halo of its series color at 22% opacity |
| Bubble | the same halo around its border |
| Bar | redrawn 8% lighter in OKLCH (`theme::lighten`), hue and chroma kept |
| Pie / donut slice | its outer radius grows 4 px, so the gaps to its neighbours keep their even width |
| Crosshair | a hovered line or area point: 1 px vertical line at its x, the full plot tall, in `Theme::crosshair` (`rgba(25, 25, 25, 0.22)` light, `rgba(239, 239, 239, 0.22)` dark); none for bars, scatter points and bubbles unless `Axis::crosshair(true)` (and `Axis::crosshair(false)` turns it off for lines) |
| Focus ring | the mark set with `Chart::focus_mark` (keyboard focus): a 2 px ring 1 px outside the mark and its hover emphasis (a circle around points and bubbles, a rectangle around bars, the grown outline of a slice), in `Theme::focus`; `None` (no ring) by default in both themes |

Every emphasis scales with its `ChartState::hover` amount, so retargeting
an animation to the new pointer's state fades the old mark out while the
new one grows in.

### Layers

Every chart type draws in the same order, so marks never cover axes,
titles or the legend, and the tooltip is always on top:

1. the surface;
2. gridlines and the zero baseline;
3. area gradient washes;
4. bars and line strokes (a hovered bar redrawn lighter);
5. scatter points, then bubbles (3–5 clipped to the plot; bubbles at an
   axis end the caller fixed reach past the plot into the margin, whole);
6. reference lines, highlight and end dots, annotation markers, tick
   labels, axis titles,
   direct labels, slice labels and a donut's callout (pies draw their
   slices just before);
7. the legend and the title;
8. the hover crosshair, halos and the focus ring;
9. the tooltip card.

### Slice geometry

Each slice is an exact outline filled once: every straight edge moves
1 px into the slice (half the gap), and every corner is a circular arc
tangent to both sides. The corner radius is capped at half the ring's
thickness and at what the slice's angle leaves room for. Where the edges
meet before the inner radius (every pie slice, thin donut slices), the
apex is rounded by `3 px × sin(half angle)`, so narrow wedges taper
cleanly into the center instead of pinching. Slices wider than half a
turn are cut around the center by an arc of radius 1 px.

### Slice labels

* Every slice with at least 2% of the total (`polar::MIN_LABEL_FRACTION`)
  is named outside the pie on a leader line in the axis tone: a pie slice
  shows its category outside and its percentage inside when the
  percentage fits with 7 px on either side (`polar::INSIDE_PAD`);
  otherwise, and on every donut slice, the outside label reads
  `Category 9%`.
* Outside labels on each side are kept at least 16 px apart
  (`polar::OUTSIDE_LABEL_SPACING`); a label that cannot fit is dropped,
  and the legend then appears so no slice goes unnamed.
* Text inside a fill is white, or `#191919` where white would fall under
  2.3:1 contrast (the yellows).
* A donut can show a center callout (`Series::center_text`): the title at
  24 px / 600 in the primary ink and an optional subtitle at 12 px in the
  secondary ink. It is left out when it does not fit the hole.

Bars and areas always include zero in the y domain (linear scales), so
bar lengths stay proportional to values. Line and scatter charts fit the
data, expanded to nice tick steps.

## Motion

| Use | Easing | Duration |
|---|---|---|
| Data update (`Chart::transition_from`) | cubic in-out (`Theme::easing`) | 250–400 ms |
| Entry (`Chart::entry_state`, `with_reveal`) | quartic out, cubic out, or `Easing::SPRING` | 400–600 ms |
| Hover emphasis (`ChartState::hover`, retarget on pointer moves) | cubic out | 120–150 ms |

`Theme::easing` is a suggestion the host passes to `AnimationState::new`;
chart-flat does not apply it by itself.

`Easing::SPRING` is 1.2 oscillations over the duration with a damping
ratio of 0.55: one small overshoot, settled by the end. Margins and tick
values come from the target data, so nothing drifts while values count
up; a transition between two charts slides the axis ranges and the plot
rectangle with the marks. A pie grows from zero by sweeping open from its
start angle, and its size and position never change during a transition.
Lines and areas can draw themselves from left to right, with highlight
dots following; scatter points and bubbles grow from radius 0 with their
2 px ring or 1.5 px border at full width. Toggling a series from the
legend fades it while its bars narrow out of their group (or its stacked
segments shrink) and the axes follow. Hosts that
respect a reduced-motion preference should pass a duration of zero, which
jumps to the target.

## Interaction

* Hit radius: 8 px around points; bars, bubbles and pie slices hit
  anywhere inside their exact shape, plus the radius.
* Ties go to the smaller bubble (the one drawn on top), then the lowest
  series index, then the lowest point index, so hover results never
  flicker between equal candidates.
* Legend entries are click targets (`Chart::hit_target`), each a box
  around its swatch and text one legend row tall; `Chart::toggled` hides
  or shows the series (or pie slice), as in Chart.js.
* Hovered marks are emphasized and listed in the tooltip as described
  under "Hover" and "Tooltip"; hidden series are never hovered.
