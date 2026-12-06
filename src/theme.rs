//! Visual defaults: palettes, typography, spacing and mark proportions.
//!
//! The values here implement `docs/DESIGN_SYSTEM.md`; change both
//! together. Invariants:
//!
//! * **Validated palettes.** The eight categorical colors per surface were
//!   checked with a palette validator: adjacent pairs keep a colour-blind
//!   ΔE of at least 8 and a normal-vision ΔE of at least 15. Series take
//!   slots in order; scatter and bubble series use only the first three.
//! * **Every value is finite and positive where a size is expected.**
//!   Setters accept any `f32`; [`Theme::sanitized`] (called by the layout)
//!   replaces non-finite or negative sizes with the light theme's value, so
//!   a hostile theme cannot reach the layout or the rasterizer.
//! * **Themes are data.** A [`Theme`] holds no host resources; cloning it
//!   is cheap apart from the palette and font family strings.

use svg_flat::Color;

use crate::anim::Easing;

/// The categorical palette on the light surface (`#ffffff`), in slot
/// order: blue, orange, aqua, yellow, magenta, green, violet, red.
pub const LIGHT_PALETTE: [u32; 8] = [
    0x257de0, 0xf47230, 0x00b894, 0xf2a600, 0xee7fac, 0x008a17, 0x6a4ce2, 0xec4647,
];

/// The same hues stepped for the dark surface (`#191919`).
pub const DARK_PALETTE: [u32; 8] = [
    0x338ced, 0xe76624, 0x00a888, 0xd28e05, 0xe24d8b, 0x0aac23, 0x9887ef, 0xeb6263,
];

/// Slots of the palette scatter and bubble series use by default: every
/// pair of the first three passes the colour-blind ΔE check when the
/// points overlap. Further point series are drawn in the secondary ink.
pub const POINT_PALETTE_SLOTS: usize = 3;

/// An opaque color from a `0xRRGGBB` value.
#[must_use]
pub const fn hex(rgb: u32) -> Color {
    Color::rgb((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8)
}

/// The look of the tooltip card (see
/// [`Chart::tooltip_at`](crate::Chart::tooltip_at)).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TooltipStyle {
    /// Card fill. Translucent by default, so the data under the card stays
    /// faintly visible.
    pub background: Color,
    /// Card border.
    pub border: Color,
    /// Title ink (the category or x value; weight 600).
    pub title: Color,
    /// Body ink (series names and values).
    pub text: Color,
    /// Border width in pixels, drawn inside the card.
    pub border_width: f32,
    /// Corner radius in pixels.
    pub corner_radius: f32,
    /// Horizontal padding inside the border in pixels.
    pub padding_x: f32,
    /// Vertical padding inside the border in pixels.
    pub padding_y: f32,
    /// Title font size in pixels.
    pub title_size: f32,
    /// Body font size in pixels.
    pub body_size: f32,
    /// Gap between text lines in pixels.
    pub line_gap: f32,
    /// Side of a series color swatch in pixels.
    pub swatch: f32,
    /// Distance between the hovered mark and the card in pixels.
    pub offset: f32,
}

impl TooltipStyle {
    /// The card of the light theme: near-black `rgba(24, 24, 27, 0.82)`
    /// with light text and a faint light border, compact (8 × 11 px
    /// padding, 11 px type, 6 px corners).
    #[must_use]
    pub fn light() -> Self {
        TooltipStyle {
            background: Color::rgba(24, 24, 27, 209),
            border: Color::rgba(255, 255, 255, 26),
            title: hex(0xffffff),
            text: hex(0xe4e4e7),
            border_width: 1.0,
            corner_radius: 6.0,
            padding_x: 11.0,
            padding_y: 8.0,
            title_size: 11.0,
            body_size: 11.0,
            line_gap: 3.0,
            swatch: 9.0,
            offset: 10.0,
        }
    }

    /// The card of the dark theme: `rgba(38, 38, 42, 0.86)` with a 1 px
    /// `rgba(255, 255, 255, 0.14)` border.
    #[must_use]
    pub fn dark() -> Self {
        TooltipStyle {
            background: Color::rgba(38, 38, 42, 219),
            border: Color::rgba(255, 255, 255, 36),
            title: hex(0xffffff),
            text: hex(0xefefef),
            ..Self::light()
        }
    }

    /// A copy with every size finite and in range.
    #[must_use]
    pub fn sanitized(&self) -> TooltipStyle {
        let d = TooltipStyle::light();
        let size = |v: f32, def: f32, max: f32| if v.is_finite() && v >= 0.0 { v.min(max) } else { def };
        TooltipStyle {
            border_width: size(self.border_width, d.border_width, 64.0),
            corner_radius: size(self.corner_radius, d.corner_radius, 4096.0),
            padding_x: size(self.padding_x, d.padding_x, 4096.0),
            padding_y: size(self.padding_y, d.padding_y, 4096.0),
            title_size: size(self.title_size, d.title_size, 512.0),
            body_size: size(self.body_size, d.body_size, 512.0),
            line_gap: size(self.line_gap, d.line_gap, 4096.0),
            swatch: size(self.swatch, d.swatch, 512.0),
            offset: size(self.offset, d.offset, 4096.0),
            ..*self
        }
    }
}

impl Default for TooltipStyle {
    fn default() -> Self {
        Self::light()
    }
}

/// How hovered marks are emphasized (see
/// [`Chart::hover_at`](crate::Chart::hover_at)).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HoverStyle {
    /// How much a hovered point's radius grows, in pixels (4 → 6 px).
    pub point_grow: f32,
    /// Width of the translucent halo around a hovered point or bubble, in
    /// pixels.
    pub halo: f32,
    /// Opacity of the halo, in the series color.
    pub halo_opacity: f32,
    /// OKLCH lightness added to a hovered bar (`0.08` is +8%).
    pub bar_lighten: f32,
    /// How far a hovered pie or donut slice's outer radius grows, in
    /// pixels (its gaps to the neighbours keep their width).
    pub slice_offset: f32,
    /// Width of the vertical crosshair, in pixels.
    pub crosshair_width: f32,
}

impl Default for HoverStyle {
    fn default() -> Self {
        HoverStyle {
            point_grow: 2.0,
            halo: 4.0,
            halo_opacity: 0.22,
            bar_lighten: 0.08,
            slice_offset: 4.0,
            crosshair_width: 1.0,
        }
    }
}

impl HoverStyle {
    /// A copy with every value finite and in range.
    #[must_use]
    pub fn sanitized(&self) -> HoverStyle {
        let d = HoverStyle::default();
        let size = |v: f32, def: f32, max: f32| if v.is_finite() && v >= 0.0 { v.min(max) } else { def };
        let unit = |v: f32, def: f32| {
            if v.is_finite() {
                crate::num::clamp_f32(v, 0.0, 1.0)
            } else {
                def
            }
        };
        HoverStyle {
            point_grow: size(self.point_grow, d.point_grow, 64.0),
            halo: size(self.halo, d.halo, 64.0),
            halo_opacity: unit(self.halo_opacity, d.halo_opacity),
            bar_lighten: unit(self.bar_lighten, d.bar_lighten),
            slice_offset: size(self.slice_offset, d.slice_offset, 64.0),
            crosshair_width: size(self.crosshair_width, d.crosshair_width, 16.0),
        }
    }
}

/// `color` with `amount` added to its OKLCH lightness (clamped to
/// `0..=1`), hue and chroma kept; alpha unchanged. Non-finite amounts
/// change nothing.
#[must_use]
pub fn lighten(color: Color, amount: f32) -> Color {
    if !amount.is_finite() || amount == 0.0 {
        return color;
    }
    let lin = |c: u8| {
        let v = f32::from(c) / 255.0;
        if v <= 0.040_45 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    let (r, g, b) = (lin(color.r), lin(color.g), lin(color.b));
    // Björn Ottosson's linear sRGB → OKLab.
    let l = (0.412_221_47 * r + 0.536_332_55 * g + 0.051_445_995 * b).cbrt();
    let m = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).cbrt();
    let s = (0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b).cbrt();
    let ll = 0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s;
    let aa = 1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s;
    let bb = 0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s;
    let out = Color::oklab(crate::num::clamp_f32(ll + amount, 0.0, 1.0), aa, bb, 1.0);
    Color { a: color.a, ..out }
}

/// Visual theme of a chart.
#[derive(Clone, Debug, PartialEq)]
pub struct Theme {
    /// Chart surface (transparent leaves the host's background; marker
    /// rings and gaps are then left out).
    pub background: Color,
    /// Primary ink: titles, data labels, outside slice labels.
    pub text: Color,
    /// Secondary ink: tick labels, axis titles, legend text.
    pub text_muted: Color,
    /// Gridlines.
    pub grid: Color,
    /// Axis baseline, zero line and leader lines.
    pub axis: Color,
    /// Categorical series colors, used in order (repeated past the end).
    pub palette: Vec<Color>,
    /// Palette slots scatter and bubble series take before falling back to
    /// [`text_muted`](Self::text_muted) (see [`POINT_PALETTE_SLOTS`]).
    pub point_palette_slots: usize,
    /// CSS `font-family` passed to the host's `GlyphOutliner`.
    pub font_family: String,
    /// Chart title font size in pixels (weight 600).
    pub title_size: f32,
    /// Axis title and legend font size in pixels.
    pub label_size: f32,
    /// Tick label font size in pixels.
    pub tick_size: f32,
    /// Data label font size in pixels (end values, bar tips, slice
    /// percentages; weight 600).
    pub data_label_size: f32,
    /// Font size of a donut's center title in pixels (weight 600).
    pub center_title_size: f32,
    /// Outer padding in pixels.
    pub padding: f32,
    /// Gap between tick labels and the plot, in pixels.
    pub label_gap: f32,
    /// Height of the title row in pixels.
    pub title_row: f32,
    /// Height of one legend row in pixels.
    pub legend_row: f32,
    /// Gridline width in pixels.
    pub grid_width: f32,
    /// Series line width in pixels.
    pub line_width: f32,
    /// Radius of the dot at the end of a directly labeled line, in pixels.
    pub end_dot_radius: f32,
    /// Width of the surface-colored ring around scatter markers and end
    /// dots, in pixels (bubbles get a tinted border instead, see
    /// [`bubble_border_width`](Self::bubble_border_width)).
    pub marker_ring: f32,
    /// Corner radius of the bar end away from the baseline, in pixels.
    pub bar_radius: f32,
    /// Fraction of a category band left empty around a group of bars
    /// (`0..1`).
    pub bar_group_gap: f32,
    /// Surface gap between adjacent bars and between stacked segments, in
    /// pixels.
    pub bar_gap: f32,
    /// Widest a bar is drawn, in pixels; leftover band space stays empty.
    pub bar_max_width: f32,
    /// Scatter point radius in pixels.
    pub point_radius: f32,
    /// Opacity of the area gradient at the line.
    pub area_opacity: f32,
    /// Opacity of the area gradient at the baseline.
    pub area_floor_opacity: f32,
    /// Fill opacity of a confidence band ([`Series::confidence_band`](crate::Series::confidence_band)), 0.18 by default.
    pub band_opacity: f32,
    /// Stroke width of error bars in pixels (1.5 by default).
    pub error_bar_width: f32,
    /// Length of an error bar's end caps in pixels (8 by default, at most
    /// 60% of the bar it sits on).
    pub error_bar_cap: f32,
    /// Hit-test search radius in pixels.
    pub hit_radius: f32,
    /// Smallest bubble radius in pixels.
    pub bubble_min_radius: f32,
    /// Largest bubble radius in pixels.
    pub bubble_max_radius: f32,
    /// Fill opacity of bubbles (`0..=1`, 0.7 by default): translucent, so
    /// overlapping bubbles blend and the ones underneath stay visible.
    pub bubble_opacity: f32,
    /// Width of the border drawn around each bubble in its series color at
    /// full opacity, in pixels (1.5 by default; 0 for none). It is centered
    /// on the bubble's edge.
    pub bubble_border_width: f32,
    /// Gap between pie slices in pixels, a straight width that stays
    /// constant from the rim to the center.
    pub slice_gap: f32,
    /// Corner radius of pie slices in pixels.
    pub slice_corner_radius: f32,
    /// Line width of sparklines in pixels.
    pub sparkline_line_width: f32,
    /// Radius of sparkline highlight dots (min, max, last) in pixels.
    pub highlight_radius: f32,
    /// Width of the surface ring around sparkline highlight dots.
    pub highlight_ring: f32,
    /// Color of the minimum highlight dot.
    pub highlight_min: Color,
    /// Color of the maximum highlight dot.
    pub highlight_max: Color,
    /// The tooltip card.
    pub tooltip: TooltipStyle,
    /// Hover emphasis: point growth and halo, bar lightening, slice
    /// pop-out.
    pub hover: HoverStyle,
    /// Color of the 1 px vertical crosshair drawn at the hovered x on
    /// cartesian charts; `None` for none.
    pub crosshair: Option<Color>,
    /// Color of the 2 px ring drawn around the mark set with
    /// [`Chart::focus_mark`](crate::Chart::focus_mark) (keyboard focus);
    /// `None`, the default, for none.
    pub focus: Option<Color>,
    /// Suggested easing for data-update transitions
    /// (`docs/DESIGN_SYSTEM.md`, "Motion"). chart-flat does not apply it by
    /// itself: pass it to [`AnimationState::new`](crate::AnimationState::new).
    pub easing: Easing,
}

impl Default for Theme {
    fn default() -> Self {
        Self::light()
    }
}

impl Theme {
    /// The light theme (`docs/DESIGN_SYSTEM.md`).
    #[must_use]
    pub fn light() -> Self {
        Theme {
            background: hex(0xffffff),
            text: hex(0x191919),
            text_muted: hex(0x666666),
            grid: hex(0xe7e7e7),
            axis: hex(0xc2c2c2),
            palette: LIGHT_PALETTE.iter().map(|&c| hex(c)).collect(),
            point_palette_slots: POINT_PALETTE_SLOTS,
            font_family: "Inter, system-ui, sans-serif".to_owned(),
            title_size: 14.0,
            label_size: 12.0,
            tick_size: 11.0,
            data_label_size: 11.0,
            center_title_size: 24.0,
            padding: 16.0,
            label_gap: 8.0,
            title_row: 22.0,
            legend_row: 20.0,
            grid_width: 1.0,
            line_width: 2.0,
            end_dot_radius: 4.0,
            marker_ring: 2.0,
            bar_radius: 4.0,
            bar_group_gap: 0.2,
            bar_gap: 2.0,
            bar_max_width: 24.0,
            point_radius: 4.0,
            area_opacity: 0.28,
            area_floor_opacity: 0.02,
            band_opacity: 0.18,
            error_bar_width: 1.5,
            error_bar_cap: 8.0,
            hit_radius: 8.0,
            bubble_min_radius: 4.0,
            bubble_max_radius: 28.0,
            bubble_opacity: 0.7,
            bubble_border_width: 1.5,
            slice_gap: 2.0,
            slice_corner_radius: 3.0,
            sparkline_line_width: 1.5,
            highlight_radius: 2.5,
            highlight_ring: 1.0,
            highlight_min: hex(0x666666),
            highlight_max: hex(0x666666),
            tooltip: TooltipStyle::light(),
            hover: HoverStyle::default(),
            crosshair: Some(Color::rgba(25, 25, 25, 56)),
            focus: None,
            easing: Easing::CubicInOut,
        }
    }

    /// The dark theme: the same proportions on the `#191919` surface, with
    /// the palette stepped for the dark ground.
    #[must_use]
    pub fn dark() -> Self {
        Theme {
            background: hex(0x191919),
            text: hex(0xefefef),
            text_muted: hex(0x9c9c9c),
            grid: hex(0x303030),
            axis: hex(0x474747),
            palette: DARK_PALETTE.iter().map(|&c| hex(c)).collect(),
            highlight_min: hex(0x9c9c9c),
            highlight_max: hex(0x9c9c9c),
            tooltip: TooltipStyle::dark(),
            crosshair: Some(Color::rgba(239, 239, 239, 56)),
            ..Self::light()
        }
    }

    /// The color of series `i`: the palette entry, repeated; the light
    /// palette if this one is empty.
    #[must_use]
    pub fn series_color(&self, i: usize) -> Color {
        match self.palette.len() {
            0 => LIGHT_PALETTE
                .get(i % LIGHT_PALETTE.len())
                .map_or(Color::BLACK, |&c| hex(c)),
            n => self.palette.get(i % n).copied().unwrap_or(Color::BLACK),
        }
    }

    /// The color of the `k`-th scatter or bubble series of a chart: palette
    /// slot `k` while `k < point_palette_slots`, the secondary ink after.
    #[must_use]
    pub fn point_series_color(&self, k: usize) -> Color {
        if k < self.point_palette_slots {
            self.series_color(k)
        } else {
            self.text_muted
        }
    }

    /// A copy with every size finite and in range (see the module docs).
    #[must_use]
    pub fn sanitized(&self) -> Theme {
        let d = Theme::light();
        let size = |v: f32, def: f32, max: f32| if v.is_finite() && v >= 0.0 { v.min(max) } else { def };
        let frac = |v: f32, def: f32| {
            if v.is_finite() && (0.0..1.0).contains(&v) {
                v
            } else {
                def
            }
        };
        let unit = |v: f32, def: f32| {
            if v.is_finite() {
                crate::num::clamp_f32(v, 0.0, 1.0)
            } else {
                def
            }
        };
        let min_r = size(self.bubble_min_radius, d.bubble_min_radius, 4096.0);
        Theme {
            title_size: size(self.title_size, d.title_size, 512.0),
            label_size: size(self.label_size, d.label_size, 512.0),
            tick_size: size(self.tick_size, d.tick_size, 512.0),
            data_label_size: size(self.data_label_size, d.data_label_size, 512.0),
            center_title_size: size(self.center_title_size, d.center_title_size, 512.0),
            padding: size(self.padding, d.padding, 4096.0),
            label_gap: size(self.label_gap, d.label_gap, 4096.0),
            title_row: size(self.title_row, d.title_row, 4096.0),
            legend_row: size(self.legend_row, d.legend_row, 4096.0),
            grid_width: size(self.grid_width, d.grid_width, 64.0),
            line_width: size(self.line_width, d.line_width, 64.0),
            end_dot_radius: size(self.end_dot_radius, d.end_dot_radius, 512.0),
            marker_ring: size(self.marker_ring, d.marker_ring, 64.0),
            bar_radius: size(self.bar_radius, d.bar_radius, 4096.0),
            bar_group_gap: frac(self.bar_group_gap, d.bar_group_gap),
            bar_gap: size(self.bar_gap, d.bar_gap, 4096.0),
            bar_max_width: size(self.bar_max_width, d.bar_max_width, 1.0e6),
            point_radius: size(self.point_radius, d.point_radius, 512.0),
            area_opacity: unit(self.area_opacity, d.area_opacity),
            area_floor_opacity: unit(self.area_floor_opacity, d.area_floor_opacity),
            band_opacity: unit(self.band_opacity, d.band_opacity),
            error_bar_width: size(self.error_bar_width, d.error_bar_width, 64.0),
            error_bar_cap: size(self.error_bar_cap, d.error_bar_cap, 512.0),
            hit_radius: size(self.hit_radius, d.hit_radius, 4096.0),
            bubble_min_radius: min_r,
            bubble_max_radius: size(self.bubble_max_radius, d.bubble_max_radius, 4096.0).max(min_r),
            bubble_opacity: unit(self.bubble_opacity, d.bubble_opacity),
            bubble_border_width: size(self.bubble_border_width, d.bubble_border_width, 64.0),
            slice_gap: size(self.slice_gap, d.slice_gap, 4096.0),
            slice_corner_radius: size(self.slice_corner_radius, d.slice_corner_radius, 4096.0),
            sparkline_line_width: size(self.sparkline_line_width, d.sparkline_line_width, 64.0),
            highlight_radius: size(self.highlight_radius, d.highlight_radius, 512.0),
            highlight_ring: size(self.highlight_ring, d.highlight_ring, 64.0),
            tooltip: self.tooltip.sanitized(),
            hover: self.hover.sanitized(),
            ..self.clone()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn palette_is_opaque_and_distinct() {
        let t = Theme::light();
        for i in 0..t.palette.len() {
            assert_eq!(t.series_color(i).a, 255);
            assert_ne!(t.series_color(i), t.series_color(i + 1));
        }
    }

    #[test]
    fn manual_palette_and_point_cap() {
        assert_eq!(Theme::light().series_color(0), Color::rgb(0x25, 0x7d, 0xe0));
        assert_eq!(Theme::dark().series_color(7), hex(0xeb6263));
        let t = Theme::light();
        assert_eq!(t.point_series_color(2), hex(0x00b894));
        assert_eq!(t.point_series_color(3), t.text_muted);
    }

    #[test]
    fn hostile_sizes_are_replaced() {
        let mut t = Theme::dark();
        t.line_width = f32::NAN;
        t.bar_gap = 7.0;
        t.bar_group_gap = 3.0;
        t.palette.clear();
        t.bubble_min_radius = 30.0;
        t.bubble_max_radius = f32::INFINITY;
        let s = t.sanitized();
        assert_eq!((s.bubble_min_radius, s.bubble_max_radius), (30.0, 30.0));
        assert_eq!(s.line_width, 2.0);
        assert_eq!(s.bar_gap, 7.0);
        assert_eq!(s.bar_group_gap, 0.2);
        assert_eq!(s.series_color(3), hex(0xf2a600));
    }

    #[test]
    fn lighten_raises_oklch_lightness() {
        let blue = hex(0x257de0);
        let light = lighten(blue, 0.08);
        let luma = |c: Color| 0.2126 * f32::from(c.r) + 0.7152 * f32::from(c.g) + 0.0722 * f32::from(c.b);
        assert!(luma(light) > luma(blue) + 10.0, "{light:?}");
        // The hue stays blue.
        assert!(light.b > light.r && light.b > light.g);
        assert_eq!(lighten(blue, f32::NAN), blue);
        assert_eq!(lighten(Color::WHITE, 0.5).r, 255);
        assert_eq!(lighten(blue.with_opacity(0.5), 0.1).a, blue.with_opacity(0.5).a);
    }
}
