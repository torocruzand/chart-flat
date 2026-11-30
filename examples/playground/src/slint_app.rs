//! The Slint backend: a native Slint window (sidebar, search, theme switch,
//! variant pills, code and about panels) presenting the chart-flat frame
//! as an image and forwarding pointer moves and clicks to it.

use std::cell::RefCell;
use std::error::Error;
use std::rc::Rc;
use std::time::{Duration, Instant};

use slint::{ComponentHandle, Image, ModelRc, Rgba8Pixel, SharedPixelBuffer, SharedString, Timer, TimerMode, VecModel};

use chart_flat::svg_flat::{Color, SvgDocument};

use crate::app::App;
use crate::catalog::Section;
use crate::icons::{self, BRAND_ACCENT, BRAND_LIGHT, Icon};

/// `doc` rendered by svg-flat into a Slint image of `w × h` points at
/// HiDPI `scale`, in `color`.
fn svg_image(doc: Option<std::sync::Arc<SvgDocument>>, (w, h): (f32, f32), scale: f32, color: Color) -> Image {
    let Some(p) = doc.and_then(|d| icons::pixmap(&d, (w * scale) as u32, (h * scale) as u32, color)) else {
        return Image::default();
    };
    let mut buffer = SharedPixelBuffer::<Rgba8Pixel>::new(p.width(), p.height());
    let bytes = buffer.make_mut_bytes();
    let n = bytes.len().min(p.data().len());
    bytes[..n].copy_from_slice(&p.data()[..n]);
    Image::from_rgba8(buffer)
}

/// An icon as a Slint image of `side` points.
fn icon_image(icon: Icon, side: f32, scale: f32, color: Color) -> Image {
    svg_image(icon.document(), (side, side), scale, color)
}

slint::slint! {
    #[edition = "1.19"]

    export struct NavItem {
        label: string,
        index: int,
        selected: bool,
        icon: image,
        icon-on: image,
    }

    export struct Icons {
        logo: image,
        mark: image,
        chevron: image,
        replay: image,
        search: image,
        sun: image,
        moon: image,
        code: image,
        info: image,
        check: image,
        heading: image,
    }

    component NavButton inherits Rectangle {
        in property <NavItem> item;
        in property <bool> rail;
        callback activate(int);
        height: 32px;
        border-radius: 7px;
        background: item.selected ? #e2512a : (touch.has-hover ? #31353c : transparent);
        Image {
            x: 12px;
            width: 18px;
            height: 18px;
            source: item.selected ? item.icon-on : item.icon;
        }
        if !rail: Text {
            x: 40px;
            text: item.label;
            color: item.selected ? white : #cfd3dc;
            font-size: 13.5px;
            font-weight: item.selected ? 600 : 400;
            vertical-alignment: center;
        }
        touch := TouchArea { clicked => { root.activate(item.index); } }
    }

    component PillButton inherits Rectangle {
        in property <string> label;
        in property <bool> on;
        in property <color> idle;
        in property <color> ink;
        callback activate();
        height: 34px;
        min-width: text.preferred-width + 28px;
        border-radius: 8px;
        background: on ? #e2512a : (touch.has-hover ? idle.darker(0.06) : idle);
        text := Text {
            text: label;
            color: on ? white : ink;
            font-size: 13px;
            font-weight: 500;
            horizontal-alignment: center;
            vertical-alignment: center;
        }
        touch := TouchArea { clicked => { root.activate(); } }
    }

    export component PlaygroundWindow inherits Window {
        title: "chart-flat — Chart Playground (Slint)";
        min-width: 640px;
        min-height: 420px;
        preferred-width: 1280px;
        preferred-height: 800px;
        in property <Icons> icons;
        // Set from Rust from the window size (a binding on `width` would
        // loop through the layout).
        in property <bool> rail;
        in property <bool> compact;
        in property <bool> short;
        in property <bool> dark;
        in property <[NavItem]> charts;
        in property <[NavItem]> features;
        in property <[string]> variants;
        in property <int> variant-index;
        in property <[string]> crumbs;
        in property <string> heading;
        in property <string> subtitle;
        in property <string> code;
        in property <string> about;
        in property <[string]> checklist;
        in property <image> chart-image;
        out property <length> chart-width: chart-area.width;
        out property <length> chart-height: chart-area.height;
        callback select-example(int);
        callback select-variant(int);
        callback search-edited(string);
        callback toggle-theme();
        callback replay();
        callback pointer(length, length);
        callback pointer-left();
        callback chart-clicked(length, length);

        property <color> bg: dark ? #111216 : #f4f5f9;
        property <color> card: dark ? #191919 : #ffffff;
        property <color> line: dark ? #2c2f37 : #e3e5ec;
        property <color> ink: dark ? #efefef : #191919;
        property <color> muted: dark ? #9c9c9c : #666666;
        property <color> pill: dark ? #262931 : #eef0f5;

        background: bg;
        HorizontalLayout {
            Rectangle {
                width: rail ? 64px : 240px;
                background: #25282d;
                VerticalLayout {
                    padding: rail ? 8px : 12px;
                    spacing: 2px;
                    alignment: start;
                    Image {
                        height: rail ? 44px : 52px;
                        source: rail ? icons.mark : icons.logo;
                        image-fit: contain;
                        horizontal-alignment: left;
                    }
                    Rectangle { height: 8px; }
                    if !rail: Text { text: "CHARTS"; color: #8d939e; font-size: 11px; font-weight: 600; }
                    for item in charts: NavButton { item: item; rail: rail; activate(i) => { root.select-example(i); } }
                    Rectangle { height: 12px; }
                    if !rail: Text { text: "FEATURES"; color: #8d939e; font-size: 11px; font-weight: 600; }
                    for item in features: NavButton { item: item; rail: rail; activate(i) => { root.select-example(i); } }
                    Rectangle { height: 12px; }
                    if !rail: Text { text: "backend: Slint"; color: #8d939e; font-size: 11px; }
                }
            }
            VerticalLayout {
                Rectangle {
                    height: 64px;
                    background: card;
                    HorizontalLayout {
                        padding-left: 28px;
                        padding-right: 28px;
                        padding-top: 14px;
                        padding-bottom: 14px;
                        spacing: 12px;
                        Rectangle {
                            border-radius: 8px;
                            border-width: 1px;
                            border-color: search.has-focus ? #e2512a : line;
                            background: bg;
                            Text {
                                x: 36px;
                                text: search.text == "" ? "Search examples..." : "";
                                color: muted;
                                font-size: 13px;
                                vertical-alignment: center;
                                height: parent.height;
                            }
                            Image {
                                x: 10px;
                                width: 18px;
                                height: 18px;
                                source: icons.search;
                            }
                            search := TextInput {
                                x: 36px;
                                width: parent.width - 50px;
                                height: parent.height;
                                color: ink;
                                font-size: 13px;
                                vertical-alignment: center;
                                edited => { root.search-edited(self.text); }
                            }
                        }
                        Rectangle {
                            width: 76px;
                            border-radius: 18px;
                            background: pill;
                            Rectangle {
                                x: dark ? 40px : 4px;
                                y: 4px;
                                width: 32px;
                                height: parent.height - 8px;
                                border-radius: 14px;
                                background: card;
                            }
                            Image { x: 11px; width: 18px; height: 18px; source: icons.sun; }
                            Image { x: 47px; width: 18px; height: 18px; source: icons.moon; }
                            TouchArea { clicked => { root.toggle-theme(); } }
                        }
                    }
                }
                VerticalLayout {
                    padding: 28px;
                    padding-top: 14px;
                    spacing: 12px;
                    HorizontalLayout {
                        spacing: 6px;
                        alignment: start;
                        for c[k] in crumbs: HorizontalLayout {
                            spacing: 6px;
                            Text { text: c; color: muted; font-size: 12.5px; vertical-alignment: center; }
                            if k < 2: Image { width: 12px; source: icons.chevron; }
                        }
                    }
                    HorizontalLayout {
                        spacing: 12px;
                        alignment: start;
                        Image { width: 30px; height: 30px; source: icons.heading; }
                        Text { text: heading; color: ink; font-size: compact ? 22px : 26px; font-weight: 700; vertical-alignment: center; }
                    }
                    if !compact: Text { text: subtitle; color: muted; font-size: 13.5px; }
                    Rectangle {
                        background: card;
                        border-radius: 12px;
                        border-width: 1px;
                        border-color: line;
                        VerticalLayout {
                            padding: 14px;
                            spacing: 10px;
                            HorizontalLayout {
                                spacing: 8px;
                                for name[i] in variants: PillButton {
                                    label: name;
                                    on: i == variant-index;
                                    idle: pill;
                                    ink: ink;
                                    activate => { root.select-variant(i); }
                                }
                                Rectangle { horizontal-stretch: 1; }
                                Rectangle {
                                    width: 40px;
                                    height: 40px;
                                    border-radius: 8px;
                                    border-width: 1px;
                                    border-color: line;
                                    Image { width: 20px; height: 20px; source: icons.replay; }
                                    TouchArea { clicked => { root.replay(); } }
                                }
                            }
                            chart-area := Rectangle {
                                min-height: 160px;
                                vertical-stretch: 1;
                                Image {
                                    width: parent.width;
                                    height: parent.height;
                                    source: chart-image;
                                    image-fit: fill;
                                }
                                touch := TouchArea {
                                    moved => { root.pointer(self.mouse-x, self.mouse-y); }
                                    clicked => { root.chart-clicked(self.mouse-x, self.mouse-y); }
                                    changed has-hover => {
                                        if self.has-hover {
                                            root.pointer(self.mouse-x, self.mouse-y);
                                        } else {
                                            root.pointer-left();
                                        }
                                    }
                                }
                            }
                        }
                    }
                    if !compact: HorizontalLayout {
                        height: short ? 170px : 230px;
                        spacing: 16px;
                        Rectangle {
                            horizontal-stretch: 58;
                            background: #25282d;
                            border-radius: 10px;
                            VerticalLayout {
                                padding: 18px;
                                spacing: 12px;
                                alignment: start;
                                HorizontalLayout {
                                    spacing: 10px;
                                    alignment: start;
                                    Image { width: 18px; height: 18px; source: icons.code; }
                                    Text { text: "Code Example"; color: white; font-size: 15px; font-weight: 600; }
                                }
                                Text {
                                    text: code;
                                    color: #dcdfe4;
                                    font-family: "monospace";
                                    font-size: 12.5px;
                                }
                            }
                        }
                        Rectangle {
                            horizontal-stretch: 42;
                            background: card;
                            border-radius: 10px;
                            border-width: 1px;
                            border-color: line;
                            VerticalLayout {
                                padding: 18px;
                                spacing: 8px;
                                alignment: start;
                                HorizontalLayout {
                                    spacing: 10px;
                                    alignment: start;
                                    Image { width: 18px; height: 18px; source: icons.info; }
                                    Text { text: "About this example"; color: ink; font-size: 15px; font-weight: 600; }
                                }
                                Text { text: about; color: muted; font-size: 12.5px; wrap: word-wrap; }
                                Text { text: "Features demonstrated:"; color: ink; font-size: 12.5px; font-weight: 600; }
                                for f in checklist: HorizontalLayout {
                                    spacing: 8px;
                                    alignment: start;
                                    Image { width: 14px; height: 14px; source: icons.check; }
                                    Text { text: f; color: ink; font-size: 12.5px; }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

/// Runs the playground in a Slint window.
pub fn run() -> Result<(), Box<dyn Error>> {
    let ui = PlaygroundWindow::new()?;
    if let Some((w, h)) = crate::window_size() {
        ui.window().set_size(slint::LogicalSize::new(w as f32, h as f32));
    }
    let app = Rc::new(RefCell::new(App::new()));
    sync(&ui, &app.borrow());

    let weak = ui.as_weak();
    let on = |f: fn(&mut App)| {
        let (weak, app) = (weak.clone(), app.clone());
        move || {
            f(&mut app.borrow_mut());
            if let Some(ui) = weak.upgrade() {
                sync(&ui, &app.borrow());
            }
        }
    };
    ui.on_toggle_theme(on(App::toggle_theme));
    ui.on_replay(on(App::replay));
    {
        let (weak, app) = (weak.clone(), app.clone());
        ui.on_select_example(move |i| {
            app.borrow_mut().select(usize::try_from(i).unwrap_or(0));
            if let Some(ui) = weak.upgrade() {
                sync(&ui, &app.borrow());
            }
        });
    }
    {
        let (weak, app) = (weak.clone(), app.clone());
        ui.on_select_variant(move |i| {
            app.borrow_mut().select_variant(usize::try_from(i).unwrap_or(0));
            if let Some(ui) = weak.upgrade() {
                sync(&ui, &app.borrow());
            }
        });
    }
    {
        let (weak, app) = (weak.clone(), app.clone());
        ui.on_search_edited(move |text| {
            app.borrow_mut().set_search(&text);
            if let Some(ui) = weak.upgrade() {
                sync(&ui, &app.borrow());
            }
        });
    }
    // Pointer positions arrive in logical pixels; the chart is drawn in
    // physical ones.
    {
        let (weak, app) = (weak.clone(), app.clone());
        ui.on_pointer(move |x, y| {
            let s = weak.upgrade().map_or(1.0, |ui| ui.window().scale_factor());
            app.borrow_mut().pointer(Some((x * s, y * s)));
        });
    }
    {
        let app = app.clone();
        ui.on_pointer_left(move || app.borrow_mut().pointer(None));
    }
    {
        let (weak, app) = (weak.clone(), app.clone());
        ui.on_chart_clicked(move |x, y| {
            let s = weak.upgrade().map_or(1.0, |ui| ui.window().scale_factor());
            app.borrow_mut().click(x * s, y * s);
        });
    }

    // Animation, resizes and frames: one tick per display frame.
    let timer = Timer::default();
    let mut last = Instant::now();
    // `PLAYGROUND_SCREENSHOT=<png>`: save the window once the entry
    // animation is over, then quit (for docs and checks).
    let screenshot = std::env::var_os("PLAYGROUND_SCREENSHOT");
    let mut ticks = 0u32;
    timer.start(TimerMode::Repeated, Duration::from_millis(16), move || {
        let Some(ui) = weak.upgrade() else { return };
        ticks += 1;
        let size = ui.window().size().to_logical(ui.window().scale_factor());
        ui.set_rail(size.width < 900.0);
        ui.set_compact(size.height < 640.0);
        ui.set_short(size.height < 760.0);
        if let (Some(path), 90) = (&screenshot, ticks)
            && let Ok(shot) = ui.window().take_snapshot()
        {
            if let Some(p) =
                chart_flat::svg_flat::Pixmap::from_rgba(shot.width(), shot.height(), shot.as_bytes().to_vec())
            {
                let _ = std::fs::write(path, p.encode_png());
            }
            let _ = slint::quit_event_loop();
            return;
        }
        let s = ui.window().scale_factor();
        let (w, h) = (ui.get_chart_width() * s, ui.get_chart_height() * s);
        let mut app = app.borrow_mut();
        app.resize(w.max(1.0) as u32, h.max(1.0) as u32, s);
        let now = Instant::now();
        let due = app.tick(now.duration_since(last));
        last = now;
        if due {
            let frame = app.frame();
            let mut buffer = SharedPixelBuffer::<Rgba8Pixel>::new(frame.width(), frame.height());
            let bytes = buffer.make_mut_bytes();
            let n = bytes.len().min(frame.data().len());
            bytes[..n].copy_from_slice(&frame.data()[..n]);
            ui.set_chart_image(Image::from_rgba8(buffer));
        }
    });

    ui.run()?;
    Ok(())
}

/// Copies the app's chrome state into the window's properties.
fn sync(ui: &PlaygroundWindow, app: &App) {
    let scale = ui.window().scale_factor().max(1.0);
    let (ink, muted) = if app.dark {
        (Color::rgb(0xef, 0xef, 0xef), Color::rgb(0x9c, 0x9c, 0x9c))
    } else {
        (Color::rgb(0x19, 0x19, 0x19), Color::rgb(0x66, 0x66, 0x66))
    };
    let (sun, moon) = if app.dark {
        (muted, BRAND_ACCENT)
    } else {
        (BRAND_ACCENT, muted)
    };
    ui.set_icons(Icons {
        logo: svg_image(icons::logo(true), (200.0, 52.0), scale, BRAND_LIGHT),
        mark: svg_image(icons::mark(true), (44.0, 44.0), scale, BRAND_LIGHT),
        chevron: icon_image(Icon::ChevronRight, 12.0, scale, muted),
        replay: icon_image(Icon::Replay, 20.0, scale, ink),
        search: icon_image(Icon::Search, 18.0, scale, muted),
        sun: icon_image(Icon::Sun, 18.0, scale, sun),
        moon: icon_image(Icon::Moon, 18.0, scale, moon),
        code: icon_image(Icon::Code, 18.0, scale, Color::WHITE),
        info: icon_image(Icon::Info, 18.0, scale, ink),
        check: icon_image(Icon::Check, 14.0, scale, Color::rgb(0x00, 0x8a, 0x17)),
        heading: icon_image(app.current().icon, 30.0, scale, BRAND_ACCENT),
    });
    let nav = |section: Section| -> ModelRc<NavItem> {
        let items: Vec<NavItem> = app
            .visible(section)
            .into_iter()
            .map(|i| NavItem {
                icon: icon_image(app.examples[i].icon, 18.0, scale, Color::rgb(0xd5, 0xd8, 0xde)),
                icon_on: icon_image(app.examples[i].icon, 18.0, scale, Color::WHITE),
                label: app.examples[i].nav.into(),
                index: i32::try_from(i).unwrap_or(0),
                selected: i == app.example,
            })
            .collect();
        ModelRc::new(VecModel::from(items))
    };
    let e = app.current();
    let [section, nav_label, variant] = app.breadcrumb();
    ui.set_dark(app.dark);
    ui.set_charts(nav(Section::Charts));
    ui.set_features(nav(Section::Features));
    let names: Vec<SharedString> = e.variants.iter().map(|v| v.name.into()).collect();
    ui.set_variants(ModelRc::new(VecModel::from(names)));
    ui.set_variant_index(i32::try_from(app.variant).unwrap_or(0));
    let crumbs: Vec<SharedString> = [section, nav_label, variant].iter().map(|c| (*c).into()).collect();
    ui.set_crumbs(ModelRc::new(VecModel::from(crumbs)));
    ui.set_heading(e.title.into());
    ui.set_subtitle(e.subtitle.into());
    ui.set_code(app.code().into());
    ui.set_about(e.about.into());
    let checks: Vec<SharedString> = e.features.iter().map(|f| (*f).into()).collect();
    ui.set_checklist(ModelRc::new(VecModel::from(checks)));
}
