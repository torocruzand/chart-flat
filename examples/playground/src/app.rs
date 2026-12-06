//! The playground's state machine, shared by every backend: which example
//! and variant are shown, the theme, the search filter, hidden series, the
//! pointer, and the running animation; and the chart frame, rendered into
//! a reused scene, rasterizer and pixmap. Hover-only frames reuse the
//! rasterized base (`Chart::render_base_into`) and draw just the hover
//! overlay (`Chart::render_overlay_into`) over it.
//!
//! Backends only forward events (pointer moves and clicks in chart
//! pixels, resizes with the HiDPI scale, selections) and present
//! [`App::frame`].

use std::sync::Arc;
use std::time::Duration;

use chart_flat::svg_flat::{Pixmap, RasterOptions, Rasterizer, VectorScene};
use chart_flat::{
    AnimationState, BarLabelMode, Chart, ChartState, Easing, HitTarget, SharedOutliner, Theme, TooltipMode,
};

use crate::catalog::{Entry, Example, Section, catalog};
use crate::vector_font::VectorFont;

/// Duration of an entry animation.
const ENTRY: f32 = 0.7;
/// Duration of a legend toggle.
const TOGGLE: f32 = 0.45;
/// Duration of a hover change.
const HOVER: f32 = 0.15;

/// Duration of a live tweak's transition.
const TWEAK: f32 = 0.4;

/// Data multipliers the sandbox cycles through.
const SCALES: [f64; 4] = [1.0, 1.5, 2.0, 0.5];

/// Live tweaks applied on top of the selected variant (the sandbox).
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Tweaks {
    /// Whether the sandbox controls are shown and applied.
    pub on: bool,
    /// Bar label mode (`None` keeps the variant's).
    pub bar_labels: Option<BarLabelMode>,
    /// Tooltip mode (`None` keeps the variant's).
    pub tooltip: Option<TooltipMode>,
    /// Force zero into the y domain.
    pub begin_at_zero: bool,
    /// Reverse the y axis.
    pub reverse: bool,
    /// Dash the y gridlines.
    pub grid_dash: bool,
    /// Lay bar charts out horizontally.
    pub horizontal: bool,
    /// Index into [`SCALES`].
    pub scale: usize,
    /// Shuffle seed (0 keeps the data).
    pub seed: u64,
}

/// A sandbox control, shown by every backend as a pill.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tweak {
    /// Show or hide the sandbox.
    Toggle,
    /// Cycle the bar label mode.
    BarLabels,
    /// Cycle the tooltip mode.
    Tooltip,
    /// Toggle begin at zero.
    Zero,
    /// Toggle the reversed y axis.
    Reverse,
    /// Toggle dashed gridlines.
    Dash,
    /// Toggle horizontal bars.
    Horizontal,
    /// Cycle the data multiplier.
    Scale,
    /// Shuffle the data.
    Shuffle,
    /// Back to the variant as written.
    Reset,
}

impl Tweaks {
    /// `true` when any tweak changes the chart.
    fn active(&self) -> bool {
        self.on
            && (self.bar_labels.is_some()
                || self.tooltip.is_some()
                || self.begin_at_zero
                || self.reverse
                || self.grid_dash
                || self.horizontal
                || self.scale != 0
                || self.seed != 0)
    }

    /// `chart` with the tweaks applied.
    fn apply(&self, chart: Chart) -> Chart {
        if !self.on {
            return chart;
        }
        let mut chart = chart;
        if self.horizontal {
            chart = chart.horizontal(true);
        }
        if let Some(m) = self.bar_labels {
            chart = chart.bar_label_mode(m);
        }
        if let Some(m) = self.tooltip {
            chart = chart.tooltip_mode(m);
        }
        if self.begin_at_zero || self.reverse || self.grid_dash {
            let mut axis = chart.y_axis_settings().clone();
            if self.begin_at_zero {
                axis = axis.begin_at_zero(true);
            }
            if self.reverse {
                axis = axis.reverse(true);
            }
            if self.grid_dash {
                axis = axis.grid_dash(&[4.0, 4.0]);
            }
            chart = chart.y_axis(axis);
        }
        let factor = SCALES.get(self.scale).copied().unwrap_or(1.0);
        if factor != 1.0 || self.seed != 0 {
            let seed = self.seed;
            chart = chart.map_series(|i, s| {
                let mut x = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15).wrapping_add(i as u64 + 1) | 1;
                let ys: Vec<f64> = s
                    .ys()
                    .iter()
                    .map(|v| {
                        x ^= x << 13;
                        x ^= x >> 7;
                        x ^= x << 17;
                        // ±35% per value when shuffled.
                        let jitter = if seed == 0 {
                            1.0
                        } else {
                            0.65 + (x % 1000) as f64 / 1000.0 * 0.7
                        };
                        v * factor * jitter
                    })
                    .collect();
                s.with_values(ys)
            });
        }
        chart
    }

    /// The tweaks as builder calls, for the live code panel.
    fn code(&self) -> String {
        let mut out = String::from("\n\n// Live tweaks\nlet chart = chart");
        if self.horizontal {
            out += "\n    .horizontal(true)";
        }
        if let Some(m) = self.bar_labels {
            out += &format!("\n    .bar_label_mode(BarLabelMode::{m:?})");
        }
        if let Some(m) = self.tooltip {
            out += &format!("\n    .tooltip_mode(TooltipMode::{m:?})");
        }
        let mut axis = Vec::new();
        if self.begin_at_zero {
            axis.push(".begin_at_zero(true)");
        }
        if self.reverse {
            axis.push(".reverse(true)");
        }
        if self.grid_dash {
            axis.push(".grid_dash(&[4.0, 4.0])");
        }
        if !axis.is_empty() {
            out += &format!("\n    .y_axis(y_axis{})", axis.concat());
        }
        let factor = SCALES.get(self.scale).copied().unwrap_or(1.0);
        if factor != 1.0 || self.seed != 0 {
            out += &format!("\n    .map_series(|_, s| s.with_values(scaled(s.ys(), {factor})))");
        }
        out + ";"
    }
}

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
    /// The keyboard-focused mark (arrow keys step through
    /// `Chart::mark_order`).
    focus: Option<(usize, usize)>,
    /// The sandbox's live tweaks.
    pub tweaks: Tweaks,
    chart: Option<Chart>,
    anim: Option<AnimationState>,
    scene: VectorScene,
    raster: Rasterizer,
    frame: Pixmap,
    /// The scene of the cached base, and the base rasterized.
    base_scene: VectorScene,
    base: Pixmap,
    /// The hover overlay, rasterized.
    overlay: Pixmap,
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
            focus: None,
            // `PLAYGROUND_SANDBOX=1` opens with the sandbox on (for
            // screenshots).
            tweaks: Tweaks {
                on: std::env::var_os("PLAYGROUND_SANDBOX").is_some_and(|v| v == "1"),
                ..Tweaks::default()
            },
            chart: None,
            anim: None,
            scene: VectorScene::default(),
            raster: Rasterizer::new(),
            frame: Pixmap::empty(),
            base_scene: VectorScene::default(),
            base: Pixmap::empty(),
            overlay: Pixmap::empty(),
            dirty: true,
        };
        app.restart();
        // `PLAYGROUND_EXAMPLE=<example>[:<variant>]` (sidebar and pill
        // indices) opens another example, for screenshots.
        if let Ok(v) = std::env::var("PLAYGROUND_EXAMPLE") {
            let mut parts = v.split(':').map(|p| p.trim().parse::<usize>().ok());
            if let Some(Some(e)) = parts.next() {
                app.select(e);
            }
            if let Some(Some(k)) = parts.next() {
                app.select_variant(k);
            }
        }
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

    /// The code snippet of the selected variant, with the live tweaks.
    pub fn code(&self) -> String {
        let base = self.current().variants.get(self.variant).map_or("", |v| v.code);
        if self.tweaks.active() {
            format!("{base}{}", self.tweaks.code())
        } else {
            base.to_owned()
        }
    }

    /// The sandbox controls: each with its label and whether it is on.
    /// Only the toggle while the sandbox is closed.
    pub fn tweak_controls(&self) -> Vec<(Tweak, String, bool)> {
        let t = &self.tweaks;
        let mut out = vec![(Tweak::Toggle, "Live tweak".to_owned(), t.on)];
        if !t.on {
            return out;
        }
        let bar = match t.bar_labels {
            None => "variant",
            Some(BarLabelMode::PeakOnly) => "peak",
            Some(BarLabelMode::All) => "all",
            Some(_) => "none",
        };
        let tip = match t.tooltip {
            None => "variant",
            Some(TooltipMode::Index) => "index",
            Some(TooltipMode::Nearest) => "nearest",
            Some(_) => "auto",
        };
        let factor = SCALES.get(t.scale).copied().unwrap_or(1.0);
        out.extend([
            (Tweak::BarLabels, format!("Bar labels: {bar}"), t.bar_labels.is_some()),
            (Tweak::Tooltip, format!("Tooltip: {tip}"), t.tooltip.is_some()),
            (Tweak::Zero, "Begin at zero".to_owned(), t.begin_at_zero),
            (Tweak::Reverse, "Reverse y".to_owned(), t.reverse),
            (Tweak::Dash, "Dashed grid".to_owned(), t.grid_dash),
            (Tweak::Horizontal, "Horizontal bars".to_owned(), t.horizontal),
            (Tweak::Scale, format!("Data x{factor}"), t.scale != 0),
            (Tweak::Shuffle, "Shuffle data".to_owned(), t.seed != 0),
            (Tweak::Reset, "Reset".to_owned(), false),
        ]);
        out
    }

    /// Applies a sandbox control; the chart morphs to the result.
    pub fn tweak(&mut self, control: Tweak) {
        let t = &mut self.tweaks;
        match control {
            Tweak::Toggle => t.on = !t.on,
            Tweak::BarLabels => {
                t.bar_labels = match t.bar_labels {
                    None => Some(BarLabelMode::All),
                    Some(BarLabelMode::All) => Some(BarLabelMode::None),
                    Some(BarLabelMode::None) => Some(BarLabelMode::PeakOnly),
                    Some(_) => None,
                }
            }
            Tweak::Tooltip => {
                t.tooltip = match t.tooltip {
                    None => Some(TooltipMode::Index),
                    Some(TooltipMode::Index) => Some(TooltipMode::Nearest),
                    Some(_) => None,
                }
            }
            Tweak::Zero => t.begin_at_zero = !t.begin_at_zero,
            Tweak::Reverse => t.reverse = !t.reverse,
            Tweak::Dash => t.grid_dash = !t.grid_dash,
            Tweak::Horizontal => t.horizontal = !t.horizontal,
            Tweak::Scale => t.scale = (t.scale + 1) % SCALES.len(),
            Tweak::Shuffle => t.seed = t.seed.wrapping_add(1),
            Tweak::Reset => {
                *t = Tweaks {
                    on: true,
                    ..Tweaks::default()
                }
            }
        }
        let old = self.chart.take();
        let new = self.build();
        if let (Some(old), Ok(to)) = (old.as_ref(), new.state()) {
            let start = new.transition_from(old).unwrap_or_else(|_| to.clone());
            self.anim = Some(AnimationState::new(start, to, TWEAK, Easing::CubicInOut));
        }
        self.chart = Some(new);
        self.dirty = true;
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

    /// Moves keyboard focus `step` marks along the chart's reading order
    /// (`Chart::mark_order`, wrapping around), or clears it for 0. The
    /// focused mark is emphasized with its tooltip, like a hovered one,
    /// and ringed in the theme's focus color.
    pub fn focus_step(&mut self, step: i32) {
        let Some(chart) = self.chart.take() else { return };
        let order = chart.mark_order().unwrap_or_default();
        let at = self.focus.and_then(|m| order.iter().position(|&o| o == m));
        self.focus = match (step, order.len(), at) {
            (0, ..) | (_, 0, _) => None,
            (s, n, Some(i)) => order
                .get((i as i64 + i64::from(s)).rem_euclid(n as i64) as usize)
                .copied(),
            (s, n, None) => order.get(if s > 0 { 0 } else { n - 1 }).copied(),
        };
        let chart = chart.focus_mark(self.focus);
        if let Ok(target) = chart.state() {
            self.animate_to(target, HOVER, Easing::CubicOut);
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
            if let Some(chart) = self.chart.take() {
                let state = self
                    .anim
                    .as_ref()
                    .filter(|a| !a.is_finished())
                    .map(|a| a.state().clone())
                    .or_else(|| chart.state().ok())
                    .unwrap_or_default();
                // The overlay composites exactly over an opaque surface.
                let split = chart
                    .layout()
                    .is_ok_and(|l| l.theme.background.a == 255 && !l.sparkline);
                if !(split && self.render_split(&chart, &state)) {
                    self.render_whole(&chart, &state);
                }
                self.chart = Some(chart);
            }
        }
        &self.frame
    }

    /// Renders the whole frame.
    fn render_whole(&mut self, chart: &Chart, state: &ChartState) {
        if chart.render_state_into(state, &mut self.scene).is_ok() {
            let opts = RasterOptions::default().limits(self.scene.limits());
            if self.raster.render_into(&self.scene, &mut self.frame, &opts).is_err() {
                self.frame = Pixmap::empty();
            }
        }
    }

    /// Renders the frame as the base (rasterized again only when its scene
    /// changed) with the hover overlay over it; `false` on any error.
    fn render_split(&mut self, chart: &Chart, state: &ChartState) -> bool {
        if chart.render_base_into(state, &mut self.scene).is_err() {
            return false;
        }
        let opts = RasterOptions::default().limits(self.scene.limits());
        let same = (self.scene.width, self.scene.height) == (self.base_scene.width, self.base_scene.height)
            && self.scene.commands() == self.base_scene.commands()
            && self.base.width() == self.scene.width;
        if !same {
            std::mem::swap(&mut self.scene, &mut self.base_scene);
            if self
                .raster
                .render_into(&self.base_scene, &mut self.base, &opts)
                .is_err()
            {
                self.base_scene.clear();
                return false;
            }
        }
        let Ok(bounds) = chart.overlay_bounds(state) else {
            return false;
        };
        if bounds.is_some()
            && (chart.render_overlay_into(state, &mut self.scene).is_err()
                || self.raster.render_into(&self.scene, &mut self.overlay, &opts).is_err())
        {
            return false;
        }
        // The frame's buffer is reused: the base, then the overlay over it.
        let mut data = std::mem::replace(&mut self.frame, Pixmap::empty()).into_data();
        data.clear();
        data.extend_from_slice(self.base.data());
        if let Some(b) = bounds {
            let rect = (b.x0 as u32, b.y0 as u32, b.x1 as u32, b.y1 as u32);
            over_opaque(&mut data, self.base.width(), &self.overlay, rect);
        }
        self.frame = Pixmap::from_rgba(self.base.width(), self.base.height(), data).unwrap_or_else(Pixmap::empty);
        true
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
        self.focus = None;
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
        self.decorate(self.tweaks.apply(self.base()))
            .hidden_series(&self.hidden)
            .hidden_slices(&self.hidden_slices)
            .pointer_at(self.pointer)
            .focus_mark(self.focus)
    }

    /// `chart` at the viewport size with the scaled theme and the font.
    fn decorate(&self, chart: Chart) -> Chart {
        let mut theme = if self.dark { Theme::dark() } else { Theme::light() };
        theme.focus = Some(theme.text);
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
        &mut t.error_bar_width,
        &mut t.error_bar_cap,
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

/// Draws straight-alpha `top` over `dst`, opaque RGBA8 rows of `width`
/// pixels the size of `top`, inside the pixel rectangle
/// `(x0, y0, x1, y1)`.
fn over_opaque(dst: &mut [u8], width: u32, top: &Pixmap, (x0, y0, x1, y1): (u32, u32, u32, u32)) {
    if top.width() != width || top.data().len() != dst.len() {
        return;
    }
    let w = width as usize;
    let (x1, y1) = (x1.min(width) as usize, y1.min(top.height()) as usize);
    let src = top.data();
    for y in y0 as usize..y1 {
        for x in x0 as usize..x1 {
            let i = (y * w + x) * 4;
            let (Some(s), Some(d)) = (src.get(i..i + 4), dst.get_mut(i..i + 4)) else {
                continue;
            };
            let a = u32::from(s[3]);
            for k in 0..3 {
                d[k] = ((u32::from(s[k]) * a + u32::from(d[k]) * (255 - a) + 127) / 255) as u8;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tweaks_rebuild_the_chart_and_its_code() {
        let mut app = App::new();
        app.select(1);
        let setting = |app: &App| app.chart.as_ref().map(Chart::bar_label_mode_setting);
        assert_eq!(setting(&app), Some(BarLabelMode::PeakOnly));
        assert_eq!(app.tweak_controls().len(), 1, "only the toggle while off");
        app.tweak(Tweak::Toggle);
        assert!(app.tweak_controls().len() > 1);
        app.tweak(Tweak::BarLabels);
        assert_eq!(setting(&app), Some(BarLabelMode::All));
        app.tweak(Tweak::Tooltip);
        assert_eq!(
            app.chart.as_ref().map(Chart::tooltip_mode_setting),
            Some(TooltipMode::Index)
        );
        app.tweak(Tweak::Scale);
        app.tweak(Tweak::Shuffle);
        let code = app.code();
        assert!(
            code.contains("BarLabelMode::All") && code.contains("map_series"),
            "{code}"
        );
        // Hiding the sandbox keeps the values but stops applying them.
        app.tweak(Tweak::Toggle);
        assert_eq!(setting(&app), Some(BarLabelMode::PeakOnly));
        assert!(!app.code().contains("Live tweaks"));
        app.tweak(Tweak::Toggle);
        app.tweak(Tweak::Reset);
        assert_eq!(setting(&app), Some(BarLabelMode::PeakOnly));
        assert!(app.tweaks.on);
    }

    #[test]
    fn hover_frames_over_the_cached_base_match_whole_frames() {
        let mut app = App::new();
        let mut hovered = 0;
        for example in 0..app.examples.len().min(12) {
            app.select(example);
            app.tick(Duration::from_secs(5));
            for step in [0, 1, 1, -1] {
                if step != 0 {
                    app.focus_step(step);
                }
                app.tick(Duration::from_secs(5));
                let frame = app.frame().clone();
                let chart = app.chart.clone().unwrap();
                hovered += usize::from(!chart.state().unwrap().hover.is_empty());
                let mut whole = App::new();
                whole.chart = Some(chart.clone());
                whole.anim = None;
                whole.render_whole(&chart, &chart.state().unwrap());
                assert_eq!(
                    (frame.width(), frame.height()),
                    (whole.frame.width(), whole.frame.height())
                );
                let worst = frame
                    .data()
                    .iter()
                    .zip(whole.frame.data())
                    .map(|(a, b)| a.abs_diff(*b))
                    .max()
                    .unwrap_or(0);
                assert!(worst <= 2, "example {example}, step {step}: off by {worst}");
            }
        }
        // Hover frames were drawn, over a cached base.
        assert!(hovered > 12, "{hovered}");
        assert!(app.base.width() > 0);
    }
}
