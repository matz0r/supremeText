// Release builds on Windows are GUI apps: don't open a console window.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod config;
mod document;
mod edit;
mod editor;
mod find;
mod highlight;
mod install;
mod instance;
mod live;
mod markdown;
mod minimap;
mod session;
mod style;
mod update;

use eframe::egui;
use std::path::PathBuf;

/// assets/icon.svg rendered as a PNG: the window icon, so a copy run
/// from the download shows it too, not only the installed one.
/// 128 px: X11 drops a 256 px icon (too big for winit's request), leaving none.
const ICON_PNG: &[u8] = include_bytes!("../assets/icon.png");

fn main() -> eframe::Result {
    let first = std::env::args_os().nth(1);
    let command = first.as_ref().and_then(|a| a.to_str());
    let result = match command {
        Some("--version") => {
            println!("{}", env!("CARGO_PKG_VERSION"));
            return Ok(());
        }
        // Same as the Install button, without starting the installed copy.
        Some("--install") => {
            install::install().map(|target| format!("Installed {}", target.display()))
        }
        Some("--update") => update::update_now().map(|version| match version {
            Some(version) => format!("Updated to {version}"),
            None => format!("{} is up to date", env!("CARGO_PKG_VERSION")),
        }),
        _ => return run(),
    };
    match result {
        Ok(message) => println!("{message}"),
        Err(e) => {
            eprintln!("supremetext: {e}");
            std::process::exit(1);
        }
    }
    Ok(())
}

fn run() -> eframe::Result {
    // Absolute: a running window has another working directory.
    let files: Vec<PathBuf> = std::env::args_os()
        .skip(1)
        .filter_map(|a| std::path::absolute(a).ok())
        .collect();
    let start = config::dir()
        .ok_or_else(|| "Can't find the user's config folder.".to_string())
        .and_then(|dir| Ok((instance::start(&dir, &files)?, dir)));
    let (instance, dir) = match start {
        Ok((instance::Start::First(instance), dir)) => (instance, dir),
        Ok((instance::Start::HandedOver, _)) => return Ok(()),
        Err(e) => {
            eprintln!("supremetext: {e}");
            rfd::MessageDialog::new()
                .set_level(rfd::MessageLevel::Error)
                .set_title("supremeText")
                .set_description(e)
                .show();
            std::process::exit(1);
        }
    };
    let icon = eframe::icon_data::from_png_bytes(ICON_PNG).expect("assets/icon.png is a valid PNG");
    eframe::run_native(
        "supremetext",
        eframe::NativeOptions {
            viewport: egui::ViewportBuilder::default()
                .with_title("supremeText")
                .with_app_id("supremetext")
                .with_inner_size([1280., 800.])
                .with_min_inner_size([720., 400.])
                .with_icon(icon),
            ..Default::default()
        },
        Box::new(|cc| {
            style::setup(&cc.egui_ctx);
            Ok(Box::new(app::App::new(&cc.egui_ctx, instance, dir, files)))
        }),
    )
}
