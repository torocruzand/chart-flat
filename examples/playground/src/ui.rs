//! The CPU backend's chrome, drawn entirely with svg-flat: the chart-flat
//! logo and every icon are SVG documents ([`crate::icons`]), text goes
//! through the same vector font as the charts.
//!
//! The layout is responsive, in logical pixels drawn at the HiDPI scale:
//!
//! * the sidebar is 240 px wide, 200 px under 1100 px, and an icon rail of
//!   64 px (the chart-flat mark and one icon per example) under 900 px;
//! * variant pills wrap onto as many rows as they need;
//! * the header loses its subtitle under 700 px of height;
//! * the code and about panels shrink under 760 px of height and leave
//!   room for the chart under 640 px; the about panel goes first when the
//!   content is narrower than 640 px;
//! * the chart keeps at least 240 px of height while the window has
//!   room (the bottom panels shrink or go first), 140 px always.

use chart_flat::SharedOutliner;
use chart_flat::svg_flat::{
    ClipPath, ClipShape, Color, FillCommand, FillRule, GlyphOutliner, LayerCommand, LineCap, LineJoin, Paint, Path,
    Pixmap, RasterOptions, Rasterizer, Rect, RenderLimits, StrokeCommand, StrokeStyle, SvgDocument, TextAnchor,
    TextRequest, Transform, VectorScene,
};

use crate::app::{App, Tweak};
use crate::between;
use crate::catalog::Section;
use crate::code::tokens;
use crate::icons::{self, BRAND_ACCENT, BRAND_INK, Icon};

/// Font family passed to the vector font (which ignores it).
const FAMILY: &str = "sans-serif";

/// Advance of a space in the vector font, in em.
const SPACE_EM: f32 = 0.26;

/// What a click on a region does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// Select an example.
    Example(usize),
    /// Select a variant.
    Variant(usize),
    /// Toggle light / dark.
    Theme,
    /// Replay the animation.
    Replay,
    /// Focus the search box.
    Search,
    /// Change a live tweak (the sandbox row).
    Tweak(Tweak),
}

/// Chrome colors for one theme.
struct Palette {
    bg: Color,
    card: Color,
    border: Color,
    text: Color,
    muted: Color,
    pill: Color,
    crumb: Color,
}

const SIDEBAR: Color = BRAND_INK;
const SIDEBAR_TEXT: Color = Color::rgb(0xd5, 0xd8, 0xde);
const SIDEBAR_MUTED: Color = Color::rgb(0x8d, 0x93, 0x9e);
const SIDEBAR_HOVER: Color = Color::rgb(0x31, 0x35, 0x3c);
const ACCENT: Color = BRAND_ACCENT;
const CODE_BG: Color = BRAND_INK;
const CHECK: Color = Color::rgb(0x00, 0x8a, 0x17);

fn palette(dark: bool) -> Palette {
    if dark {
        Palette {
            bg: Color::rgb(0x11, 0x12, 0x14),
            card: Color::rgb(0x19, 0x19, 0x19),
            border: Color::rgb(0x2e, 0x30, 0x35),
            text: Color::rgb(0xef, 0xef, 0xef),
            muted: Color::rgb(0x9c, 0x9c, 0x9c),
            pill: Color::rgb(0x27, 0x29, 0x2e),
            crumb: Color::rgb(0x23, 0x25, 0x29),
        }
    } else {
        Palette {
            bg: Color::rgb(0xf4, 0xf5, 0xf7),
            card: Color::rgb(0xff, 0xff, 0xff),
            border: Color::rgb(0xe3, 0xe5, 0xea),
            text: Color::rgb(0x19, 0x19, 0x19),
            muted: Color::rgb(0x66, 0x66, 0x66),
            pill: Color::rgb(0xef, 0xf0, 0xf3),
            crumb: Color::rgb(0xea, 0xec, 0xf0),
        }
    }
}

/// The chart's minimum height in logical pixels (when the window has it).
pub const MIN_CHART: f32 = 240.0;

/// Pill height and the gaps around pills, in logical pixels.
const PILL_H: f32 = 34.0;
const PILL_GAP: f32 = 8.0;
/// Width of the replay button and its gap.
const REPLAY_W: f32 = 56.0;
/// The copyright footer after its \u{a9} sign, which the vector font
/// lacks and is drawn as [`Icon::Copyright`].
const FOOTER: &str = "2026 @torocruzand \u{b7} torocruzand.com";

/// Logical layout of the window (before scaling).
struct Layout {
    sidebar: f32,
    rail: bool,
    top: f32,
    content_x: f32,
    content_w: f32,
    header_h: f32,
    subtitle: bool,
    card: Rect,
    pills: Vec<(usize, Rect)>,
    chart: Rect,
    code: Option<Rect>,
    about: Option<Rect>,
}

/// The layout for a `w × h` logical window whose pills have the widths
/// `pill_w` (logical pixels): the first `variants` are variant pills, the
/// rest the sandbox's tweak pills, which start on a row of their own.
fn layout(w: f32, h: f32, pill_w: &[f32], variants: usize) -> Layout {
    let (sidebar, rail) = if w >= 1100.0 {
        (240.0, false)
    } else if w >= 900.0 {
        (200.0, false)
    } else {
        (64.0, true)
    };
    let margin = if w >= 900.0 { 28.0 } else { 16.0 };
    let top = if h >= 600.0 { 64.0 } else { 56.0 };
    let content_x = sidebar + margin;
    let content_w = (w - content_x - margin).max(240.0);
    let subtitle = h >= 700.0;
    let header_h = if subtitle { 128.0 } else { 88.0 };
    let card_y = top + header_h;
    // Pills flow onto rows inside the card, left of the replay button.
    let inner = content_w - 32.0 - REPLAY_W;
    let (mut x, mut row) = (0.0f32, 0usize);
    let mut placed = Vec::with_capacity(pill_w.len());
    for (k, &pw) in pill_w.iter().enumerate() {
        let pw = pw.min(inner);
        if x > 0.0 && (x + pw > inner || k == variants) {
            row += 1;
            x = 0.0;
        }
        placed.push((k, row, x, pw));
        x += pw + PILL_GAP;
    }
    let rows = placed.last().map_or(1, |p| p.1 + 1);
    let pills_h = rows as f32 * PILL_H + (rows as f32 - 1.0) * PILL_GAP;
    // Bottom panels: full, compact, or none, the largest that leaves the
    // chart `MIN_CHART` px (more sandbox rows push them out).
    let chrome = card_y + 16.0 + pills_h + 12.0 + 16.0 + 24.0;
    let tallest = if h >= 760.0 {
        230.0
    } else if h >= 640.0 {
        170.0
    } else {
        0.0
    };
    let bottom_h = [230.0, 170.0]
        .into_iter()
        .filter(|&b| b <= tallest)
        .find(|&b| h - chrome - b - 16.0 >= MIN_CHART)
        .unwrap_or(0.0);
    let card_bottom = if bottom_h > 0.0 {
        h - 24.0 - bottom_h - 16.0
    } else {
        h - 24.0
    };
    // At least `MIN_CHART` px when the window has them, 140 px always.
    let card_bottom = card_bottom
        .max((chrome - 24.0 + MIN_CHART).min(h - 24.0))
        .max(chrome - 24.0 + 140.0);
    let card = Rect::from_xywh(content_x, card_y, content_w, card_bottom - card_y);
    let pills_y = card.y0 + 16.0;
    let pills = placed
        .into_iter()
        .map(|(k, row, x, pw)| {
            let y = pills_y + row as f32 * (PILL_H + PILL_GAP);
            (k, Rect::from_xywh(card.x0 + 16.0 + x, y, pw, PILL_H))
        })
        .collect();
    let chart_y = pills_y + pills_h + 12.0;
    let chart = Rect::from_xywh(
        card.x0 + 12.0,
        chart_y,
        card.width() - 24.0,
        (card.y1 - chart_y - 12.0).max(80.0),
    );
    let (code, about) = if bottom_h > 0.0 {
        let y = card.y1 + 16.0;
        if content_w >= 640.0 {
            let gap = 16.0;
            let code_w = ((content_w - gap) * 0.58).round();
            (
                Some(Rect::from_xywh(content_x, y, code_w, bottom_h)),
                Some(Rect::from_xywh(
                    content_x + code_w + gap,
                    y,
                    content_w - code_w - gap,
                    bottom_h,
                )),
            )
        } else {
            (Some(Rect::from_xywh(content_x, y, content_w, bottom_h)), None)
        }
    } else {
        (None, None)
    };
    Layout {
        sidebar,
        rail,
        top,
        content_x,
        content_w,
        header_h,
        subtitle,
        card,
        pills,
        chart,
        code,
        about,
    }
}

/// The chrome renderer and its click regions.
pub struct Ui {
    font: SharedOutliner,
    scene: VectorScene,
    raster: Rasterizer,
    pixmap: Pixmap,
    hits: Vec<(Rect, Action)>,
    /// Whether typing goes to the search box.
    pub search_focused: bool,
}

impl Ui {
    /// A chrome renderer drawing text with `font`.
    pub fn new(font: SharedOutliner) -> Self {
        Ui {
            font,
            scene: VectorScene::new(1, 1, Vec::new()).with_limits(RenderLimits::default().max_scene_commands(200_000)),
            raster: Rasterizer::new(),
            pixmap: Pixmap::empty(),
            hits: Vec::new(),
            search_focused: false,
        }
    }

    /// Widths of the current example's variant pills, then of the tweak
    /// pills, in logical pixels, and the number of variant pills.
    fn pill_widths(&self, app: &App) -> (Vec<f32>, usize) {
        let variants = &app.current().variants;
        let mut widths: Vec<f32> = variants
            .iter()
            .map(|v| measure(&*self.font, v.name, 13.0, 500, 1.0) + 28.0)
            .collect();
        widths.extend(
            app.tweak_controls()
                .iter()
                .map(|(_, label, _)| measure(&*self.font, label, 12.5, 500, 1.0) + 24.0),
        );
        (widths, variants.len())
    }

    /// The chart viewport in physical pixels for `app` in a `w × h` window
    /// at `scale`.
    pub fn chart_rect(&self, app: &App, w: u32, h: u32, scale: f32) -> Rect {
        let (widths, variants) = self.pill_widths(app);
        let l = layout(w as f32 / scale, h as f32 / scale, &widths, variants);
        let c = l.chart;
        Rect::from_xywh(
            (c.x0 * scale).round(),
            (c.y0 * scale).round(),
            (c.width() * scale).round().max(1.0),
            (c.height() * scale).round().max(1.0),
        )
    }

    /// The action of a click at physical `(x, y)`, if any.
    pub fn hit(&self, x: f32, y: f32) -> Option<Action> {
        self.hits
            .iter()
            .rev()
            .find(|(r, _)| x >= r.x0 && x <= r.x1 && y >= r.y0 && y <= r.y1)
            .map(|(_, a)| *a)
    }

    /// Draws the chrome for `app` into a `w × h` pixmap at `scale`.
    #[expect(clippy::too_many_lines, reason = "the whole window, top to bottom")]
    pub fn draw(&mut self, app: &App, w: u32, h: u32, scale: f32) -> &Pixmap {
        let (lw, lh) = (w as f32 / scale, h as f32 / scale);
        let (widths, variants) = self.pill_widths(app);
        let l = layout(lw, lh, &widths, variants);
        let p = palette(app.dark);
        self.hits.clear();
        self.scene.clear();
        self.scene.width = w;
        self.scene.height = h;
        let mut d = Draw {
            scene: &mut self.scene,
            font: &*self.font,
            s: scale,
        };

        d.rect(Rect::from_xywh(0.0, 0.0, lw, lh), 0.0, p.bg);

        // Sidebar: the logo (or the mark on the rail), then the examples.
        d.rect(Rect::from_xywh(0.0, 0.0, l.sidebar, lh), 0.0, SIDEBAR);
        if l.rail {
            if let Some(mark) = icons::mark(true) {
                d.doc(&mark, Rect::from_xywh(14.0, 14.0, 36.0, 36.0), SIDEBAR_TEXT);
            }
        } else if let Some(logo) = icons::logo(true) {
            d.doc(&logo, Rect::from_xywh(18.0, 16.0, l.sidebar - 60.0, 40.0), SIDEBAR_TEXT);
        }
        // Rows shrink so every example fits the window's height.
        let count = app.visible(Section::Charts).len() + app.visible(Section::Features).len();
        let header = if l.rail { 2.0 * 24.0 } else { 2.0 * 34.0 };
        let fit = (lh - 76.0 - header - 30.0) / count.max(1) as f32;
        let row_h = between(fit - 2.0, 18.0, if l.rail { 36.0 } else { 34.0 });
        let mut y = 76.0;
        for (title, section) in [("CHARTS", Section::Charts), ("FEATURES", Section::Features)] {
            if l.rail {
                d.rect(Rect::from_xywh(16.0, y + 2.0, 32.0, 1.0), 0.0, SIDEBAR_HOVER);
                y += 10.0;
            } else {
                d.text(title, 22.0, y + 10.0, 11.0, 600, SIDEBAR_MUTED, TextAnchor::Start);
                y += 20.0;
            }
            for i in app.visible(section) {
                let on = i == app.example;
                let r = if l.rail {
                    Rect::from_xywh(10.0, y, 44.0, row_h)
                } else {
                    Rect::from_xywh(12.0, y, l.sidebar - 24.0, row_h)
                };
                if on {
                    d.rect(r, 7.0, ACCENT);
                }
                let ink = if on { Color::WHITE } else { SIDEBAR_TEXT };
                let e = &app.examples[i];
                if let Some(icon) = e.icon.document() {
                    let ix = r.x0 + 12.0;
                    d.doc(
                        &icon,
                        Rect::from_xywh(
                            ix,
                            r.y0 + (r.height() - r.height().min(18.0)) / 2.0,
                            r.height().min(18.0),
                            r.height().min(18.0),
                        ),
                        ink,
                    );
                }
                if !l.rail {
                    let weight = if on { 600 } else { 400 };
                    d.text(
                        e.nav,
                        r.x0 + 40.0,
                        r.y0 + r.height() / 2.0 + 5.0,
                        13.5,
                        weight,
                        ink,
                        TextAnchor::Start,
                    );
                }
                self.hits.push((d.px(r), Action::Example(i)));
                y += r.height() + 2.0;
            }
            y += 14.0;
        }
        if !l.rail {
            for (k, line) in ["Renderer: CPU (svg-flat)", "Window: winit"].iter().enumerate() {
                d.text(
                    line,
                    22.0,
                    lh - 32.0 + k as f32 * 15.0,
                    11.0,
                    400,
                    SIDEBAR_MUTED,
                    TextAnchor::Start,
                );
            }
        }

        // Top bar: search and the theme switch.
        d.rect(Rect::from_xywh(l.sidebar, 0.0, lw - l.sidebar, l.top), 0.0, p.card);
        d.rect(
            Rect::from_xywh(l.sidebar, l.top - 1.0, lw - l.sidebar, 1.0),
            0.0,
            p.border,
        );
        let toggle = Rect::from_xywh(lw - 16.0 - 76.0, (l.top - 36.0) / 2.0, 76.0, 36.0);
        let sw = between(l.content_w * 0.5, 160.0, 480.0).min(toggle.x0 - l.content_x - 16.0);
        let search = Rect::from_xywh(l.content_x, (l.top - 36.0) / 2.0, sw, 36.0);
        d.rect(search, 8.0, p.bg);
        d.outline(search, 8.0, if self.search_focused { ACCENT } else { p.border });
        if let Some(icon) = Icon::Search.document() {
            d.doc(
                &icon,
                Rect::from_xywh(search.x0 + 10.0, search.y0 + 9.0, 18.0, 18.0),
                p.muted,
            );
        }
        let (query, ink) = if app.search.is_empty() {
            ("Search examples...".to_owned(), p.muted)
        } else {
            (app.search.clone(), p.text)
        };
        d.clip(search);
        let end = d.text(
            &query,
            search.x0 + 36.0,
            search.y0 + 23.0,
            13.0,
            400,
            ink,
            TextAnchor::Start,
        );
        if self.search_focused {
            let x = if app.search.is_empty() { search.x0 + 36.0 } else { end };
            d.rect(Rect::from_xywh(x + 1.0, search.y0 + 10.0, 1.5, 16.0), 0.0, ACCENT);
        }
        d.unclip();
        self.hits.push((d.px(search), Action::Search));
        d.rect(toggle, 18.0, p.pill);
        let knob = if app.dark { toggle.x0 + 40.0 } else { toggle.x0 + 4.0 };
        d.rect(Rect::from_xywh(knob, toggle.y0 + 4.0, 32.0, 28.0), 14.0, p.card);
        let (sun, moon) = if app.dark { (p.muted, ACCENT) } else { (ACCENT, p.muted) };
        if let (Some(s), Some(m)) = (Icon::Sun.document(), Icon::Moon.document()) {
            d.doc(&s, Rect::from_xywh(toggle.x0 + 11.0, toggle.y0 + 9.0, 18.0, 18.0), sun);
            d.doc(&m, Rect::from_xywh(toggle.x0 + 47.0, toggle.y0 + 9.0, 18.0, 18.0), moon);
        }
        self.hits.push((d.px(toggle), Action::Theme));

        // Breadcrumb (SVG chevrons), title and, when there is room, the
        // subtitle.
        let crumb_y = l.top + 14.0;
        let crumbs = app.breadcrumb();
        let mut x = l.content_x + 12.0;
        let chevron = Icon::ChevronRight.document();
        let widths: Vec<f32> = crumbs.iter().map(|c| d.measure(c, 12.5, 400)).collect();
        let total: f32 = widths.iter().sum::<f32>() + 2.0 * 22.0;
        d.rect(Rect::from_xywh(l.content_x, crumb_y, total + 24.0, 28.0), 6.0, p.crumb);
        for (k, (c, cw)) in crumbs.iter().zip(&widths).enumerate() {
            d.text(c, x, crumb_y + 18.5, 12.5, 400, p.muted, TextAnchor::Start);
            x += cw;
            if k < 2
                && let Some(ch) = &chevron
            {
                d.doc(ch, Rect::from_xywh(x + 4.0, crumb_y + 8.0, 12.0, 12.0), p.muted);
                x += 22.0;
            }
        }
        let example = app.current();
        let title_y = crumb_y + 28.0 + if l.subtitle { 44.0 } else { 34.0 };
        if let Some(icon) = example.icon.document() {
            d.doc(&icon, Rect::from_xywh(l.content_x, title_y - 26.0, 32.0, 32.0), ACCENT);
        }
        let size = if l.subtitle { 26.0 } else { 22.0 };
        d.text(
            example.title,
            l.content_x + 44.0,
            title_y,
            size,
            700,
            p.text,
            TextAnchor::Start,
        );
        if l.subtitle {
            d.text(
                example.subtitle,
                l.content_x + 44.0,
                title_y + 22.0,
                13.5,
                400,
                p.muted,
                TextAnchor::Start,
            );
        }
        let _ = l.header_h;

        // The chart card: wrapped pills, replay, and room for the chart's
        // frame (copied by the backend into `chart_rect`).
        d.rect(l.card, 12.0, p.card);
        d.outline(l.card, 12.0, p.border);
        let tweaks = app.tweak_controls();
        for &(k, r) in &l.pills {
            if let Some((tweak, label, on)) = k.checked_sub(example.variants.len()).and_then(|t| tweaks.get(t)) {
                d.rect(r, 8.0, p.card);
                d.outline(r, 8.0, if *on { ACCENT } else { p.border });
                d.clip(r);
                d.text(
                    label,
                    r.x0 + 12.0,
                    r.y0 + 21.5,
                    12.5,
                    500,
                    if *on { ACCENT } else { p.muted },
                    TextAnchor::Start,
                );
                d.unclip();
                self.hits.push((d.px(r), Action::Tweak(*tweak)));
                continue;
            }
            let Some(v) = example.variants.get(k) else { continue };
            let on = k == app.variant;
            d.rect(r, 8.0, if on { ACCENT } else { p.pill });
            let ink = if on { Color::WHITE } else { p.text };
            d.clip(r);
            d.text(v.name, r.x0 + 14.0, r.y0 + 22.0, 13.0, 500, ink, TextAnchor::Start);
            d.unclip();
            self.hits.push((d.px(r), Action::Variant(k)));
        }
        let replay = Rect::from_xywh(l.card.x1 - 16.0 - 40.0, l.card.y0 + 13.0, 40.0, 40.0);
        d.rect(replay, 8.0, p.card);
        d.outline(replay, 8.0, p.border);
        if let Some(icon) = Icon::Replay.document() {
            d.doc(
                &icon,
                Rect::from_xywh(replay.x0 + 10.0, replay.y0 + 10.0, 20.0, 20.0),
                p.text,
            );
        }
        self.hits.push((d.px(replay), Action::Replay));

        // Code panel.
        if let Some(code) = l.code {
            d.rect(code, 10.0, CODE_BG);
            if let Some(icon) = Icon::Code.document() {
                d.doc(
                    &icon,
                    Rect::from_xywh(code.x0 + 16.0, code.y0 + 14.0, 20.0, 20.0),
                    SIDEBAR_TEXT,
                );
            }
            d.text(
                "Code Example",
                code.x0 + 46.0,
                code.y0 + 30.0,
                15.0,
                600,
                Color::WHITE,
                TextAnchor::Start,
            );
            d.text(
                "Rust",
                code.x1 - 18.0,
                code.y0 + 30.0,
                13.0,
                400,
                SIDEBAR_MUTED,
                TextAnchor::End,
            );
            d.rect(
                Rect::from_xywh(code.x0, code.y0 + 46.0, code.width(), 1.0),
                0.0,
                SIDEBAR_HOVER,
            );
            d.clip(Rect::from_xywh(
                code.x0 + 1.0,
                code.y0 + 47.0,
                code.width() - 2.0,
                code.height() - 48.0,
            ));
            d.code(&app.code(), code.x0 + 18.0, code.y0 + 72.0, 12.5);
            d.unclip();
        }

        // About panel.
        if let Some(about) = l.about {
            d.rect(about, 10.0, p.card);
            d.outline(about, 10.0, p.border);
            if let Some(icon) = Icon::Info.document() {
                d.doc(
                    &icon,
                    Rect::from_xywh(about.x0 + 16.0, about.y0 + 14.0, 20.0, 20.0),
                    p.text,
                );
            }
            d.text(
                "About this example",
                about.x0 + 46.0,
                about.y0 + 31.0,
                15.0,
                600,
                p.text,
                TextAnchor::Start,
            );
            d.clip(about);
            let mut y = about.y0 + 58.0;
            for line in d.wrap(example.about, about.width() - 40.0, 12.5) {
                d.text(&line, about.x0 + 20.0, y, 12.5, 400, p.muted, TextAnchor::Start);
                y += 17.0;
            }
            y += 8.0;
            d.text(
                "Features demonstrated:",
                about.x0 + 20.0,
                y,
                12.5,
                600,
                p.text,
                TextAnchor::Start,
            );
            y += 20.0;
            let check = Icon::Check.document();
            for f in example.features {
                if let Some(c) = &check {
                    d.doc(c, Rect::from_xywh(about.x0 + 18.0, y - 12.0, 15.0, 15.0), CHECK);
                }
                d.text(f, about.x0 + 42.0, y, 12.5, 400, p.text, TextAnchor::Start);
                y += 18.0;
            }
            d.unclip();
        }

        // Copyright footer: bottom-right, in the margin under the panels.
        let right = l.content_x + l.content_w;
        let fw = d.measure(FOOTER, 11.0, 400);
        d.text(FOOTER, right, lh - 8.0, 11.0, 400, p.muted, TextAnchor::End);
        if let Some(c) = Icon::Copyright.document() {
            d.doc(&c, Rect::from_xywh(right - fw - 14.0, lh - 17.0, 10.0, 10.0), p.muted);
        }

        let opts = RasterOptions::default().limits(self.scene.limits());
        if self.raster.render_into(&self.scene, &mut self.pixmap, &opts).is_err() {
            self.pixmap = Pixmap::new(w.max(1), h.max(1)).unwrap_or_else(Pixmap::empty);
        }
        &self.pixmap
    }
}

/// Advance of `text` in logical pixels at HiDPI `s`.
fn measure(font: &(dyn GlyphOutliner + Send + Sync), text: &str, size: f32, weight: u16, s: f32) -> f32 {
    TextRequest::new(text, FAMILY, size * s)
        .weight(weight)
        .layout(font, TextAnchor::Start)
        .map_or(0.0, |t| t.advance / s)
}

/// A drawing context in logical pixels, scaled to physical ones.
struct Draw<'a> {
    scene: &'a mut VectorScene,
    font: &'a (dyn GlyphOutliner + Send + Sync),
    s: f32,
}

impl Draw<'_> {
    /// `r` in physical pixels.
    fn px(&self, r: Rect) -> Rect {
        Rect::from_xywh(r.x0 * self.s, r.y0 * self.s, r.width() * self.s, r.height() * self.s)
    }

    fn scale(&self) -> Transform {
        Transform::scale(f64::from(self.s), f64::from(self.s))
    }

    fn fill(&mut self, path: Path, color: Color) {
        let t = self.scale();
        let _ = self
            .scene
            .push_fill(FillCommand::new(path, t, Paint::Solid(color), FillRule::NonZero));
    }

    fn stroke(&mut self, path: Path, color: Color, width: f32) {
        let t = self.scale();
        let style = StrokeStyle::new(width).cap(LineCap::Round).join(LineJoin::Round);
        let _ = self
            .scene
            .push_stroke(StrokeCommand::new(path, t, Paint::Solid(color), style));
    }

    fn rect(&mut self, r: Rect, radius: f32, color: Color) {
        self.fill(Path::rect(r.x0, r.y0, r.width(), r.height(), radius, radius), color);
    }

    fn outline(&mut self, r: Rect, radius: f32, color: Color) {
        let path = Path::rect(
            r.x0 + 0.5,
            r.y0 + 0.5,
            r.width() - 1.0,
            r.height() - 1.0,
            radius,
            radius,
        );
        self.stroke(path, color, 1.0);
    }

    /// An SVG document (an icon or the logo) fitted to `r`, in `color`.
    fn doc(&mut self, doc: &SvgDocument, r: Rect, color: Color) {
        let r = self.px(r);
        icons::draw(self.scene, doc, (r.x0, r.y0, r.width(), r.height()), color);
    }

    /// Draws `text` with its baseline at `(x, y)`; returns where it ends.
    #[expect(clippy::too_many_arguments, reason = "a drawing helper")]
    fn text(&mut self, text: &str, x: f32, y: f32, size: f32, weight: u16, color: Color, anchor: TextAnchor) -> f32 {
        let request = TextRequest::new(text, FAMILY, size * self.s).weight(weight);
        let at = Transform::translate(f64::from(x * self.s), f64::from(y * self.s));
        let advance = self
            .scene
            .push_text(self.font, &request, anchor, at, Paint::Solid(color))
            .map_or(0.0, |t| t.advance / self.s);
        x + advance
    }

    /// Advance of `text` in logical pixels.
    fn measure(&self, text: &str, size: f32, weight: u16) -> f32 {
        measure(self.font, text, size, weight, self.s)
    }

    /// `text` broken into lines at most `width` wide.
    fn wrap(&self, text: &str, width: f32, size: f32) -> Vec<String> {
        let mut lines = Vec::new();
        let mut line = String::new();
        for word in text.split_whitespace() {
            let candidate = if line.is_empty() {
                word.to_owned()
            } else {
                format!("{line} {word}")
            };
            if !line.is_empty() && self.measure(&candidate, size, 400) > width {
                lines.push(std::mem::replace(&mut line, word.to_owned()));
            } else {
                line = candidate;
            }
        }
        if !line.is_empty() {
            lines.push(line);
        }
        lines
    }

    /// Syntax-colored code, one line per source line.
    fn code(&mut self, code: &str, x0: f32, y0: f32, size: f32) {
        let (mut x, mut y) = (x0, y0);
        for t in tokens(code) {
            if t.text == "\n" {
                x = x0;
                y += size * 1.6;
                continue;
            }
            if t.text.trim().is_empty() {
                // Whitespace draws nothing (and reports no advance): the
                // font's space is 0.26 em.
                x += t.text.chars().count() as f32 * size * SPACE_EM;
                continue;
            }
            x = self.text(t.text, x, y, size, 400, t.kind.color(), TextAnchor::Start);
        }
    }

    fn clip(&mut self, r: Rect) {
        let mut layer = LayerCommand::new(1.0);
        let r = self.px(r);
        layer.clip = Some(ClipPath::new(vec![ClipShape::new(
            Path::rect(r.x0, r.y0, r.width(), r.height(), 0.0, 0.0),
            Transform::IDENTITY,
            FillRule::NonZero,
        )]));
        let _ = self.scene.push_layer(layer);
    }

    fn unclip(&mut self) {
        let _ = self.scene.pop_layer();
    }
}
