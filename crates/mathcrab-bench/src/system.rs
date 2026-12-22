//! Build, machine and memory information.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::report::Metadata;

/// Workspace root this binary was built from.
pub fn workspace_root() -> PathBuf {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    manifest.ancestors().nth(2).unwrap_or(manifest).into()
}

/// Describe the current build and machine.
pub fn metadata() -> Metadata {
    let release = !cfg!(debug_assertions);
    Metadata {
        git_sha: git(&["rev-parse", "HEAD"]).unwrap_or_else(|| "unknown".into()),
        git_dirty: git(&["status", "--porcelain", "--untracked-files=no"])
            .is_some_and(|status| !status.is_empty()),
        rustc: env!("MATHCRAB_BENCH_RUSTC").into(),
        profile: if release { "release" } else { "debug" }.into(),
        target: format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH),
        cpu: read_field("/proc/cpuinfo", "model name").unwrap_or_else(|| "unknown".into()),
        logical_cpus: std::thread::available_parallelism().map_or(1, usize::from),
        cpu_governor: read_trimmed("/sys/devices/system/cpu/cpu0/cpufreq/scaling_governor"),
        load_average_1m: read_trimmed("/proc/loadavg")
            .and_then(|text| text.split_whitespace().next()?.parse().ok()),
        timestamp_unix: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_secs()),
    }
}

fn git(args: &[&str]) -> Option<String> {
    let output = Command::new("git")
        .args(args)
        .current_dir(workspace_root())
        .output()
        .ok()?;
    let text = String::from_utf8(output.stdout).ok()?;
    output.status.success().then(|| text.trim().to_string())
}

fn read_trimmed(path: &str) -> Option<String> {
    Some(std::fs::read_to_string(path).ok()?.trim().to_string())
}

/// First `key : value` line of a `/proc` file.
fn read_field(path: &str, key: &str) -> Option<String> {
    let text = std::fs::read_to_string(path).ok()?;
    text.lines().find_map(|line| {
        let (name, value) = line.split_once(':')?;
        (name.trim() == key).then(|| value.trim().to_string())
    })
}

/// Restart peak-RSS tracking (Linux). Returns `false` when unsupported; the
/// peak would then include earlier benchmarks and must not be reported.
pub fn reset_peak_rss() -> bool {
    std::fs::write("/proc/self/clear_refs", "5").is_ok()
}

/// Peak resident set size (`VmHWM`) of this process.
pub fn peak_rss_kib() -> Option<u64> {
    read_field("/proc/self/status", "VmHWM")?
        .strip_suffix("kB")?
        .trim()
        .parse()
        .ok()
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[test]
    fn peak_rss_sees_a_large_allocation() {
        if !reset_peak_rss() {
            return; // Restricted /proc, e.g. inside some sandboxes.
        }
        let before = peak_rss_kib().unwrap();
        let block = std::hint::black_box(vec![1u8; 64 << 20]);
        let after = peak_rss_kib().unwrap();
        drop(block);
        assert!(after > before + 32 * 1024, "{before} -> {after} KiB");
    }
}
