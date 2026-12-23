//! Link settings for the desktop binary.

/// Main-thread stack size, matching the CLI's evaluation thread.
const STACK_BYTES: u32 = 16 * 1024 * 1024;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    // Worksheets are evaluated on the UI thread. Windows gives it 1 MiB by
    // default, which user functions overflow well before the recursion limit.
    let target = |name: &str| std::env::var(name).unwrap_or_default();
    if target("CARGO_CFG_TARGET_OS") == "windows" {
        let flag = match target("CARGO_CFG_TARGET_ENV").as_str() {
            "msvc" => "/STACK:",
            _ => "-Wl,--stack,",
        };
        println!("cargo:rustc-link-arg-bins={flag}{STACK_BYTES}");
    }
}
