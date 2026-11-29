//! The CPU backend's chrome, drawn entirely with svg-flat: sidebar, top
//! bar with search and theme switch, breadcrumb, title, variant pills,
//! replay button, the chart card, the code panel and the about panel.
//! Everything is laid out in logical pixels and drawn at the HiDPI scale;
//! text goes through the same vector font as the charts.

use chart_flat::SharedOutliner;
use chart_flat::svg_flat::{
    ClipPath, ClipShape, Color, FillCommand, FillRule, GlyphOutliner, LayerCommand, LineCap, LineJoin, Paint, Path,
    Pixmap, Point, RasterOptions, Rasterizer, Rect, RenderLimits, StrokeCommand, StrokeStyle, TextAnchor, TextRequest,
    Transform, VectorScene,
};

use crate::app::App;
use crate::catalog::Section;
use crate::code::{Kind, tokens};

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

const SIDEBAR: Color = Color::rgb(0x1f, 0x22, 0x2b);
const SIDEBAR_TEXT: Color = Color::rgb(0xcf, 0xd3, 0xdc);
const SIDEBAR_MUTED: Color = Color::rgb(0x8b, 0x91, 0x9e);
const ACCENT: Color = Color::rgb(0x25, 0x7d, 0xe0);
const CODE_BG: Color = Color::rgb(0x1f, 0x22, 0x2b);
const CHECK: Color = Color::rgb(0x00, 0x8a, 0x17);

fn palette(dark: bool) -> Palette {
    if dark {
        Palette {
            bg: Color::rgb(0x11, 0x12, 0x16),
            card: Color::rgb(0x19, 0x19, 0x19),
            border: Color::rgb(0x2c, 0x2f, 0x37),
            text: Color::rgb(0xef, 0xef, 0xef),
            muted: Color::rgb(0x9c, 0x9c, 0x9c),
            pill: Color::rgb(0x26, 0x29, 0x31),
            crumb: Color::rgb(0x22, 0x25, 0x2c),
        }
    } else {
        Palette {
            bg: Color::rgb(0xf4, 0xf5, 0xf9),
            card: Color::rgb(0xff, 0xff, 0xff),
            border: Color::rgb(0xe3, 0xe5, 0xec),
            text: Color::rgb(0x19, 0x19, 0x19),
            muted: Color::rgb(0x66, 0x66, 0x66),
            pill: Color::rgb(0xee, 0xf0, 0xf5),
            crumb: Color::rgb(0xea, 0xec, 0xf2),
        }
    }
}

/// `v` limited to `lo..=hi` (`lo` for NaN; `f32::clamp` panics on NaN
/// bounds, so chart-flat's clippy settings ban it).
fn between(v: f32, lo: f32, hi: f32) -> f32 {
    if v.is_nan() { lo } else { v.max(lo).min(hi) }
}

/// Logical layout of the window (before scaling).
struct Layout {
    sidebar: f32,
    top: f32,
    content_x: f32,
    content_w: f32,
    card: Rect,
    pills_y: f32,
    chart: Rect,
    bottom: Rect,
}

fn layout(w: f32, h: f32) -> Layout {
    let sidebar = 240.0;
    let top = 64.0;
    let content_x = sidebar + 28.0;
    let content_w = (w - content_x - 28.0).max(200.0);
    let bottom_h = 230.0;
    let card_y = top + 128.0;
    let card_bottom = (h - 24.0 - bottom_h - 16.0).max(card_y + 160.0);
    let card = Rect::from_xywh(content_x, card_y, content_w, card_bottom - card_y);
    let pills_y = card.y0 + 16.0;
    let chart = Rect::from_xywh(
        card.x0 + 12.0,
        pills_y + 46.0,
        card.width() - 24.0,
        (card.y1 - pills_y - 58.0).max(80.0),
    );
    let bottom = Rect::from_xywh(content_x, card.y1 + 16.0, content_w, bottom_h);
    Layout {
        sidebar,
        top,
        content_x,
        content_w,
        card,
        pills_y,
        chart,
        bottom,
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

    /// The chart viewport in physical pixels for a `w × h` window at
    /// `scale`.
    pub fn chart_rect(w: u32, h: u32, scale: f32) -> Rect {
        let l = layout(w as f32 / scale, h as f32 / scale);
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
        let l = layout(lw, lh);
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
        // Sidebar.
        d.rect(Rect::from_xywh(0.0, 0.0, l.sidebar, lh), 0.0, SIDEBAR);
        for (k, bh) in [14.0f32, 22.0, 30.0].iter().enumerate() {
            let x = 22.0 + k as f32 * 9.0;
            d.rect(Rect::from_xywh(x, 50.0 - bh, 6.0, *bh), 2.0, ACCENT);
        }
        d.text("Rust Charts", 60.0, 34.0, 18.0, 700, Color::WHITE, TextAnchor::Start);
        d.text(
            "Chart Playground v0.1.0",
            60.0,
            52.0,
            11.0,
            400,
            SIDEBAR_MUTED,
            TextAnchor::Start,
        );
        let mut y = 84.0;
        for (title, section) in [("CHARTS", Section::Charts), ("FEATURES", Section::Features)] {
            d.text(title, 22.0, y, 11.0, 600, SIDEBAR_MUTED, TextAnchor::Start);
            y += 12.0;
            for i in app.visible(section) {
                let r = Rect::from_xywh(12.0, y, l.sidebar - 24.0, 32.0);
                let on = i == app.example;
                if on {
                    d.rect(r, 7.0, ACCENT);
                }
                let color = if on { Color::WHITE } else { SIDEBAR_TEXT };
                let weight = if on { 600 } else { 400 };
                d.text(
                    app.examples[i].nav,
                    26.0,
                    y + 21.0,
                    13.5,
                    weight,
                    color,
                    TextAnchor::Start,
                );
                self.hits.push((d.px(r), Action::Example(i)));
                y += 34.0;
            }
            y += 18.0;
        }
        d.text(
            "backend: CPU · svg-flat",
            22.0,
            lh - 20.0,
            11.0,
            400,
            SIDEBAR_MUTED,
            TextAnchor::Start,
        );

        // Top bar: search and the theme switch.
        d.rect(Rect::from_xywh(l.sidebar, 0.0, lw - l.sidebar, l.top), 0.0, p.card);
        d.rect(
            Rect::from_xywh(l.sidebar, l.top - 1.0, lw - l.sidebar, 1.0),
            0.0,
            p.border,
        );
        let sw = between(l.content_w * 0.5, 220.0, 480.0);
        let search = Rect::from_xywh(l.content_x + (l.content_w - sw) / 2.0 - 40.0, 14.0, sw, 36.0);
        d.rect(search, 8.0, p.bg);
        d.outline(search, 8.0, if self.search_focused { ACCENT } else { p.border });
        d.magnifier(search.x0 + 18.0, search.y0 + 18.0, p.muted);
        let (query, ink) = if app.search.is_empty() {
            ("Search examples...".to_owned(), p.muted)
        } else {
            (app.search.clone(), p.text)
        };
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
        self.hits.push((d.px(search), Action::Search));
        let toggle = Rect::from_xywh(lw - 28.0 - 76.0, 14.0, 76.0, 36.0);
        d.rect(toggle, 18.0, p.pill);
        let knob = if app.dark { toggle.x0 + 40.0 } else { toggle.x0 + 4.0 };
        d.rect(Rect::from_xywh(knob, toggle.y0 + 4.0, 32.0, 28.0), 14.0, p.card);
        d.sun(
            toggle.x0 + 20.0,
            toggle.y0 + 18.0,
            if app.dark { p.muted } else { ACCENT },
        );
        let (moon, ground) = if app.dark { (ACCENT, p.card) } else { (p.muted, p.pill) };
        d.moon(toggle.x0 + 56.0, toggle.y0 + 18.0, moon, ground);
        self.hits.push((d.px(toggle), Action::Theme));

        // Breadcrumb, title, subtitle.
        let [section, nav, variant] = app.breadcrumb();
        let crumb = format!("{section}   >   {nav}   >   {variant}");
        let cw = d.measure(&crumb, 12.5, 400);
        d.rect(
            Rect::from_xywh(l.content_x, l.top + 14.0, cw + 24.0, 28.0),
            6.0,
            p.crumb,
        );
        d.text(
            &crumb,
            l.content_x + 12.0,
            l.top + 32.5,
            12.5,
            400,
            p.muted,
            TextAnchor::Start,
        );
        let example = app.current();
        d.line_icon(l.content_x + 2.0, l.top + 58.0, 34.0, ACCENT);
        d.text(
            example.title,
            l.content_x + 46.0,
            l.top + 84.0,
            26.0,
            700,
            p.text,
            TextAnchor::Start,
        );
        d.text(
            example.subtitle,
            l.content_x + 46.0,
            l.top + 106.0,
            13.5,
            400,
            p.muted,
            TextAnchor::Start,
        );

        // The chart card: pills, replay, and room for the chart's frame
        // (copied by the backend into `chart_rect`).
        d.rect(l.card, 12.0, p.card);
        d.outline(l.card, 12.0, p.border);
        let mut x = l.card.x0 + 16.0;
        for (k, v) in example.variants.iter().enumerate() {
            let tw = d.measure(v.name, 13.0, 500);
            let r = Rect::from_xywh(x, l.pills_y, tw + 28.0, 34.0);
            if r.x1 > l.card.x1 - 70.0 {
                break;
            }
            let on = k == app.variant;
            d.rect(r, 8.0, if on { ACCENT } else { p.pill });
            let ink = if on { Color::WHITE } else { p.text };
            d.text(v.name, x + 14.0, l.pills_y + 22.0, 13.0, 500, ink, TextAnchor::Start);
            self.hits.push((d.px(r), Action::Variant(k)));
            x = r.x1 + 8.0;
        }
        let replay = Rect::from_xywh(l.card.x1 - 16.0 - 40.0, l.pills_y - 3.0, 40.0, 40.0);
        d.rect(replay, 8.0, p.card);
        d.outline(replay, 8.0, p.border);
        d.replay_icon(replay.x0 + 20.0, replay.y0 + 20.0, p.text);
        self.hits.push((d.px(replay), Action::Replay));

        // Code panel.
        let gap = 16.0;
        let code_w = ((l.bottom.width() - gap) * 0.58).round();
        let code = Rect::from_xywh(l.bottom.x0, l.bottom.y0, code_w, l.bottom.height());
        d.rect(code, 10.0, CODE_BG);
        d.text(
            "</>",
            code.x0 + 18.0,
            code.y0 + 30.0,
            14.0,
            600,
            SIDEBAR_TEXT,
            TextAnchor::Start,
        );
        d.text(
            "Code Example",
            code.x0 + 50.0,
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
            Color::rgb(0x2e, 0x32, 0x3d),
        );
        d.clip(Rect::from_xywh(
            code.x0 + 1.0,
            code.y0 + 47.0,
            code.width() - 2.0,
            code.height() - 48.0,
        ));
        d.code(app.code(), code.x0 + 18.0, code.y0 + 72.0, 12.5);
        d.unclip();

        // About panel.
        let about = Rect::from_xywh(
            code.x1 + gap,
            l.bottom.y0,
            l.bottom.width() - code_w - gap,
            l.bottom.height(),
        );
        d.rect(about, 10.0, p.card);
        d.outline(about, 10.0, p.border);
        d.info_icon(about.x0 + 26.0, about.y0 + 26.0, p.text);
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
        for f in example.features {
            d.check(about.x0 + 26.0, y - 4.0, CHECK);
            d.text(f, about.x0 + 42.0, y, 12.5, 400, p.text, TextAnchor::Start);
            y += 18.0;
        }
        d.unclip();

        let opts = RasterOptions::default().limits(self.scene.limits());
        if self.raster.render_into(&self.scene, &mut self.pixmap, &opts).is_err() {
            self.pixmap = Pixmap::new(w.max(1), h.max(1)).unwrap_or_else(Pixmap::empty);
        }
        &self.pixmap
    }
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
        TextRequest::new(text, FAMILY, size * self.s)
            .weight(weight)
            .layout(self.font, TextAnchor::Start)
            .map_or(0.0, |t| t.advance / self.s)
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
            let color = match t.kind {
                Kind::Keyword => Color::rgb(0xc6, 0x78, 0xdd),
                Kind::String => Color::rgb(0xe5, 0xc0, 0x7b),
                Kind::Number => Color::rgb(0xd1, 0x9a, 0x66),
                Kind::Method => Color::rgb(0x61, 0xaf, 0xef),
                Kind::Type => Color::rgb(0x56, 0xb6, 0xc2),
                Kind::Comment => Color::rgb(0x7f, 0x84, 0x8e),
                Kind::Plain => Color::rgb(0xdc, 0xdf, 0xe4),
            };
            if t.text.trim().is_empty() {
                // Whitespace draws nothing (and reports no advance): the
                // font's space is 0.26 em.
                x += t.text.chars().count() as f32 * size * SPACE_EM;
                continue;
            }
            x = self.text(t.text, x, y, size, 400, color, TextAnchor::Start);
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

    // Icons, drawn as paths.

    fn magnifier(&mut self, cx: f32, cy: f32, color: Color) {
        self.stroke(Path::circle(cx - 1.0, cy - 1.0, 5.5), color, 1.6);
        let mut h = Path::new();
        h.move_to(Point::new(cx + 3.0, cy + 3.0));
        h.line_to(Point::new(cx + 7.0, cy + 7.0));
        self.stroke(h, color, 1.6);
    }

    fn sun(&mut self, cx: f32, cy: f32, color: Color) {
        self.fill(Path::circle(cx, cy, 4.0), color);
        let mut rays = Path::new();
        for k in 0..8 {
            let a = k as f32 * std::f32::consts::FRAC_PI_4;
            rays.move_to(Point::new(cx + 6.5 * a.cos(), cy + 6.5 * a.sin()));
            rays.line_to(Point::new(cx + 9.0 * a.cos(), cy + 9.0 * a.sin()));
        }
        self.stroke(rays, color, 1.5);
    }

    fn moon(&mut self, cx: f32, cy: f32, color: Color, ground: Color) {
        self.fill(Path::circle(cx, cy, 7.0), color);
        self.fill(Path::circle(cx + 4.0, cy - 3.0, 6.0), ground);
    }

    fn replay_icon(&mut self, cx: f32, cy: f32, color: Color) {
        let r = 8.0;
        let (a0, a1) = (-0.6f32, 4.4f32);
        let mut arc = Path::new();
        arc.move_to(Point::new(cx + r * a0.cos(), cy + r * a0.sin()));
        let steps = 24;
        for k in 1..=steps {
            let a = a0 + (a1 - a0) * k as f32 / steps as f32;
            arc.line_to(Point::new(cx + r * a.cos(), cy + r * a.sin()));
        }
        self.stroke(arc, color, 1.8);
        let tip = Point::new(cx + r * a0.cos(), cy + r * a0.sin());
        let mut head = Path::new();
        head.move_to(Point::new(tip.x + 4.5, tip.y - 1.0));
        head.line_to(tip);
        head.line_to(Point::new(tip.x + 0.5, tip.y - 5.0));
        self.stroke(head, color, 1.8);
    }

    fn info_icon(&mut self, cx: f32, cy: f32, color: Color) {
        self.stroke(Path::circle(cx, cy, 8.0), color, 1.5);
        self.text("i", cx, cy + 4.5, 12.0, 700, color, TextAnchor::Middle);
    }

    fn check(&mut self, cx: f32, cy: f32, color: Color) {
        let mut p = Path::new();
        p.move_to(Point::new(cx - 5.0, cy));
        p.line_to(Point::new(cx - 1.5, cy + 3.5));
        p.line_to(Point::new(cx + 5.0, cy - 3.5));
        self.stroke(p, color, 1.8);
    }

    /// A small line-chart glyph next to the title.
    fn line_icon(&mut self, x: f32, y: f32, size: f32, color: Color) {
        let mut axes = Path::new();
        axes.move_to(Point::new(x, y));
        axes.line_to(Point::new(x, y + size));
        axes.line_to(Point::new(x + size, y + size));
        self.stroke(axes, color, 2.0);
        let mut line = Path::new();
        line.move_to(Point::new(x + 5.0, y + size - 8.0));
        line.line_to(Point::new(x + 13.0, y + size - 17.0));
        line.line_to(Point::new(x + 20.0, y + size - 12.0));
        line.line_to(Point::new(x + size - 3.0, y + 6.0));
        self.stroke(line, color, 2.0);
    }
}
