//! Mathcrab desktop application launcher.
//!
//! Use `mathcrab-app [--open] [path.mcrab|path.mcdx]` to start the worksheet shell.

// Release builds must not open a console window next to the app on Windows.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::ffi::OsString;
use std::process::ExitCode;

use mathcrab_app::app::MathcrabApp;
use mathcrab_app::branding;
use mathcrab_app::startup::parse_args;

const USAGE: &str = "Usage: mathcrab-app [--open <path.mcrab|path.mcdx> | <path.mcrab|path.mcdx>]";

fn main() -> ExitCode {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    if let Some(first) = args.first() {
        let first = first.to_string_lossy();
        match first.as_ref() {
            "-h" | "--help" => {
                println!("{USAGE}");
                return ExitCode::SUCCESS;
            }
            "-V" | "--version" => {
                println!("mathcrab-app {}", env!("CARGO_PKG_VERSION"));
                return ExitCode::SUCCESS;
            }
            _ => {}
        }
    }

    let startup = match parse_args(args) {
        Ok(options) => options,
        Err(message) => {
            eprintln!("error: {message}\n{USAGE}");
            return ExitCode::from(2);
        }
    };

    mathcrab_app::system_fonts::preload_system_fonts();
    let mut viewport = egui::ViewportBuilder::default()
        .with_inner_size([1200.0, 800.0])
        .with_title("Mathcrab")
        .with_app_id(branding::APP_ID);
    match eframe::icon_data::from_png_bytes(branding::APP_ICON_PNG) {
        Ok(icon) => viewport = viewport.with_icon(icon),
        Err(error) => eprintln!("warning: app icon not loaded: {error}"),
    }
    let native_options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };

    let result = eframe::run_native(
        "Mathcrab",
        native_options,
        Box::new(move |_cc| Ok(Box::new(MathcrabApp::new(startup)))),
    );
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("failed to start Mathcrab desktop app: {error}");
            ExitCode::FAILURE
        }
    }
}
