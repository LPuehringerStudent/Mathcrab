//! WP-93 headless app tests: direct `.mcdx` editing and saving.

use std::fs;
use std::io::Read;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use eframe::egui;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use mathcrab_app::app::MathcrabApp;
use mathcrab_app::domain::{Document, DocumentFormat, load_document};
use mathcrab_app::startup::StartupOptions;
use mathcrab_core::{Expr, Statement};
use mathcrab_document::{McdxWarning, McdxWarningKind, Position, RegionKind, Worksheet};

static NEXT_DIR: AtomicUsize = AtomicUsize::new(0);

fn temp_dir(label: &str) -> PathBuf {
    let id = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "mathcrab-app-wp93-{}-{label}-{id}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn push_u16(out: &mut Vec<u8>, value: u16) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn push_u32(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &byte in data {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

/// Minimal stored (uncompressed) ZIP builder for test fixtures.
fn stored_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut central = Vec::new();
    for &(name, data) in entries {
        let name_bytes = name.as_bytes();
        let offset = out.len() as u32;
        let crc = crc32(data);
        let size = data.len() as u32;
        push_u32(&mut out, 0x0403_4b50);
        push_u16(&mut out, 20);
        push_u16(&mut out, 0);
        push_u16(&mut out, 0);
        push_u16(&mut out, 0);
        push_u16(&mut out, 0);
        push_u32(&mut out, crc);
        push_u32(&mut out, size);
        push_u32(&mut out, size);
        push_u16(&mut out, name_bytes.len() as u16);
        push_u16(&mut out, 0);
        out.extend_from_slice(name_bytes);
        out.extend_from_slice(data);

        push_u32(&mut central, 0x0201_4b50);
        push_u16(&mut central, 20);
        push_u16(&mut central, 20);
        push_u16(&mut central, 0);
        push_u16(&mut central, 0);
        push_u16(&mut central, 0);
        push_u16(&mut central, 0);
        push_u32(&mut central, crc);
        push_u32(&mut central, size);
        push_u32(&mut central, size);
        push_u16(&mut central, name_bytes.len() as u16);
        push_u16(&mut central, 0);
        push_u16(&mut central, 0);
        push_u16(&mut central, 0);
        push_u16(&mut central, 0);
        push_u32(&mut central, 0);
        push_u32(&mut central, offset);
        central.extend_from_slice(name_bytes);
    }
    let central_offset = out.len() as u32;
    let central_size = central.len() as u32;
    out.extend_from_slice(&central);
    push_u32(&mut out, 0x0605_4b50);
    push_u16(&mut out, 0);
    push_u16(&mut out, 0);
    push_u16(&mut out, entries.len() as u16);
    push_u16(&mut out, entries.len() as u16);
    push_u32(&mut out, central_size);
    push_u32(&mut out, central_offset);
    push_u16(&mut out, 0);
    out
}

fn read_u16(bytes: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes([bytes[offset], bytes[offset + 1]])
}

fn read_u32(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes([
        bytes[offset],
        bytes[offset + 1],
        bytes[offset + 2],
        bytes[offset + 3],
    ])
}

fn zip_entries(bytes: &[u8]) -> std::collections::HashMap<String, Vec<u8>> {
    let eocd = (0..bytes.len().saturating_sub(21))
        .rev()
        .find(|&offset| read_u32(bytes, offset) == 0x0605_4b50)
        .expect("zip EOCD");
    let count = usize::from(read_u16(bytes, eocd + 10));
    let mut offset = read_u32(bytes, eocd + 16) as usize;
    let mut entries = std::collections::HashMap::new();
    for _ in 0..count {
        assert_eq!(read_u32(bytes, offset), 0x0201_4b50);
        let method = read_u16(bytes, offset + 10);
        let compressed_size = read_u32(bytes, offset + 20) as usize;
        let name_len = usize::from(read_u16(bytes, offset + 28));
        let extra_len = usize::from(read_u16(bytes, offset + 30));
        let comment_len = usize::from(read_u16(bytes, offset + 32));
        let local_offset = read_u32(bytes, offset + 42) as usize;
        let name = String::from_utf8(bytes[offset + 46..offset + 46 + name_len].to_vec()).unwrap();
        let local_name_len = usize::from(read_u16(bytes, local_offset + 26));
        let local_extra_len = usize::from(read_u16(bytes, local_offset + 28));
        let data_start = local_offset + 30 + local_name_len + local_extra_len;
        let compressed = &bytes[data_start..data_start + compressed_size];
        let data = match method {
            0 => compressed.to_vec(),
            8 => {
                let mut decoder = flate2::read::DeflateDecoder::new(compressed);
                let mut out = Vec::new();
                decoder.read_to_end(&mut out).unwrap();
                out
            }
            other => panic!("unsupported zip method {other}"),
        };
        entries.insert(name, data);
        offset += 46 + name_len + extra_len + comment_len;
    }
    entries
}

fn clean_mcdx() -> Vec<u8> {
    let worksheet = r#"<?xml version="1.0" encoding="UTF-8"?>
<worksheet xmlns="http://schemas.mathsoft.com/worksheet50"
           xmlns:ml="http://schemas.mathsoft.com/math50">
  <regions>
    <region region-id="0" top="18" left="9">
      <math><ml:define><ml:id>x</ml:id><ml:real>6</ml:real></ml:define></math>
    </region>
    <region region-id="1" top="54" left="9">
      <math><ml:eval><ml:apply><ml:mult/><ml:id>x</ml:id><ml:real>7</ml:real></ml:apply></ml:eval></math>
    </region>
  </regions>
</worksheet>"#;
    stored_zip(&[
        (
            "[Content_Types].xml",
            br#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="png" ContentType="image/png"/><Override PartName="/custom/thing.xml" ContentType="application/x-custom"/></Types>"#,
        ),
        ("mathcad/worksheet.xml", worksheet.as_bytes()),
        ("mathcad/media/picture1.png", b"png-bytes"),
        ("mathcad/excel/excel1.ole", b"excel-payload"),
        ("docProps/core.xml", b"<coreProperties/>"),
        ("custom/thing.xml", b"<thing/>"),
    ])
}

fn warning_mcdx() -> Vec<u8> {
    let worksheet = r#"<?xml version="1.0" encoding="UTF-8"?>
<worksheet xmlns="http://schemas.mathsoft.com/worksheet50"
           xmlns:ml="http://schemas.mathsoft.com/math50">
  <regions>
    <region region-id="0" top="18" left="9">
      <math><ml:define><ml:id>x</ml:id><ml:real>6</ml:real></ml:define></math>
    </region>
    <region region-id="3" top="126" left="9">
      <excelComponent resultRef="9"><regions/></excelComponent>
    </region>
  </regions>
</worksheet>"#;
    stored_zip(&[
        (
            "[Content_Types].xml",
            br#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="png" ContentType="image/png"/></Types>"#,
        ),
        ("mathcad/worksheet.xml", worksheet.as_bytes()),
        ("mathcad/media/keep.png", b"keep-me"),
    ])
}

fn build_harness(app: MathcrabApp) -> Harness<'static, MathcrabApp> {
    let mut harness = Harness::builder()
        .with_size(egui::vec2(1200.0, 900.0))
        .with_pixels_per_point(2.0)
        .with_max_steps(16)
        .allow_missing_glyphs()
        .build_ui_state(
            |ui, app: &mut MathcrabApp| {
                app.show(ui);
            },
            app,
        );
    harness.run();
    harness
}

fn open_mcdx(path: PathBuf) -> MathcrabApp {
    let parent = path
        .parent()
        .unwrap_or_else(|| std::path::Path::new("."))
        .to_path_buf();
    let app = MathcrabApp::with_paths(
        StartupOptions { open: Some(path) },
        Some(parent.join("preferences.conf")),
        Some(parent.join("recovery")),
    );
    assert!(
        app.status_error().is_none(),
        "error: {:?}",
        app.status_error()
    );
    app
}

#[test]
fn opening_mcdx_preserves_path_format_and_original_bytes() {
    let dir = temp_dir("open");
    let path = dir.join("sheet.mcdx");
    let raw = clean_mcdx();
    fs::write(&path, &raw).unwrap();
    let doc = load_document(&path).unwrap();
    assert_eq!(doc.path.as_deref(), Some(path.as_path()));
    assert_eq!(doc.format, DocumentFormat::Mcdx);
    assert_eq!(doc.original_mcdx_bytes.as_deref(), Some(raw.as_slice()));
    assert!(doc.warnings().is_empty());
    assert!(doc.needs_mcdx_save_warning().is_none());
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn mctx_template_still_opens_untitled() {
    let dir = temp_dir("template");
    let path = dir.join("template.mctx");
    fs::write(&path, clean_mcdx()).unwrap();
    let doc = load_document(&path).unwrap();
    assert!(doc.path.is_none());
    assert_eq!(doc.format, DocumentFormat::Mcrab);
    assert!(doc.original_mcdx_bytes.is_none());
    assert_eq!(doc.imported_from.as_deref(), Some(path.as_path()));
    assert_eq!(doc.worksheet.regions().len(), 2);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn clean_mcdx_save_writes_directly_without_dialog_and_preserves_entries() {
    let dir = temp_dir("clean-save");
    let path = dir.join("sheet.mcdx");
    fs::write(&path, clean_mcdx()).unwrap();
    let app = open_mcdx(path.clone());
    assert!(!app.mcdx_save_dialog_open());
    let mut harness = build_harness(app);
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::S);
    harness.run();
    assert!(!harness.state().mcdx_save_dialog_open());
    assert_eq!(harness.state().document().format, DocumentFormat::Mcdx);
    assert_eq!(
        harness.state().document().path.as_deref(),
        Some(path.as_path())
    );
    assert!(!harness.state().document().dirty);

    let entries = zip_entries(&fs::read(&path).unwrap());
    assert_eq!(entries["mathcad/media/picture1.png"], b"png-bytes");
    assert_eq!(entries["mathcad/excel/excel1.ole"], b"excel-payload");
    assert_eq!(entries["docProps/core.xml"], b"<coreProperties/>");
    assert_eq!(entries["custom/thing.xml"], b"<thing/>");
    let content_types = String::from_utf8(entries["[Content_Types].xml"].clone()).unwrap();
    assert!(content_types.contains("application/x-custom"));
    assert!(content_types.contains("image/png"));

    let reloaded = load_document(&path).unwrap();
    assert_eq!(reloaded.worksheet.regions().len(), 2);
    assert_eq!(
        reloaded.worksheet.regions()[0].kind,
        RegionKind::Math(Statement::Define {
            name: "x".into(),
            expr: Expr::Number(6.0),
        })
    );
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn warning_mcdx_prompts_once_and_save_anyway_writes_same_file() {
    let dir = temp_dir("warn-save");
    let path = dir.join("warn.mcdx");
    fs::write(&path, warning_mcdx()).unwrap();
    let app = open_mcdx(path.clone());
    let original = fs::read(&path).unwrap();

    let mut harness = build_harness(app);
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::S);
    harness.run();
    assert!(harness.state().mcdx_save_dialog_open());
    let reason = harness
        .state()
        .mcdx_save_dialog_reason()
        .expect("dialog reason")
        .to_string();
    assert!(reason.contains("conversion warning"), "reason: {reason}");
    // The modal offers three clear choices.
    let _ = harness.get_by_label_contains("Save to .mcdx anyway");
    let _ = harness.get_by_label_contains("Save as .mcrab...");
    let _ = harness.get_by_label_contains("Cancel");
    harness
        .get_by_label_contains("Save to .mcdx anyway")
        .click();
    harness.run();

    let app = harness.state();
    assert!(!app.mcdx_save_dialog_open());
    assert_eq!(app.document().format, DocumentFormat::Mcdx);
    assert_eq!(app.document().path.as_deref(), Some(path.as_path()));
    assert!(app.document().mcdx_save_confirmed);
    assert!(!app.document().dirty);
    let saved = fs::read(&path).unwrap();
    assert_ne!(saved, original);
    let entries = zip_entries(&saved);
    assert_eq!(entries["mathcad/media/keep.png"], b"keep-me");
    let reloaded = load_document(&path).unwrap();
    assert_eq!(reloaded.worksheet.regions().len(), 1);
    assert!(reloaded.warnings().is_empty());

    // The warning is one-time per document/tab.
    assert!(harness.state_mut().save());
    assert!(!harness.state().mcdx_save_dialog_open());
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn cancelling_mcdx_save_warning_leaves_file_untouched() {
    let dir = temp_dir("cancel");
    let path = dir.join("warn.mcdx");
    fs::write(&path, warning_mcdx()).unwrap();
    let original = fs::read(&path).unwrap();
    let mut app = open_mcdx(path.clone());
    assert!(!app.save());
    assert!(app.cancel_mcdx_save_warning());
    assert!(!app.mcdx_save_dialog_open());
    assert_eq!(fs::read(&path).unwrap(), original);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn needs_mcdx_save_warning_tracks_conversion_and_mathcrab_only_state() {
    let mut doc = Document::new_blank();
    doc.format = DocumentFormat::Mcdx;
    doc.path = Some(PathBuf::from("sheet.mcdx"));
    assert!(doc.needs_mcdx_save_warning().is_none());

    doc.warnings.push(McdxWarning {
        region_id: Some("3".into()),
        kind: McdxWarningKind::UnsupportedControl,
        element: "excelComponent".into(),
        message: "skipped".into(),
    });
    let reason = doc.needs_mcdx_save_warning().expect("warning reason");
    assert!(reason.contains("conversion warning"), "reason: {reason}");
    doc.mcdx_save_confirmed = true;
    assert!(doc.needs_mcdx_save_warning().is_none());

    let mut clean = Document::new_blank();
    clean.format = DocumentFormat::Mcdx;
    clean.path = Some(PathBuf::from("sheet.mcdx"));
    clean.worksheet.add(
        Position { x: 10.0, y: 10.0 },
        RegionKind::Control(mathcrab_document::ControlRegion {
            variable: "s".into(),
            label: "S".into(),
            hide_name: false,
            kind: mathcrab_document::ControlKind::Slider {
                min: 0.0,
                max: 10.0,
                step: 1.0,
                orientation: mathcrab_document::SliderOrientation::Horizontal,
                value: 5.0,
                unit: None,
            },
        }),
    );
    let reason = clean.needs_mcdx_save_warning().expect("lossy reason");
    assert!(reason.contains("control"), "reason: {reason}");
}

#[test]
fn save_as_mcrab_switches_document_format_and_keeps_mcdx_untouched() {
    let dir = temp_dir("save-as");
    let path = dir.join("sheet.mcdx");
    let original = clean_mcdx();
    fs::write(&path, &original).unwrap();
    let mut app = open_mcdx(path.clone());
    let mcrab_path = dir.join("copy.mcrab");
    assert!(app.save_to_path(&mcrab_path));
    assert_eq!(app.document().format, DocumentFormat::Mcrab);
    assert_eq!(app.document().path.as_deref(), Some(mcrab_path.as_path()));
    assert!(app.document().original_mcdx_bytes.is_none());
    assert!(app.document().needs_mcdx_save_warning().is_none());
    assert_eq!(fs::read(&path).unwrap(), original);
    assert!(app.save());
    assert!(
        fs::read_to_string(&mcrab_path)
            .unwrap()
            .contains("\"format\": \"mathcrab.worksheet\"")
    );
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn save_as_mcdx_from_mcrab_is_supported_and_sets_format() {
    let dir = temp_dir("save-mcdx");
    let mut ws = Worksheet::new("Sheet");
    ws.add(
        Position { x: 72.0, y: 72.0 },
        RegionKind::Math(Statement::Evaluate(Expr::Number(7.0))),
    );
    let mcrab_path = dir.join("source.mcrab");
    fs::write(
        &mcrab_path,
        mathcrab_document::to_mcrab_string(&ws).unwrap(),
    )
    .unwrap();
    let mut app = MathcrabApp::with_paths(
        StartupOptions {
            open: Some(mcrab_path),
        },
        Some(dir.join("preferences.conf")),
        Some(dir.join("recovery")),
    );
    assert_eq!(app.document().format, DocumentFormat::Mcrab);
    let mcdx_path = dir.join("written.mcdx");
    assert!(app.save_to_path(&mcdx_path));
    assert_eq!(app.document().format, DocumentFormat::Mcdx);
    assert_eq!(app.document().path.as_deref(), Some(mcdx_path.as_path()));
    assert!(app.document().original_mcdx_bytes.is_some());
    assert!(load_document(&mcdx_path).is_ok());
    let _ = fs::remove_dir_all(dir);
}
