//! GNOME draws no title bar for Wayland windows, so winit has to do it.

/// The title bar comes from a feature of `winit`, which reaches the window only
/// while this crate and `eframe` use the same `winit`.
#[test]
fn the_title_bar_feature_reaches_the_window() {
    let lock = include_str!("../../../../Cargo.lock").replace("\r\n", "\n");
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

#[test]
fn an_open_file_is_shown_instead_of_opened_twice() {
    let dir = std::env::temp_dir().join(format!("mathcrab-open-twice-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let paths = ["a.mcrab", "b.mcrab"].map(|name| {
        let path = dir.join(name);
        let worksheet = mathcrab_document::Worksheet::new(name);
        let text = mathcrab_document::to_mcrab_string(&worksheet).unwrap();
        std::fs::write(&path, text).unwrap();
        path
    });
    let mut app = mathcrab_app::app::MathcrabApp::with_preferences_path(
        mathcrab_app::startup::StartupOptions::default(),
        None,
    );
    assert!(paths.iter().all(|path| app.open_path(path)));
    assert_eq!((app.tab_count(), app.active_tab_index()), (2, 1));
    assert!(app.open_path(dir.join(".").join("a.mcrab")));
    assert_eq!((app.tab_count(), app.active_tab_index()), (2, 0));
    assert!(!app.open_path(dir.join("c.mcrab")));
    let error = app.status_error().unwrap();
    assert!(
        error.ends_with("c.mcrab: the file was not found"),
        "{error}"
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn new_worksheets_are_numbered() {
    let mut app = mathcrab_app::app::MathcrabApp::with_preferences_path(
        mathcrab_app::startup::StartupOptions::default(),
        None,
    );
    let titles = |app: &mathcrab_app::app::MathcrabApp| -> Vec<String> {
        (0..app.tab_count())
            .filter_map(|tab| app.tab_title(tab))
            .collect()
    };
    app.new_blank();
    assert_eq!(titles(&app), ["Untitled"], "the unused tab is used");
    app.new_tab();
    app.new_tab();
    assert_eq!(titles(&app), ["Untitled", "Untitled 2", "Untitled 3"]);
    app.new_blank();
    assert_eq!(titles(&app), ["Untitled", "Untitled 2", "Untitled 3"]);
    app.switch_to_tab(1);
    app.request_close_tab(1);
    app.new_tab();
    assert_eq!(titles(&app), ["Untitled", "Untitled 3", "Untitled 2"]);
}
