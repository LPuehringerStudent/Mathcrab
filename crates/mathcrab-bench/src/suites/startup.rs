//! Process spawn and application start.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use mathcrab_app::app::MathcrabApp;
use mathcrab_app::domain::region_specs;
use mathcrab_app::startup::StartupOptions;
use mathcrab_document::from_mcrab_str;

use super::worksheet_e2e::evaluated_engine;
use super::{showcase_path, showcase_source, text};
use crate::runner::{Benchmark, timed, timed_with};
use crate::system::workspace_root;

const WORKSHEET: &str = "beam_deflection";

pub(super) fn benchmarks() -> Vec<Benchmark> {
    let mut benchmarks = Vec::new();
    for (name, subcommand) in [("version", "--version"), ("check", "check"), ("run", "run")] {
        let command = move |cli: &Path| {
            let mut command = Command::new(cli);
            command.arg(subcommand).stdout(Stdio::null());
            if subcommand != "--version" {
                command.arg(showcase_path(WORKSHEET));
            }
            command
        };
        // Evicting files from the page cache without root needs GNU `dd`.
        if cfg!(target_os = "linux") {
            benchmarks.push(Benchmark::child_process(
                format!("startup/cli_{name}_cold"),
                move || {
                    let cli = build_cli()?;
                    // Dirty pages cannot be evicted; flush the fresh binary.
                    std::fs::File::open(&cli)
                        .and_then(|file| file.sync_all())
                        .map_err(text)?;
                    let evicted = [cli.clone(), showcase_path(WORKSHEET)];
                    Ok(timed_with(
                        move || evicted.iter().try_for_each(|path| evict(path)),
                        move |()| succeed(&mut command(&cli)),
                    ))
                },
            ));
        }
        benchmarks.push(Benchmark::child_process(
            format!("startup/cli_{name}_warm"),
            move || {
                let cli = build_cli()?;
                Ok(timed(move || succeed(&mut command(&cli))))
            },
        ));
    }
    for (name, open) in [("blank", None), (WORKSHEET, Some(showcase_path(WORKSHEET)))] {
        let options = StartupOptions { open };
        let frame_options = options.clone();
        benchmarks.push(Benchmark::new(
            format!("startup/app_new/{name}"),
            move || {
                let profile = Profile::create()?;
                Ok(timed_with(|| Ok(()), move |()| profile.app(&options)))
            },
        ));
        benchmarks.push(Benchmark::new(
            format!("startup/app_first_frame/{name}"),
            move || {
                let profile = Profile::create()?;
                Ok(timed_with(move || profile.app(&frame_options), first_frame))
            },
        ));
    }
    benchmarks.push(Benchmark::new(
        format!("startup/load_and_first_eval/{WORKSHEET}"),
        || {
            let source = showcase_source(WORKSHEET)?;
            Ok(timed(move || {
                let worksheet = from_mcrab_str(&source).map_err(text)?;
                evaluated_engine(&worksheet, &region_specs(&worksheet, None))
            }))
        },
    ));
    benchmarks
}

/// Build the CLI next to this binary, so a stale one is never measured.
fn build_cli() -> Result<PathBuf, String> {
    let bench = std::env::current_exe().map_err(text)?;
    let directory = bench.parent().ok_or("no executable directory")?;
    let target = directory.parent().ok_or("no target directory")?;
    let mut cargo = Command::new(std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into()));
    cargo
        .args(["build", "--package", "mathcrab-cli", "--target-dir"])
        .arg(target)
        .current_dir(workspace_root());
    if !cfg!(debug_assertions) {
        cargo.arg("--release");
    }
    succeed(&mut cargo)?;
    Ok(directory.join(format!("mathcrab{}", std::env::consts::EXE_SUFFIX)))
}

fn succeed(command: &mut Command) -> Result<(), String> {
    let status = command
        .status()
        .map_err(|error| format!("{command:?}: {error}"))?;
    status
        .success()
        .then_some(())
        .ok_or_else(|| format!("{command:?}: {status}"))
}

/// Drop `path` from the page cache.
fn evict(path: &Path) -> Result<(), String> {
    let mut input = std::ffi::OsString::from("if=");
    input.push(path);
    succeed(
        Command::new("dd")
            .arg(input)
            .args(["iflag=nocache", "count=0", "status=none"]),
    )
}

/// Isolated preferences and recovery folder: real user settings must neither
/// influence the timing nor be modified.
struct Profile(PathBuf);

impl Profile {
    fn create() -> Result<Self, String> {
        let path = std::env::temp_dir().join(format!("mathcrab-bench-{}", std::process::id()));
        std::fs::create_dir_all(path.join("recovery")).map_err(text)?;
        Ok(Self(path))
    }

    fn app(&self, options: &StartupOptions) -> Result<MathcrabApp, String> {
        let app = MathcrabApp::with_paths(
            options.clone(),
            Some(self.0.join("preferences")),
            Some(self.0.join("recovery")),
        );
        match app.status_error() {
            Some(error) => Err(error.into()),
            None => Ok(app),
        }
    }
}

impl Drop for Profile {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// CPU side of the first painted frame: fonts, UI layout and tessellation.
fn first_frame(mut app: MathcrabApp) -> Result<impl Sized, String> {
    let context = egui::Context::default();
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1200.0, 800.0),
        )),
        ..Default::default()
    };
    let mut output = context.run_ui(input, |ui| app.show(ui));
    // No GPU uploads the textures; egui requires discarding them explicitly.
    output.textures_delta.clear();
    let primitives = context.tessellate(output.shapes, output.pixels_per_point);
    if primitives.is_empty() {
        return Err("the first frame painted nothing".into());
    }
    Ok((app, primitives, context))
}
