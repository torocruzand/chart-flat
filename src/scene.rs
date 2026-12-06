//! Stage 5: scene emission and output.
//!
//! The emitter writes a [`ChartLayout`] into a [`VectorScene`], the
//! renderer-agnostic draw list svg-flat defines. From there a host can
//! rasterize it on the CPU ([`svg_flat::Rasterizer::render_into`], then
//! [`Pixmap::encode_png`](svg_flat::Pixmap::encode_png)), hand it to a GPU
//! renderer, or serialize it with [`to_svg`]. Invariants:
//!
//! * **One draw list for every backend.** PNG, RGBA8, GPU and SVG output
//!   all come from the same commands, so what differs between backends is
//!   only their anti-aliasing, never the geometry.
//! * **Few, cacheable commands.** Gridlines are one stroke and each bar
//!   series one fill. Scatter points get one surface ring and one fill
//!   each, so overlapping marks stay apart (series past
//!   [`MAX_RINGED_MARKERS`] points batch their rings). Bubbles get a
//!   translucent fill and a thin border in their series color, so
//!   overlapping bubbles blend instead of hiding each other. Each label is
//!   pushed with [`VectorScene::push_text`] (one fill per shaped run), with
//!   no SVG document built or parsed. The scene is cleared and refilled in
//!   place, so a host redrawing every frame reuses its memory.
//! * **Marks are clipped to the plot.** Series are drawn inside a layer
//!   clipped to the plot rectangle, so data pinned to the coordinate limit
//!   never spills over labels.
//! * **Bounded.** Every push goes through the scene's own
//!   [`RenderLimits::max_scene_commands`](svg_flat::RenderLimits) and layer
//!   nesting checks; [`to_svg`] stops at
//!   [`ChartLimits::max_svg_bytes`](crate::ChartLimits::max_svg_bytes).
//! * **Gaps stay gaps.** A line with breaks is one stroke of several
//!   subpaths; its area is one fill with each run closed to the baseline
//!   separately. A run of a single point is drawn as a dot.
//! * **Pies are not clipped.** Slices, leader lines and highlight dots
//!   are drawn outside the plot clip; pies fit the plot by construction.
//! * **Text needs a host font.** Without a [`GlyphOutliner`] labels are
//!   laid out (margins still fit them) but not drawn, the same rule
//!   svg-flat applies to `<text>`.
//! * **Layers, in a fixed order** on every chart type, so marks never
//!   cover axes, titles or the legend:
//!   1. the surface;
//!   2. gridlines and the zero baseline;
//!   3. area gradient washes (clipped to the plot, as are 4 and 5);
//!   4. bars and line strokes, then a hovered bar redrawn lighter;
//!   5. scatter points, then bubbles;
//!   6. highlight and end dots, annotation markers, and the plot's labels
//!      (ticks, axis titles, direct labels, slice labels, a donut's
//!      callout); pies are drawn just before this layer;
//!   7. the legend and the title;
//!   8. the hover crosshair, the halos of hovered points and the
//!      keyboard focus ring ([`Theme::focus`](crate::Theme::focus));
//!   9. the [`Tooltip`] card (rounded translucent fill, border inside its
//!      edge, swatches, text), over everything.
//! * **Hover is an overlay.** The hover emphasis changes layers 1–7
//!   only for marks emphasized in place (a lighter bar, a grown pie or
//!   polar area slice); everything else it adds is in layers 8 and 9. So
//!   a frame splits into a base drawn with no overlay and an overlay that
//!   redraws layers 1–7 clipped to pixel-aligned rectangles around those
//!   marks, then layers 8 and 9: over an opaque surface the two
//!   composite to the whole frame.
//! * **Hidden series stay in the legend.** Their swatch (or icon) is drawn
//!   at [`HIDDEN_LEGEND_OPACITY`] and, when labels are drawn, a 1 px line
//!   strikes through their text.
//!
//! [`GlyphOutliner`]: svg_flat::GlyphOutliner

use std::fmt::Write as _;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use svg_flat::{
    ClipPath, ClipShape, Color, FillCommand, FillRule, GlyphOutliner, GradientStop, LayerCommand, LineCap, LineJoin,
    LinearGradient, Paint, Path, PathSegment, Point, Rect, RenderOptions, SceneCommand, StrokeCommand, StrokeStyle,
    SvgDocument, TextRequest, Transform, VectorScene,
};

use crate::ChartError;
use crate::anim::Hover;
use crate::data::{IntervalStyle, Mark};
use crate::hover::Emphasis;
use crate::layout::PlacedLabel;
use crate::layout::{
    ChartLayout, HIDDEN_LEGEND_OPACITY, LegendEntry, MAX_RINGED_MARKERS, PieGeometry, SWATCH, SeriesGeometry,
    SwatchShape, num,
};
use crate::polar;
use crate::tooltip::Tooltip;

/// What is drawn over a layout without being part of it: the tooltip
/// card and the hover emphasis.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Overlay<'a> {
    pub(crate) tooltip: Option<&'a Tooltip>,
    pub(crate) hover: &'a [Hover],
    pub(crate) focus: Option<FocusRing>,
}

/// The keyboard focus ring: the focused mark's hit item and the ring color
/// ([`Theme::focus`](crate::Theme::focus)).
#[derive(Clone, Copy, Debug)]
pub(crate) struct FocusRing {
    pub(crate) item: crate::hit::HitItem,
    pub(crate) color: Color,
}

/// Width of the focus ring, in pixels.
const FOCUS_WIDTH: f32 = 2.0;

/// Gap between a mark (with its hover emphasis) and its focus ring.
const FOCUS_GAP: f32 = 1.0;

/// Writes `layout` into `scene`, replacing its contents, in a fixed order
/// (see the module docs, "Layers").
pub(crate) fn emit(
    layout: &ChartLayout,
    scene: &mut VectorScene,
    outliner: Option<&dyn GlyphOutliner>,
    cancel: Option<&AtomicBool>,
    overlay: Overlay<'_>,
) -> Result<(), ChartError> {
    begin(layout, scene);
    let (emphasis, crosshair) = crate::hover::emphasis(layout, overlay.hover);
    body(layout, scene, outliner, cancel, overlay.hover, &emphasis)?;
    top(layout, scene, outliner, overlay, &emphasis, crosshair)
}

/// Writes into `scene` only what `overlay` adds to the frame [`emit`] draws
/// with no overlay (the base): layers 1–7 again with the hover emphasis,
/// clipped to pixel-aligned rectangles around the marks emphasized in
/// place (lighter bars, grown pie and polar area slices), then layers 8
/// and 9. Composited over the base it gives [`emit`]'s frame when the
/// surface is opaque.
///
/// Returns the pixel-aligned bounds of everything it can paint (the
/// clip rectangles and the top layers' draws, grown by a pixel for
/// anti-aliasing, clamped to the canvas), `None` when it paints nothing.
pub(crate) fn emit_overlay(
    layout: &ChartLayout,
    scene: &mut VectorScene,
    outliner: Option<&dyn GlyphOutliner>,
    cancel: Option<&AtomicBool>,
    overlay: Overlay<'_>,
) -> Result<Option<Rect>, ChartError> {
    begin(layout, scene);
    let (emphasis, crosshair) = crate::hover::emphasis(layout, overlay.hover);
    let repaint = repaint_rects(layout, overlay.hover, &emphasis);
    let mut bounds: Option<Rect> = None;
    if !repaint.is_empty() {
        let mut area = Path::new();
        for r in &repaint {
            area.extend(&Path::rect(r.x0, r.y0, r.width(), r.height(), 0.0, 0.0));
            bounds = Some(bounds.map_or(*r, |b| b.union(r)));
        }
        let mut clip = LayerCommand::new(1.0);
        clip.clip = Some(ClipPath::new(vec![ClipShape::new(
            area,
            Transform::IDENTITY,
            FillRule::NonZero,
        )]));
        scene.push_layer(clip)?;
        body(layout, scene, outliner, cancel, overlay.hover, &emphasis)?;
        scene.pop_layer()?;
    }
    let start = scene.commands().len();
    top(layout, scene, outliner, overlay, &emphasis, crosshair)?;
    for c in scene.commands().get(start..).unwrap_or(&[]) {
        if let Some(r) = c.device_bounds().and_then(|b| pixel_rect(b, layout)) {
            bounds = Some(bounds.map_or(r, |b| b.union(&r)));
        }
    }
    Ok(bounds)
}

/// Clears `scene` and sizes it to `layout`.
fn begin(layout: &ChartLayout, scene: &mut VectorScene) {
    scene.clear();
    scene.width = layout.width;
    scene.height = layout.height;
}

/// `r` grown by a pixel (anti-aliasing), rounded out to whole pixels and
/// clamped to the canvas; `None` when nothing of it is on the canvas.
fn pixel_rect(r: Rect, layout: &ChartLayout) -> Option<Rect> {
    let r = r.outset(1.0);
    let (w, h) = (layout.width as f32, layout.height as f32);
    let x0 = r.x0.floor().max(0.0);
    let y0 = r.y0.floor().max(0.0);
    let x1 = r.x1.ceil().min(w);
    let y1 = r.y1.ceil().min(h);
    // Written so NaN fails.
    (x1 > x0 && y1 > y0).then(|| Rect::from_xywh(x0, y0, x1 - x0, y1 - y0))
}

/// The pixel-aligned rectangles where the hover emphasis changes layers
/// 1–7: hovered bars (redrawn lighter) and hovered pie and polar area
/// slices (grown outward), each covering the mark both as the base draws
/// it and as emphasized. At most one rectangle per hovered mark.
fn repaint_rects(layout: &ChartLayout, hover: &[Hover], emphasis: &[Emphasis]) -> Vec<Rect> {
    let theme = &layout.theme;
    let mut out = Vec::new();
    for e in emphasis {
        if let Emphasis::Bar { series, bar, .. } = *e
            && let Some(r) = layout.series.get(series).and_then(|g| g.bars.get(bar))
        {
            out.extend(pixel_rect(*r, layout));
        }
    }
    // A slice's bounds at its larger radius, base or emphasized.
    let mut slice = |c: Point, inner: f32, outer: f32, pop: f32, s: (f32, f32), pad: f32, corner: f32| {
        if pop != 0.0
            && let Some(b) =
                polar::slice_outline(c, inner, outer + pop.max(0.0), s.0, s.1, pad, corner).and_then(|p| p.bounds())
        {
            out.extend(pixel_rect(b, layout));
        }
    };
    if let Some(pie) = &layout.pie {
        let full = pie.slices.iter().filter(|s| s.end > s.start).count() == 1;
        for s in &pie.slices {
            // A lone full slice is drawn as a ring and never grows.
            if full && s.end - s.start >= std::f32::consts::TAU - 1e-3 {
                continue;
            }
            let pop = crate::hover::amount(hover, pie.series, s.index) * theme.hover.slice_offset;
            let pad = if full { 0.0 } else { pie.pad };
            slice(
                pie.center,
                pie.inner,
                pie.outer,
                pop,
                (s.start, s.end),
                pad,
                pie.corner_radius,
            );
        }
    }
    if let Some(r) = &layout.radial
        && let Some(series) = r.polar_series
    {
        for s in &r.slices {
            let pop = crate::hover::amount(hover, series, s.index) * theme.hover.slice_offset;
            slice(
                r.center,
                0.0,
                s.outer,
                pop,
                (s.start, s.end),
                theme.slice_gap / 2.0,
                theme.slice_corner_radius,
            );
        }
    }
    out
}

/// Layers 1–7: everything the hover overlay does not add, with the hover
/// emphasis that changes marks in place (bars, pie and polar area slices).
#[expect(clippy::too_many_lines, reason = "the layers, in order")]
fn body(
    layout: &ChartLayout,
    scene: &mut VectorScene,
    outliner: Option<&dyn GlyphOutliner>,
    cancel: Option<&AtomicBool>,
    hover: &[Hover],
    emphasis: &[Emphasis],
) -> Result<(), ChartError> {
    let theme = &layout.theme;
    let opts = RenderOptions::default()
        .glyph_outliner(outliner)
        .limits(scene.limits())
        .cancel(cancel);
    let (w, h) = (layout.width as f32, layout.height as f32);
    let cartesian = layout.pie.is_none() && layout.radial.is_none() && !layout.sparkline;

    // 1. The surface.
    if theme.background.a > 0 && !layout.sparkline {
        fill(scene, Path::rect(0.0, 0.0, w, h, 0.0, 0.0), theme.background.into())?;
    }
    // 2. Gridlines and the zero baseline.
    // One stroke per run of gridlines sharing a dash pattern (one run per
    // axis; a single run when no axis dashes its grid).
    let mut runs: Vec<(std::ops::Range<usize>, &[f32])> = layout
        .grid_dash
        .iter()
        .map(|(r, d)| (r.clone(), d.as_slice()))
        .collect();
    if runs.is_empty() && !layout.grid.is_empty() {
        runs.push((0..layout.grid.len(), &[]));
    }
    for (range, dash) in runs {
        let mut grid = Path::new();
        for &(a, b) in layout.grid.get(range).unwrap_or(&[]) {
            grid.move_to(a);
            grid.line_to(b);
        }
        if !grid.is_empty() {
            let mut style = StrokeStyle::new(theme.grid_width);
            if !dash.is_empty() {
                style = style.dash_array(Arc::from(dash));
            }
            stroke(scene, grid, theme.grid, style)?;
        }
    }
    if cartesian {
        let (a, b) = layout.baseline;
        let mut axis = Path::new();
        axis.move_to(a);
        axis.line_to(b);
        stroke(scene, axis, theme.axis, StrokeStyle::new(theme.grid_width))?;
    }
    if let Some(r) = &layout.radial {
        radial_grid(scene, r, theme)?;
    }
    // Axis borders and tick marks.
    for d in &layout.decor {
        let mut path = Path::new();
        for &(a, b) in &d.segments {
            path.move_to(a);
            path.line_to(b);
        }
        let mut style = StrokeStyle::new(d.width);
        if !d.dash.is_empty() {
            style = style.dash_array(Arc::from(d.dash.as_slice()));
        }
        stroke(scene, path, d.color, style)?;
    }

    // 3–5. Marks, clipped to the plot: area washes under every line and
    // bar, then lines and bars, then scatter points, then bubbles.
    let mut clip = LayerCommand::new(1.0);
    let p = layout.mark_area;
    clip.clip = Some(ClipPath::new(vec![ClipShape::new(
        Path::rect(p.x0, p.y0, p.width(), p.height(), 0.0, 0.0),
        Transform::IDENTITY,
        FillRule::NonZero,
    )]));
    scene.push_layer(clip)?;
    for g in layout.series.iter().filter(|g| g.mark == Mark::Area) {
        area(scene, g, layout.plot, theme.area_opacity, theme.area_floor_opacity)?;
    }
    // Confidence bands, under every line and bar.
    for g in &layout.series {
        if g.mark.is_line() && g.interval_style == IntervalStyle::Band && g.opacity > 0.0 {
            band(scene, g, theme.band_opacity)?;
        }
    }
    for g in &layout.series {
        if crate::data::is_cancelled(cancel) {
            return Err(ChartError::Cancelled);
        }
        if matches!(g.mark, Mark::Line | Mark::Area | Mark::Bar) {
            series(scene, g, layout, &opts)?;
        }
    }
    for e in emphasis {
        if let Emphasis::Bar { series, bar, color } = *e
            && let Some(g) = layout.series.get(series)
            && let (Some(r), Some(&neg), Some(&round)) =
                (g.bars.get(bar), g.bar_negative.get(bar), g.bar_round.get(bar))
        {
            let mut path = Path::new();
            rounded_bar(
                &mut path,
                r,
                if round { theme.bar_radius } else { 0.0 },
                neg,
                layout.horizontal,
            );
            fill(scene, path, color.into())?;
        }
    }
    for g in layout.series.iter().filter(|g| g.mark == Mark::Scatter) {
        series(scene, g, layout, &opts)?;
    }
    for g in &layout.series {
        if !g.intervals.is_empty() && !(g.mark.is_line() && g.interval_style == IntervalStyle::Band) {
            error_bars(scene, g, layout)?;
        }
    }
    bubbles(scene, layout)?;
    scene.pop_layer()?;
    if let Some(pie) = &layout.pie {
        pie_chart(scene, pie, layout, hover)?;
    }
    if let Some(r) = &layout.radial {
        radial_marks(scene, r, layout, hover)?;
    }

    // Reference lines, over the marks (their labels follow with the
    // plot's labels).
    for r in &layout.references {
        let mut path = Path::new();
        path.move_to(r.from);
        path.line_to(r.to);
        let mut style = StrokeStyle::new(r.width);
        if !r.dash.is_empty() {
            style = style.dash_array(Arc::from(r.dash.as_slice()));
        }
        stroke(scene, path, r.color, style)?;
    }

    // 6. Dots, annotation markers and the plot's labels (ticks, axis
    // titles, direct labels, slice labels, a donut's callout).
    for dot in &layout.highlights {
        let c = dot.center;
        if theme.background.a > 0 && dot.ring > 0.0 {
            fill(
                scene,
                Path::circle(c.x, c.y, dot.radius + dot.ring),
                theme.background.into(),
            )?;
        }
        fill(scene, Path::circle(c.x, c.y, dot.radius), dot.color.into())?;
    }
    for a in &layout.annotations {
        match &a.icon {
            Some(icon) => icon_at(
                scene,
                icon,
                Rect::from_xywh(a.anchor.x - 8.0, a.anchor.y - 8.0, 16.0, 16.0),
                &opts,
            )?,
            None => fill(scene, Path::circle(a.anchor.x, a.anchor.y, 3.0), theme.text.into())?,
        }
    }
    let header = layout.header_labels.min(layout.labels.len());
    if let Some(outliner) = outliner {
        labels(
            scene,
            layout,
            layout.labels.get(header..).unwrap_or(&[]),
            outliner,
            cancel,
        )?;
    }

    // 7. The title and the legend.
    for entry in &layout.legend {
        legend_entry(scene, entry, layout, outliner.is_some(), &opts)?;
    }
    if let Some(outliner) = outliner {
        labels(
            scene,
            layout,
            layout.labels.get(..header).unwrap_or(&[]),
            outliner,
            cancel,
        )?;
    }
    Ok(())
}

/// Layers 8 and 9: the crosshair, the halos of hovered points, the focus
/// ring and the tooltip.
fn top(
    layout: &ChartLayout,
    scene: &mut VectorScene,
    outliner: Option<&dyn GlyphOutliner>,
    overlay: Overlay<'_>,
    emphasis: &[Emphasis],
    crosshair: Option<(f32, f32)>,
) -> Result<(), ChartError> {
    let theme = &layout.theme;
    let cartesian = layout.pie.is_none() && layout.radial.is_none() && !layout.sparkline;
    // 8. The crosshair and hovered points.
    if let (Some(color), Some((x, strength)), true) = (theme.crosshair, crosshair, cartesian)
        && let Some(r) = crate::hover::crosshair_rect(layout.plot, x, theme.hover.crosshair_width)
    {
        fill(
            scene,
            Path::rect(r.x0, r.y0, r.width(), r.height(), 0.0, 0.0),
            color.with_opacity(strength).into(),
        )?;
    }
    for e in emphasis {
        match *e {
            Emphasis::Point {
                center,
                radius,
                halo,
                color,
                halo_color,
            } => {
                if halo > 0.0 {
                    halo_ring(scene, center, radius, radius + halo, halo_color)?;
                }
                fill(scene, Path::circle(center.x, center.y, radius), color.into())?;
            }
            Emphasis::Ring {
                center,
                radius,
                halo,
                color,
            } if halo > 0.0 => halo_ring(scene, center, radius, radius + halo, color)?,
            _ => {}
        }
    }

    if let Some(ring) = overlay.focus {
        focus_ring(scene, layout, ring, overlay.hover)?;
    }

    // 9. The tooltip, over everything.
    if let Some(t) = overlay.tooltip {
        tooltip_card(scene, t, &layout.theme, outliner)?;
    }
    Ok(())
}

/// Draws the focus ring around the focused mark, outside its hover
/// emphasis: a circle around points and bubbles, a rectangle around bars,
/// the grown outline of a slice.
fn focus_ring(
    scene: &mut VectorScene,
    layout: &ChartLayout,
    ring: FocusRing,
    hover: &[Hover],
) -> Result<(), ChartError> {
    let item = ring.item;
    let style = layout.theme.hover;
    let amount = crate::hover::amount(hover, item.series, item.index);
    let mark = layout.series.get(item.series).map(|g| g.mark);
    match item.shape {
        crate::hit::HitShape::Circle { center, radius } => {
            let r = radius + layout.theme.bubble_border_width / 2.0 + style.halo * amount + FOCUS_GAP;
            halo_ring(scene, center, r, r + FOCUS_WIDTH, ring.color)
        }
        crate::hit::HitShape::Sector {
            center,
            inner,
            outer,
            start,
            end,
        } => {
            let outer = outer + style.slice_offset * amount + FOCUS_GAP + FOCUS_WIDTH / 2.0;
            let inner = (inner - FOCUS_GAP - FOCUS_WIDTH / 2.0).max(0.0);
            match polar::slice_outline(center, inner, outer, start, end, 0.0, 0.0) {
                Some(path) => stroke(
                    scene,
                    path,
                    ring.color,
                    StrokeStyle::new(FOCUS_WIDTH).join(LineJoin::Round),
                ),
                None => Ok(()),
            }
        }
        crate::hit::HitShape::Rect if mark == Some(Mark::Bar) => {
            let r = item.rect;
            let d = FOCUS_GAP + FOCUS_WIDTH / 2.0;
            let path = Path::rect(r.x0 - d, r.y0 - d, r.width() + 2.0 * d, r.height() + 2.0 * d, 2.0, 2.0);
            stroke(scene, path, ring.color, StrokeStyle::new(FOCUS_WIDTH))
        }
        crate::hit::HitShape::Rect => {
            let r = layout.theme.point_radius + (style.point_grow + style.halo) * amount + FOCUS_GAP;
            halo_ring(scene, item.anchor, r, r + FOCUS_WIDTH, ring.color)
        }
    }
}

/// A ring between radii `inner` and `outer` around `c` (even-odd), so a
/// halo never tints the mark it surrounds.
fn halo_ring(scene: &mut VectorScene, c: Point, inner: f32, outer: f32, color: Color) -> Result<(), ChartError> {
    if !(outer > inner && inner >= 0.0) {
        return Ok(());
    }
    scene.push_fill(FillCommand::new(
        polar::ring(c, inner, outer),
        Transform::IDENTITY,
        color.into(),
        FillRule::EvenOdd,
    ))?;
    Ok(())
}

/// Draws a tooltip card over everything else: the rounded card, its
/// border inside the card's edge, the swatch and, with a host font, the
/// text.
fn tooltip_card(
    scene: &mut VectorScene,
    t: &Tooltip,
    theme: &crate::Theme,
    outliner: Option<&dyn GlyphOutliner>,
) -> Result<(), ChartError> {
    let style = theme.tooltip.sanitized();
    let c = t.card;
    let r = style.corner_radius.min(c.width() / 2.0).min(c.height() / 2.0);
    fill(
        scene,
        Path::rect(c.x0, c.y0, c.width(), c.height(), r, r),
        style.background.with_opacity(t.opacity).into(),
    )?;
    let bw = style.border_width.min(c.width() / 2.0).min(c.height() / 2.0);
    if bw > 0.0 {
        let (i, ri) = (bw / 2.0, (r - bw / 2.0).max(0.0));
        let border = Path::rect(c.x0 + i, c.y0 + i, c.width() - bw, c.height() - bw, ri, ri);
        stroke(
            scene,
            border,
            style.border.with_opacity(t.opacity),
            StrokeStyle::new(bw),
        )?;
    }
    for &(s, color) in &t.swatches {
        fill(
            scene,
            Path::rect(s.x0, s.y0, s.width(), s.height(), 2.0, 2.0),
            color.into(),
        )?;
    }
    if let Some(outliner) = outliner {
        for l in &t.labels {
            text_label(scene, l, &theme.font_family, outliner)?;
        }
    }
    Ok(())
}

/// Draws a legend swatch (or icon); a hidden series' entry is muted and,
/// when labels are drawn, its text is struck through.
fn legend_entry(
    scene: &mut VectorScene,
    entry: &LegendEntry,
    layout: &ChartLayout,
    with_text: bool,
    opts: &RenderOptions<'_>,
) -> Result<(), ChartError> {
    let s = entry.swatch;
    let (cx, cy) = ((s.x0 + s.x1) / 2.0, (s.y0 + s.y1) / 2.0);
    let muted = if entry.hidden { HIDDEN_LEGEND_OPACITY } else { 1.0 };
    let color = entry.color.with_opacity(muted);
    match (&entry.icon, entry.shape) {
        (Some(icon), _) => {
            if entry.hidden {
                scene.push_layer(LayerCommand::new(muted))?;
            }
            icon_at(scene, icon, s, opts)?;
            if entry.hidden {
                scene.pop_layer()?;
            }
        }
        (None, SwatchShape::Line) => {
            fill(
                scene,
                Path::rect(s.x0, cy - 1.0, s.width(), 2.0, 1.0, 1.0),
                color.into(),
            )?;
        }
        (None, SwatchShape::Dot) => fill(scene, Path::circle(cx, cy, 4.0), color.into())?,
        (None, _) => fill(
            scene,
            Path::rect(s.x0, s.y0, s.width(), s.height(), 2.0, 2.0),
            color.into(),
        )?,
    }
    if entry.hidden
        && with_text
        && let Some(l) = layout.labels.get(entry.label)
        && l.width > 0.0
    {
        // Through the middle of the x-height, in the label's own ink.
        let y = l.y - l.size * 0.3;
        fill(scene, Path::rect(l.x, y - 0.5, l.width, 1.0, 0.0, 0.0), l.color.into())?;
    }
    Ok(())
}

/// Draws every placed label through the host outliner, each with
/// [`VectorScene::push_text`]: the fills a `<text>` element at the label's
/// anchor would emit, without building or parsing a document.
fn labels(
    scene: &mut VectorScene,
    layout: &ChartLayout,
    list: &[PlacedLabel],
    outliner: &dyn GlyphOutliner,
    cancel: Option<&AtomicBool>,
) -> Result<(), ChartError> {
    let family = layout.theme.font_family.as_str();
    for l in list {
        if crate::data::is_cancelled(cancel) {
            return Err(ChartError::Cancelled);
        }
        text_label(scene, l, family, outliner)?;
    }
    Ok(())
}

/// Draws one placed label with [`VectorScene::push_text`].
fn text_label(
    scene: &mut VectorScene,
    l: &PlacedLabel,
    family: &str,
    outliner: &dyn GlyphOutliner,
) -> Result<(), ChartError> {
    // The layout places labels at finite points; skip anything else
    // rather than draw it at a NaN transform.
    if !(l.x.is_finite() && l.y.is_finite()) {
        return Ok(());
    }
    let mut at = Transform::translate(l.x, l.y);
    if l.rotation != 0.0 && l.rotation.is_finite() {
        at = at * Transform::rotate(l.rotation);
    }
    let request = TextRequest::new(&l.text, family, l.size).weight(l.weight);
    scene.push_text(outliner, &request, l.anchor.text_anchor(), at, l.color.into())?;
    Ok(())
}

/// Draws one series.
fn series(
    scene: &mut VectorScene,
    g: &SeriesGeometry,
    layout: &ChartLayout,
    opts: &RenderOptions<'_>,
) -> Result<(), ChartError> {
    let theme = &layout.theme;
    let color = g.color.with_opacity(g.opacity);
    match g.mark {
        Mark::Line | Mark::Area => {
            let width = if layout.sparkline {
                theme.sparkline_line_width
            } else {
                theme.line_width
            };
            let mut line = Path::new();
            let mut dots = Path::new();
            for run in g.segments() {
                match run {
                    [p] => dots.extend(&Path::circle(p.x, p.y, (width * 1.25).max(1.0))),
                    run => line.extend(&polyline(run)),
                }
            }
            if !line.is_empty() {
                let style = StrokeStyle::new(width).cap(LineCap::Round).join(LineJoin::Round);
                stroke(scene, line, color, style)?;
            }
            if !dots.is_empty() {
                fill(scene, dots, color.into())?;
            }
        }
        Mark::Bubble | Mark::Pie | Mark::Radar | Mark::PolarArea => {}
        Mark::Scatter => {
            let ring =
                (theme.background.a > 0 && theme.marker_ring > 0.0).then(|| theme.background.with_opacity(g.opacity));
            // Markers at scale 0 are not drawn; every other one keeps the
            // full ring width, however small it is.
            let marks = g
                .points
                .iter()
                .zip(&g.radii)
                .filter(|&(_, &r)| r > 0.0 && r.is_finite());
            match &g.icon {
                Some(icon) => {
                    for (p, &r) in marks {
                        // Icons sit in a box one ring wider than the circle.
                        let half = r + theme.marker_ring / 2.0;
                        if let Some(bg) = ring {
                            fill(scene, Path::circle(p.x, p.y, half + theme.marker_ring), bg.into())?;
                        }
                        icon_at(
                            scene,
                            icon,
                            Rect::from_xywh(p.x - half, p.y - half, 2.0 * half, 2.0 * half),
                            opts,
                        )?;
                    }
                }
                None if g.points.len() <= MAX_RINGED_MARKERS => {
                    for (p, &r) in marks {
                        if let Some(bg) = ring {
                            fill(scene, Path::circle(p.x, p.y, r + theme.marker_ring), bg.into())?;
                        }
                        fill(scene, Path::circle(p.x, p.y, r), color.into())?;
                    }
                }
                None => {
                    let (mut rings, mut dots) = (Path::new(), Path::new());
                    for (p, &r) in marks {
                        rings.extend(&Path::circle(p.x, p.y, r + theme.marker_ring));
                        dots.extend(&Path::circle(p.x, p.y, r));
                    }
                    if dots.is_empty() {
                        return Ok(());
                    }
                    if let Some(bg) = ring {
                        fill(scene, rings, bg.into())?;
                    }
                    fill(scene, dots, color.into())?;
                }
            }
        }
        Mark::Bar => {
            if !g.bars.is_empty() {
                let mut path = Path::new();
                for ((r, &neg), &round) in g.bars.iter().zip(&g.bar_negative).zip(&g.bar_round) {
                    let radius = if round { theme.bar_radius } else { 0.0 };
                    rounded_bar(&mut path, r, radius, neg, layout.horizontal);
                }
                fill(scene, path, color.into())?;
            }
        }
    }
    Ok(())
}

/// A confidence band: per run of points (split at the line's breaks and
/// at points without an interval), a polygon through the highs forward
/// and the lows backward, in the series color at `opacity`.
fn band(scene: &mut VectorScene, g: &SeriesGeometry, opacity: f32) -> Result<(), ChartError> {
    let mut path = Path::new();
    let mut run: Vec<(Point, Point)> = Vec::new();
    let flush = |run: &mut Vec<(Point, Point)>, path: &mut Path| {
        if run.len() >= 2 {
            let ring: Vec<Point> = run
                .iter()
                .map(|iv| iv.1)
                .chain(run.iter().rev().map(|iv| iv.0))
                .collect();
            let mut poly = polyline(&ring);
            poly.close();
            path.extend(&poly);
        }
        run.clear();
    };
    let mut next_break = g.breaks.iter().copied().peekable();
    for (j, iv) in g.intervals.iter().enumerate() {
        if next_break.next_if(|&b| b <= j).is_some() {
            flush(&mut run, &mut path);
        }
        match iv {
            Some(iv) => run.push(*iv),
            None => flush(&mut run, &mut path),
        }
    }
    flush(&mut run, &mut path);
    if path.is_empty() {
        return Ok(());
    }
    fill(scene, path, g.color.with_opacity(opacity * g.opacity).into())
}

/// Error bars: a whisker from each interval's low end to its high end
/// with a cap across each end, in the primary ink. Caps are
/// [`Theme::error_bar_cap`](crate::Theme::error_bar_cap) long, at most 60%
/// of the bar they sit on.
fn error_bars(scene: &mut VectorScene, g: &SeriesGeometry, layout: &ChartLayout) -> Result<(), ChartError> {
    let theme = &layout.theme;
    if g.opacity <= 0.0 {
        return Ok(());
    }
    let mut path = Path::new();
    for (k, iv) in g.intervals.iter().enumerate() {
        let Some((a, b)) = *iv else { continue };
        // Caps run across the whisker: horizontal on a vertical whisker.
        let vertical = (a.x - b.x).abs() <= (a.y - b.y).abs();
        let across = g.bars.get(k).map_or(
            f32::INFINITY,
            |r| {
                if layout.horizontal { r.height() } else { r.width() }
            },
        );
        let half = theme.error_bar_cap.min(across * 0.6) / 2.0;
        path.move_to(a);
        path.line_to(b);
        for p in [a, b] {
            if vertical {
                path.move_to(Point::new(p.x - half, p.y));
                path.line_to(Point::new(p.x + half, p.y));
            } else {
                path.move_to(Point::new(p.x, p.y - half));
                path.line_to(Point::new(p.x, p.y + half));
            }
        }
    }
    if path.is_empty() {
        return Ok(());
    }
    let style = StrokeStyle::new(theme.error_bar_width).cap(LineCap::Butt);
    stroke(scene, path, theme.text.with_opacity(0.75 * g.opacity), style)
}

/// Bubbles of every series, largest first: a translucent fill
/// ([`Theme::bubble_opacity`](crate::Theme::bubble_opacity)) and a thin
/// border in the series color, so overlapping bubbles blend and the ones
/// underneath stay readable through the ones on top.
fn bubbles(scene: &mut VectorScene, layout: &ChartLayout) -> Result<(), ChartError> {
    let theme = &layout.theme;
    for &(gi, pi) in &layout.bubble_order {
        let Some(g) = layout.series.get(gi) else { continue };
        let (Some(p), Some(&r)) = (g.points.get(pi), g.radii.get(pi)) else {
            continue;
        };
        // A bubble at scale 0 is not drawn.
        if !(r > 0.0 && r.is_finite()) {
            continue;
        }
        let body = g.color.with_opacity(g.opacity * theme.bubble_opacity);
        fill(scene, Path::circle(p.x, p.y, r), body.into())?;
        if theme.bubble_border_width > 0.0 {
            let style = StrokeStyle::new(theme.bubble_border_width);
            stroke(scene, Path::circle(p.x, p.y, r), g.color.with_opacity(g.opacity), style)?;
        }
    }
    Ok(())
}

/// The gradient-filled area under a line: each run of two or more points
/// is closed to the baseline on its own. The gradient runs from `opacity`
/// at the highest point to `floor` at the baseline.
fn area(scene: &mut VectorScene, g: &SeriesGeometry, plot: Rect, opacity: f32, floor: f32) -> Result<(), ChartError> {
    let mut path = Path::new();
    for run in g.segments() {
        let (Some(first), Some(last)) = (run.first(), run.last()) else {
            continue;
        };
        if run.len() < 2 {
            continue;
        }
        path.extend(&polyline(run));
        path.line_to(Point::new(last.x, g.baseline));
        path.line_to(Point::new(first.x, g.baseline));
        path.close();
    }
    if path.is_empty() {
        return Ok(());
    }
    let top = g.points.iter().map(|p| p.y).fold(plot.y1, f32::min);
    let c = g.color;
    let stops: Arc<[GradientStop]> = Arc::from([
        GradientStop::new(0.0, c.with_opacity(opacity)),
        GradientStop::new(1.0, c.with_opacity(floor)),
    ]);
    let mut gradient = LinearGradient::new(0.0, top, 0.0, g.baseline.max(top + 1.0), stops);
    gradient.opacity = g.opacity;
    fill(scene, path, Paint::LinearGradient(Box::new(gradient)))
}

/// Draws a pie or donut: one fill per slice (a hovered slice's outer
/// radius grown by its emphasis times
/// [`HoverStyle::slice_offset`](crate::HoverStyle::slice_offset)), inside
/// a group layer when it is translucent, then the leader lines.
fn pie_chart(
    scene: &mut VectorScene,
    pie: &PieGeometry,
    layout: &ChartLayout,
    hover: &[Hover],
) -> Result<(), ChartError> {
    let theme = &layout.theme;
    let group = pie.opacity < 1.0;
    if group {
        scene.push_layer(LayerCommand::new(pie.opacity))?;
    }
    let full = pie.slices.iter().filter(|s| s.end > s.start).count() == 1;
    for s in &pie.slices {
        if full && s.end - s.start >= std::f32::consts::TAU - 1e-3 {
            let path = polar::ring(pie.center, pie.inner, pie.outer);
            scene.push_fill(FillCommand::new(
                path,
                Transform::IDENTITY,
                s.color.into(),
                FillRule::EvenOdd,
            ))?;
            continue;
        }
        let pad = if full { 0.0 } else { pie.pad };
        // A hovered slice grows outward: its gaps keep their straight,
        // even width on both sides, unlike a slice moved off-center.
        let pop = crate::hover::amount(hover, pie.series, s.index) * theme.hover.slice_offset;
        if let Some(path) = polar::slice_outline(
            pie.center,
            pie.inner,
            pie.outer + pop,
            s.start,
            s.end,
            pad,
            pie.corner_radius,
        ) {
            fill(scene, path, s.color.into())?;
        }
    }
    if group {
        scene.pop_layer()?;
    }
    let mut leaders = Path::new();
    for [a, b, c] in pie.slices.iter().filter_map(|s| s.leader) {
        leaders.move_to(a);
        leaders.line_to(b);
        leaders.line_to(c);
    }
    if !leaders.is_empty() {
        let style = StrokeStyle::new(1.0).join(LineJoin::Round);
        stroke(scene, leaders, theme.axis.with_opacity(pie.opacity), style)?;
    }
    Ok(())
}

/// The radial grid: rings (polygons through the spokes on a radar,
/// circles on a polar area) and spokes, in one stroke.
fn radial_grid(
    scene: &mut VectorScene,
    r: &crate::radial::RadialGeometry,
    theme: &crate::Theme,
) -> Result<(), ChartError> {
    let mut path = Path::new();
    let c = r.center;
    let at = |rad: f32, a: f32| Point::new(c.x + rad * a.cos(), c.y + rad * a.sin());
    for &ring in &r.rings {
        if r.polygon_rings && r.spokes.len() >= 3 {
            for (k, &a) in r.spokes.iter().enumerate() {
                if k == 0 {
                    path.move_to(at(ring, a));
                } else {
                    path.line_to(at(ring, a));
                }
            }
            path.close();
        } else {
            path.extend(&Path::circle(c.x, c.y, ring));
        }
    }
    for &a in &r.spokes {
        path.move_to(c);
        path.line_to(at(r.radius, a));
    }
    if !path.is_empty() {
        stroke(scene, path, theme.grid, StrokeStyle::new(theme.grid_width))?;
    }
    Ok(())
}

/// Polar area slices (a hovered slice grows outward), then radar series:
/// a translucent fill, the outline and a dot at every vertex.
fn radial_marks(
    scene: &mut VectorScene,
    r: &crate::radial::RadialGeometry,
    layout: &ChartLayout,
    hover: &[Hover],
) -> Result<(), ChartError> {
    let theme = &layout.theme;
    if let Some(series) = r.polar_series {
        let group = r.opacity < 1.0;
        if group {
            scene.push_layer(LayerCommand::new(r.opacity))?;
        }
        let pad = theme.slice_gap / 2.0;
        for s in &r.slices {
            let pop = crate::hover::amount(hover, series, s.index) * theme.hover.slice_offset;
            let outer = s.outer + pop;
            if outer <= 0.5 {
                continue;
            }
            if let Some(path) =
                polar::slice_outline(r.center, 0.0, outer, s.start, s.end, pad, theme.slice_corner_radius)
            {
                fill(scene, path, s.color.with_opacity(theme.bubble_opacity).into())?;
            }
        }
        if group {
            scene.pop_layer()?;
        }
    }
    for g in layout
        .series
        .iter()
        .filter(|g| g.mark == Mark::Radar && g.opacity > 0.0)
    {
        // One or two spokes give a point or a segment: their dots still
        // show the values.
        if g.points.len() >= 2 {
            let mut poly = polyline(&g.points);
            poly.close();
            fill(
                scene,
                poly.clone(),
                g.color.with_opacity(theme.area_opacity * g.opacity).into(),
            )?;
            let style = StrokeStyle::new(theme.line_width).join(LineJoin::Round);
            stroke(scene, poly, g.color.with_opacity(g.opacity), style)?;
        }
        let mut dots = Path::new();
        for p in &g.points {
            dots.extend(&Path::circle(p.x, p.y, theme.point_radius * 0.75));
        }
        fill(scene, dots, g.color.with_opacity(g.opacity).into())?;
    }
    Ok(())
}

/// A polyline through `points`.
fn polyline(points: &[Point]) -> Path {
    let mut path = Path::new();
    for (i, &p) in points.iter().enumerate() {
        if i == 0 {
            path.move_to(p);
        } else {
            path.line_to(p);
        }
    }
    path
}

/// Appends a bar with the end away from the baseline rounded (radius
/// capped at half the bar's width and height): the top or bottom end, or
/// for a `horizontal` bar the right or left one.
fn rounded_bar(path: &mut Path, r: &Rect, radius: f32, negative: bool, horizontal: bool) {
    let rad = radius.min(r.width() / 2.0).min(r.height() / 2.0).max(0.0);
    // Cubic approximation of a quarter circle.
    let k = rad * 0.552_284_8;
    let (x0, x1, y0, y1) = (r.x0, r.x1, r.y0, r.y1);
    if horizontal {
        // The data end is the right one (left for negative values).
        if negative {
            path.move_to(Point::new(x1, y0));
            path.line_to(Point::new(x1, y1));
            path.line_to(Point::new(x0 + rad, y1));
            path.cubic_to(
                Point::new(x0 + rad - k, y1),
                Point::new(x0, y1 - rad + k),
                Point::new(x0, y1 - rad),
            );
            path.line_to(Point::new(x0, y0 + rad));
            path.cubic_to(
                Point::new(x0, y0 + rad - k),
                Point::new(x0 + rad - k, y0),
                Point::new(x0 + rad, y0),
            );
        } else {
            path.move_to(Point::new(x0, y0));
            path.line_to(Point::new(x1 - rad, y0));
            path.cubic_to(
                Point::new(x1 - rad + k, y0),
                Point::new(x1, y0 + rad - k),
                Point::new(x1, y0 + rad),
            );
            path.line_to(Point::new(x1, y1 - rad));
            path.cubic_to(
                Point::new(x1, y1 - rad + k),
                Point::new(x1 - rad + k, y1),
                Point::new(x1 - rad, y1),
            );
            path.line_to(Point::new(x0, y1));
        }
        path.close();
        return;
    }
    if negative {
        path.move_to(Point::new(x0, y0));
        path.line_to(Point::new(x1, y0));
        path.line_to(Point::new(x1, y1 - rad));
        path.cubic_to(
            Point::new(x1, y1 - rad + k),
            Point::new(x1 - rad + k, y1),
            Point::new(x1 - rad, y1),
        );
        path.line_to(Point::new(x0 + rad, y1));
        path.cubic_to(
            Point::new(x0 + rad - k, y1),
            Point::new(x0, y1 - rad + k),
            Point::new(x0, y1 - rad),
        );
    } else {
        path.move_to(Point::new(x0, y1));
        path.line_to(Point::new(x0, y0 + rad));
        path.cubic_to(
            Point::new(x0, y0 + rad - k),
            Point::new(x0 + rad - k, y0),
            Point::new(x0 + rad, y0),
        );
        path.line_to(Point::new(x1 - rad, y0));
        path.cubic_to(
            Point::new(x1 - rad + k, y0),
            Point::new(x1, y0 + rad - k),
            Point::new(x1, y0 + rad),
        );
        path.line_to(Point::new(x1, y1));
    }
    path.close();
}

/// Draws `icon` scaled to fit `bx`, centered.
fn icon_at(scene: &mut VectorScene, icon: &SvgDocument, bx: Rect, opts: &RenderOptions<'_>) -> Result<(), ChartError> {
    let (iw, ih) = icon.size();
    let side = iw.max(ih);
    if !side.is_finite() || side <= 0.0 {
        return Ok(());
    }
    let s = (bx.width().min(bx.height()) / side).max(0.0);
    let (ox, oy) = (
        bx.x0 + (bx.width() - iw * s) / 2.0,
        bx.y0 + (bx.height() - ih * s) / 2.0,
    );
    let t = Transform::translate(ox, oy) * Transform::scale(s, s);
    scene.push_document(icon, t, Color::BLACK, opts)?;
    Ok(())
}

/// Pushes an anti-aliased non-zero fill in device space.
fn fill(scene: &mut VectorScene, path: Path, paint: Paint) -> Result<(), ChartError> {
    scene.push_fill(FillCommand::new(path, Transform::IDENTITY, paint, FillRule::NonZero))?;
    Ok(())
}

/// Pushes a solid stroke in device space.
fn stroke(scene: &mut VectorScene, path: Path, color: Color, style: StrokeStyle) -> Result<(), ChartError> {
    scene.push_stroke(StrokeCommand::new(path, Transform::IDENTITY, color.into(), style))?;
    Ok(())
}

/// Legend swatch size, re-exported for hosts that draw their own legend.
pub const LEGEND_SWATCH: f32 = SWATCH;

/// Serializes `scene` as a standalone SVG document of at most `max_bytes`.
///
/// Fills, strokes, linear and radial gradients, layers with opacity and
/// clips, and images (as PNG `data:` URIs) are written. Pattern paints,
/// masks, filters, blend modes and nested clips are not: chart-flat never
/// emits them, and an embedded icon that uses them is written without
/// them.
///
/// # Errors
///
/// [`ChartError::LimitExceeded`] when the document would exceed
/// `max_bytes`.
pub fn to_svg(scene: &VectorScene, max_bytes: usize) -> Result<String, ChartError> {
    let mut out = String::new();
    let _ = write!(
        out,
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" viewBox="0 0 {w} {h}">"#,
        w = scene.width,
        h = scene.height
    );
    let mut ids = 0usize;
    let mut depth = 0usize;
    for cmd in scene.commands() {
        match cmd {
            SceneCommand::Fill(f) => {
                let paint = paint_attr(&mut out, &f.paint, &mut ids);
                let _ = write!(
                    out,
                    r#"<path d="{}"{}"#,
                    path_data(&f.path),
                    transform_attr(&f.transform)
                );
                let _ = write!(out, r#" fill={paint}"#);
                if f.rule == FillRule::EvenOdd {
                    out.push_str(r#" fill-rule="evenodd""#);
                }
                out.push_str("/>");
            }
            SceneCommand::Stroke(s) => {
                let paint = paint_attr(&mut out, &s.paint, &mut ids);
                let _ = write!(
                    out,
                    r#"<path d="{}"{}"#,
                    path_data(&s.path),
                    transform_attr(&s.transform)
                );
                let st = &s.style;
                let _ = write!(
                    out,
                    r#" fill="none" stroke={paint} stroke-width="{}" stroke-linecap="{}" stroke-linejoin="{}" stroke-miterlimit="{}""#,
                    num(st.width),
                    match st.cap {
                        LineCap::Butt => "butt",
                        LineCap::Round => "round",
                        LineCap::Square => "square",
                    },
                    match st.join {
                        LineJoin::Round => "round",
                        LineJoin::Bevel => "bevel",
                        _ => "miter",
                    },
                    num(st.miter_limit)
                );
                if !st.dash_array.is_empty() {
                    let dashes: Vec<String> = st.dash_array.iter().map(|&d| num(d)).collect();
                    let _ = write!(
                        out,
                        r#" stroke-dasharray="{}" stroke-dashoffset="{}""#,
                        dashes.join(" "),
                        num(st.dash_offset)
                    );
                }
                out.push_str("/>");
            }
            SceneCommand::PushLayer(l) => {
                depth += 1;
                let clip = l.clip.as_ref().map(|c| {
                    ids += 1;
                    let id = format!("c{ids}");
                    let _ = write!(out, r#"<clipPath id="{id}">"#);
                    for shape in &c.shapes {
                        let _ = write!(
                            out,
                            r#"<path d="{}"{}"#,
                            path_data(&shape.path),
                            transform_attr(&shape.transform)
                        );
                        if shape.rule == FillRule::EvenOdd {
                            out.push_str(r#" clip-rule="evenodd""#);
                        }
                        out.push_str("/>");
                    }
                    out.push_str("</clipPath>");
                    id
                });
                out.push_str("<g");
                if l.opacity < 1.0 {
                    let _ = write!(out, r#" opacity="{}""#, num(l.opacity.max(0.0)));
                }
                if let Some(id) = clip {
                    let _ = write!(out, r#" clip-path="url(#{id})""#);
                }
                out.push('>');
            }
            SceneCommand::PopLayer => {
                if depth > 0 {
                    depth -= 1;
                    out.push_str("</g>");
                }
            }
            SceneCommand::Image(img) => {
                let png = img.image.encode_png();
                let _ = write!(
                    out,
                    r#"<image width="{}" height="{}"{} href="data:image/png;base64,{}"/>"#,
                    img.image.width(),
                    img.image.height(),
                    transform_attr(&img.transform),
                    base64(&png)
                );
            }
            _ => {}
        }
        if out.len() > max_bytes {
            return Err(ChartError::LimitExceeded {
                what: "SVG bytes",
                limit: max_bytes,
            });
        }
    }
    for _ in 0..depth {
        out.push_str("</g>");
    }
    out.push_str("</svg>");
    if out.len() > max_bytes {
        return Err(ChartError::LimitExceeded {
            what: "SVG bytes",
            limit: max_bytes,
        });
    }
    Ok(out)
}

/// Writes a gradient definition if needed and returns the quoted paint value.
fn paint_attr(out: &mut String, paint: &Paint, ids: &mut usize) -> String {
    match paint {
        Paint::Solid(c) => color_attr(*c),
        Paint::LinearGradient(g) => {
            *ids += 1;
            let _ = write!(
                out,
                r#"<defs><linearGradient id="g{ids}" gradientUnits="userSpaceOnUse" x1="{}" y1="{}" x2="{}" y2="{}"{}>"#,
                num(g.x1),
                num(g.y1),
                num(g.x2),
                num(g.y2),
                gradient_transform(&g.transform)
            );
            stops(out, &g.stops, g.opacity);
            out.push_str("</linearGradient></defs>");
            format!(r#""url(#g{ids})""#)
        }
        Paint::RadialGradient(g) => {
            *ids += 1;
            let _ = write!(
                out,
                r#"<defs><radialGradient id="g{ids}" gradientUnits="userSpaceOnUse" cx="{}" cy="{}" r="{}" fx="{}" fy="{}" fr="{}"{}>"#,
                num(g.cx),
                num(g.cy),
                num(g.r),
                num(g.fx),
                num(g.fy),
                num(g.fr),
                gradient_transform(&g.transform)
            );
            stops(out, &g.stops, g.opacity);
            out.push_str("</radialGradient></defs>");
            format!(r#""url(#g{ids})""#)
        }
        _ => r#""none""#.to_owned(),
    }
}

/// Writes gradient stops with `opacity` folded in.
fn stops(out: &mut String, stops: &[GradientStop], opacity: f32) {
    let opacity = if opacity.is_finite() {
        crate::num::clamp_f32(opacity, 0.0, 1.0)
    } else {
        1.0
    };
    for s in stops {
        let c = s.color;
        let _ = write!(
            out,
            r#"<stop offset="{}" stop-color="rgb({},{},{})" stop-opacity="{}"/>"#,
            num(s.offset),
            c.r,
            c.g,
            c.b,
            num(f32::from(c.a) / 255.0 * opacity)
        );
    }
}

/// A quoted color value with an opacity attribute when translucent.
fn color_attr(c: Color) -> String {
    if c.a == 255 {
        format!(r#""rgb({},{},{})""#, c.r, c.g, c.b)
    } else {
        format!(r#""rgba({},{},{},{})""#, c.r, c.g, c.b, num(f32::from(c.a) / 255.0))
    }
}

/// ` transform="matrix(…)"`, or nothing for the identity.
fn transform_attr(t: &Transform) -> String {
    if t.is_identity() {
        String::new()
    } else {
        format!(r#" transform="{}""#, matrix(t))
    }
}

/// ` gradientTransform="matrix(…)"`, or nothing for the identity.
fn gradient_transform(t: &Transform) -> String {
    if t.is_identity() {
        String::new()
    } else {
        format!(r#" gradientTransform="{}""#, matrix(t))
    }
}

/// `matrix(a b c d e f)`.
fn matrix(t: &Transform) -> String {
    let f = |v: f64| num(crate::num::to_px(v));
    format!(
        "matrix({} {} {} {} {} {})",
        f(t.a),
        f(t.b),
        f(t.c),
        f(t.d),
        f(t.e),
        f(t.f)
    )
}

/// SVG path data for `path`.
fn path_data(path: &Path) -> String {
    let mut d = String::with_capacity(path.segments().len() * 16);
    let p = |pt: Point| format!("{} {}", num(pt.x), num(pt.y));
    for seg in path.segments() {
        if !d.is_empty() {
            d.push(' ');
        }
        match *seg {
            PathSegment::MoveTo(a) => {
                d.push('M');
                d.push_str(&p(a));
            }
            PathSegment::LineTo(a) => {
                d.push('L');
                d.push_str(&p(a));
            }
            PathSegment::QuadTo(a, b) => {
                let _ = write!(d, "Q{} {}", p(a), p(b));
            }
            PathSegment::CubicTo(a, b, c) => {
                let _ = write!(d, "C{} {} {}", p(a), p(b), p(c));
            }
            PathSegment::Close => d.push('Z'),
        }
    }
    d
}

/// Standard base64 with padding.
fn base64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let sym = |i: u32| char::from(T.get((i & 63) as usize).copied().unwrap_or(b'A'));
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b = |i: usize| u32::from(chunk.get(i).copied().unwrap_or(0));
        let n = (b(0) << 16) | (b(1) << 8) | b(2);
        out.push(sym(n >> 18));
        out.push(sym(n >> 12));
        out.push(if chunk.len() > 1 { sym(n >> 6) } else { '=' });
        out.push(if chunk.len() > 2 { sym(n) } else { '=' });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_matches_rfc4648() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foobar"), "Zm9vYmFy");
    }

    #[test]
    fn rounded_bar_caps_radius() {
        let mut p = Path::new();
        rounded_bar(&mut p, &Rect::from_xywh(0.0, 0.0, 4.0, 100.0), 50.0, false, false);
        let b = p.bounds().unwrap();
        assert_eq!((b.x0, b.x1, b.y0, b.y1), (0.0, 4.0, 0.0, 100.0));
    }

    #[test]
    fn svg_output_is_bounded() {
        let mut scene = VectorScene::new(10, 10, Vec::new());
        scene
            .push_fill(FillCommand::new(
                Path::rect(0.0, 0.0, 5.0, 5.0, 0.0, 0.0),
                Transform::IDENTITY,
                Color::BLACK.into(),
                FillRule::NonZero,
            ))
            .unwrap();
        assert!(to_svg(&scene, 1 << 20).unwrap().contains("<path"));
        assert!(matches!(to_svg(&scene, 10), Err(ChartError::LimitExceeded { .. })));
    }
}
