//! LumaZine Desktop Application (`eframe` / `egui`), matching `LumaPrint` startup & KDE theming.
#![forbid(unsafe_code)]
#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::unimplemented,
        clippy::todo,
        clippy::unreachable
    )
)]

use lumazine_ui_egui::LumaZineApp;
use std::path::PathBuf;
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    let initial_project = args
        .iter()
        .skip(1)
        .find(|a| !a.starts_with('-'))
        .map(PathBuf::from);

    // Initialize language before the first frame (matching LumaPrint)
    LumaZineApp::init_language();

    let native_options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("LumaZine — Fine-Art Photo Zine & Booklet Studio")
            .with_app_id("de.colorcube.lumazine")
            .with_inner_size([1520.0, 960.0])
            .with_min_inner_size([1100.0, 720.0])
            .with_drag_and_drop(true),
        ..Default::default()
    };

    let res = eframe::run_native(
        "LumaZine",
        native_options,
        Box::new(move |cc| {
            let kde_typo = LumaZineApp::init_kde_theme(&cc.egui_ctx);
            let mut app = LumaZineApp::new();
            app.kde_typography = kde_typo;
            if let Some(path) = initial_project {
                app.open_project_file(path);
            }
            Ok(Box::new(app))
        }),
    );

    match res {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("LumaZine GUI error: {err}");
            ExitCode::FAILURE
        }
    }
}
