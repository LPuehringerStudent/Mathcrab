# Packaging

Platform files that are not part of the Rust build. The icons come from
`crates/mathcrab-app/assets/branding/icon/` (rebuild with `build_icons.py`).

## Linux (freedesktop)

Install for the current user:

```sh
ID=io.github.lpuehringerstudent.Mathcrab
ICONS=crates/mathcrab-app/assets/branding/icon
install -Dm644 packaging/linux/$ID.desktop ~/.local/share/applications/$ID.desktop
install -Dm644 packaging/linux/$ID.xml ~/.local/share/mime/packages/$ID.xml
install -Dm644 $ICONS/mathcrab.svg ~/.local/share/icons/hicolor/scalable/apps/$ID.svg
for s in 32 64 128 256 512; do
  install -Dm644 $ICONS/mathcrab-$s.png ~/.local/share/icons/hicolor/${s}x${s}/apps/$ID.png
done
update-mime-database ~/.local/share/mime
update-desktop-database ~/.local/share/applications
```

`mathcrab-app` must be on `PATH`. `StartupWMClass` matches the app id the binary sets (`mathcrab_app::branding::APP_ID`).

## Windows and macOS

`mathcrab.ico` and `mathcrab.icns` are ready for an installer or app bundle; no
installer exists yet.
