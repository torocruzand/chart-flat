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
    /// Width of the surface-colored ring around markers, end dots and
    /// bubbles, in pixels.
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
    /// Hit-test search radius in pixels.
    pub hit_radius: f32,
    /// Smallest bubble radius in pixels.
    pub bubble_min_radius: f32,
    /// Largest bubble radius in pixels.
    pub bubble_max_radius: f32,
    /// Fill opacity of bubbles.
    pub bubble_opacity: f32,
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
            hit_radius: 8.0,
            bubble_min_radius: 4.0,
            bubble_max_radius: 28.0,
            bubble_opacity: 0.78,
            slice_gap: 2.0,
            slice_corner_radius: 3.0,
            sparkline_line_width: 1.5,
            highlight_radius: 2.5,
            highlight_ring: 1.0,
            highlight_min: hex(0x666666),
            highlight_max: hex(0x666666),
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
            hit_radius: size(self.hit_radius, d.hit_radius, 4096.0),
            bubble_min_radius: min_r,
            bubble_max_radius: size(self.bubble_max_radius, d.bubble_max_radius, 4096.0).max(min_r),
            bubble_opacity: unit(self.bubble_opacity, d.bubble_opacity),
            slice_gap: size(self.slice_gap, d.slice_gap, 4096.0),
            slice_corner_radius: size(self.slice_corner_radius, d.slice_corner_radius, 4096.0),
            sparkline_line_width: size(self.sparkline_line_width, d.sparkline_line_width, 64.0),
            highlight_radius: size(self.highlight_radius, d.highlight_radius, 512.0),
            highlight_ring: size(self.highlight_ring, d.highlight_ring, 64.0),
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
}
