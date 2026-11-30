//! The playground's icons and the chart-flat logo, as SVG rendered by
//! svg-flat in every backend: no emoji or font glyphs, which differ
//! between systems (and often draw as boxes).
//!
//! Icons are original 24 × 24 monoline drawings in `currentColor`, so one
//! document draws in any color ([`VectorScene::push_document`]'s current
//! color). The logo is the project's own artwork from `assets/`.

use std::sync::{Arc, OnceLock};

use chart_flat::svg_flat::{Color, RenderOptions, SvgDocument, Transform, VectorScene};
#[cfg(any(feature = "backend-egui", feature = "backend-slint"))]
use chart_flat::svg_flat::{Pixmap, RasterOptions, Rasterizer};

/// Wraps icon contents in the shared 24 × 24 stroke style.
macro_rules! icon {
    ($body:expr) => {
        concat!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" width="24" height="24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round">"#,
            $body,
            "</svg>"
        )
    };
}

/// The chart-flat brand's ink (the logo's dark color).
#[cfg(any(feature = "backend-cpu", feature = "backend-egui"))]
pub const BRAND_INK: Color = Color::rgb(0x25, 0x28, 0x2d);
/// The brand's light color (the logo on dark grounds).
#[cfg(any(feature = "backend-egui", feature = "backend-slint"))]
pub const BRAND_LIGHT: Color = Color::rgb(0xe8, 0xea, 0xed);
/// The brand's accent (the logo's orange), for selection and focus.
pub const BRAND_ACCENT: Color = Color::rgb(0xe2, 0x51, 0x2a);

/// An icon of the playground.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Icon {
    ChevronRight,
    Replay,
    Check,
    Sun,
    Moon,
    Search,
    Info,
    Code,
    Line,
    Bar,
    Pie,
    Scatter,
    Bubble,
    Area,
    Spark,
    Axes,
    Legend,
    Tooltip,
    Labels,
    Animation,
    Stress,
    Radar,
    Polar,
    Clock,
    DualAxis,
    Style,
    HBar,
    Band,
    /// The \u{a9} sign, which the CPU chrome's vector font lacks.
    #[cfg(feature = "backend-cpu")]
    Copyright,
}

/// Parsed icons, shared by every frame.
type IconCache = std::sync::Mutex<Vec<(Icon, Arc<SvgDocument>)>>;

impl Icon {
    /// The icon's SVG source (24 × 24, strokes and fills in `currentColor`).
    pub fn svg(self) -> &'static str {
        match self {
            Icon::ChevronRight => icon!(r#"<path d="M9 5l7 7-7 7"/>"#),
            Icon::Replay => icon!(r#"<path d="M20 12a8 8 0 1 1-2.6-5.9"/><path d="M20 4v5h-5"/>"#),
            Icon::Check => icon!(r#"<path d="M4.5 12.5l5 5 10-11"/>"#),
            Icon::Sun => icon!(
                r#"<circle cx="12" cy="12" r="4.2"/><path d="M12 2.5v2.2M12 19.3v2.2M2.5 12h2.2M19.3 12h2.2M5.3 5.3l1.6 1.6M17.1 17.1l1.6 1.6M5.3 18.7l1.6-1.6M17.1 6.9l1.6-1.6"/>"#
            ),
            Icon::Moon => icon!(r#"<path d="M19.5 14.5A8 8 0 0 1 9.5 4.5a8 8 0 1 0 10 10z"/>"#),
            Icon::Search => icon!(r#"<circle cx="10.5" cy="10.5" r="6.5"/><path d="M15.5 15.5l5 5"/>"#),
            Icon::Info => icon!(r#"<circle cx="12" cy="12" r="9"/><path d="M12 11v6"/><path d="M12 7.2v.1"/>"#),
            Icon::Code => icon!(r#"<path d="M8 7l-5 5 5 5M16 7l5 5-5 5M13.5 4.5l-3 15"/>"#),
            Icon::Line => icon!(r#"<path d="M3 3v18h18"/><path d="M6.5 15.5l4-5 3.5 3 5-7"/>"#),
            Icon::Bar => icon!(r#"<path d="M3 21h18"/><path d="M6 21v-7M11 21V8M16 21v-10M20.5 21V4"/>"#),
            Icon::Pie => icon!(r#"<path d="M12 3a9 9 0 1 0 9 9h-9z"/><path d="M15 2.5A7 7 0 0 1 21.5 9H15z"/>"#),
            Icon::Scatter => icon!(
                r#"<path d="M3 3v18h18"/><circle cx="8" cy="15" r="1.4"/><circle cx="12" cy="10" r="1.4"/><circle cx="16" cy="13" r="1.4"/><circle cx="18" cy="6.5" r="1.4"/>"#
            ),
            Icon::Bubble => icon!(
                r#"<circle cx="8" cy="15" r="4.5"/><circle cx="16.5" cy="8" r="3.5"/><circle cx="17.5" cy="17.5" r="2"/>"#
            ),
            Icon::Area => icon!(r#"<path d="M3 21V14l5-5 4 3 4-5 5 4v10z"/>"#),
            Icon::Spark => icon!(r#"<path d="M2.5 15l4-4 3 3 4.5-7 3 5 4.5-3"/><circle cx="21.5" cy="9" r="1.2"/>"#),
            Icon::Axes => icon!(r#"<path d="M5 3v16h16"/><path d="M5 8h2M5 13h2M10 19v-2M15 19v-2"/>"#),
            Icon::Legend => icon!(
                r#"<rect x="3.5" y="5" width="4" height="4" rx="1"/><rect x="3.5" y="15" width="4" height="4" rx="1"/><path d="M11 7h9.5M11 17h9.5"/>"#
            ),
            Icon::Tooltip => icon!(r#"<path d="M4 4.5h16v11H13l-4 4v-4H4z"/><path d="M8 9h8M8 12h5"/>"#),
            Icon::Labels => icon!(r#"<path d="M4 20V11M10 20V6M16 20v-6"/><path d="M8 3.5h4M14 10.5h4M2 7.5h4"/>"#),
            Icon::Animation => {
                icon!(r#"<path d="M4 18c3-9 6-12 9-12"/><circle cx="17" cy="6" r="3"/><path d="M4 21h16"/>"#)
            }
            Icon::Stress => icon!(r#"<path d="M2.5 13h3l2-6 3.5 12 3-9 2 5 2-2h3.5"/>"#),
            Icon::Radar => {
                icon!(r#"<path d="M12 3l8.5 6.2-3.3 10H6.8L3.5 9.2z"/><path d="M12 8l4.4 3.2-1.7 5.1H9.3l-1.7-5.1z"/>"#)
            }
            Icon::Polar => icon!(
                r#"<path d="M12 12V3a9 9 0 0 1 9 9z"/><path d="M12 12h6a6 6 0 0 1-6 6z"/><path d="M12 12v4.5A4.5 4.5 0 0 1 7.5 12z"/><path d="M12 12H5a7 7 0 0 1 7-7z"/>"#
            ),
            Icon::Clock => icon!(r#"<circle cx="12" cy="12" r="9"/><path d="M12 7v5l3.5 2"/>"#),
            Icon::DualAxis => icon!(r#"<path d="M3 3v18M21 3v18M3 21h18"/><path d="M6 16l4-5 3 3 5-6"/>"#),
            #[cfg(feature = "backend-cpu")]
            Icon::Copyright => icon!(r#"<circle cx="12" cy="12" r="9.5"/><path d="M15 9.2a4 4 0 1 0 0 5.6"/>"#),
            Icon::HBar => icon!(r#"<path d="M3 3v18"/><path d="M3 6h9M3 11h15M3 16h6"/>"#),
            Icon::Band => icon!(
                r#"<path d="M3 15c4-1 6-6 9-6s5 3 9 1" /><path d="M3 18c4-1 6-4 9-4s5 2 9 0M3 11c4-2 6-7 9-7s5 3 9 1" stroke-dasharray="1.5 2.5"/>"#
            ),
            Icon::Style => icon!(
                r#"<path d="M4 20h16"/><path d="M4 15h2M8 15h2M12 15h2M16 15h2M20 15h0"/><path d="M4 10h16" stroke-dasharray="1 3"/><path d="M4 4v16"/>"#
            ),
        }
    }

    /// The parsed icon (parsed once, then shared).
    pub fn document(self) -> Option<Arc<SvgDocument>> {
        static CACHE: OnceLock<IconCache> = OnceLock::new();
        let cache = CACHE.get_or_init(Default::default);
        let mut cache = cache.lock().ok()?;
        if let Some((_, d)) = cache.iter().find(|(i, _)| *i == self) {
            return Some(d.clone());
        }
        let doc = Arc::new(SvgDocument::parse(self.svg()).ok()?);
        cache.push((self, doc.clone()));
        Some(doc)
    }
}

/// The horizontal chart-flat logo: the dark-ink artwork for light grounds,
/// the light one for dark grounds.
pub fn logo(on_dark: bool) -> Option<Arc<SvgDocument>> {
    static LIGHT: OnceLock<Option<Arc<SvgDocument>>> = OnceLock::new();
    static DARK: OnceLock<Option<Arc<SvgDocument>>> = OnceLock::new();
    let (cell, src) = if on_dark {
        (&DARK, include_str!("../../../assets/chart-flat-horizontal-dark.svg"))
    } else {
        (&LIGHT, include_str!("../../../assets/chart-flat-horizontal.svg"))
    };
    cell.get_or_init(|| SvgDocument::parse(src).ok().map(Arc::new)).clone()
}

/// The chart-flat mark alone (the square icon), for the collapsed sidebar.
pub fn mark(on_dark: bool) -> Option<Arc<SvgDocument>> {
    static LIGHT: OnceLock<Option<Arc<SvgDocument>>> = OnceLock::new();
    static DARK: OnceLock<Option<Arc<SvgDocument>>> = OnceLock::new();
    let (cell, src) = if on_dark {
        (&DARK, include_str!("../../../assets/chart-flat-icon-dark.svg"))
    } else {
        (&LIGHT, include_str!("../../../assets/chart-flat-icon.svg"))
    };
    cell.get_or_init(|| SvgDocument::parse(src).ok().map(Arc::new)).clone()
}

/// Draws `doc` into `scene` fitted to the box `(x, y, w, h)` (aspect kept,
/// centered), with `color` as its current color.
pub fn draw(scene: &mut VectorScene, doc: &SvgDocument, (x, y, w, h): (f32, f32, f32, f32), color: Color) {
    let (dw, dh) = doc.size();
    if !(dw > 0.0 && dh > 0.0) {
        return;
    }
    let s = (w / dw).min(h / dh);
    let (ox, oy) = (x + (w - dw * s) / 2.0, y + (h - dh * s) / 2.0);
    let t = Transform::translate(f64::from(ox), f64::from(oy)) * Transform::scale(f64::from(s), f64::from(s));
    let _ = scene.push_document(doc, t, color, &RenderOptions::default());
}

/// `doc` rasterized into a `w × h` pixmap (aspect kept, centered) in
/// `color`: what the egui and Slint backends show as images.
#[cfg(any(feature = "backend-egui", feature = "backend-slint"))]
pub fn pixmap(doc: &SvgDocument, w: u32, h: u32, color: Color) -> Option<Pixmap> {
    let mut scene = VectorScene::new(w.max(1), h.max(1), Vec::new());
    draw(&mut scene, doc, (0.0, 0.0, w as f32, h as f32), color);
    let mut out = Pixmap::empty();
    Rasterizer::new()
        .render_into(&scene, &mut out, &RasterOptions::default())
        .ok()?;
    Some(out)
}
