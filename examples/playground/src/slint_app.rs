//! The Slint backend: a native Slint window (sidebar, search, theme switch,
//! variant pills, code and about panels) presenting the chart-flat frame
//! as an image and forwarding pointer moves and clicks to it.

use std::cell::RefCell;
use std::error::Error;
use std::rc::Rc;
use std::time::{Duration, Instant};

use slint::{ComponentHandle, Image, ModelRc, Rgba8Pixel, SharedPixelBuffer, SharedString, Timer, TimerMode, VecModel};

use crate::app::App;
use crate::catalog::Section;

slint::slint! {
    #[edition = "1.19"]

    export struct NavItem {
        label: string,
        index: int,
        selected: bool,
    }

    component NavButton inherits Rectangle {
        in property <NavItem> item;
        callback activate(int);
        height: 32px;
        border-radius: 7px;
        background: item.selected ? #257de0 : (touch.has-hover ? #2a2e39 : transparent);
        Text {
            x: 14px;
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
        background: on ? #257de0 : (touch.has-hover ? idle.darker(0.06) : idle);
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
        title: "Rust Charts — Chart Playground (Slint)";
        min-width: 1100px;
        min-height: 780px;
        in property <bool> dark;
        in property <[NavItem]> charts;
        in property <[NavItem]> features;
        in property <[string]> variants;
        in property <int> variant-index;
        in property <string> breadcrumb;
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
                width: 240px;
                background: #1f222b;
                VerticalLayout {
                    padding: 12px;
                    spacing: 2px;
                    alignment: start;
                    HorizontalLayout {
                        padding: 10px;
                        spacing: 10px;
                        Rectangle {
                            width: 30px;
                            height: 30px;
                            Rectangle { x: 0px; y: 16px; width: 6px; height: 14px; border-radius: 2px; background: #257de0; }
                            Rectangle { x: 9px; y: 8px; width: 6px; height: 22px; border-radius: 2px; background: #257de0; }
                            Rectangle { x: 18px; y: 0px; width: 6px; height: 30px; border-radius: 2px; background: #257de0; }
                        }
                        VerticalLayout {
                            Text { text: "Rust Charts"; color: white; font-size: 18px; font-weight: 700; }
                            Text { text: "Chart Playground v0.1.0"; color: #8b919e; font-size: 11px; }
                        }
                    }
                    Text { text: "CHARTS"; color: #8b919e; font-size: 11px; font-weight: 600; }
                    for item in charts: NavButton { item: item; activate(i) => { root.select-example(i); } }
                    Rectangle { height: 12px; }
                    Text { text: "FEATURES"; color: #8b919e; font-size: 11px; font-weight: 600; }
                    for item in features: NavButton { item: item; activate(i) => { root.select-example(i); } }
                    Rectangle { height: 12px; }
                    Text { text: "backend: Slint"; color: #8b919e; font-size: 11px; }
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
                            border-color: search.has-focus ? #257de0 : line;
                            background: bg;
                            Text {
                                x: 14px;
                                text: search.text == "" ? "Search examples..." : "";
                                color: muted;
                                font-size: 13px;
                                vertical-alignment: center;
                                height: parent.height;
                            }
                            search := TextInput {
                                x: 14px;
                                width: parent.width - 28px;
                                height: parent.height;
                                color: ink;
                                font-size: 13px;
                                vertical-alignment: center;
                                edited => { root.search-edited(self.text); }
                            }
                        }
                        PillButton {
                            width: 110px;
                            label: dark ? "Light mode" : "Dark mode";
                            idle: pill;
                            ink: ink;
                            activate => { root.toggle-theme(); }
                        }
                    }
                }
                VerticalLayout {
                    padding: 28px;
                    padding-top: 14px;
                    spacing: 12px;
                    Text { text: breadcrumb; color: muted; font-size: 12.5px; }
                    Text { text: heading; color: ink; font-size: 26px; font-weight: 700; }
                    Text { text: subtitle; color: muted; font-size: 13.5px; }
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
                                PillButton {
                                    width: 90px;
                                    label: "Replay";
                                    idle: pill;
                                    ink: ink;
                                    activate => { root.replay(); }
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
                    HorizontalLayout {
                        height: 230px;
                        spacing: 16px;
                        Rectangle {
                            horizontal-stretch: 58;
                            background: #1f222b;
                            border-radius: 10px;
                            VerticalLayout {
                                padding: 18px;
                                spacing: 12px;
                                alignment: start;
                                Text { text: "</>  Code Example"; color: white; font-size: 15px; font-weight: 600; }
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
                                Text { text: "About this example"; color: ink; font-size: 15px; font-weight: 600; }
                                Text { text: about; color: muted; font-size: 12.5px; wrap: word-wrap; }
                                Text { text: "Features demonstrated:"; color: ink; font-size: 12.5px; font-weight: 600; }
                                for f in checklist: Text { text: "+  " + f; color: ink; font-size: 12.5px; }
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
    let nav = |section: Section| -> ModelRc<NavItem> {
        let items: Vec<NavItem> = app
            .visible(section)
            .into_iter()
            .map(|i| NavItem {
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
    ui.set_breadcrumb(format!("{section}  >  {nav_label}  >  {variant}").into());
    ui.set_heading(e.title.into());
    ui.set_subtitle(e.subtitle.into());
    ui.set_code(app.code().into());
    ui.set_about(e.about.into());
    let checks: Vec<SharedString> = e.features.iter().map(|f| (*f).into()).collect();
    ui.set_checklist(ModelRc::new(VecModel::from(checks)));
}
