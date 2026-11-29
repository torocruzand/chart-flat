//! The playground's state machine, shared by every backend: which example
//! and variant are shown, the theme, the search filter, hidden series, the
//! pointer, and the running animation; and the chart frame, rendered into
//! a reused scene, rasterizer and pixmap.
//!
//! Backends only forward events (pointer moves and clicks in chart
//! pixels, resizes with the HiDPI scale, selections) and present
//! [`App::frame`].

use std::sync::Arc;
use std::time::Duration;

use chart_flat::svg_flat::{Pixmap, RasterOptions, Rasterizer, VectorScene};
use chart_flat::{AnimationState, Chart, ChartState, Easing, HitTarget, SharedOutliner, Theme};

use crate::catalog::{Entry, Example, Section, catalog};
use crate::vector_font::VectorFont;

/// Duration of an entry animation.
const ENTRY: f32 = 0.7;
/// Duration of a legend toggle.
const TOGGLE: f32 = 0.45;
/// Duration of a hover change.
const HOVER: f32 = 0.15;

/// The playground state.
pub struct App {
    /// Every example.
    pub examples: Vec<Example>,
    /// The selected example.
    pub example: usize,
    /// The selected variant of it.
    pub variant: usize,
    /// Dark theme.
    pub dark: bool,
    /// The search filter, as typed.
    pub search: String,
    font: SharedOutliner,
    /// Chart viewport size in physical pixels, and the HiDPI scale.
    size: (u32, u32),
    scale: f32,
    hidden: Vec<usize>,
    hidden_slices: Vec<usize>,
    pointer: Option<(f32, f32)>,
    chart: Option<Chart>,
    anim: Option<AnimationState>,
    scene: VectorScene,
    raster: Rasterizer,
    frame: Pixmap,
    dirty: bool,
}

impl Default for App {
    fn default() -> Self {
        Self::new()
    }
}

impl App {
    /// The playground on its first example.
    pub fn new() -> Self {
        let mut app = App {
            examples: catalog(),
            example: 0,
            variant: 0,
            dark: false,
            search: String::new(),
            font: Arc::new(VectorFont::new()),
            size: (720, 360),
            scale: 1.0,
            hidden: Vec::new(),
            hidden_slices: Vec::new(),
            pointer: None,
            chart: None,
            anim: None,
            scene: VectorScene::default(),
            raster: Rasterizer::new(),
            frame: Pixmap::empty(),
            dirty: true,
        };
        app.restart();
        app
    }

    /// The shared vector font (also used by the CPU backend's chrome).
    #[cfg(feature = "backend-cpu")]
    pub fn font(&self) -> SharedOutliner {
        self.font.clone()
    }

    /// The selected example.
    pub fn current(&self) -> &Example {
        // `example` is always a valid index (see `select`).
        &self.examples[self.example.min(self.examples.len() - 1)]
    }

    /// Indices of the examples in `section` matching the search filter.
    pub fn visible(&self, section: Section) -> Vec<usize> {
        let q = self.search.trim().to_lowercase();
        (0..self.examples.len())
            .filter(|&i| self.examples[i].section == section && self.examples[i].matches(&q))
            .collect()
    }

    /// The breadcrumb: section, example, variant.
    pub fn breadcrumb(&self) -> [&str; 3] {
        let e = self.current();
        let section = match e.section {
            Section::Charts => "Charts",
            Section::Features => "Features",
        };
        [section, e.nav, e.variants.get(self.variant).map_or("", |v| v.name)]
    }

    /// The code snippet of the selected variant.
    pub fn code(&self) -> &str {
        self.current().variants.get(self.variant).map_or("", |v| v.code)
    }

    /// Selects example `i` (its first variant) and plays its entry.
    pub fn select(&mut self, i: usize) {
        if i < self.examples.len() {
            self.example = i;
            self.variant = 0;
            self.reset_view();
        }
    }

    /// Selects variant `v` of the current example and plays its entry.
    pub fn select_variant(&mut self, v: usize) {
        if v < self.current().variants.len() {
            self.variant = v;
            self.reset_view();
        }
    }

    /// Sets the search filter; selects the first match when the current
    /// example no longer matches.
    pub fn set_search(&mut self, text: &str) {
        self.search = text.to_owned();
        let q = self.search.trim().to_lowercase();
        if !self.current().matches(&q)
            && let Some(first) = (0..self.examples.len()).find(|&i| self.examples[i].matches(&q))
        {
            self.select(first);
        }
        self.dirty = true;
    }

    /// Switches between the light and dark theme (the animation goes on).
    pub fn toggle_theme(&mut self) {
        self.dark = !self.dark;
        self.chart = Some(self.build());
        self.dirty = true;
    }

    /// Resizes the chart viewport to `w × h` physical pixels at HiDPI
    /// `scale` (the animation goes on).
    pub fn resize(&mut self, w: u32, h: u32, scale: f32) {
        let (w, h) = (w.max(1), h.max(1));
        let scale = if scale.is_finite() && scale > 0.0 { scale } else { 1.0 };
        if (w, h) != self.size || scale != self.scale {
            self.size = (w, h);
            self.scale = scale;
            self.chart = Some(self.build());
            // A state carries the old size's plot rectangle and domains: a
            // running animation restarts, a finished one is dropped.
            if self.animating() {
                self.restart();
            } else {
                self.anim = None;
            }
            self.dirty = true;
        }
    }

    /// Replays the selected variant's entry animation.
    pub fn replay(&mut self) {
        self.restart();
    }

    /// The pointer moved to `(x, y)` in chart pixels, or left the chart.
    /// Hover emphasis and the tooltip follow, animated.
    pub fn pointer(&mut self, at: Option<(f32, f32)>) {
        if at == self.pointer {
            return;
        }
        self.pointer = at;
        let Some(chart) = self.chart.take() else { return };
        let chart = chart.pointer_at(at);
        if let Ok(target) = chart.state() {
            let hovered_before = self.anim.as_ref().map(|a| a.target().hover.clone());
            if hovered_before.as_ref() != Some(&target.hover) {
                self.animate_to(target, HOVER, Easing::CubicOut);
            }
        }
        self.chart = Some(chart);
        self.dirty = true;
    }

    /// A click at `(x, y)` in chart pixels: a legend entry toggles its
    /// series (or slice), animated. Returns whether anything changed.
    pub fn click(&mut self, x: f32, y: f32) -> bool {
        let Some(chart) = self.chart.as_ref() else { return false };
        let Some(target @ HitTarget::LegendItem { .. }) = chart.hit_target(x, y) else {
            return false;
        };
        let next = chart.toggled(&target);
        self.hidden = next.hidden_series_list().to_vec();
        self.hidden_slices = next.hidden_slices_list().to_vec();
        let old = self.chart.take();
        let new = self.build();
        if let (Some(old), Ok(to)) = (old.as_ref(), new.state()) {
            let start = new.transition_from(old).unwrap_or_else(|_| to.clone());
            self.anim = Some(AnimationState::new(start, to, TOGGLE, Easing::CubicInOut));
        }
        self.chart = Some(new);
        self.dirty = true;
        true
    }

    /// Advances the animation by `dt`; returns whether a new frame is due.
    pub fn tick(&mut self, dt: Duration) -> bool {
        if let Some(anim) = self.anim.as_mut()
            && !anim.is_finished()
        {
            anim.advance(dt.as_secs_f32());
            self.dirty = true;
        }
        self.dirty
    }

    /// `true` while an animation is running.
    pub fn animating(&self) -> bool {
        self.anim.as_ref().is_some_and(|a| !a.is_finished())
    }

    /// The chart frame, rendered if anything changed since the last call.
    pub fn frame(&mut self) -> &Pixmap {
        if self.dirty {
            self.dirty = false;
            if let Some(chart) = self.chart.as_ref() {
                let state = self
                    .anim
                    .as_ref()
                    .filter(|a| !a.is_finished())
                    .map(|a| a.state().clone())
                    .or_else(|| chart.state().ok())
                    .unwrap_or_default();
                if chart.render_state_into(&state, &mut self.scene).is_ok() {
                    let opts = RasterOptions::default().limits(self.scene.limits());
                    if self.raster.render_into(&self.scene, &mut self.frame, &opts).is_err() {
                        self.frame = Pixmap::empty();
                    }
                }
            }
        }
        &self.frame
    }

    /// Resets hidden series to the variant's own, rebuilds and plays the
    /// entry.
    fn reset_view(&mut self) {
        self.hidden = self.base().hidden_series_list().to_vec();
        self.hidden_slices = self.base().hidden_slices_list().to_vec();
        self.restart();
    }

    /// The selected variant's chart as the catalog builds it.
    fn base(&self) -> Chart {
        self.current()
            .variants
            .get(self.variant)
            .map_or_else(|| Chart::new(1, 1), |v| (v.build)())
    }

    /// Rebuilds the chart and starts its entry animation.
    fn restart(&mut self) {
        let chart = self.build();
        let entry = self.current().variants.get(self.variant).map(|v| v.entry);
        let to = chart.state().unwrap_or_default();
        let (from, easing) = match entry {
            Some(Entry::Rise(e)) => (chart.entry_state().unwrap_or_else(|_| to.clone()), e),
            Some(Entry::Reveal(e)) => (
                chart
                    .entry_state()
                    .map(|s| s.with_reveal(0.0))
                    .unwrap_or_else(|_| to.clone()),
                e,
            ),
            Some(Entry::Morph(before, e)) => {
                let before = self.decorate(before());
                (chart.transition_from(&before).unwrap_or_else(|_| to.clone()), e)
            }
            None => (to.clone(), Easing::Linear),
        };
        self.anim = Some(AnimationState::new(from, to, ENTRY, easing));
        self.chart = Some(chart);
        self.dirty = true;
    }

    /// Animates from the current frame to `target`: retargets a running
    /// animation, or starts a short one.
    fn animate_to(&mut self, target: ChartState, duration: f32, easing: Easing) {
        match self.anim.as_mut() {
            Some(a) if !a.is_finished() => a.retarget(target),
            _ => {
                let from = self
                    .anim
                    .as_ref()
                    .map(|a| a.state().clone())
                    .unwrap_or_else(|| target.clone());
                self.anim = Some(AnimationState::new(from, target, duration, easing));
            }
        }
    }

    /// The selected variant's chart at the viewport size, theme and font,
    /// with the hidden series and the pointer.
    fn build(&self) -> Chart {
        self.decorate(self.base())
            .hidden_series(&self.hidden)
            .hidden_slices(&self.hidden_slices)
            .pointer_at(self.pointer)
    }

    /// `chart` at the viewport size with the scaled theme and the font.
    fn decorate(&self, chart: Chart) -> Chart {
        let theme = if self.dark { Theme::dark() } else { Theme::light() };
        chart
            .size(self.size.0, self.size.1)
            .theme(scaled(theme, self.scale))
            .glyph_outliner(self.font.clone())
    }
}

/// `theme` with every size multiplied by the HiDPI `s`.
pub fn scaled(mut t: Theme, s: f32) -> Theme {
    if (s - 1.0).abs() < f32::EPSILON {
        return t;
    }
    for v in [
        &mut t.title_size,
        &mut t.label_size,
        &mut t.tick_size,
        &mut t.data_label_size,
        &mut t.center_title_size,
        &mut t.padding,
        &mut t.label_gap,
        &mut t.title_row,
        &mut t.legend_row,
        &mut t.grid_width,
        &mut t.line_width,
        &mut t.end_dot_radius,
        &mut t.marker_ring,
        &mut t.bar_radius,
        &mut t.bar_gap,
        &mut t.bar_max_width,
        &mut t.point_radius,
        &mut t.hit_radius,
        &mut t.bubble_min_radius,
        &mut t.bubble_max_radius,
        &mut t.bubble_border_width,
        &mut t.slice_gap,
        &mut t.slice_corner_radius,
        &mut t.sparkline_line_width,
        &mut t.highlight_radius,
        &mut t.highlight_ring,
        &mut t.tooltip.border_width,
        &mut t.tooltip.corner_radius,
        &mut t.tooltip.padding_x,
        &mut t.tooltip.padding_y,
        &mut t.tooltip.title_size,
        &mut t.tooltip.body_size,
        &mut t.tooltip.line_gap,
        &mut t.tooltip.swatch,
        &mut t.tooltip.offset,
        &mut t.hover.point_grow,
        &mut t.hover.halo,
        &mut t.hover.slice_offset,
        &mut t.hover.crosshair_width,
    ] {
        *v *= s;
    }
    t
}
