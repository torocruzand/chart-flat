//! The CPU backend: a winit window presented with softbuffer. The whole UI
//! is drawn by svg-flat ([`crate::ui`]) into one pixmap, and the chart's
//! own frame is copied into the chart card; no UI toolkit is involved.

use std::error::Error;
use std::num::NonZeroU32;
use std::rc::Rc;
use std::time::{Duration, Instant};

use winit::application::ApplicationHandler;
use winit::event::{ElementState, MouseButton, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{Key, NamedKey};
use winit::window::{Window, WindowId};

use crate::app::App;
use crate::ui::{Action, Ui};

/// Runs the playground in a winit window.
pub fn run() -> Result<(), Box<dyn Error>> {
    let event_loop = EventLoop::new()?;
    let app = App::new();
    let ui = Ui::new(app.font());
    let mut host = Host {
        app,
        ui,
        window: None,
        surface: None,
        cursor: None,
        last: Instant::now(),
        chrome_dirty: true,
        chrome: Vec::new(),
    };
    event_loop.run_app(&mut host)?;
    Ok(())
}

/// Renders the whole window headlessly (chrome and chart, after the entry
/// animation) for example `example`, variant `variant`, to a PNG at
/// `path`: a `w × h` logical window at HiDPI `scale`, optionally dark and
/// with the pointer at a logical `pointer` position.
pub fn snapshot(
    path: &str,
    (example, variant): (usize, usize),
    (w, h, scale): (u32, u32, f32),
    dark: bool,
    pointer: Option<(f32, f32)>,
) -> Result<(), Box<dyn Error>> {
    let mut app = App::new();
    app.select(example);
    app.select_variant(variant);
    if dark {
        app.toggle_theme();
    }
    let (pw, ph) = ((w as f32 * scale) as u32, (h as f32 * scale) as u32);
    let mut ui = Ui::new(app.font());
    let r = ui.chart_rect(&app, pw, ph, scale);
    app.resize(r.width() as u32, r.height() as u32, scale);
    app.tick(Duration::from_secs(5));
    if let Some((x, y)) = pointer {
        app.pointer(Some((x * scale - r.x0, y * scale - r.y0)));
        app.tick(Duration::from_secs(5));
    }
    let mut out = ui.draw(&app, pw, ph, scale).clone();
    let frame = app.frame().clone();
    let mut data = out.data().to_vec();
    let (fw, x0, y0) = (frame.width() as usize, r.x0 as usize, r.y0 as usize);
    for (row, src) in frame.data().chunks(fw * 4).enumerate() {
        let dst = ((y0 + row) * pw as usize + x0) * 4;
        if let Some(d) = data.get_mut(dst..dst + src.len()) {
            d.copy_from_slice(src);
        }
    }
    out = chart_flat::svg_flat::Pixmap::from_rgba(pw, ph, data).ok_or("pixmap size")?;
    std::fs::write(path, out.encode_png())?;
    Ok(())
}

type Surface = softbuffer::Surface<Rc<Window>, Rc<Window>>;

/// The winit host state.
struct Host {
    app: App,
    ui: Ui,
    window: Option<Rc<Window>>,
    surface: Option<Surface>,
    cursor: Option<(f32, f32)>,
    last: Instant,
    /// The chrome needs drawing again (anything but the chart changed).
    chrome_dirty: bool,
    /// The last chrome frame as softbuffer pixels.
    chrome: Vec<u32>,
}

impl ApplicationHandler for Host {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let attrs = Window::default_attributes()
            .with_title("chart-flat — Chart Playground (CPU · svg-flat)")
            .with_inner_size(winit::dpi::LogicalSize::new(1280.0, 800.0))
            .with_min_inner_size(winit::dpi::LogicalSize::new(640.0, 420.0));
        let Ok(window) = event_loop.create_window(attrs) else {
            event_loop.exit();
            return;
        };
        let window = Rc::new(window);
        let surface =
            softbuffer::Context::new(window.clone()).and_then(|context| Surface::new(&context, window.clone()));
        match surface {
            Ok(s) => self.surface = Some(s),
            Err(_) => {
                event_loop.exit();
                return;
            }
        }
        self.window = Some(window);
        self.chrome_dirty = true;
        self.request_redraw();
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. } => {
                self.chrome_dirty = true;
                self.request_redraw();
            }
            WindowEvent::CursorMoved { position, .. } => {
                let p = (position.x as f32, position.y as f32);
                self.cursor = Some(p);
                let chart = self.chart_point(p);
                self.app.pointer(chart);
                self.request_redraw();
            }
            WindowEvent::CursorLeft { .. } => {
                self.cursor = None;
                self.app.pointer(None);
                self.request_redraw();
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } => self.click(),
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
                if !self.ui.search_focused {
                    // Arrow keys move keyboard focus through the marks.
                    let step = match &event.logical_key {
                        Key::Named(NamedKey::ArrowRight | NamedKey::ArrowDown) => Some(1),
                        Key::Named(NamedKey::ArrowLeft | NamedKey::ArrowUp) => Some(-1),
                        Key::Named(NamedKey::Escape) => Some(0),
                        _ => None,
                    };
                    if let Some(step) = step {
                        self.app.focus_step(step);
                        self.request_redraw();
                    }
                    return;
                }
                let mut search = self.app.search.clone();
                match &event.logical_key {
                    Key::Named(NamedKey::Backspace) => {
                        search.pop();
                    }
                    Key::Named(NamedKey::Escape) => {
                        search.clear();
                        self.ui.search_focused = false;
                    }
                    Key::Named(NamedKey::Enter) => self.ui.search_focused = false,
                    _ => {
                        if let Some(text) = &event.text {
                            search.extend(text.chars().filter(|c| !c.is_control()));
                        }
                    }
                }
                let search: String = search.chars().take(64).collect();
                self.app.set_search(&search);
                self.chrome_dirty = true;
                self.request_redraw();
            }
            WindowEvent::RedrawRequested => self.redraw(),
            _ => {}
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        if self.app.animating() {
            event_loop.set_control_flow(ControlFlow::WaitUntil(Instant::now() + Duration::from_millis(8)));
            self.request_redraw();
        } else {
            event_loop.set_control_flow(ControlFlow::Wait);
        }
    }
}

impl Host {
    fn request_redraw(&self) {
        if let Some(w) = &self.window {
            w.request_redraw();
        }
    }

    /// Window size in physical pixels and the HiDPI scale.
    fn geometry(&self) -> Option<(u32, u32, f32)> {
        let w = self.window.as_ref()?;
        let size = w.inner_size();
        Some((size.width.max(1), size.height.max(1), w.scale_factor() as f32))
    }

    /// `p` (physical window pixels) in chart pixels, if inside the chart.
    fn chart_point(&self, p: (f32, f32)) -> Option<(f32, f32)> {
        let (w, h, s) = self.geometry()?;
        let r = self.ui.chart_rect(&self.app, w, h, s);
        (p.0 >= r.x0 && p.0 < r.x1 && p.1 >= r.y0 && p.1 < r.y1).then_some((p.0 - r.x0, p.1 - r.y0))
    }

    fn click(&mut self) {
        let Some(p) = self.cursor else { return };
        if let Some(c) = self.chart_point(p) {
            self.app.click(c.0, c.1);
            self.request_redraw();
            return;
        }
        let action = self.ui.hit(p.0, p.1);
        self.ui.search_focused = action == Some(Action::Search);
        match action {
            Some(Action::Example(i)) => self.app.select(i),
            Some(Action::Variant(k)) => self.app.select_variant(k),
            Some(Action::Theme) => self.app.toggle_theme(),
            Some(Action::Replay) => self.app.replay(),
            Some(Action::Tweak(t)) => self.app.tweak(t),
            Some(Action::Search) | None => {}
        }
        self.chrome_dirty = true;
        self.request_redraw();
    }

    fn redraw(&mut self) {
        let Some((w, h, s)) = self.geometry() else { return };
        let now = Instant::now();
        self.app.tick(now.duration_since(self.last));
        self.last = now;
        let r = self.ui.chart_rect(&self.app, w, h, s);
        self.app.resize(r.width() as u32, r.height() as u32, s);
        if self.chrome_dirty || self.chrome.len() != (w * h) as usize {
            let pixmap = self.ui.draw(&self.app, w, h, s);
            self.chrome = pixmap.to_0rgb_u32(chart_flat::svg_flat::Color::WHITE);
            self.chrome_dirty = false;
        }
        let frame = self.app.frame();
        let chart = frame.to_0rgb_u32(chart_flat::svg_flat::Color::WHITE);
        let (fw, fh) = (frame.width() as usize, frame.height() as usize);
        let Some(surface) = self.surface.as_mut() else { return };
        let (Some(nw), Some(nh)) = (NonZeroU32::new(w), NonZeroU32::new(h)) else {
            return;
        };
        if surface.resize(nw, nh).is_err() {
            return;
        }
        let Ok(mut buffer) = surface.buffer_mut() else { return };
        let (w, h) = (w as usize, h as usize);
        let n = buffer.len().min(self.chrome.len());
        buffer[..n].copy_from_slice(&self.chrome[..n]);
        // The chart frame into the card.
        let (x0, y0) = (r.x0 as usize, r.y0 as usize);
        for row in 0..fh.min(h.saturating_sub(y0)) {
            let cols = fw.min(w.saturating_sub(x0));
            let dst = (y0 + row) * w + x0;
            let src = row * fw;
            if let (Some(d), Some(s)) = (buffer.get_mut(dst..dst + cols), chart.get(src..src + cols)) {
                d.copy_from_slice(s);
            }
        }
        let _ = buffer.present();
    }
}
