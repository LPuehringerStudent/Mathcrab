//! GNOME draws no title bar for Wayland windows, so winit has to do it.

/// The title bar comes from a feature of `winit`, which reaches the window only
/// while this crate and `eframe` use the same `winit`.
#[test]
fn the_title_bar_feature_reaches_the_window() {
    let lock = include_str!("../../../Cargo.lock").replace("\r\n", "\n");
    let package = |name: &str| {
        let head = format!("[[package]]\nname = \"{name}\"\n");
        lock.split(&head)
            .skip(1)
            .map(|rest| rest.split("\n\n").next().unwrap_or_default())
            .collect::<Vec<_>>()
    };
    let winit = package("winit");
    assert_eq!(winit.len(), 1, "one winit for eframe and the title bar");
    assert!(winit[0].contains("\"sctk-adwaita\""), "{}", winit[0]);
}
