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
    // Development aid: `--screenshot text|textpanel|menu-file|menu-view|menu-edit|menu-settings|image|layouts|styles|output <file.ppm> [photo]` shows the scene, saves it,
    // quits.
    let dev_shot = args.iter().position(|a| a == "--screenshot").and_then(|i| {
        Some((
            args.get(i + 1)?.clone(),
            args.get(i + 2)?.clone(),
            args.get(i + 3).map(PathBuf::from),
        ))
    });
    let initial_project = if dev_shot.is_some() {
        None
    } else {
        args.iter()
            .skip(1)
            .find(|a| !a.starts_with('-'))
            .map(PathBuf::from)
    };

    // Initialize language before the first frame (matching LumaPrint)
    LumaZineApp::init_language();

    let native_options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("LumaZine — Fine-Art Photo Zine & Booklet Studio")
            .with_app_id("de.colorcube.lumazine")
            .with_icon(lumazine_ui_egui::app_icon_data())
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
            if let Some((scene, path, photo)) = dev_shot {
                let scene = match scene.as_str() {
                    "image" => lumazine_ui_egui::DevShotScene::Image,
                    "textpanel" => lumazine_ui_egui::DevShotScene::TextPanel,
                    "menu-file" => lumazine_ui_egui::DevShotScene::Menu(0),
                    "menu-edit" => lumazine_ui_egui::DevShotScene::Menu(1),
                    "menu-view" => lumazine_ui_egui::DevShotScene::Menu(2),
                    "menu-pages" => lumazine_ui_egui::DevShotScene::Menu(3),
                    "menu-image" => lumazine_ui_egui::DevShotScene::Menu(4),
                    "menu-settings" => lumazine_ui_egui::DevShotScene::Menu(5),
                    "menu-help" => lumazine_ui_egui::DevShotScene::Menu(6),
                    "layouts" => lumazine_ui_egui::DevShotScene::Layouts,
                    "styles" => lumazine_ui_egui::DevShotScene::Styles,
                    "output" => lumazine_ui_egui::DevShotScene::Output,
                    "calibration" => lumazine_ui_egui::DevShotScene::Calibration,
                    "notices" => lumazine_ui_egui::DevShotScene::Notices,
                    _ => lumazine_ui_egui::DevShotScene::Text,
                };
                app.screenshot_and_quit(scene, PathBuf::from(path), photo);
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
