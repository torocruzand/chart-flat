//! Visual defaults: palettes, typography, spacing and mark proportions.
//!
//! The values here implement `docs/DESIGN_SYSTEM.md`; change both
//! together. Invariants:
//!
//! * **Perceptual palettes.** Series colors are generated with
//!   [`Color::oklch`] at one lightness and chroma per theme, with hues
//!   spaced for distinctness, so no series looks heavier than another.
//! * **Every value is finite and positive where a size is expected.**
//!   Setters accept any `f32`; [`Theme::sanitized`] (called by the layout)
//!   replaces non-finite or negative sizes with the light theme's value, so
//!   a hostile theme cannot reach the layout or the rasterizer.
//! * **Themes are data.** A [`Theme`] holds no host resources; cloning it
//!   is cheap apart from the palette and font family strings.

use svg_flat::Color;

use crate::anim::Easing;

/// Hues (degrees) of the default categorical palette, ordered so adjacent
/// series differ strongly.
pub const PALETTE_HUES: [f32; 8] = [255.0, 45.0, 150.0, 330.0, 85.0, 200.0, 290.0, 20.0];

/// Visual theme of a chart.
#[derive(Clone, Debug, PartialEq)]
pub struct Theme {
    /// Canvas background (transparent leaves the host's background).
    pub background: Color,
    /// Primary text (titles, legend).
    pub text: Color,
    /// Secondary text (tick labels, axis titles).
    pub text_muted: Color,
    /// Gridlines.
    pub grid: Color,
    /// Axis baselines.
    pub axis: Color,
    /// Categorical series colors, used in order and repeated.
    pub palette: Vec<Color>,
    /// CSS `font-family` passed to the host's `GlyphOutliner`.
    pub font_family: String,
    /// Title font size in pixels.
    pub title_size: f32,
    /// Axis title and legend font size in pixels.
    pub label_size: f32,
    /// Tick label font size in pixels.
    pub tick_size: f32,
    /// Outer padding in pixels.
    pub padding: f32,
    /// Gap between a tick label and the plot, in pixels.
    pub label_gap: f32,
    /// Gridline width in pixels.
    pub grid_width: f32,
    /// Series line width in pixels.
    pub line_width: f32,
    /// Corner radius of the bar end away from the baseline, in pixels.
    pub bar_radius: f32,
    /// Fraction of a category band left empty between groups (0..1).
    pub bar_group_gap: f32,
    /// Fraction of a bar slot left empty between bars of a group (0..1).
    pub bar_gap: f32,
    /// Scatter point radius in pixels.
    pub point_radius: f32,
    /// Opacity of the area gradient at the line (fades to 0 at the baseline).
    pub area_opacity: f32,
    /// Hit-test search radius in pixels.
    pub hit_radius: f32,
    /// Radius of the smallest bubble in pixels.
    pub bubble_min_radius: f32,
    /// Radius of the largest bubble in pixels.
    pub bubble_max_radius: f32,
    /// Fill opacity of bubbles (their outline is opaque).
    pub bubble_opacity: f32,
    /// Default gap between pie slices, in degrees at the outer radius.
    pub slice_pad_angle: f32,
    /// Default corner radius of pie slices in pixels.
    pub slice_corner_radius: f32,
    /// Line width of sparklines in pixels.
    pub sparkline_line_width: f32,
    /// Radius of highlight dots (min, max, last point) in pixels.
    pub highlight_radius: f32,
    /// Color of the minimum highlight dot.
    pub highlight_min: Color,
    /// Color of the maximum highlight dot.
    pub highlight_max: Color,
    /// Default easing for state transitions.
    pub easing: Easing,
}

impl Default for Theme {
    fn default() -> Self {
        Self::light()
    }
}

impl Theme {
    /// The light theme.
    #[must_use]
    pub fn light() -> Self {
        Theme {
            background: Color::rgb(255, 255, 255),
            text: Color::oklch(0.25, 0.01, 260.0, 1.0),
            text_muted: Color::oklch(0.50, 0.01, 260.0, 1.0),
            grid: Color::oklch(0.92, 0.005, 260.0, 1.0),
            axis: Color::oklch(0.75, 0.01, 260.0, 1.0),
            palette: palette(0.62, 0.15),
            font_family: "Inter, system-ui, sans-serif".to_owned(),
            title_size: 16.0,
            label_size: 12.0,
            tick_size: 11.0,
            padding: 16.0,
            label_gap: 6.0,
            grid_width: 1.0,
            line_width: 2.0,
            bar_radius: 3.0,
            bar_group_gap: 0.2,
            bar_gap: 0.1,
            point_radius: 3.5,
            area_opacity: 0.28,
            hit_radius: 8.0,
            bubble_min_radius: 3.0,
            bubble_max_radius: 24.0,
            bubble_opacity: 0.6,
            slice_pad_angle: 1.0,
            slice_corner_radius: 3.0,
            sparkline_line_width: 1.5,
            highlight_radius: 2.5,
            highlight_min: Color::oklch(0.60, 0.19, 25.0, 1.0),
            highlight_max: Color::oklch(0.62, 0.15, 150.0, 1.0),
            easing: Easing::CubicInOut,
        }
    }

    /// The dark theme: same proportions, lighter series colors on a dark
    /// background.
    #[must_use]
    pub fn dark() -> Self {
        Theme {
            background: Color::oklch(0.18, 0.01, 260.0, 1.0),
            text: Color::oklch(0.93, 0.01, 260.0, 1.0),
            text_muted: Color::oklch(0.70, 0.01, 260.0, 1.0),
            grid: Color::oklch(0.27, 0.01, 260.0, 1.0),
            axis: Color::oklch(0.42, 0.01, 260.0, 1.0),
            palette: palette(0.72, 0.14),
            area_opacity: 0.35,
            bubble_opacity: 0.55,
            highlight_min: Color::oklch(0.72, 0.17, 25.0, 1.0),
            highlight_max: Color::oklch(0.76, 0.15, 150.0, 1.0),
            ..Self::light()
        }
    }

    /// The color of series `i`: the palette entry, repeated; the light
    /// theme's palette if this one is empty.
    #[must_use]
    pub fn series_color(&self, i: usize) -> Color {
        match self.palette.len() {
            0 => palette_color(i, 0.62, 0.15),
            n => self.palette.get(i % n).copied().unwrap_or(Color::BLACK),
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
            padding: size(self.padding, d.padding, 4096.0),
            label_gap: size(self.label_gap, d.label_gap, 4096.0),
            grid_width: size(self.grid_width, d.grid_width, 64.0),
            line_width: size(self.line_width, d.line_width, 64.0),
            bar_radius: size(self.bar_radius, d.bar_radius, 4096.0),
            bar_group_gap: frac(self.bar_group_gap, d.bar_group_gap),
            bar_gap: frac(self.bar_gap, d.bar_gap),
            point_radius: size(self.point_radius, d.point_radius, 512.0),
            area_opacity: unit(self.area_opacity, d.area_opacity),
            hit_radius: size(self.hit_radius, d.hit_radius, 4096.0),
            bubble_min_radius: min_r,
            bubble_max_radius: size(self.bubble_max_radius, d.bubble_max_radius, 4096.0).max(min_r),
            bubble_opacity: unit(self.bubble_opacity, d.bubble_opacity),
            slice_pad_angle: size(self.slice_pad_angle, d.slice_pad_angle, 30.0),
            slice_corner_radius: size(self.slice_corner_radius, d.slice_corner_radius, 4096.0),
            sparkline_line_width: size(self.sparkline_line_width, d.sparkline_line_width, 64.0),
            highlight_radius: size(self.highlight_radius, d.highlight_radius, 512.0),
            ..self.clone()
        }
    }
}

/// The default palette at lightness `l` and chroma `c`.
fn palette(l: f32, c: f32) -> Vec<Color> {
    (0..PALETTE_HUES.len()).map(|i| palette_color(i, l, c)).collect()
}

/// Entry `i` of the default palette.
fn palette_color(i: usize, l: f32, c: f32) -> Color {
    let h = PALETTE_HUES.get(i % PALETTE_HUES.len()).copied().unwrap_or(0.0);
    Color::oklch(l, c, h, 1.0)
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
    fn hostile_sizes_are_replaced() {
        let mut t = Theme::dark();
        t.line_width = f32::NAN;
        t.bar_gap = 7.0;
        t.palette.clear();
        t.bubble_min_radius = 30.0;
        t.bubble_max_radius = f32::INFINITY;
        let s = t.sanitized();
        assert_eq!((s.bubble_min_radius, s.bubble_max_radius), (30.0, 30.0));
        assert_eq!(s.line_width, 2.0);
        assert_eq!(s.bar_gap, 0.1);
        assert_eq!(s.series_color(3).a, 255);
    }
}
