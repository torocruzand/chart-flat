//! Rust Charts — Chart Playground: every chart-flat chart type and feature,
//! interactive, on a choice of GUI backends.
//!
//! ```sh
//! cargo run --release                                                      # CPU (winit + softbuffer)
//! cargo run --release --no-default-features --features backend-egui
//! cargo run --release --no-default-features --features backend-slint
//! ```
//!
//! With several backend features enabled, pick one with `--backend cpu`,
//! `--backend egui` or `--backend slint` (the first enabled one otherwise).

#[cfg(not(any(feature = "backend-cpu", feature = "backend-egui", feature = "backend-slint")))]
compile_error!("enable at least one of the features backend-cpu, backend-egui, backend-slint");

mod app;
mod catalog;
#[cfg(any(feature = "backend-cpu", feature = "backend-egui"))]
mod code;
#[path = "../../../tests/support/vector_font.rs"]
mod vector_font;

#[cfg(feature = "backend-cpu")]
mod cpu;
#[cfg(feature = "backend-cpu")]
mod ui;

#[cfg(feature = "backend-egui")]
mod egui_app;

#[cfg(feature = "backend-slint")]
mod slint_app;

use std::error::Error;

/// The backends compiled in, in preference order.
const BACKENDS: &[&str] = &[
    #[cfg(feature = "backend-cpu")]
    "cpu",
    #[cfg(feature = "backend-egui")]
    "egui",
    #[cfg(feature = "backend-slint")]
    "slint",
];

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = std::env::args().collect();
    // `--snapshot <png> [example] [variant] [dark] [x y]`: render the CPU
    // UI headlessly (a 1280 × 860 window at 2×), for docs and checks.
    #[cfg(feature = "backend-cpu")]
    if let Some(at) = args.iter().position(|a| a == "--snapshot") {
        let arg = |k: usize| args.get(at + k).cloned().unwrap_or_default();
        let num = |k: usize| arg(k).parse::<usize>().unwrap_or(0);
        let float = |k: usize| arg(k).parse::<f32>().ok();
        let pointer = float(5).zip(float(6));
        return cpu::snapshot(&arg(1), (num(2), num(3)), (1280, 860, 2.0), arg(4) == "dark", pointer);
    }
    let chosen = args
        .windows(2)
        .find(|w| w.first().is_some_and(|a| a == "--backend"))
        .and_then(|w| w.get(1).cloned());
    let backend = match chosen {
        Some(b) if BACKENDS.contains(&b.as_str()) => b,
        Some(b) => return Err(format!("backend `{b}` is not compiled in (available: {})", BACKENDS.join(", ")).into()),
        None => BACKENDS
            .first()
            .map(|b| (*b).to_owned())
            .ok_or("no backend compiled in")?,
    };
    match backend.as_str() {
        #[cfg(feature = "backend-cpu")]
        "cpu" => cpu::run(),
        #[cfg(feature = "backend-egui")]
        "egui" => egui_app::run(),
        #[cfg(feature = "backend-slint")]
        "slint" => slint_app::run(),
        other => Err(format!("unknown backend `{other}`").into()),
    }
}
