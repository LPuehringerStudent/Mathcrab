//! WP-43 headless app test: open a synthetic `.mcdx` directly, evaluate it,
//! show partial-conversion warnings, save it as `.mcrab`, and export HTML,
//! RTF, and PDF.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use mathcrab_app::app::MathcrabApp;
use mathcrab_app::export::PageSelection;
use mathcrab_app::startup::StartupOptions;

static NEXT_DIR: AtomicUsize = AtomicUsize::new(0);

fn temp_dir(label: &str) -> PathBuf {
    let id = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "mathcrab-app-wp43-{}-{label}-{id}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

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
        push_u16(&mut out, 0x0021);
        push_u32(&mut out, crc);
        push_u32(&mut out, size);
        push_u32(&mut out, size);
        push_u16(&mut out, name_bytes.len() as u16);
        push_u16(&mut out, 0);
        out.extend_from_slice(name_bytes);
        out.extend_from_slice(data);

        push_u32(&mut central, 0x0201_4b50);
        push_u16(&mut central, 0x031e);
        push_u16(&mut central, 20);
        push_u16(&mut central, 0);
        push_u16(&mut central, 0);
        push_u16(&mut central, 0);
        push_u16(&mut central, 0x0021);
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

fn synthetic_mcdx() -> Vec<u8> {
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
    <region region-id="2" top="90" left="9">
      <text><FlowDocument xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation">
        <Paragraph><Run FontWeight="Bold">WP-43 imported note</Run></Paragraph>
      </FlowDocument></text>
    </region>
    <region region-id="3" top="126" left="9">
      <excelComponent resultRef="9"><regions/></excelComponent>
    </region>
  </regions>
</worksheet>"#;
    stored_zip(&[
        (
            "[Content_Types].xml",
            br#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"/>"#,
        ),
        ("mathcad/worksheet.xml", worksheet.as_bytes()),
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

fn assert_valid_pdf(bytes: &[u8]) {
    assert!(bytes.starts_with(b"%PDF-"), "missing PDF header");
    assert!(
        String::from_utf8_lossy(bytes).trim_end().ends_with("%%EOF"),
        "missing PDF trailer"
    );
}

fn assert_valid_html(text: &str) {
    assert!(text.starts_with("<!DOCTYPE html>"), "missing doctype");
    assert!(text.contains("<math xmlns=\"http://www.w3.org/1998/Math/MathML\""));
    assert!(text.contains("WP-43 imported note"));
    assert!(text.trim_end().ends_with("</html>"));
}

fn assert_valid_rtf(text: &str) {
    assert!(text.starts_with("{\\rtf1"), "missing RTF header");
    assert!(text.contains("WP-43 imported note"));
    assert!(text.contains("42"));
    assert!(text.trim_end().ends_with('}'));
}

#[test]
fn opens_mcdx_evaluates_warns_saves_and_exports_html_rtf_and_pdf() {
    let dir = temp_dir("open-export");
    let mcdx_path = dir.join("sample.mcdx");
    fs::write(&mcdx_path, synthetic_mcdx()).unwrap();

    let app = MathcrabApp::with_paths(
        StartupOptions {
            open: Some(mcdx_path.clone()),
        },
        Some(dir.join("preferences.conf")),
        Some(dir.join("recovery")),
    );
    assert!(
        app.status_error().is_none(),
        "error: {:?}",
        app.status_error()
    );
    // `.mcdx` worksheets keep their path and format so Ctrl+S saves back.
    assert_eq!(app.document().path.as_deref(), Some(mcdx_path.as_path()));
    assert_eq!(
        app.document().format,
        mathcrab_app::domain::DocumentFormat::Mcdx
    );
    assert!(app.document().original_mcdx_bytes.is_some());
    assert_eq!(app.document().worksheet.regions().len(), 3);
    assert_eq!(app.document().warnings().len(), 1);
    assert_eq!(app.document().warnings()[0].element, "excelComponent");
    let notice = app.status_notice().expect("open notice");
    assert!(notice.contains("Opened sample.mcdx"), "notice: {notice}");
    assert!(notice.contains("conversion warning"), "notice: {notice}");
    assert!(notice.contains("excelComponent"), "notice: {notice}");
    assert!(notice.contains(".mcdx"), "notice: {notice}");

    let mut harness = build_harness(app);
    // Evaluated math result is visible in the live worksheet.
    let math = harness.get_by_label_contains("Math region 1:");
    let label = math.accesskit_node().label().unwrap().to_string();
    assert!(label.contains("= 42"), "math label: {label}");
    // Warning banner is exposed through AccessKit without blocking editing.
    let banner = harness.get_by_label_contains("Opened sample.mcdx");
    let value = banner.accesskit_node().value().unwrap().to_string();
    assert!(value.contains("conversion warning"), "banner: {value}");

    // Export through the File menu (override path) to prove UI wiring.
    let html_path = dir.join("exported.html");
    harness
        .state_mut()
        .set_export_path_override(Some(html_path.clone()));
    harness.get_by_label("File").click();
    harness.run();
    harness.get_by_label("Export HTML…").click();
    harness.run();
    let html = fs::read_to_string(&html_path).unwrap();
    assert_valid_html(&html);
    let notice = harness.state().status_notice().expect("HTML notice");
    assert!(notice.contains("Exported HTML"), "notice: {notice}");

    let rtf_path = dir.join("exported.rtf");
    harness
        .state_mut()
        .set_export_path_override(Some(rtf_path.clone()));
    harness.get_by_label("File").click();
    harness.run();
    harness.get_by_label("Export RTF…").click();
    harness.run();
    let rtf = fs::read_to_string(&rtf_path).unwrap();
    assert_valid_rtf(&rtf);
    let notice = harness.state().status_notice().expect("RTF notice");
    assert!(notice.contains("Exported RTF"), "notice: {notice}");

    // Direct file export helpers and PDF bytes also work on the imported sheet.
    assert!(harness.state_mut().export_html_to_path(&html_path));
    assert!(harness.state_mut().export_rtf_to_path(&rtf_path));
    let pdf = harness
        .state_mut()
        .export_pdf_bytes(PageSelection::AllPages)
        .expect("PDF export");
    assert_valid_pdf(&pdf);

    // Save the imported worksheet as a native `.mcrab` document.
    let mcrab_path = dir.join("saved.mcrab");
    assert!(harness.state_mut().save_to_path(&mcrab_path));
    assert_eq!(
        harness.state().document().path.as_deref(),
        Some(mcrab_path.as_path())
    );
    assert_eq!(
        harness.state().document().format,
        mathcrab_app::domain::DocumentFormat::Mcrab
    );
    assert!(!harness.state().document().dirty);
    let saved = fs::read_to_string(&mcrab_path).unwrap();
    assert!(
        saved.contains("\"format\": \"mathcrab.worksheet\""),
        "saved={saved}"
    );
    // Reloading the saved worksheet preserves regions without mcdx warnings.
    let loaded = mathcrab_app::domain::load_document(&mcrab_path).expect("reload saved mcrab");
    assert_eq!(loaded.worksheet.regions().len(), 3);
    assert!(loaded.warnings().is_empty());

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn drag_and_drop_accepts_mcdx_and_rejects_other_extensions() {
    let dir = temp_dir("drop");
    let mcdx_path = dir.join("dropped.MCDX");
    fs::write(&mcdx_path, synthetic_mcdx()).unwrap();
    let mut app = MathcrabApp::with_paths(
        StartupOptions::default(),
        Some(dir.join("preferences.conf")),
        Some(dir.join("recovery")),
    );
    app.drop_path(&mcdx_path);
    assert!(
        app.status_error().is_none(),
        "error: {:?}",
        app.status_error()
    );
    assert_eq!(app.document().worksheet.regions().len(), 3);
    assert!(app.status_notice().unwrap().contains("Opened dropped.MCDX"));

    let other = dir.join("notes.txt");
    fs::write(&other, "hello").unwrap();
    app.drop_path(&other);
    assert!(
        app.status_error()
            .is_some_and(|error| error.contains(".mcrab or .mcdx")),
        "error: {:?}",
        app.status_error()
    );
    // The imported document stays open after a rejected drop.
    assert_eq!(app.document().worksheet.regions().len(), 3);
    let _ = fs::remove_dir_all(&dir);
}
