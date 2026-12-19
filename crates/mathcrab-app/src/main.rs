//! Mathcrab desktop application launcher.
//!
//! Use `mathcrab-app [--open] [path.mcrab]` to start the worksheet shell.

use std::ffi::OsString;
use std::process::ExitCode;

use mathcrab_app::app::MathcrabApp;
use mathcrab_app::startup::parse_args;

const USAGE: &str = "Usage: mathcrab-app [--open <path.mcrab> | <path.mcrab>]";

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

    let native_options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1200.0, 800.0])
            .with_title("Mathcrab"),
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
