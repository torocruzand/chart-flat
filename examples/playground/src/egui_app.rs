//! The egui backend: native egui chrome (sidebar, search, theme switch,
//! variant pills, code and about panels) around the chart-flat frame,
//! uploaded as an egui texture each time it changes.

use std::error::Error;
use std::time::{Duration, Instant};

use eframe::egui::{
    self, Color32, ColorImage, CornerRadius, FontId, Frame, Margin, RichText, Sense, Stroke, TextFormat, TextureHandle,
    TextureOptions, Vec2, text::LayoutJob,
};

use std::collections::HashMap;

use chart_flat::svg_flat::{Color, SvgDocument};

use crate::app::App;
use crate::catalog::Section;
use crate::icons::{self, BRAND_ACCENT, BRAND_INK, BRAND_LIGHT, Icon};

/// Runs the playground in an eframe window.
pub fn run() -> Result<(), Box<dyn Error>> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("chart-flat — Chart Playground (egui)")
            .with_inner_size(crate::window_size().map_or([1280.0, 800.0], |(w, h)| [w as f32, h as f32]))
            .with_min_inner_size([640.0, 420.0]),
        ..Default::default()
    };
    eframe::run_native(
        "chart-flat Playground",
        options,
        Box::new(|_cc| Ok(Box::new(EguiApp::default()))),
    )
    .map_err(|e| e.to_string().into())
}

/// The egui host state.
struct EguiApp {
    app: App,
    texture: Option<TextureHandle>,
    last: Instant,
    /// Frames drawn, for `PLAYGROUND_SCREENSHOT`.
    frames: u32,
    /// SVG icons and the logo rendered by svg-flat, by (key, color).
    images: HashMap<(ImageKey, [u8; 4]), TextureHandle>,
    /// The chart's height and the bottom panels' height last frame.
    chart_h: f32,
    bottom_h: f32,
}

impl Default for EguiApp {
    fn default() -> Self {
        EguiApp {
            app: App::new(),
            texture: None,
            last: Instant::now(),
            frames: 0,
            images: HashMap::new(),
            chart_h: 0.0,
            bottom_h: 0.0,
        }
    }
}

/// The chart's minimum height in points (when the window has it).
const MIN_CHART: f32 = 240.0;

/// The chart-flat accent.
const ACCENT: Color32 = rgb(BRAND_ACCENT);
/// The sidebar ground (the brand ink).
const SIDEBAR: Color32 = rgb(BRAND_INK);

/// Which SVG document a cached texture shows.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum ImageKey {
    Icon(Icon),
    Logo,
    Mark,
}

/// An svg-flat color as an egui one.
const fn rgb(c: Color) -> Color32 {
    Color32::from_rgb(c.r, c.g, c.b)
}

/// The svg-flat color of an egui one.
fn svg_color(c: Color32) -> Color {
    Color::rgb(c.r(), c.g(), c.b())
}

impl eframe::App for EguiApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        ctx.set_visuals(if self.app.dark {
            egui::Visuals::dark()
        } else {
            egui::Visuals::light()
        });
        let now = Instant::now();
        let dt = now.duration_since(self.last);
        self.last = now;
        self.app.tick(dt);

        // Responsive: an icon rail under 900 points, no bottom panels
        // under 640.
        let size = ctx.content_rect().size();
        let rail = size.x < 900.0;
        egui::Panel::left("nav")
            .resizable(false)
            .exact_size(if rail { 64.0 } else { 240.0 })
            .frame(
                Frame::new()
                    .fill(SIDEBAR)
                    .inner_margin(Margin::same(if rail { 8 } else { 14 })),
            )
            .show(ui, |ui| self.sidebar(ui, rail));
        egui::Panel::top("top")
            .frame(
                Frame::new()
                    .inner_margin(Margin::symmetric(20, 12))
                    .fill(ui.visuals().panel_fill),
            )
            .show(ui, |ui| self.top_bar(ui));
        // Copyright footer, bottom-right, under everything else.
        egui::Panel::bottom("footer")
            .resizable(false)
            .exact_size(22.0)
            .frame(
                Frame::new()
                    .inner_margin(Margin::symmetric(20, 3))
                    .fill(ui.visuals().panel_fill),
            )
            .show(ui, |ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(
                        RichText::new("\u{a9} 2026 @torocruzand \u{b7} torocruzand.com")
                            .size(11.0)
                            .color(ui.visuals().weak_text_color()),
                    );
                });
            });
        // Bottom panels: the largest the window allows that leaves the
        // chart `MIN_CHART` (the height it had last frame, with last
        // frame's panels given back), so an open sandbox pushes them out.
        let tallest = if size.y >= 760.0 {
            230.0
        } else if size.y >= 640.0 {
            170.0
        } else {
            0.0
        };
        let room = self.chart_h + if self.bottom_h > 0.0 { self.bottom_h + 8.0 } else { 0.0 };
        self.bottom_h = [230.0, 170.0]
            .into_iter()
            .filter(|&b| b <= tallest)
            .find(|&b| self.chart_h == 0.0 || room - b - 8.0 >= MIN_CHART)
            .unwrap_or(0.0);
        if self.bottom_h > 0.0 {
            egui::Panel::bottom("bottom")
                .resizable(false)
                .exact_size(self.bottom_h)
                .frame(
                    Frame::new()
                        .inner_margin(Margin::symmetric(20, 12))
                        .fill(ui.visuals().panel_fill),
                )
                .show(ui, |ui| self.bottom(ui));
        }
        egui::CentralPanel::default().show(ui, |ui| self.main(ui));

        // `PLAYGROUND_SCREENSHOT=<png>`: save the window once the entry
        // animation is over, then quit (for docs and checks).
        self.frames += 1;
        if let Some(path) = std::env::var_os("PLAYGROUND_SCREENSHOT") {
            if self.frames == 90 {
                ctx.request_screenshot(move |image| {
                    let [w, h] = image.size;
                    let data: Vec<u8> = image.pixels.iter().flat_map(|c| c.to_array()).collect();
                    if let Some(p) = chart_flat::svg_flat::Pixmap::from_rgba(w as u32, h as u32, data) {
                        let _ = std::fs::write(&path, p.encode_png());
                    }
                    std::process::exit(0);
                });
            }
            ctx.request_repaint();
        } else if self.app.animating() {
            ctx.request_repaint();
        } else {
            ctx.request_repaint_after(Duration::from_millis(250));
        }
    }
}

impl EguiApp {
    /// An SVG document rendered by svg-flat into a texture of `px`
    /// physical pixels per side, in `color` (cached).
    fn svg_texture(
        &mut self,
        ctx: &egui::Context,
        key: ImageKey,
        doc: &SvgDocument,
        (w, h): (f32, f32),
        color: Color32,
    ) -> Option<TextureHandle> {
        let id = (key, color.to_array());
        if let Some(t) = self.images.get(&id) {
            return Some(t.clone());
        }
        let ppp = ctx.pixels_per_point().max(1.0);
        let p = icons::pixmap(doc, (w * ppp) as u32, (h * ppp) as u32, svg_color(color))?;
        let image = ColorImage::from_rgba_unmultiplied([p.width() as usize, p.height() as usize], p.data());
        let t = ctx.load_texture("svg", image, TextureOptions::LINEAR);
        self.images.insert(id, t.clone());
        Some(t)
    }

    /// An icon as an egui image of `side` points.
    fn icon(&mut self, ctx: &egui::Context, icon: Icon, side: f32, color: Color32) -> Option<egui::Image<'static>> {
        let doc = icon.document()?;
        let t = self.svg_texture(ctx, ImageKey::Icon(icon), &doc, (side, side), color)?;
        Some(egui::Image::new(&t).fit_to_exact_size(Vec2::splat(side)))
    }

    fn sidebar(&mut self, ui: &mut egui::Ui, rail: bool) {
        let ctx = ui.ctx().clone();
        let (doc, key, size) = if rail {
            (icons::mark(true), ImageKey::Mark, (40.0, 40.0))
        } else {
            (icons::logo(true), ImageKey::Logo, (176.0, 52.0))
        };
        if let Some(doc) = doc
            && let Some(t) = self.svg_texture(&ctx, key, &doc, size, rgb(BRAND_LIGHT))
        {
            ui.add(egui::Image::new(&t).fit_to_exact_size(Vec2::new(size.0, size.1)));
        }
        ui.add_space(10.0);
        // Rows shrink so every example and the status label fit.
        let count = self.app.visible(Section::Charts).len() + self.app.visible(Section::Features).len();
        let gap = ui.spacing().item_spacing.y;
        let reserve = 2.0 * 22.0 + 2.0 * 12.0 + if rail { 0.0 } else { 40.0 };
        let row_h = crate::between(
            (ui.available_height() - reserve) / count.max(1) as f32 - gap,
            20.0,
            30.0,
        );
        for (title, section) in [("CHARTS", Section::Charts), ("FEATURES", Section::Features)] {
            if rail {
                ui.separator();
            } else {
                ui.label(RichText::new(title).size(11.0).strong().color(Color32::from_gray(150)));
            }
            for i in self.app.visible(section) {
                let selected = i == self.app.example;
                let ink = if selected {
                    Color32::WHITE
                } else {
                    Color32::from_gray(212)
                };
                let e = &self.app.examples[i];
                let (nav, icon) = (e.nav, e.icon);
                let Some(image) = self.icon(&ctx, icon, 18.0, ink) else {
                    continue;
                };
                let button = if rail {
                    egui::Button::image(image)
                } else {
                    egui::Button::image_and_text(image, RichText::new(nav).size(14.0).color(ink))
                };
                let button = button
                    .fill(if selected { ACCENT } else { Color32::TRANSPARENT })
                    .stroke(Stroke::NONE)
                    .corner_radius(CornerRadius::same(6))
                    .min_size(Vec2::new(ui.available_width(), row_h));
                let response = ui.add(button);
                let response = if rail { response.on_hover_text(nav) } else { response };
                if response.clicked() {
                    self.app.select(i);
                }
            }
            ui.add_space(12.0);
        }
        if !rail {
            ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
                let ink = Color32::from_gray(150);
                ui.label(RichText::new("Window: eframe (winit)").size(11.0).color(ink));
                ui.label(RichText::new("Renderer: egui (glow)").size(11.0).color(ink));
            });
        }
    }

    fn top_bar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            let mut search = self.app.search.clone();
            let ctx = ui.ctx().clone();
            let muted = ui.visuals().weak_text_color();
            if let Some(image) = self.icon(&ctx, Icon::Search, 18.0, muted) {
                ui.add(image);
            }
            let edit = egui::TextEdit::singleline(&mut search)
                .hint_text("Search examples...")
                .desired_width(crate::between(ui.available_width() - 120.0, 120.0, 420.0));
            if ui.add(edit).changed() {
                self.app.set_search(&search);
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let (icon, tip) = if self.app.dark {
                    (Icon::Sun, "Light mode")
                } else {
                    (Icon::Moon, "Dark mode")
                };
                let ink = ui.visuals().text_color();
                if let Some(image) = self.icon(&ctx, icon, 18.0, ink)
                    && ui.add(egui::Button::image(image)).on_hover_text(tip).clicked()
                {
                    self.app.toggle_theme();
                }
            });
        });
    }

    fn main(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let crumbs = self.app.breadcrumb().map(str::to_owned);
        let muted = ui.visuals().weak_text_color();
        ui.horizontal(|ui| {
            for (k, c) in crumbs.iter().enumerate() {
                ui.label(RichText::new(c).size(13.0).color(muted));
                if k < 2
                    && let Some(image) = self.icon(&ctx, Icon::ChevronRight, 12.0, muted)
                {
                    ui.add(image);
                }
            }
        });
        let (title, subtitle, icon) = {
            let e = self.app.current();
            (e.title, e.subtitle, e.icon)
        };
        ui.horizontal(|ui| {
            if let Some(image) = self.icon(&ctx, icon, 28.0, ACCENT) {
                ui.add(image);
            }
            ui.label(RichText::new(title).size(26.0).strong());
        });
        if ui.available_height() > 360.0 {
            ui.label(RichText::new(subtitle).size(14.0));
        }
        let example = self.app.current();
        ui.add_space(8.0);
        let names: Vec<&str> = example.variants.iter().map(|v| v.name).collect();
        // Pills wrap onto more rows in a narrow window.
        let replay_icon = self.icon(&ctx, Icon::Replay, 18.0, ui.visuals().text_color());
        ui.horizontal_wrapped(|ui| {
            for (k, name) in names.iter().enumerate() {
                let on = k == self.app.variant;
                let pill = egui::Button::new(RichText::new(*name).color(if on {
                    Color32::WHITE
                } else {
                    ui.visuals().text_color()
                }))
                .fill(if on { ACCENT } else { ui.visuals().faint_bg_color })
                .corner_radius(CornerRadius::same(8));
                if ui.add(pill).clicked() {
                    self.app.select_variant(k);
                }
            }
            if let Some(image) = replay_icon
                && ui
                    .add(egui::Button::image(image))
                    .on_hover_text("Replay the animation")
                    .clicked()
            {
                self.app.replay();
            }
        });
        // The sandbox: live tweaks on top of the variant.
        let tweaks = self.app.tweak_controls();
        ui.horizontal_wrapped(|ui| {
            for (tweak, label, on) in tweaks {
                let ink = if on { ACCENT } else { ui.visuals().weak_text_color() };
                let pill = egui::Button::new(RichText::new(label).size(12.5).color(ink))
                    .fill(ui.visuals().panel_fill)
                    .stroke(egui::Stroke::new(
                        1.0,
                        if on {
                            ACCENT
                        } else {
                            ui.visuals().widgets.noninteractive.bg_stroke.color
                        },
                    ))
                    .corner_radius(CornerRadius::same(8));
                if ui.add(pill).clicked() {
                    self.app.tweak(tweak);
                }
            }
        });
        ui.add_space(8.0);

        // The chart: the viewport in physical pixels, events in chart pixels.
        let avail = Vec2::new(ui.available_width(), ui.available_height().max(140.0));
        self.chart_h = avail.y;
        let ppp = ui.ctx().pixels_per_point();
        let (w, h) = ((avail.x * ppp).max(1.0) as u32, (avail.y * ppp).max(1.0) as u32);
        self.app.resize(w, h, ppp);
        let frame = self.app.frame();
        let image = ColorImage::from_rgba_unmultiplied([frame.width() as usize, frame.height() as usize], frame.data());
        match self.texture.as_mut() {
            Some(t) => t.set(image, TextureOptions::LINEAR),
            None => self.texture = Some(ui.ctx().load_texture("chart", image, TextureOptions::LINEAR)),
        }
        if let Some(texture) = &self.texture {
            let response = ui.add(egui::Image::new(texture).fit_to_exact_size(avail).sense(Sense::click()));
            let local = |p: egui::Pos2| ((p.x - response.rect.min.x) * ppp, (p.y - response.rect.min.y) * ppp);
            self.app.pointer(response.hover_pos().map(local));
            // Arrow keys move keyboard focus through the marks (unless a
            // text field has the keyboard).
            if !ui.ctx().egui_wants_keyboard_input() {
                let step = ui.input(|i| {
                    if i.key_pressed(egui::Key::ArrowRight) || i.key_pressed(egui::Key::ArrowDown) {
                        Some(1)
                    } else if i.key_pressed(egui::Key::ArrowLeft) || i.key_pressed(egui::Key::ArrowUp) {
                        Some(-1)
                    } else if i.key_pressed(egui::Key::Escape) {
                        Some(0)
                    } else {
                        None
                    }
                });
                if let Some(step) = step {
                    self.app.focus_step(step);
                }
            }
            if response.clicked()
                && let Some(p) = response.interact_pointer_pos()
            {
                let (x, y) = local(p);
                self.app.click(x, y);
            }
        }
    }

    fn bottom(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let example = self.app.current();
        let (about, features) = (example.about, example.features);
        let code = self.app.code();
        let code_icon = self.icon(&ctx, Icon::Code, 16.0, Color32::WHITE);
        let info_icon = self.icon(&ctx, Icon::Info, 16.0, ui.visuals().text_color());
        let check = self.icon(&ctx, Icon::Check, 14.0, Color32::from_rgb(0x00, 0x8a, 0x17));
        ui.columns(2, |cols| {
            let [left, right] = cols else { return };
            Frame::new()
                .fill(SIDEBAR)
                .corner_radius(CornerRadius::same(10))
                .inner_margin(Margin::same(14))
                .show(left, |ui| {
                    ui.set_min_height(190.0);
                    ui.horizontal(|ui| {
                        if let Some(i) = code_icon {
                            ui.add(i);
                        }
                        ui.label(RichText::new("Code Example").strong().color(Color32::WHITE));
                    });
                    ui.add_space(6.0);
                    ui.add(egui::Label::new(highlight(&code)).wrap_mode(egui::TextWrapMode::Extend));
                });
            Frame::new()
                .stroke(right.visuals().widgets.noninteractive.bg_stroke)
                .corner_radius(CornerRadius::same(10))
                .inner_margin(Margin::same(14))
                .show(right, |ui| {
                    ui.set_min_height(190.0);
                    ui.horizontal(|ui| {
                        if let Some(i) = info_icon {
                            ui.add(i);
                        }
                        ui.label(RichText::new("About this example").strong());
                    });
                    ui.add_space(4.0);
                    ui.label(about);
                    ui.add_space(8.0);
                    ui.label(RichText::new("Features demonstrated:").strong());
                    for f in features {
                        ui.horizontal(|ui| {
                            if let Some(c) = check.clone() {
                                ui.add(c);
                            }
                            ui.label(*f);
                        });
                    }
                });
        });
    }
}

/// Rust syntax highlighting for the code panel (keywords, strings,
/// numbers, method calls and types).
fn highlight(code: &str) -> LayoutJob {
    let mut job = LayoutJob::default();
    let font = FontId::monospace(13.0);
    for token in crate::code::tokens(code) {
        job.append(
            token.text,
            0.0,
            TextFormat::simple(font.clone(), rgb(token.kind.color())),
        );
    }
    job
}
