//! The egui backend: native egui chrome (sidebar, search, theme switch,
//! variant pills, code and about panels) around the chart-flat frame,
//! uploaded as an egui texture each time it changes.

use std::error::Error;
use std::time::{Duration, Instant};

use eframe::egui::{
    self, Color32, ColorImage, CornerRadius, FontId, Frame, Margin, RichText, Sense, Stroke, TextFormat, TextureHandle,
    TextureOptions, Vec2, text::LayoutJob,
};

use crate::app::App;
use crate::catalog::Section;

/// Runs the playground in an eframe window.
pub fn run() -> Result<(), Box<dyn Error>> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Rust Charts — Chart Playground (egui)")
            .with_inner_size([1280.0, 860.0]),
        ..Default::default()
    };
    eframe::run_native(
        "Rust Charts Playground",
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
}

impl Default for EguiApp {
    fn default() -> Self {
        EguiApp {
            app: App::new(),
            texture: None,
            last: Instant::now(),
            frames: 0,
        }
    }
}

/// Accent blue of the playground.
const ACCENT: Color32 = Color32::from_rgb(0x25, 0x7d, 0xe0);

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

        egui::Panel::left("nav")
            .resizable(false)
            .exact_size(240.0)
            .frame(
                Frame::new()
                    .fill(Color32::from_rgb(0x1f, 0x22, 0x2b))
                    .inner_margin(Margin::same(14)),
            )
            .show(ui, |ui| self.sidebar(ui));
        egui::Panel::top("top")
            .frame(
                Frame::new()
                    .inner_margin(Margin::symmetric(20, 12))
                    .fill(ui.visuals().panel_fill),
            )
            .show(ui, |ui| self.top_bar(ui));
        egui::Panel::bottom("bottom")
            .resizable(false)
            .exact_size(230.0)
            .frame(
                Frame::new()
                    .inner_margin(Margin::symmetric(20, 12))
                    .fill(ui.visuals().panel_fill),
            )
            .show(ui, |ui| self.bottom(ui));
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
    fn sidebar(&mut self, ui: &mut egui::Ui) {
        ui.label(RichText::new("Rust Charts").size(20.0).strong().color(Color32::WHITE));
        ui.label(
            RichText::new("Chart Playground v0.1.0")
                .size(11.0)
                .color(Color32::from_gray(170)),
        );
        ui.add_space(14.0);
        for (title, section) in [("CHARTS", Section::Charts), ("FEATURES", Section::Features)] {
            ui.label(RichText::new(title).size(11.0).strong().color(Color32::from_gray(150)));
            for i in self.app.visible(section) {
                let selected = i == self.app.example;
                let text = RichText::new(self.app.examples[i].nav).size(14.0).color(if selected {
                    Color32::WHITE
                } else {
                    Color32::from_gray(205)
                });
                let button = egui::Button::new(text)
                    .fill(if selected { ACCENT } else { Color32::TRANSPARENT })
                    .stroke(Stroke::NONE)
                    .corner_radius(CornerRadius::same(6))
                    .min_size(Vec2::new(ui.available_width(), 30.0));
                if ui.add(button).clicked() {
                    self.app.select(i);
                }
            }
            ui.add_space(12.0);
        }
        ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
            ui.label(RichText::new("backend: egui").size(11.0).color(Color32::from_gray(150)));
        });
    }

    fn top_bar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            let mut search = self.app.search.clone();
            let edit = egui::TextEdit::singleline(&mut search)
                .hint_text("Search examples…")
                .desired_width(420.0);
            if ui.add(edit).changed() {
                self.app.set_search(&search);
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let label = if self.app.dark { "Light mode" } else { "Dark mode" };
                if ui.button(label).clicked() {
                    self.app.toggle_theme();
                }
            });
        });
    }

    fn main(&mut self, ui: &mut egui::Ui) {
        let [section, nav, variant] = self.app.breadcrumb();
        ui.label(
            RichText::new(format!("{section}  ›  {nav}  ›  {variant}"))
                .size(13.0)
                .weak(),
        );
        let example = self.app.current();
        ui.label(RichText::new(example.title).size(26.0).strong());
        ui.label(RichText::new(example.subtitle).size(14.0));
        ui.add_space(8.0);
        let names: Vec<&str> = example.variants.iter().map(|v| v.name).collect();
        ui.horizontal(|ui| {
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
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("Replay").on_hover_text("Replay the animation").clicked() {
                    self.app.replay();
                }
            });
        });
        ui.add_space(8.0);

        // The chart: the viewport in physical pixels, events in chart pixels.
        let avail = ui.available_size();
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
            if response.clicked()
                && let Some(p) = response.interact_pointer_pos()
            {
                let (x, y) = local(p);
                self.app.click(x, y);
            }
        }
    }

    fn bottom(&mut self, ui: &mut egui::Ui) {
        let example = self.app.current();
        let (about, features) = (example.about, example.features);
        let code = self.app.code().to_owned();
        ui.columns(2, |cols| {
            let [left, right] = cols else { return };
            Frame::new()
                .fill(Color32::from_rgb(0x1f, 0x22, 0x2b))
                .corner_radius(CornerRadius::same(10))
                .inner_margin(Margin::same(14))
                .show(left, |ui| {
                    ui.set_min_height(190.0);
                    ui.label(RichText::new("</>  Code Example").strong().color(Color32::WHITE));
                    ui.add_space(6.0);
                    ui.add(egui::Label::new(highlight(&code)).wrap_mode(egui::TextWrapMode::Extend));
                });
            Frame::new()
                .stroke(right.visuals().widgets.noninteractive.bg_stroke)
                .corner_radius(CornerRadius::same(10))
                .inner_margin(Margin::same(14))
                .show(right, |ui| {
                    ui.set_min_height(190.0);
                    ui.label(RichText::new("About this example").strong());
                    ui.add_space(4.0);
                    ui.label(about);
                    ui.add_space(8.0);
                    ui.label(RichText::new("Features demonstrated:").strong());
                    for f in features {
                        ui.label(RichText::new(format!("+  {f}")).color(Color32::from_rgb(0x00, 0x8a, 0x17)));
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
        let color = match token.kind {
            crate::code::Kind::Keyword => Color32::from_rgb(0xc6, 0x78, 0xdd),
            crate::code::Kind::String => Color32::from_rgb(0xe5, 0xc0, 0x7b),
            crate::code::Kind::Number => Color32::from_rgb(0xd1, 0x9a, 0x66),
            crate::code::Kind::Method => Color32::from_rgb(0x61, 0xaf, 0xef),
            crate::code::Kind::Type => Color32::from_rgb(0x56, 0xb6, 0xc2),
            crate::code::Kind::Comment => Color32::from_gray(120),
            crate::code::Kind::Plain => Color32::from_gray(220),
        };
        job.append(token.text, 0.0, TextFormat::simple(font.clone(), color));
    }
    job
}
