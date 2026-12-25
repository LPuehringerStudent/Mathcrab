//! TP-11 conformance suite: export, platform, startup and GUI adapter.
//!
//! Covers `docs/specs/app.md` ("Export, platform, startup, GUI adapter") on top
//! of the existing `export.rs`/`startup.rs`/`app.rs` unit tests and the
//! `export_pdf_m5`, `export_headless_m5`, `m5b_polish`, `authoring_*`,
//! `editor_headless` and `headless_smoke` integration tests, which stay the
//! authoritative coverage for the flows they already exercise.
//!
//! PDF checks use a small structural reader in this file. It validates the
//! cross-reference table and the page tree, follows font resources to their
//! `ToUnicode` maps and replays page content streams, so tests can assert
//! selectable text, page selection and exact screen/PDF geometry instead of
//! byte patterns.
//!
//! Every fixture is synthetic and every file lives in a per-test temporary
//! directory. Nothing here needs a network, display, GPU or printer, and no
//! test launches the platform print/viewer helpers: the print flow is only
//! driven down paths that fail before any process could be spawned.

use std::collections::{BTreeMap, HashMap};
use std::ffi::OsString;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use flate2::read::ZlibDecoder;
use mathcrab_app::app::MathcrabApp;
use mathcrab_app::domain::{
    EvalOutcome, MATH_FONT_SIZE, MathLayout, REGION_PADDING, RegionDisplay, RegionDisplayKind,
    ResultPlacement, Size, TEXT_FONT_SIZE, TEXT_LINE_HEIGHT, evaluate_worksheet, math_lines_for,
};
use mathcrab_app::export::{
    EMBEDDED_LICENSE_FILE_NAME, ExportError, FONT_BOLD_BYTES, FONT_ITALIC_BYTES, FONT_LICENSE_TEXT,
    FONT_REGULAR_BYTES, MATH_FONT_BOLD_BYTES, MATH_FONT_BOLD_ITALIC_BYTES, MATH_FONT_ITALIC_BYTES,
    MATH_FONT_REGULAR_BYTES, MAX_EXPORT_DRAW_OPS, MAX_EXPORT_PAGE_DIMENSION_PT, MAX_EXPORT_PAGES,
    MAX_EXPORT_REGIONS, MAX_EXPORT_TEXT_BYTES, MathFontShaper, PageSelection,
    export_pdf_from_regions, export_pdf_from_regions_with_setup, export_pdf_to_path,
    export_pdf_to_path_with_setup, export_worksheet_pdf, export_worksheet_pdf_to_path,
    export_worksheet_with_editor_pdf, selected_page_count,
};
use mathcrab_app::formatting::{formatted_result_layout, layout_equals_result};
use mathcrab_app::page_setup::{Margins, PageOrientation, PageSetup, PageSize};
use mathcrab_app::platform::{self, PlatformError};
use mathcrab_app::prefs::{Preferences, ThemePreference, load_preferences, save_preferences};
use mathcrab_app::recalc::RegionState;
use mathcrab_app::render_bridge::{DrawOp, Point, layout_to_draw_ops, math_layout_to_draw_ops};
use mathcrab_app::session::EditorSession;
use mathcrab_app::startup::{StartupOptions, parse_args};
use mathcrab_app::text_layout::TextGeometry;
use mathcrab_core::{BinOp, Expr, Statement};
use mathcrab_document::{Page, Position, RegionKind, Worksheet, to_mcrab_string};
use mathcrab_render::{Baseline, Height, LayoutBox, LayoutStyle, Metrics, Text, TextStyle, Width};

// ---------------------------------------------------------------------------
// Shared fixtures
// ---------------------------------------------------------------------------

static NEXT_DIR: AtomicUsize = AtomicUsize::new(0);

/// Fresh, empty per-test directory under the system temp dir.
fn temp_dir(label: &str) -> PathBuf {
    let id = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
    let dir =
        std::env::temp_dir().join(format!("mathcrab-tp11-{}-{label}-{id}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

/// Sorted file names inside `dir` (used to prove no temp siblings remain).
fn dir_entries(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

fn fixture_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("sample.mcrab")
}

fn div(lhs: Expr, rhs: Expr) -> Expr {
    Expr::Binary {
        op: BinOp::Div,
        lhs: Box::new(lhs),
        rhs: Box::new(rhs),
    }
}

/// One page of math covering every structured layout the exporter draws:
/// definition head, fraction, radical, power, vector, matrix, inline values,
/// an error line, and wrapped multi-line text.
fn geometry_worksheet() -> Worksheet {
    let mut ws = Worksheet::new("Geometry");
    let regions = vec![
        (
            Position { x: 48.0, y: 48.0 },
            RegionKind::Math(Statement::Define {
                name: "F".into(),
                expr: Expr::Number(4.0),
            }),
        ),
        (
            Position { x: 48.0, y: 92.0 },
            RegionKind::Math(Statement::Evaluate(div(
                Expr::Ident("F".into()),
                Expr::Number(2.0),
            ))),
        ),
        (
            Position { x: 260.0, y: 92.0 },
            RegionKind::Math(Statement::Evaluate(Expr::Call {
                name: "sqrt".into(),
                args: vec![Expr::Number(16.0)],
            })),
        ),
        (
            Position { x: 48.0, y: 150.0 },
            RegionKind::Math(Statement::Evaluate(Expr::Binary {
                op: BinOp::Pow,
                lhs: Box::new(Expr::Number(3.0)),
                rhs: Box::new(Expr::Number(2.0)),
            })),
        ),
        (
            Position { x: 48.0, y: 200.0 },
            RegionKind::Math(Statement::Evaluate(Expr::Vector(vec![
                Expr::Number(1.0),
                Expr::Number(2.0),
                Expr::Number(3.0),
            ]))),
        ),
        (
            Position { x: 260.0, y: 200.0 },
            RegionKind::Math(Statement::Evaluate(Expr::Matrix {
                rows: 2,
                cols: 2,
                data: vec![
                    Expr::Number(1.0),
                    Expr::Number(2.0),
                    Expr::Number(3.0),
                    Expr::Number(4.0),
                ],
            })),
        ),
        (
            Position { x: 48.0, y: 300.0 },
            RegionKind::Math(Statement::Evaluate(Expr::Ident("undefined_name".into()))),
        ),
        (
            Position { x: 48.0, y: 360.0 },
            RegionKind::Text(
                "Notes on geometry\nA second paragraph that is long enough to wrap onto \
                 several lines inside the default text region width of the worksheet."
                    .into(),
            ),
        ),
    ];
    for (position, kind) in regions {
        ws.add(position, kind);
    }
    ws
}

/// Worksheet with one text region per page; page `i` says `"page {name}"`.
fn paged_worksheet(names: &[&str], sizes: &[(f32, f32)]) -> Worksheet {
    let mut ws = Worksheet::new("Paged");
    ws.pages = sizes
        .iter()
        .map(|&(width, height)| Page { width, height })
        .collect();
    for (index, name) in names.iter().enumerate() {
        let id = ws.add(
            Position { x: 40.0, y: 40.0 },
            RegionKind::Text(format!("page {name}")),
        );
        assert!(ws.set_region_page(id, index));
    }
    ws
}

fn text_region(id: u64, page: usize, text: String) -> RegionDisplay {
    RegionDisplay {
        id,
        page,
        pos: Position { x: 40.0, y: 40.0 },
        bounds: Size {
            width: 400.0,
            height: 20.0,
        },
        kind: RegionDisplayKind::Text {
            text,
            editing: false,
        },
    }
}

/// Math region with an arbitrary `source` string and a single text run body.
fn math_region(id: u64, page: usize, source: String, body_text: &str) -> RegionDisplay {
    math_region_with_style(id, page, source, body_text, TextStyle::NORMAL)
}

fn math_region_with_style(
    id: u64,
    page: usize,
    source: String,
    body_text: &str,
    style: TextStyle,
) -> RegionDisplay {
    RegionDisplay {
        id,
        page,
        pos: Position { x: 40.0, y: 60.0 },
        bounds: Size {
            width: 200.0,
            height: 28.0,
        },
        kind: RegionDisplayKind::Math {
            look: mathcrab_app::math_look::MathLook::default(),
            source,
            layout: MathLayout {
                head: None,
                body: LayoutBox::Text(Text {
                    label: None,
                    metrics: Metrics::new(Width(40.0), Height(14.0), Baseline(11.0)),
                    text: body_text.into(),
                    font_size: 12.0,
                    style,
                    muted: false,
                    rotation_deg: 0.0,
                    source: None,
                }),
            },
            outcome: None,
            parse_error: None,
            editing: false,
            eval_state: RegionState::Empty,
            result_matrix: None,
            result_embedded: false,
            symbolic_result: None,
            evaluating: false,
        },
    }
}

fn build_harness(app: MathcrabApp) -> Harness<'static, MathcrabApp> {
    let mut harness = Harness::builder()
        .with_size(egui::vec2(1200.0, 950.0))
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

/// App with preferences/recovery isolated in `dir`, optionally opening `open`.
fn app_in(dir: &Path, open: Option<PathBuf>) -> MathcrabApp {
    MathcrabApp::with_paths(
        StartupOptions { open },
        Some(dir.join("preferences.conf")),
        Some(dir.join("recovery")),
    )
}

// ---------------------------------------------------------------------------
// Minimal structural PDF reader
// ---------------------------------------------------------------------------

mod pdf {
    use super::*;

    /// One `Tj`/`TJ` text show with its text-matrix position and decoded text.
    #[derive(Debug, Clone)]
    pub struct Run {
        pub font: String,
        pub size: f32,
        pub x: f32,
        pub y: f32,
        pub text: String,
    }

    /// Decoded drawing of one page content stream.
    #[derive(Debug, Default)]
    pub struct Content {
        pub runs: Vec<Run>,
        /// Start points of filled paths.
        pub fills: Vec<(f32, f32)>,
        /// Start points of stroked paths.
        pub strokes: Vec<(f32, f32)>,
        /// Every `cm` matrix in the stream.
        pub matrices: Vec<[f32; 6]>,
    }

    impl Content {
        pub fn texts(&self) -> Vec<String> {
            self.runs.iter().map(|run| run.text.clone()).collect()
        }

        pub fn joined_text(&self) -> String {
            self.texts().join("\n")
        }
    }

    pub struct PdfPage {
        pub media: (f32, f32),
        pub content: Content,
    }

    /// Font object reachable from a page's `/Resources`.
    pub struct FontInfo {
        pub base_font: String,
        pub subtype: String,
        pub descendant_subtype: String,
        pub font_file: Vec<u8>,
        pub has_to_unicode: bool,
    }

    pub struct Pdf {
        pub raw: Vec<u8>,
        offsets: BTreeMap<u32, usize>,
        root: u32,
        info: Option<u32>,
    }

    pub fn find(haystack: &[u8], needle: &[u8], start: usize) -> Option<usize> {
        if needle.is_empty() || start >= haystack.len() || needle.len() > haystack.len() {
            return None;
        }
        haystack[start..]
            .windows(needle.len())
            .position(|window| window == needle)
            .map(|offset| offset + start)
    }

    fn rfind(haystack: &[u8], needle: &[u8]) -> Option<usize> {
        haystack
            .windows(needle.len())
            .rposition(|window| window == needle)
    }

    fn is_delimiter(byte: u8) -> bool {
        byte.is_ascii_whitespace()
            || matches!(
                byte,
                b'/' | b'[' | b']' | b'<' | b'>' | b'(' | b')' | b'{' | b'}' | b'%'
            )
    }

    /// Position just after `key` where `key` is a complete PDF name.
    fn key_end(dict: &[u8], key: &str) -> Option<usize> {
        let mut start = 0;
        while let Some(pos) = find(dict, key.as_bytes(), start) {
            let end = pos + key.len();
            if dict
                .get(end)
                .is_none_or(|&byte| !byte.is_ascii_alphanumeric())
            {
                return Some(end);
            }
            start = end;
        }
        None
    }

    fn skip_ws(data: &[u8], mut pos: usize) -> usize {
        while pos < data.len() && data[pos].is_ascii_whitespace() {
            pos += 1;
        }
        pos
    }

    fn number_at(data: &[u8], pos: usize) -> Option<(f32, usize)> {
        let start = skip_ws(data, pos);
        let mut end = start;
        while end < data.len()
            && (data[end].is_ascii_digit() || matches!(data[end], b'-' | b'+' | b'.'))
        {
            end += 1;
        }
        let value = std::str::from_utf8(&data[start..end]).ok()?.parse().ok()?;
        Some((value, end))
    }

    /// `/Key N 0 R` → `N`.
    pub fn reference(dict: &[u8], key: &str) -> Option<u32> {
        let end = key_end(dict, key)?;
        let (number, after) = number_at(dict, end)?;
        let rest = &dict[skip_ws(dict, after)..];
        rest.starts_with(b"0 R").then_some(number as u32)
    }

    /// `/Key [N 0 R M 0 R]` → `[N, M]`.
    pub fn references(dict: &[u8], key: &str) -> Vec<u32> {
        let Some(end) = key_end(dict, key) else {
            return Vec::new();
        };
        let open = skip_ws(dict, end);
        assert_eq!(dict.get(open), Some(&b'['), "{key} must be an array");
        let close = find(dict, b"]", open).expect("array end");
        let tokens: Vec<&str> = std::str::from_utf8(&dict[open + 1..close])
            .unwrap()
            .split_whitespace()
            .collect();
        tokens
            .chunks(3)
            .map(|chunk| {
                assert_eq!(&chunk[1..], ["0", "R"], "indirect reference in {key}");
                chunk[0].parse().unwrap()
            })
            .collect()
    }

    /// `/Key /Value` → `"Value"`.
    pub fn name(dict: &[u8], key: &str) -> Option<String> {
        let end = key_end(dict, key)?;
        let start = skip_ws(dict, end);
        if dict.get(start) != Some(&b'/') {
            return None;
        }
        let mut stop = start + 1;
        while stop < dict.len() && !is_delimiter(dict[stop]) {
            stop += 1;
        }
        Some(String::from_utf8_lossy(&dict[start + 1..stop]).into_owned())
    }

    /// `/Key [a b c d]` numeric array.
    pub fn numbers(dict: &[u8], key: &str) -> Option<Vec<f32>> {
        let end = key_end(dict, key)?;
        let open = skip_ws(dict, end);
        if dict.get(open) != Some(&b'[') {
            return None;
        }
        let close = find(dict, b"]", open)?;
        Some(
            std::str::from_utf8(&dict[open + 1..close])
                .ok()?
                .split_whitespace()
                .map(|value| value.parse().unwrap())
                .collect(),
        )
    }

    /// `/Key (literal)` → decoded bytes.
    pub fn literal(dict: &[u8], key: &str) -> Option<Vec<u8>> {
        let end = key_end(dict, key)?;
        let start = skip_ws(dict, end);
        if dict.get(start) != Some(&b'(') {
            return None;
        }
        let mut pos = start;
        match next_token(dict, &mut pos) {
            Some(Tok::Str(bytes)) => Some(bytes),
            _ => None,
        }
    }

    pub fn inflate(data: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        ZlibDecoder::new(data)
            .read_to_end(&mut out)
            .expect("FlateDecode stream must be valid zlib");
        out
    }

    impl Pdf {
        /// Parse and validate header, trailer and cross-reference table.
        pub fn parse(raw: Vec<u8>) -> Self {
            assert!(raw.starts_with(b"%PDF-1."), "PDF header");
            let tail = String::from_utf8_lossy(&raw[raw.len().saturating_sub(64)..]).into_owned();
            assert!(tail.trim_end().ends_with("%%EOF"), "PDF EOF marker");

            let startxref = rfind(&raw, b"startxref").expect("startxref");
            let (xref_offset, _) = number_at(&raw, startxref + b"startxref".len()).unwrap();
            let xref_offset = xref_offset as usize;
            assert!(
                raw[xref_offset..].starts_with(b"xref"),
                "startxref must point at the xref table"
            );
            let trailer_pos = find(&raw, b"trailer", xref_offset).expect("trailer");
            let table = std::str::from_utf8(&raw[xref_offset + 4..trailer_pos]).unwrap();
            let tokens: Vec<&str> = table.split_whitespace().collect();
            assert_eq!(tokens[0], "0", "single xref subsection starting at 0");
            let count: usize = tokens[1].parse().unwrap();
            let entries = &tokens[2..];
            assert_eq!(entries.len(), count * 3, "xref entry count");
            let mut offsets = BTreeMap::new();
            for (number, entry) in entries.chunks(3).enumerate() {
                if number == 0 {
                    assert_eq!(entry[2], "f", "object 0 heads the free list");
                    continue;
                }
                assert_eq!(entry[2], "n", "object {number} must be in use");
                let offset: usize = entry[0].parse().unwrap();
                let header = format!("{number} 0 obj");
                assert!(
                    raw[offset..].starts_with(header.as_bytes()),
                    "xref offset {offset} must point at `{header}`"
                );
                offsets.insert(number as u32, offset);
            }
            let trailer = raw[trailer_pos..startxref].to_vec();
            let size = number_at(&trailer, key_end(&trailer, "/Size").unwrap())
                .unwrap()
                .0 as usize;
            assert_eq!(size, count, "trailer /Size matches the xref table");
            let root = reference(&trailer, "/Root").expect("trailer /Root");
            let info = reference(&trailer, "/Info");
            Self {
                raw,
                offsets,
                root,
                info,
            }
        }

        /// Dictionary (or plain body) and optional raw stream of object `number`.
        pub fn object(&self, number: u32) -> (&[u8], Option<&[u8]>) {
            let offset = *self
                .offsets
                .get(&number)
                .unwrap_or_else(|| panic!("object {number} is not in the xref table"));
            let start = offset + format!("{number} 0 obj").len();
            let body_start = skip_ws(&self.raw, start);
            if !self.raw[body_start..].starts_with(b"<<") {
                let end = find(&self.raw, b"endobj", body_start).expect("endobj");
                return (&self.raw[body_start..end], None);
            }
            let mut depth = 0usize;
            let mut pos = body_start;
            let dict_end = loop {
                if self.raw[pos..].starts_with(b"<<") {
                    depth += 1;
                    pos += 2;
                } else if self.raw[pos..].starts_with(b">>") {
                    depth -= 1;
                    pos += 2;
                    if depth == 0 {
                        break pos;
                    }
                } else if self.raw[pos] == b'(' {
                    let mut cursor = pos;
                    next_token(&self.raw, &mut cursor);
                    pos = cursor;
                } else {
                    pos += 1;
                }
            };
            let dict = &self.raw[body_start..dict_end];
            let after = skip_ws(&self.raw, dict_end);
            if !self.raw[after..].starts_with(b"stream") {
                return (dict, None);
            }
            let mut data_start = after + b"stream".len();
            if self.raw[data_start..].starts_with(b"\r\n") {
                data_start += 2;
            } else {
                data_start += 1;
            }
            let length = number_at(dict, key_end(dict, "/Length").unwrap())
                .unwrap()
                .0 as usize;
            let data = &self.raw[data_start..data_start + length];
            let rest = skip_ws(&self.raw, data_start + length);
            assert!(
                self.raw[rest..].starts_with(b"endstream"),
                "object {number}: /Length must end exactly at endstream"
            );
            (dict, Some(data))
        }

        /// Stream data of `number`, inflated when the dictionary says so.
        pub fn stream(&self, number: u32) -> Vec<u8> {
            let (dict, data) = self.object(number);
            let data = data.unwrap_or_else(|| panic!("object {number} has no stream"));
            if name(dict, "/Filter").as_deref() == Some("FlateDecode") {
                inflate(data)
            } else {
                data.to_vec()
            }
        }

        pub fn catalog(&self) -> &[u8] {
            let (dict, _) = self.object(self.root);
            assert_eq!(name(dict, "/Type").as_deref(), Some("Catalog"));
            dict
        }

        pub fn info(&self) -> Option<&[u8]> {
            self.info.map(|number| self.object(number).0)
        }

        fn pages_root(&self) -> u32 {
            reference(self.catalog(), "/Pages").expect("catalog /Pages")
        }

        /// Declared `/Count` of the page tree root.
        pub fn declared_page_count(&self) -> usize {
            let (dict, _) = self.object(self.pages_root());
            assert_eq!(name(dict, "/Type").as_deref(), Some("Pages"));
            number_at(dict, key_end(dict, "/Count").unwrap()).unwrap().0 as usize
        }

        fn page_numbers(&self) -> Vec<u32> {
            let root = self.pages_root();
            let kids = references(self.object(root).0, "/Kids");
            for &kid in &kids {
                let (dict, _) = self.object(kid);
                assert_eq!(name(dict, "/Type").as_deref(), Some("Page"));
                assert_eq!(reference(dict, "/Parent"), Some(root), "page /Parent");
            }
            kids
        }

        fn resources(&self, page: u32) -> Vec<u8> {
            let (dict, _) = self.object(page);
            match reference(dict, "/Resources") {
                Some(number) => self.object(number).0.to_vec(),
                None => dict.to_vec(),
            }
        }

        /// `/f0` → font object number for one page.
        pub fn page_fonts(&self, page: u32) -> BTreeMap<String, u32> {
            let resources = self.resources(page);
            let mut fonts = BTreeMap::new();
            let Some(end) = key_end(&resources, "/Font") else {
                return fonts;
            };
            let open = skip_ws(&resources, end);
            assert!(resources[open..].starts_with(b"<<"), "inline font dict");
            let close = find(&resources, b">>", open).unwrap();
            let body = String::from_utf8_lossy(&resources[open + 2..close]).into_owned();
            for entry in body.split('/').skip(1) {
                let parts: Vec<&str> = entry.split_whitespace().collect();
                assert_eq!(&parts[2..], ["0", "R"], "font resource reference");
                fonts.insert(parts[0].to_string(), parts[1].parse().unwrap());
            }
            fonts
        }

        pub fn font_info(&self, number: u32) -> FontInfo {
            let (dict, _) = self.object(number);
            assert_eq!(name(dict, "/Type").as_deref(), Some("Font"));
            let descendant = references(dict, "/DescendantFonts");
            assert_eq!(descendant.len(), 1, "one descendant CID font");
            let (cid, _) = self.object(descendant[0]);
            let descriptor = reference(cid, "/FontDescriptor").expect("font descriptor");
            let (descriptor_dict, _) = self.object(descriptor);
            assert_eq!(
                name(descriptor_dict, "/Type").as_deref(),
                Some("FontDescriptor")
            );
            let file = reference(descriptor_dict, "/FontFile2").expect("embedded TrueType");
            FontInfo {
                base_font: name(dict, "/BaseFont").unwrap(),
                subtype: name(dict, "/Subtype").unwrap(),
                descendant_subtype: name(cid, "/Subtype").unwrap(),
                font_file: self.stream(file),
                has_to_unicode: reference(dict, "/ToUnicode").is_some(),
            }
        }

        fn to_unicode(&self, font: u32) -> HashMap<u16, String> {
            let (dict, _) = self.object(font);
            let cmap = reference(dict, "/ToUnicode").expect("ToUnicode CMap");
            parse_cmap(&self.stream(cmap))
        }

        /// All pages in tree order with decoded content.
        pub fn pages(&self) -> Vec<PdfPage> {
            self.page_numbers()
                .into_iter()
                .map(|page| {
                    let (dict, _) = self.object(page);
                    let media = numbers(dict, "/MediaBox").expect("MediaBox");
                    assert_eq!(media.len(), 4);
                    let contents = reference(dict, "/Contents").expect("page /Contents");
                    let maps: HashMap<String, HashMap<u16, String>> = self
                        .page_fonts(page)
                        .into_iter()
                        .map(|(key, font)| (key, self.to_unicode(font)))
                        .collect();
                    PdfPage {
                        media: (media[2] - media[0], media[3] - media[1]),
                        content: interpret(&self.stream(contents), &maps),
                    }
                })
                .collect()
        }

        /// Every distinct font object used by any page.
        pub fn fonts(&self) -> Vec<FontInfo> {
            let mut seen = std::collections::BTreeSet::new();
            for page in self.page_numbers() {
                seen.extend(self.page_fonts(page).into_values());
            }
            seen.into_iter()
                .map(|number| self.font_info(number))
                .collect()
        }

        /// Decoded bytes of the embedded file attached under `file_name`.
        pub fn embedded_file(&self, file_name: &str) -> Option<(Vec<u8>, Vec<u8>)> {
            let catalog = self.catalog();
            let names_end = key_end(catalog, "/EmbeddedFiles")?;
            let array_end = find(catalog, b"]", names_end)?;
            let names = &catalog[names_end..array_end];
            let label = format!("({file_name})");
            let at = find(names, label.as_bytes(), 0)? + label.len();
            let (spec_number, _) = number_at(names, at)?;
            let (spec, _) = self.object(spec_number as u32);
            assert_eq!(name(spec, "/Type").as_deref(), Some("Filespec"));
            let ef = key_end(spec, "/EF")?;
            let file = reference(&spec[ef..], "/F")?;
            let (file_dict, _) = self.object(file);
            Some((file_dict.to_vec(), self.stream(file)))
        }
    }

    fn hex_to_bytes(hex: &str) -> Vec<u8> {
        let digits: Vec<u8> = hex
            .bytes()
            .filter(|byte| byte.is_ascii_hexdigit())
            .collect();
        digits
            .chunks(2)
            .map(|pair| {
                let text = std::str::from_utf8(pair).unwrap();
                u8::from_str_radix(&format!("{text:0<2}"), 16).unwrap()
            })
            .collect()
    }

    fn utf16_hex(hex: &str) -> String {
        let bytes = hex_to_bytes(hex);
        let units: Vec<u16> = bytes
            .chunks(2)
            .map(|pair| u16::from_be_bytes([pair[0], *pair.get(1).unwrap_or(&0)]))
            .collect();
        String::from_utf16_lossy(&units)
    }

    fn hex_code(hex: &str) -> u16 {
        u16::from_str_radix(hex, 16).unwrap()
    }

    /// Parse `bfchar`/`bfrange` sections of a ToUnicode CMap.
    pub fn parse_cmap(data: &[u8]) -> HashMap<u16, String> {
        let text = String::from_utf8_lossy(data).into_owned();
        let mut map = HashMap::new();
        let mut rest = text.as_str();
        while let Some(start) = rest.find("beginbfchar") {
            let section = &rest[start + "beginbfchar".len()..];
            let end = section.find("endbfchar").expect("endbfchar");
            let hexes: Vec<&str> = section[..end]
                .split(['<', '>'])
                .map(str::trim)
                .filter(|part| !part.is_empty())
                .collect();
            for pair in hexes.chunks(2) {
                map.insert(hex_code(pair[0]), utf16_hex(pair[1]));
            }
            rest = &section[end..];
        }
        let mut rest = text.as_str();
        while let Some(start) = rest.find("beginbfrange") {
            let section = &rest[start + "beginbfrange".len()..];
            let end = section.find("endbfrange").expect("endbfrange");
            for line in section[..end]
                .lines()
                .filter(|line| !line.trim().is_empty())
            {
                let parts: Vec<&str> = line
                    .split(['<', '>'])
                    .map(str::trim)
                    .filter(|part| !part.is_empty() && *part != "[" && *part != "]")
                    .collect();
                let low = hex_code(parts[0]);
                let high = hex_code(parts[1]);
                if line.contains('[') {
                    for (offset, target) in parts[2..].iter().enumerate() {
                        map.insert(low + offset as u16, utf16_hex(target));
                    }
                } else {
                    let base: Vec<u16> = utf16_hex(parts[2]).encode_utf16().collect();
                    for code in low..=high {
                        let mut units = base.clone();
                        if let Some(last) = units.last_mut() {
                            *last += code - low;
                        }
                        map.insert(code, String::from_utf16_lossy(&units));
                    }
                }
            }
            rest = &section[end..];
        }
        map
    }

    #[derive(Debug, Clone)]
    pub enum Tok {
        Num(f32),
        Name(String),
        Str(Vec<u8>),
        Arr(Vec<Tok>),
        Op(String),
    }

    fn literal_string(data: &[u8], pos: &mut usize) -> Vec<u8> {
        // `pos` points at the opening parenthesis.
        *pos += 1;
        let mut out = Vec::new();
        let mut depth = 1usize;
        while *pos < data.len() {
            let byte = data[*pos];
            *pos += 1;
            match byte {
                b'\\' => {
                    let escaped = data[*pos];
                    *pos += 1;
                    match escaped {
                        b'n' => out.push(b'\n'),
                        b'r' => out.push(b'\r'),
                        b't' => out.push(b'\t'),
                        b'b' => out.push(0x08),
                        b'f' => out.push(0x0c),
                        b'0'..=b'7' => {
                            let mut value = u32::from(escaped - b'0');
                            for _ in 0..2 {
                                match data.get(*pos) {
                                    Some(digit @ b'0'..=b'7') => {
                                        value = value * 8 + u32::from(digit - b'0');
                                        *pos += 1;
                                    }
                                    _ => break,
                                }
                            }
                            out.push((value & 0xff) as u8);
                        }
                        b'\r' => {
                            if data.get(*pos) == Some(&b'\n') {
                                *pos += 1;
                            }
                        }
                        b'\n' => {}
                        other => out.push(other),
                    }
                }
                b'(' => {
                    depth += 1;
                    out.push(byte);
                }
                b')' => {
                    depth -= 1;
                    if depth == 0 {
                        return out;
                    }
                    out.push(byte);
                }
                other => out.push(other),
            }
        }
        panic!("unterminated literal string");
    }

    /// Next token or `None` at end of data / closing bracket.
    pub fn next_token(data: &[u8], pos: &mut usize) -> Option<Tok> {
        loop {
            *pos = skip_ws(data, *pos);
            if *pos >= data.len() {
                return None;
            }
            match data[*pos] {
                b'%' => {
                    while *pos < data.len() && data[*pos] != b'\n' {
                        *pos += 1;
                    }
                }
                b'(' => return Some(Tok::Str(literal_string(data, pos))),
                b'[' => {
                    *pos += 1;
                    let mut items = Vec::new();
                    while let Some(token) = next_token(data, pos) {
                        items.push(token);
                    }
                    return Some(Tok::Arr(items));
                }
                b']' => {
                    *pos += 1;
                    return None;
                }
                b'<' if data.get(*pos + 1) == Some(&b'<') => *pos += 2,
                b'>' if data.get(*pos + 1) == Some(&b'>') => *pos += 2,
                b'<' => {
                    let end = find(data, b">", *pos).expect("hex string end");
                    let hex = String::from_utf8_lossy(&data[*pos + 1..end]).into_owned();
                    *pos = end + 1;
                    return Some(Tok::Str(hex_to_bytes(&hex)));
                }
                b'/' => {
                    let start = *pos + 1;
                    *pos = start;
                    while *pos < data.len() && !is_delimiter(data[*pos]) {
                        *pos += 1;
                    }
                    return Some(Tok::Name(
                        String::from_utf8_lossy(&data[start..*pos]).into_owned(),
                    ));
                }
                byte if byte.is_ascii_digit() || matches!(byte, b'-' | b'+' | b'.') => {
                    let (value, end) = number_at(data, *pos).expect("number");
                    *pos = end;
                    return Some(Tok::Num(value));
                }
                _ => {
                    let start = *pos;
                    while *pos < data.len() && !is_delimiter(data[*pos]) {
                        *pos += 1;
                    }
                    if start == *pos {
                        *pos += 1;
                        continue;
                    }
                    return Some(Tok::Op(
                        String::from_utf8_lossy(&data[start..*pos]).into_owned(),
                    ));
                }
            }
        }
    }

    fn decode(bytes: &[u8], map: &HashMap<u16, String>) -> String {
        bytes
            .chunks(2)
            .map(|pair| {
                let code = u16::from_be_bytes([pair[0], *pair.get(1).unwrap_or(&0)]);
                map.get(&code)
                    .cloned()
                    .unwrap_or_else(|| char::REPLACEMENT_CHARACTER.to_string())
            })
            .collect()
    }

    /// Replay the operators this exporter emits.
    pub fn interpret(data: &[u8], fonts: &HashMap<String, HashMap<u16, String>>) -> Content {
        let empty = HashMap::new();
        let mut content = Content::default();
        let mut operands: Vec<Tok> = Vec::new();
        let mut font = String::new();
        let mut size = 0.0f32;
        let mut text_pos = (0.0f32, 0.0f32);
        let mut path_start = (0.0f32, 0.0f32);
        let mut pos = 0usize;
        let nums = |operands: &[Tok]| -> Vec<f32> {
            operands
                .iter()
                .filter_map(|token| match token {
                    Tok::Num(value) => Some(*value),
                    _ => None,
                })
                .collect()
        };
        while pos < data.len() {
            let Some(token) = next_token(data, &mut pos) else {
                continue;
            };
            let Tok::Op(op) = token else {
                operands.push(token);
                continue;
            };
            let map = fonts.get(&font).unwrap_or(&empty);
            match op.as_str() {
                "BT" => text_pos = (0.0, 0.0),
                "Tf" => {
                    if let [Tok::Name(name), Tok::Num(value)] = operands.as_slice() {
                        font = name.clone();
                        size = *value;
                    }
                }
                "Tm" => {
                    let values = nums(&operands);
                    text_pos = (values[4], values[5]);
                }
                "Td" => {
                    let values = nums(&operands);
                    text_pos = (text_pos.0 + values[0], text_pos.1 + values[1]);
                }
                "Tj" | "TJ" => {
                    let mut bytes = Vec::new();
                    for token in &operands {
                        match token {
                            Tok::Str(value) => bytes.extend_from_slice(value),
                            Tok::Arr(items) => {
                                for item in items {
                                    if let Tok::Str(value) = item {
                                        bytes.extend_from_slice(value);
                                    }
                                }
                            }
                            _ => {}
                        }
                    }
                    content.runs.push(Run {
                        font: font.clone(),
                        size,
                        x: text_pos.0,
                        y: text_pos.1,
                        text: decode(&bytes, map),
                    });
                }
                "m" => {
                    let values = nums(&operands);
                    path_start = (values[0], values[1]);
                }
                "f" | "f*" | "F" => content.fills.push(path_start),
                "S" | "s" => content.strokes.push(path_start),
                "B" | "B*" | "b" | "b*" => {
                    content.fills.push(path_start);
                    content.strokes.push(path_start);
                }
                "cm" => {
                    let values = nums(&operands);
                    content.matrices.push([
                        values[0], values[1], values[2], values[3], values[4], values[5],
                    ]);
                }
                _ => {}
            }
            operands.clear();
        }
        content
    }
}

use pdf::Pdf;

fn close(a: f32, b: f32) -> bool {
    (a - b).abs() <= 1e-2
}

fn parse_pdf(bytes: Vec<u8>) -> Pdf {
    Pdf::parse(bytes)
}

/// Text runs, fill starts and stroke starts the screen geometry predicts for
/// one region, offset by `offset` (page margins when a setup is applied).
struct ExpectedInk {
    runs: Vec<(f32, f32, String)>,
    fills: Vec<(f32, f32)>,
    strokes: Vec<(f32, f32)>,
}

fn expected_ink(region: &RegionDisplay, offset: (f32, f32)) -> ExpectedInk {
    let content_origin = Point {
        x: region.pos.x + REGION_PADDING + offset.0,
        y: region.pos.y + REGION_PADDING + offset.1,
    };
    let mut ink = ExpectedInk {
        runs: Vec::new(),
        fills: Vec::new(),
        strokes: Vec::new(),
    };
    match &region.kind {
        RegionDisplayKind::Math {
            layout,
            outcome,
            result_embedded,
            ..
        } => {
            let style = LayoutStyle::new(MATH_FONT_SIZE);
            // Math regions are baseline-anchored: the math axis sits on the
            // region's top Y coordinate like Mathcad Prime's
            // `VerticalAlignmentOffset = -TextBaselineOffset`.
            let math_origin = Point {
                x: content_origin.x,
                y: region.pos.y + offset.1 - layout.body.metrics().baseline.0,
            };
            for op in math_layout_to_draw_ops(layout, &style, math_origin) {
                match op {
                    DrawOp::TextRun {
                        origin,
                        baseline,
                        text,
                        ..
                    } => ink.runs.push((origin.x, baseline, text)),
                    DrawOp::Rule { rect } => {
                        if rect.width > 0.0 && rect.height > 0.0 {
                            ink.fills.push((rect.x, rect.y));
                        }
                    }
                    DrawOp::Line { from, .. } => ink.strokes.push((from.x, from.y)),
                    DrawOp::Polyline { points, .. } => {
                        if points.len() >= 2 {
                            ink.strokes.push((points[0].x, points[0].y));
                        }
                    }
                }
            }
            if let Some(outcome) = outcome
                && !*result_embedded
            {
                let lines = math_lines_for(layout, MATH_FONT_SIZE, false, false, Some(outcome));
                let origin = lines.result_origin.expect("result origin");
                let baseline = lines.result_baseline.expect("result baseline");
                match outcome.placement() {
                    ResultPlacement::Inline => {
                        let raw = outcome.sheet_text();
                        let clean = raw.strip_prefix("= ").unwrap_or(&raw);
                        let result_layout = formatted_result_layout(clean, &style, &MathFontShaper);
                        let combined = layout_equals_result(result_layout, &style, &MathFontShaper);
                        let result_origin = Point {
                            x: math_origin.x + origin.x,
                            y: math_origin.y + baseline - combined.baseline().0,
                        };
                        for op in layout_to_draw_ops(&combined, result_origin) {
                            if let DrawOp::TextRun {
                                origin,
                                baseline,
                                text,
                                ..
                            } = op
                            {
                                ink.runs.push((origin.x, baseline, text));
                            }
                        }
                    }
                    // A failed equation has a frame, not its message.
                    ResultPlacement::Below => {}
                }
            }
        }
        RegionDisplayKind::Plot { .. } => {}
        RegionDisplayKind::Text { text, .. } => {
            let wrap_width = (region.bounds.width - 2.0 * REGION_PADDING).max(1.0);
            let geometry = TextGeometry::new_with_measurer(
                text,
                wrap_width,
                TEXT_FONT_SIZE,
                TEXT_LINE_HEIGHT,
                &mathcrab_app::system_fonts::SystemTextMeasurer,
            );
            for (index, line) in geometry.lines.iter().enumerate() {
                if line.start >= line.end {
                    continue;
                }
                // Text regions are baseline-anchored: line 0's baseline sits
                // on the region's top Y coordinate.
                ink.runs.push((
                    content_origin.x,
                    region.pos.y + offset.1 - TEXT_FONT_SIZE * 0.8
                        + geometry.line_top(index)
                        + TEXT_FONT_SIZE * 0.8,
                    text[line.start..line.end].to_string(),
                ));
            }
        }
        RegionDisplayKind::RichText { .. } => {}
    }
    ink
}

fn assert_ink_matches(content: &pdf::Content, regions: &[RegionDisplay], offset: (f32, f32)) {
    let mut expected_runs = 0;
    for region in regions {
        let ink = expected_ink(region, offset);
        expected_runs += ink.runs.len();
        for (x, y, text) in &ink.runs {
            assert!(
                content
                    .runs
                    .iter()
                    .any(|run| close(run.x, *x) && close(run.y, *y) && run.text == *text),
                "region {} run {text:?} at ({x}, {y}) missing from PDF runs {:?}",
                region.id,
                content.runs
            );
            // Exported ink stays inside the region box the screen draws.
            let left = region.pos.x + offset.0;
            let top = region.pos.y + offset.1;
            assert!(
                *x >= left - 1e-3 && *x <= left + region.bounds.width,
                "region {} run {text:?} x={x} outside screen box",
                region.id
            );
            // Baseline-anchored math and text may extend above the region's
            // stored top coordinate by their ascent/height.
            assert!(
                *y >= top - region.bounds.height - 32.0 && *y <= top + region.bounds.height + 1e-3,
                "region {} run {text:?} baseline={y} outside baseline-anchored extent",
                region.id
            );
        }
        for (x, y) in &ink.fills {
            assert!(
                content
                    .fills
                    .iter()
                    .any(|(fx, fy)| close(*fx, *x) && close(*fy, *y)),
                "region {} rule at ({x}, {y}) missing from PDF fills {:?}",
                region.id,
                content.fills
            );
        }
        for (x, y) in &ink.strokes {
            assert!(
                content
                    .strokes
                    .iter()
                    .any(|(sx, sy)| close(*sx, *x) && close(*sy, *y)),
                "region {} stroke at ({x}, {y}) missing from PDF strokes {:?}",
                region.id,
                content.strokes
            );
        }
    }
    assert_eq!(
        content.runs.len(),
        expected_runs,
        "PDF must not contain text the screen does not draw: {:?}",
        content.texts()
    );
    for run in &content.runs {
        assert!(!run.font.is_empty(), "run {:?} selects a font", run.text);
        assert!(run.size > 0.0, "run {:?} has a positive size", run.text);
    }
}

// ---------------------------------------------------------------------------
// PDF structure, fonts, license and selectable text
// ---------------------------------------------------------------------------

#[test]
fn wp41_pdf_export_renders_headers_footers_areas_images_tables_and_solve_blocks() {
    use mathcrab_app::document_regions;
    use mathcrab_document::{
        HeaderFooterField, HeaderFooterItem, HeaderFooterSet, ImageContent, ImageFormat,
        ImageSource, Position, RegionKind, TableColumn, TableData, Worksheet,
    };

    let mut ws = Worksheet::new("Beam PDF");
    ws.header_footer = HeaderFooterSet {
        header: vec![
            HeaderFooterItem::text("BeamHeader"),
            HeaderFooterItem::field(HeaderFooterField::FileName),
            HeaderFooterItem::field(HeaderFooterField::PageNumber),
        ],
        footer: vec![
            HeaderFooterItem::text("BeamFooter"),
            HeaderFooterItem::field(HeaderFooterField::TotalPages),
        ],
        ..HeaderFooterSet::default()
    };
    let area = document_regions::insert_collapsible_area(&mut ws, 0, Position { x: 72.0, y: 72.0 })
        .unwrap();
    assert!(
        document_regions::append_area_child(
            &mut ws,
            area,
            Position { x: 16.0, y: 28.0 },
            RegionKind::Math(Statement::Evaluate(Expr::Number(5.0))),
        )
        .is_some()
    );
    assert!(
        document_regions::insert_image(
            &mut ws,
            0,
            Position { x: 350.0, y: 90.0 },
            ImageContent {
                source: ImageSource::Embedded {
                    format: ImageFormat::Png,
                    base64: "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=".into(),
                },
                display_width: 40.0,
                display_height: 40.0,
                preserve_aspect_ratio: true,
            },
        )
        .is_some()
    );
    let table =
        document_regions::insert_input_table(&mut ws, 0, Position { x: 72.0, y: 190.0 }).unwrap();
    assert!(document_regions::set_table_column_name(
        &mut ws, table, 0, "load"
    ));
    assert!(document_regions::set_table_column_name(
        &mut ws, table, 1, "span"
    ));
    assert!(document_regions::replace_table_data(
        &mut ws,
        table,
        TableData {
            columns: vec![
                TableColumn {
                    name: "load".into(),
                    unit: Some("N".into())
                },
                TableColumn {
                    name: "span".into(),
                    unit: Some("m".into())
                },
            ],
            rows: vec![vec![1.0, 2.0], vec![3.0, 4.0]],
        },
    ));
    let solve =
        document_regions::insert_solve_block(&mut ws, 0, Position { x: 72.0, y: 340.0 }).unwrap();
    use mathcrab_document::SolveBlockRole;
    document_regions::append_solve_block_child(
        &mut ws,
        solve,
        SolveBlockRole::Guess,
        RegionKind::Math(Statement::Define {
            name: "x".into(),
            expr: Expr::Number(2.0),
        }),
    )
    .unwrap();
    document_regions::append_solve_block_child(
        &mut ws,
        solve,
        SolveBlockRole::Constraint,
        RegionKind::Math(Statement::Evaluate(Expr::Compare {
            op: mathcrab_core::CompareOp::Eq,
            lhs: Box::new(Expr::Binary {
                op: mathcrab_core::BinOp::Pow,
                lhs: Box::new(Expr::Ident("x".into())),
                rhs: Box::new(Expr::Number(2.0)),
            }),
            rhs: Box::new(Expr::Number(4.0)),
        })),
    )
    .unwrap();
    document_regions::append_solve_block_child(
        &mut ws,
        solve,
        SolveBlockRole::Solver,
        RegionKind::Math(Statement::Evaluate(Expr::Call {
            name: "Find".into(),
            args: vec![Expr::Ident("x".into())],
        })),
    )
    .unwrap();

    let pdf = parse_pdf(export_worksheet_pdf(&ws, PageSelection::AllPages).unwrap());
    assert_eq!(pdf.pages().len(), 1);
    let text = pdf.pages()[0].content.joined_text();
    for needle in [
        "BeamHeader",
        "Beam PDF",
        "BeamFooter",
        "Area",
        "load",
        "span",
        "Guess Values",
        "Constraints",
        "Solver",
    ] {
        assert!(
            text.contains(needle),
            "missing {needle:?} in PDF text: {text:?}"
        );
    }
    // Solve Block chrome labels and child math equations must each be drawn
    // exactly once (no second child-render pass after the container bands).
    for needle in ["Guess Values", "Constraints", "Solver"] {
        assert_eq!(
            text.matches(needle).count(),
            1,
            "Solve Block band {needle:?} should appear once in PDF text: {text:?}"
        );
    }
    for token in ["Find", "(", ")"] {
        assert_eq!(
            text.lines().filter(|line| *line == token).count(),
            1,
            "Solve Block token {token:?} should appear once in PDF text: {text:?}"
        );
    }
    assert_eq!(
        text.lines().filter(|line| *line == ":=").count(),
        1,
        "guess definition math should render once: {text:?}"
    );
    assert_eq!(
        text.lines().filter(|line| *line == "x").count(),
        3,
        "guess, constraint and Find(x) variable tokens should each render once: {text:?}"
    );
    let image_xobject = pdf::find(&pdf.raw, b"/Subtype /Image", 0).is_some()
        || pdf::find(&pdf.raw, b"/Subtype/Image", 0).is_some()
        || pdf::find(&pdf.raw, b"/Image", 0).is_some();
    assert!(
        image_xobject,
        "embedded image XObject must be present in the exported PDF"
    );
    // Header and footer runs must sit inside the top/bottom page margins,
    // never in the content area or past the page edge.
    let runs = &pdf.pages()[0].content.runs;
    let header = runs
        .iter()
        .find(|run| run.text.contains("BeamHeader"))
        .expect("header text run");
    let footer = runs
        .iter()
        .find(|run| run.text.contains("BeamFooter"))
        .expect("footer text run");
    assert!(
        header.y > 0.0 && header.y < 72.0,
        "header must be in the top margin: {:?}",
        header
    );
    assert!(
        footer.y > 792.0 - 72.0 && footer.y < 792.0,
        "footer must be in the bottom margin: {:?}",
        footer
    );
}

#[test]
fn pdf_xref_trailer_and_page_tree_are_consistent_for_mixed_page_sizes() {
    let ws = paged_worksheet(
        &["alpha", "beta", "gamma"],
        &[(612.0, 792.0), (842.0, 595.0), (300.0, 400.0)],
    );
    let pdf = parse_pdf(export_worksheet_pdf(&ws, PageSelection::AllPages).unwrap());
    assert_eq!(pdf.declared_page_count(), 3);
    let pages = pdf.pages();
    assert_eq!(pages.len(), 3, "/Count equals the number of /Kids");
    let medias: Vec<(f32, f32)> = pages.iter().map(|page| page.media).collect();
    assert_eq!(medias, vec![(612.0, 792.0), (842.0, 595.0), (300.0, 400.0)]);
    for (page, (_, height)) in pages.iter().zip(&medias) {
        // Drawing uses a top-left origin: every block flips y around the
        // page height, so PDF coordinates equal page-local document points.
        assert!(!page.content.matrices.is_empty());
        for matrix in &page.content.matrices {
            assert_eq!(*matrix, [1.0, 0.0, 0.0, -1.0, 0.0, *height]);
        }
    }
    let texts: Vec<String> = pages
        .iter()
        .map(|page| page.content.joined_text())
        .collect();
    assert_eq!(texts, ["page alpha", "page beta", "page gamma"]);
}

/// Hints such as `type math…` belong to the screen. No export and no saved
/// file may contain them, or the old content of a block that was emptied.
#[test]
fn empty_blocks_leave_nothing_in_any_export_or_saved_file() {
    let dir = temp_dir("empty-blocks");
    let mut worksheet = Worksheet::new("Hints");
    let at = |y| Position { x: 90.0, y };
    worksheet.add(at(90.0), RegionKind::Text("Kept".into()));
    let emptied = worksheet.add(
        at(130.0),
        RegionKind::Math(mathcrab_parser::parse_statement("oldname := 4711").unwrap()),
    );
    worksheet.add(at(170.0), RegionKind::Text(String::new()));
    worksheet.add(
        at(210.0),
        RegionKind::RichText(mathcrab_document::RichTextDocument::default()),
    );
    worksheet.add(
        at(250.0),
        RegionKind::Plot(mathcrab_document::PlotRegion::new(
            mathcrab_plot::Plot::default(),
        )),
    );
    let sheet = dir.join("sheet.mcrab");
    fs::write(&sheet, to_mcrab_string(&worksheet).unwrap()).unwrap();
    let mut app = app_in(&dir, Some(sheet.clone()));

    let live = app.document().worksheet.clone();
    assert!(app.editor_mut().open_region(&live, emptied));
    app.editor_mut().select_all();
    app.editor_mut().backspace();
    assert_eq!(app.editor().region_source(emptied), Some(""));

    let check = |text: &str, what: &str| {
        assert!(text.contains("Kept"), "{what}: {text}");
        for hint in ["type", "math…", "…", "oldname", "4711", "y(x)", "▯"] {
            assert!(!text.contains(hint), "{what} shows {hint:?}: {text}");
        }
    };
    let pdf_text = |app: &mut MathcrabApp| {
        let bytes = app.export_pdf_bytes(PageSelection::AllPages).unwrap();
        parse_pdf(bytes).pages()[0].content.joined_text()
    };
    check(&pdf_text(&mut app), "PDF while editing");
    app.editor_mut().close_region();
    check(&pdf_text(&mut app), "PDF after leaving");

    let (html, rtf) = (dir.join("sheet.html"), dir.join("sheet.rtf"));
    assert!(app.export_html_to_path(&html));
    assert!(app.export_rtf_to_path(&rtf));
    for path in [&html, &rtf] {
        let text = fs::read_to_string(path).unwrap();
        assert!(text.contains("Kept"));
        assert!(
            !text.contains("oldname") && !text.contains("math…"),
            "{text}"
        );
    }

    assert!(app.save_to_path(&sheet));
    // The block on screen stays, only the file leaves it out.
    assert_eq!(app.editor().region_source(emptied), Some(""));
    let mut reopened = app_in(&dir, Some(sheet.clone()));
    assert!(reopened.document().worksheet.region(emptied).is_none());
    check(&pdf_text(&mut reopened), "PDF after reopening");
}

#[test]
fn pdf_leaves_out_the_hidden_parts_of_a_symbolic_result() {
    let text = |source: &str| {
        let mut worksheet = Worksheet::new("Hidden parts");
        let statement = mathcrab_parser::parse_statement(source).unwrap();
        let pos = Position { x: 90.0, y: 90.0 };
        worksheet.add(pos, RegionKind::Math(statement));
        let pdf = export_worksheet_pdf(&worksheet, PageSelection::AllPages).unwrap();
        parse_pdf(pdf).pages()[0].content.joined_text()
    };
    let shown = text("width + 1 -> expand");
    assert!(
        shown.contains("expand") && shown.contains("width"),
        "{shown}"
    );
    let hidden = text("width + 1 -> expand hide_lhs hide_keywords");
    assert!(!hidden.contains("expand"), "{hidden}");
    assert!(hidden.matches("width").count() < shown.matches("width").count());
}

#[test]
fn single_page_selection_exports_only_that_pages_content_and_size() {
    let ws = paged_worksheet(
        &["alpha", "beta", "gamma"],
        &[(612.0, 792.0), (842.0, 595.0), (300.0, 400.0)],
    );
    for (index, expected) in ["page alpha", "page beta", "page gamma"].iter().enumerate() {
        let pdf = parse_pdf(export_worksheet_pdf(&ws, PageSelection::SinglePage(index)).unwrap());
        assert_eq!(pdf.declared_page_count(), 1);
        let pages = pdf.pages();
        assert_eq!(
            pages[0].media,
            (ws.pages[index].width, ws.pages[index].height)
        );
        assert_eq!(pages[0].content.texts(), [expected.to_string()]);
    }
    assert_eq!(PageSelection::default(), PageSelection::AllPages);
    assert_eq!(PageSelection::current_page(2), PageSelection::SinglePage(2));
    assert_eq!(
        selected_page_count(3, PageSelection::current_page(2)).unwrap(),
        1
    );
}

#[test]
fn embedded_fonts_are_subset_truetype_cid_fonts_with_unicode_maps() {
    let pdf =
        parse_pdf(export_worksheet_pdf(&geometry_worksheet(), PageSelection::AllPages).unwrap());
    let fonts = pdf.fonts();
    assert!(!fonts.is_empty());
    let mut faces = Vec::new();
    for font in &fonts {
        assert_eq!(font.subtype, "Type0");
        assert_eq!(font.descendant_subtype, "CIDFontType2");
        assert!(
            font.has_to_unicode,
            "{} needs a ToUnicode map",
            font.base_font
        );
        let (tag, face) = font
            .base_font
            .split_once('+')
            .unwrap_or_else(|| panic!("{} must carry a subset tag", font.base_font));
        assert_eq!(tag.len(), 6);
        assert!(tag.bytes().all(|byte| byte.is_ascii_uppercase()));
        assert!(
            face.starts_with("LiberationSans") || face.starts_with("LiberationSerif"),
            "bundled face, got {face}"
        );
        // Embedded program is a real TrueType file and smaller than the
        // bundled face, i.e. a subset rather than the whole font.
        assert_eq!(&font.font_file[..4], &[0, 1, 0, 0], "TrueType sfnt version");
        let full = match face {
            "LiberationSans" => FONT_REGULAR_BYTES.len(),
            "LiberationSans-Italic" => FONT_ITALIC_BYTES.len(),
            "LiberationSans-Bold" => FONT_BOLD_BYTES.len(),
            "LiberationSerif" => MATH_FONT_REGULAR_BYTES.len(),
            "LiberationSerif-Italic" => MATH_FONT_ITALIC_BYTES.len(),
            "LiberationSerif-Bold" => MATH_FONT_BOLD_BYTES.len(),
            "LiberationSerif-BoldItalic" => MATH_FONT_BOLD_ITALIC_BYTES.len(),
            other => panic!("unexpected face {other}"),
        };
        assert!(font.font_file.len() < full, "{face} must be subset");
        faces.push(face.to_string());
    }
    // Text regions use Liberation Sans; math uses serif regular/italic faces.
    assert!(faces.iter().any(|face| face == "LiberationSans"));
    assert!(faces.iter().any(|face| face == "LiberationSerif"));
    assert!(faces.iter().any(|face| face == "LiberationSerif-Italic"));
}

#[test]
fn bundled_faces_parse_so_font_unavailable_is_unreachable() {
    for (face, bytes) in [
        ("regular", FONT_REGULAR_BYTES),
        ("italic", FONT_ITALIC_BYTES),
        ("bold", FONT_BOLD_BYTES),
        ("math regular", MATH_FONT_REGULAR_BYTES),
        ("math italic", MATH_FONT_ITALIC_BYTES),
        ("math bold", MATH_FONT_BOLD_BYTES),
        ("math bold italic", MATH_FONT_BOLD_ITALIC_BYTES),
    ] {
        assert!(
            krilla::text::Font::new(bytes.to_vec().into(), 0).is_some(),
            "bundled {face} face must parse"
        );
    }
    let message = ExportError::FontUnavailable { face: "italic" }.to_string();
    assert!(message.contains("italic"), "{message}");
}

#[test]
fn license_attachment_round_trips_the_exact_ofl_text() {
    let pdf = parse_pdf(
        export_worksheet_pdf(&Worksheet::new("License"), PageSelection::AllPages).unwrap(),
    );
    let (dict, data) = pdf
        .embedded_file(EMBEDDED_LICENSE_FILE_NAME)
        .expect("license attachment listed in /EmbeddedFiles");
    assert_eq!(data, FONT_LICENSE_TEXT.as_bytes());
    assert_eq!(pdf::name(&dict, "/Type").as_deref(), Some("EmbeddedFile"));
    assert_eq!(
        pdf::name(&dict, "/Subtype").as_deref(),
        Some("text#2Fplain")
    );
    assert!(FONT_LICENSE_TEXT.contains("SIL OPEN FONT LICENSE"));
}

#[test]
fn metadata_title_is_present_only_for_non_blank_titles() {
    let mut ws = Worksheet::new("Bridge (span) loads");
    let pdf = parse_pdf(export_worksheet_pdf(&ws, PageSelection::AllPages).unwrap());
    let info = pdf.info().expect("document info").to_vec();
    assert_eq!(
        pdf::literal(&info, "/Title").as_deref(),
        Some(&b"Bridge (span) loads"[..])
    );
    assert_eq!(
        pdf::literal(&info, "/Creator").as_deref(),
        Some(&b"Mathcrab"[..])
    );

    ws.title = "   ".into();
    let pdf = parse_pdf(export_worksheet_pdf(&ws, PageSelection::AllPages).unwrap());
    let info = pdf.info().map(<[u8]>::to_vec).unwrap_or_default();
    assert!(
        pdf::literal(&info, "/Title").is_none(),
        "blank title omitted"
    );
}

#[test]
fn exported_text_is_selectable_through_to_unicode_maps() {
    let mut ws = Worksheet::new("Selectable");
    ws.add(
        Position { x: 40.0, y: 40.0 },
        RegionKind::Text("Zebra crossing: π ≈ 3.14159, naïve café".into()),
    );
    ws.add(
        Position { x: 40.0, y: 120.0 },
        RegionKind::Math(Statement::Define {
            name: "width".into(),
            expr: Expr::Number(12.5),
        }),
    );
    ws.add(
        Position { x: 40.0, y: 160.0 },
        RegionKind::Math(Statement::Evaluate(Expr::Binary {
            op: BinOp::Mul,
            lhs: Box::new(Expr::Ident("width".into())),
            rhs: Box::new(Expr::Number(2.0)),
        })),
    );
    let pdf = parse_pdf(export_worksheet_pdf(&ws, PageSelection::AllPages).unwrap());
    let text = pdf.pages()[0].content.joined_text();
    assert!(
        text.contains("Zebra crossing: π ≈ 3.14159, naïve café"),
        "text region extracts verbatim: {text:?}"
    );
    assert!(text.contains("width"), "identifier extracts: {text:?}");
    assert!(text.contains("="), "inline equals extracts: {text:?}");
    assert!(text.contains("25"), "inline result extracts: {text:?}");
    assert!(!text.contains(char::REPLACEMENT_CHARACTER), "{text:?}");
}

#[test]
fn bold_italic_runs_use_the_bundled_bold_italic_face() {
    let regions = vec![math_region_with_style(
        0,
        0,
        "x".into(),
        "Emphasis",
        TextStyle {
            italic: true,
            bold: true,
        },
    )];
    let bytes = export_pdf_from_regions(
        "Bold italic",
        &[Page::default()],
        &regions,
        PageSelection::AllPages,
    )
    .unwrap();
    let pdf = parse_pdf(bytes);
    let faces: Vec<String> = pdf
        .fonts()
        .into_iter()
        .map(|font| font.base_font.split_once('+').unwrap().1.to_string())
        .collect();
    assert_eq!(
        faces,
        ["LiberationSerif-BoldItalic"],
        "the bundled bold-italic math face is embedded"
    );
    assert_eq!(pdf.pages()[0].content.texts(), ["Emphasis"]);
}

#[test]
fn hostile_and_missing_glyph_text_exports_a_structurally_valid_pdf() {
    let hostile = [
        "🙂🚀🦀",                           // astral emoji, no glyphs
        "\u{E000}\u{F8FF}\u{10FFFF}",       // private use
        "\u{0378}\u{0379}",                 // unassigned
        "\u{0}\u{7}\u{1b}[31m\u{7f}",       // control characters
        "e\u{301}\u{301}\u{301}\u{20dd}",   // stacked combining marks
        "\u{200d}\u{200b}\u{feff}\u{2060}", // zero-width format characters
        "مرحبا שלום",                       // right-to-left scripts
        "漢字かなカナ한국어",               // CJK, missing from the face
        "(unbalanced \\ parens) ) (",       // PDF string delimiters
        "\u{2028}\u{2029}",                 // Unicode line separators
    ];
    let mut ws = Worksheet::new("Hostile \u{0} title (");
    for (index, text) in hostile.iter().enumerate() {
        ws.add(
            Position {
                x: 40.0,
                y: 40.0 + 30.0 * index as f32,
            },
            RegionKind::Text((*text).into()),
        );
    }
    ws.add(
        Position { x: 300.0, y: 40.0 },
        RegionKind::Math(Statement::Evaluate(Expr::String(hostile.concat()))),
    );
    let first = export_worksheet_pdf(&ws, PageSelection::AllPages).expect("hostile export");
    let second = export_worksheet_pdf(&ws, PageSelection::AllPages).unwrap();
    assert_eq!(first, second, "missing glyphs do not break determinism");
    let pdf = parse_pdf(first);
    assert_eq!(pdf.declared_page_count(), 1);
    let text = pdf.pages()[0].content.joined_text();
    assert!(text.contains("(unbalanced"), "{text:?}");
    assert!(text.contains("parens)"), "{text:?}");
    assert!(text.contains("\""), "{text:?}");
}

// ---------------------------------------------------------------------------
// Geometry and determinism
// ---------------------------------------------------------------------------

#[test]
fn pdf_geometry_matches_screen_draw_ops_for_fractions_radicals_arrays_and_text() {
    let ws = geometry_worksheet();
    let regions = evaluate_worksheet(&ws);
    // The fixture really exercises fractions, radicals and errors.
    let ops: Vec<DrawOp> = regions
        .iter()
        .filter_map(|region| match &region.kind {
            RegionDisplayKind::Math { layout, .. } => Some(math_layout_to_draw_ops(
                layout,
                &LayoutStyle::new(MATH_FONT_SIZE),
                Point::default(),
            )),
            RegionDisplayKind::Text { .. }
            | RegionDisplayKind::RichText { .. }
            | RegionDisplayKind::Plot { .. } => None,
        })
        .flatten()
        .collect();
    assert!(ops.iter().any(|op| matches!(op, DrawOp::Rule { .. })));
    assert!(ops.iter().any(|op| matches!(op, DrawOp::Polyline { .. })));
    assert!(regions.iter().any(|region| matches!(
        &region.kind,
        RegionDisplayKind::Math {
            outcome: Some(EvalOutcome::Error(_)),
            ..
        }
    )));

    let pdf = parse_pdf(
        export_pdf_from_regions(&ws.title, &ws.pages, &regions, PageSelection::AllPages).unwrap(),
    );
    let pages = pdf.pages();
    assert_ink_matches(&pages[0].content, &regions, (0.0, 0.0));
}

#[test]
fn page_setup_margins_shift_all_ink_and_override_every_page_box() {
    let ws = geometry_worksheet();
    let regions = evaluate_worksheet(&ws);
    let setup = PageSetup {
        size: PageSize::A4,
        orientation: PageOrientation::Landscape,
        margins: Margins {
            top: 50.0,
            right: 30.0,
            bottom: 40.0,
            left: 20.0,
        },
    };
    // Document pages are ignored for the page box, even when invalid.
    let pages = vec![
        Page {
            width: f32::NAN,
            height: -5.0,
        },
        Page::default(),
    ];
    let pdf = parse_pdf(
        export_pdf_from_regions_with_setup(
            &ws.title,
            &pages,
            &regions,
            PageSelection::AllPages,
            &setup,
        )
        .expect("setup drives the page box"),
    );
    let exported = pdf.pages();
    assert_eq!(exported.len(), 2);
    let (width, height) = setup.page_dimensions_pt();
    for page in &exported {
        assert!(close(page.media.0, width) && close(page.media.1, height));
    }
    assert_ink_matches(&exported[0].content, &regions, (20.0, 50.0));
    assert!(exported[1].content.runs.is_empty(), "no regions on page 2");

    // Out-of-range margins are sanitized, never rejected.
    let hostile = PageSetup {
        margins: Margins {
            top: f32::NAN,
            right: f32::INFINITY,
            bottom: -10.0,
            left: 1.0e9,
        },
        ..setup
    };
    let bytes = export_pdf_from_regions_with_setup(
        &ws.title,
        &ws.pages,
        &regions,
        PageSelection::AllPages,
        &hostile,
    )
    .expect("hostile margins are sanitized");
    let sanitized = hostile.sanitized();
    let pdf = parse_pdf(bytes);
    let first = &pdf.pages()[0];
    let shifted = expected_ink(&regions[0], (sanitized.margins.left, sanitized.margins.top));
    let (x, y, text) = &shifted.runs[0];
    assert!(
        first
            .content
            .runs
            .iter()
            .any(|run| close(run.x, *x) && close(run.y, *y) && run.text == *text),
        "sanitized margins offset ink: {:?}",
        first.content.runs
    );
}

#[test]
fn exports_are_byte_identical_across_paths_sessions_and_time_fields() {
    let ws = geometry_worksheet();
    let dir = temp_dir("determinism");
    let first = dir.join("first.pdf");
    let second = dir.join("nested name ü.pdf");
    let report_a = export_worksheet_pdf_to_path(&first, &ws, PageSelection::AllPages).unwrap();
    let report_b = export_worksheet_pdf_to_path(&second, &ws, PageSelection::AllPages).unwrap();
    let bytes_a = fs::read(&first).unwrap();
    let bytes_b = fs::read(&second).unwrap();
    assert_eq!(bytes_a, bytes_b, "target path does not leak into the PDF");
    assert_eq!(report_a, report_b);
    assert_eq!(report_a.bytes, bytes_a.len());
    assert_eq!(report_a.page_count, 1);

    // A fresh editor session over the same worksheet exports identically.
    let editor = EditorSession::from_worksheet(&ws);
    let with_editor =
        export_worksheet_with_editor_pdf(&ws, &editor, PageSelection::AllPages).unwrap();
    assert_eq!(with_editor, bytes_a);

    // No wall-clock timestamps: the only PDF date is the fixed license date.
    let text = String::from_utf8_lossy(&bytes_a).into_owned();
    let dates: Vec<&str> = text
        .match_indices("(D:")
        .map(|(at, _)| &text[at..at + 18])
        .collect();
    assert!(!dates.is_empty());
    assert!(
        dates.iter().all(|date| *date == "(D:20240101000000Z"),
        "unexpected dates {dates:?}"
    );
    assert!(!text.contains("/CreationDate"), "no creation timestamp");
    assert_eq!(dir_entries(&dir).len(), 2, "{:?}", dir_entries(&dir));
    let _ = fs::remove_dir_all(&dir);
}

// ---------------------------------------------------------------------------
// Limits and error variants
// ---------------------------------------------------------------------------

#[test]
fn export_limit_constants_match_the_spec() {
    assert_eq!(MAX_EXPORT_PAGES, 4096);
    assert_eq!(MAX_EXPORT_REGIONS, 100_000);
    assert_eq!(MAX_EXPORT_DRAW_OPS, 2_000_000);
    assert_eq!(MAX_EXPORT_TEXT_BYTES, 16 * 1024 * 1024);
    assert_eq!(MAX_EXPORT_PAGE_DIMENSION_PT, 1_000_000.0);
}

#[test]
fn page_limit_is_exact_and_only_counts_selected_pages() {
    assert_eq!(
        selected_page_count(MAX_EXPORT_PAGES, PageSelection::AllPages).unwrap(),
        MAX_EXPORT_PAGES
    );
    assert!(matches!(
        selected_page_count(MAX_EXPORT_PAGES + 1, PageSelection::AllPages),
        Err(ExportError::TooManyPages {
            limit: MAX_EXPORT_PAGES
        })
    ));
    assert!(matches!(
        selected_page_count(0, PageSelection::SinglePage(0)),
        Err(ExportError::NoPages)
    ));

    let at_limit = vec![Page::default(); MAX_EXPORT_PAGES];
    let pdf = parse_pdf(
        export_pdf_from_regions("limit", &at_limit, &[], PageSelection::AllPages)
            .expect("exactly MAX_EXPORT_PAGES pages export"),
    );
    assert_eq!(pdf.declared_page_count(), MAX_EXPORT_PAGES);

    // One page out of an oversized worksheet is still a one-page export.
    let oversized = vec![Page::default(); MAX_EXPORT_PAGES + 1];
    let pdf = parse_pdf(
        export_pdf_from_regions(
            "single",
            &oversized,
            &[],
            PageSelection::SinglePage(MAX_EXPORT_PAGES),
        )
        .expect("single page of a huge worksheet"),
    );
    assert_eq!(pdf.declared_page_count(), 1);
    assert!(matches!(
        export_pdf_from_regions("huge", &oversized, &[], PageSelection::AllPages),
        Err(ExportError::TooManyPages {
            limit: MAX_EXPORT_PAGES
        })
    ));
}

#[test]
fn region_limit_is_exact_and_counts_regions_on_every_page() {
    let pages = vec![Page::default(), Page::default()];
    // All regions live on the unselected second page, so drawing is free.
    let mut regions: Vec<RegionDisplay> = (0..MAX_EXPORT_REGIONS as u64)
        .map(|id| text_region(id, 1, String::new()))
        .collect();
    let pdf = parse_pdf(
        export_pdf_from_regions("regions", &pages, &regions, PageSelection::SinglePage(0))
            .expect("exactly MAX_EXPORT_REGIONS regions export"),
    );
    assert_eq!(pdf.declared_page_count(), 1);

    regions.push(text_region(MAX_EXPORT_REGIONS as u64, 1, String::new()));
    assert!(matches!(
        export_pdf_from_regions("regions", &pages, &regions, PageSelection::SinglePage(0)),
        Err(ExportError::TooManyRegions {
            limit: MAX_EXPORT_REGIONS
        })
    ));
}

#[test]
fn text_budget_is_exact_sums_regions_and_ignores_unselected_pages() {
    let pages = vec![Page::default(), Page::default()];
    // Math sources count toward the preflight budget without being drawn.
    let exact = vec![math_region(0, 0, "a".repeat(MAX_EXPORT_TEXT_BYTES), "a")];
    export_pdf_from_regions("exact", &pages, &exact, PageSelection::AllPages)
        .expect("exactly MAX_EXPORT_TEXT_BYTES is accepted");

    let half = MAX_EXPORT_TEXT_BYTES / 2;
    let split_over = vec![
        math_region(0, 0, "a".repeat(half), "a"),
        math_region(1, 0, "b".repeat(half + 1), "b"),
    ];
    assert!(matches!(
        export_pdf_from_regions("over", &pages, &split_over, PageSelection::AllPages),
        Err(ExportError::TooMuchText {
            limit: MAX_EXPORT_TEXT_BYTES
        })
    ));

    // The same oversized content on an unselected page does not count.
    let elsewhere = vec![
        math_region(0, 1, "a".repeat(half), "a"),
        math_region(1, 1, "b".repeat(half + 1), "b"),
        math_region(2, 0, "c".into(), "c"),
    ];
    export_pdf_from_regions(
        "elsewhere",
        &pages,
        &elsewhere,
        PageSelection::SinglePage(0),
    )
    .expect("unselected pages are not preflighted");

    // Laid-out runs are counted again while drawing, so a layout far larger
    // than its source is still rejected.
    let drawn = vec![math_region(
        0,
        0,
        "x".into(),
        &"y".repeat(MAX_EXPORT_TEXT_BYTES + 1),
    )];
    assert!(matches!(
        export_pdf_from_regions("drawn", &pages, &drawn, PageSelection::AllPages),
        Err(ExportError::TooMuchText {
            limit: MAX_EXPORT_TEXT_BYTES
        })
    ));
}

#[test]
fn page_dimension_limit_is_exact_and_checked_only_for_selected_pages() {
    let limit = MAX_EXPORT_PAGE_DIMENSION_PT;
    let pdf = parse_pdf(
        export_pdf_from_regions(
            "edge",
            &[Page {
                width: limit,
                height: 1.0,
            }],
            &[],
            PageSelection::AllPages,
        )
        .expect("a page exactly at the dimension limit exports"),
    );
    assert_eq!(pdf.pages()[0].media, (limit, 1.0));

    let just_over = f32::from_bits(limit.to_bits() + 1);
    for (index, bad) in [
        Page {
            width: just_over,
            height: 792.0,
        },
        Page {
            width: 612.0,
            height: just_over,
        },
        Page {
            width: -0.0,
            height: 792.0,
        },
        Page {
            width: 612.0,
            height: f32::NEG_INFINITY,
        },
    ]
    .into_iter()
    .enumerate()
    {
        let pages = vec![Page::default(), bad];
        match export_pdf_from_regions("bad", &pages, &[], PageSelection::AllPages) {
            Err(ExportError::InvalidPage {
                page: 1,
                width,
                height,
            }) => {
                assert_eq!(width.to_bits(), bad.width.to_bits(), "case {index}");
                assert_eq!(height.to_bits(), bad.height.to_bits(), "case {index}");
            }
            other => panic!("case {index}: expected InvalidPage on page 1, got {other:?}"),
        }
        // Selecting only the valid page ignores the invalid one.
        export_pdf_from_regions("ok", &pages, &[], PageSelection::SinglePage(0))
            .unwrap_or_else(|error| panic!("case {index}: {error}"));
    }
}

#[test]
fn error_variants_display_one_based_pages_limits_and_sources() {
    use std::error::Error as _;
    let cases: Vec<(ExportError, &[&str])> = vec![
        (ExportError::NoPages, &["no pages"]),
        (
            ExportError::PageOutOfRange {
                requested: 4,
                available: 2,
            },
            &["page 5", "2-page"],
        ),
        (
            ExportError::InvalidPage {
                page: 0,
                width: f32::NAN,
                height: 792.0,
            },
            &["page 1", "NaN", "792"],
        ),
        (ExportError::TooManyPages { limit: 4096 }, &["4096-page"]),
        (
            ExportError::TooManyRegions { limit: 100_000 },
            &["100000-region"],
        ),
        (
            ExportError::TooManyDrawOps { limit: 2_000_000 },
            &["2000000"],
        ),
        (ExportError::TooMuchText { limit: 16 }, &["16-byte"]),
        (ExportError::FontUnavailable { face: "bold" }, &["bold"]),
    ];
    for (error, fragments) in cases {
        let message = error.to_string();
        for fragment in fragments {
            assert!(message.contains(fragment), "{message:?} lacks {fragment:?}");
        }
        assert!(error.source().is_none(), "{message} has no source");
    }

    let io = ExportError::from(std::io::Error::new(
        std::io::ErrorKind::PermissionDenied,
        "denied by test",
    ));
    assert!(matches!(io, ExportError::Io(_)));
    assert!(io.to_string().contains("denied by test"));
    assert!(io.source().is_some());

    let font = krilla::text::Font::new(FONT_REGULAR_BYTES.to_vec().into(), 0).unwrap();
    let pdf = ExportError::from(krilla::error::KrillaError::Font(
        font,
        "broken by test".into(),
    ));
    assert!(matches!(pdf, ExportError::Pdf(_)));
    assert!(pdf.to_string().contains("broken by test"), "{pdf}");
    assert!(pdf.source().is_some());

    fn assert_thread_safe<T: Send + Sync + 'static>() {}
    assert_thread_safe::<ExportError>();
}

/// Every pre-write failure, through every path-writing entry point, leaves a
/// missing target missing, an existing target byte-identical, and no
/// temporary siblings in the directory.
#[test]
fn failed_exports_never_create_or_modify_the_target() {
    let page = Page::default();
    let text = |page: usize, text: String| vec![text_region(0, page, text)];
    let too_many_regions: Vec<RegionDisplay> = (0..=MAX_EXPORT_REGIONS as u64)
        .map(|id| text_region(id, 0, String::new()))
        .collect();
    let cases: Vec<(&str, Vec<Page>, Vec<RegionDisplay>, PageSelection)> = vec![
        ("no-pages", vec![], vec![], PageSelection::AllPages),
        (
            "out-of-range",
            vec![page],
            vec![],
            PageSelection::SinglePage(1),
        ),
        (
            "invalid-page",
            vec![Page {
                width: 0.0,
                height: 10.0,
            }],
            vec![],
            PageSelection::AllPages,
        ),
        (
            "too-many-pages",
            vec![page; MAX_EXPORT_PAGES + 1],
            vec![],
            PageSelection::AllPages,
        ),
        (
            "too-many-regions",
            vec![page],
            too_many_regions,
            PageSelection::AllPages,
        ),
        (
            "too-much-text",
            vec![page],
            text(0, "t".repeat(MAX_EXPORT_TEXT_BYTES + 1)),
            PageSelection::AllPages,
        ),
    ];
    let dir = temp_dir("no-partial");
    for (label, pages, regions, selection) in &cases {
        let missing = dir.join(format!("{label}-missing.pdf"));
        let existing = dir.join(format!("{label}-existing.pdf"));
        fs::write(&existing, b"previous bytes").unwrap();
        let before = dir_entries(&dir);

        let plain = export_pdf_to_path(&missing, "t", pages, regions, *selection);
        assert!(plain.is_err(), "{label} must fail");
        let plain = export_pdf_to_path(&existing, "t", pages, regions, *selection);
        assert!(plain.is_err(), "{label} must fail");
        // The setup variant ignores document page sizes, so the invalid-page
        // case is a success there and is skipped.
        if *label != "invalid-page" {
            let setup = PageSetup::default();
            assert!(
                export_pdf_to_path_with_setup(&missing, "t", pages, regions, *selection, &setup)
                    .is_err(),
                "{label} must fail with setup"
            );
            assert!(
                export_pdf_to_path_with_setup(&existing, "t", pages, regions, *selection, &setup)
                    .is_err(),
                "{label} must fail with setup"
            );
        }

        assert!(!missing.exists(), "{label}: no file created");
        assert_eq!(fs::read(&existing).unwrap(), b"previous bytes", "{label}");
        assert_eq!(dir_entries(&dir), before, "{label}: no temp siblings");
    }

    // Worksheet-level entry point with an out-of-range selection.
    let target = dir.join("worksheet.pdf");
    assert!(matches!(
        export_worksheet_pdf_to_path(&target, &Worksheet::new("w"), PageSelection::SinglePage(3)),
        Err(ExportError::PageOutOfRange {
            requested: 3,
            available: 1
        })
    ));
    assert!(!target.exists());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn io_failures_report_io_and_create_nothing() {
    let dir = temp_dir("io");
    let ws = Worksheet::new("io");
    // A regular file used as a directory component cannot hold the target.
    let blocker = dir.join("blocker");
    fs::write(&blocker, b"file, not a directory").unwrap();
    let target = blocker.join("nested").join("out.pdf");
    let error = export_worksheet_pdf_to_path(&target, &ws, PageSelection::AllPages)
        .expect_err("parent is a regular file");
    assert!(matches!(error, ExportError::Io(_)), "{error:?}");
    assert!(error.to_string().starts_with("I/O error"), "{error}");
    assert_eq!(dir_entries(&dir), ["blocker"]);
    assert_eq!(fs::read(&blocker).unwrap(), b"file, not a directory");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn successful_export_replaces_an_existing_target_without_leftovers() {
    let dir = temp_dir("replace");
    let target = dir.join("Résumé π.pdf");
    fs::write(&target, b"stale contents that are longer than nothing").unwrap();
    let ws = paged_worksheet(&["one", "two"], &[(612.0, 792.0), (612.0, 792.0)]);
    let regions = evaluate_worksheet(&ws);
    let report = export_pdf_to_path(
        &target,
        &ws.title,
        &ws.pages,
        &regions,
        PageSelection::SinglePage(1),
    )
    .unwrap();
    let bytes = fs::read(&target).unwrap();
    assert_eq!(report.page_count, 1);
    assert_eq!(report.bytes, bytes.len());
    let pdf = parse_pdf(bytes);
    assert_eq!(pdf.pages()[0].content.texts(), ["page two"]);
    assert_eq!(dir_entries(&dir), ["Résumé π.pdf"]);

    let setup = PageSetup {
        size: PageSize::A4,
        ..PageSetup::default()
    };
    let report = export_pdf_to_path_with_setup(
        &target,
        &ws.title,
        &ws.pages,
        &regions,
        PageSelection::AllPages,
        &setup,
    )
    .unwrap();
    assert_eq!(report.page_count, 2);
    let pdf = parse_pdf(fs::read(&target).unwrap());
    let (width, height) = setup.page_dimensions_pt();
    for page in pdf.pages() {
        assert!(close(page.media.0, width) && close(page.media.1, height));
    }
    assert_eq!(dir_entries(&dir), ["Résumé π.pdf"]);
    let _ = fs::remove_dir_all(&dir);
}

// ---------------------------------------------------------------------------
// Startup arguments
// ---------------------------------------------------------------------------

fn open_of(args: &[&str]) -> Result<Option<PathBuf>, String> {
    parse_args(args.iter().copied()).map(|options| options.open)
}

#[test]
fn startup_end_of_options_makes_every_later_argument_a_path() {
    assert_eq!(open_of(&["--"]), Ok(None));
    assert_eq!(open_of(&["--", "--open"]), Ok(Some("--open".into())));
    assert_eq!(open_of(&["--", "-x.mcrab"]), Ok(Some("-x.mcrab".into())));
    assert_eq!(open_of(&["--", "--"]), Ok(Some("--".into())));
    assert_eq!(
        open_of(&["--open", "a.mcrab", "--"]),
        Ok(Some("a.mcrab".into()))
    );
    assert!(open_of(&["--", "a.mcrab", "b.mcrab"]).is_err());
    assert!(open_of(&["--open", "a.mcrab", "--", "b.mcrab"]).is_err());
    assert!(open_of(&["--", ""]).is_err(), "empty path after --");
}

#[test]
fn startup_open_value_is_taken_verbatim_and_lone_dash_is_a_path() {
    assert_eq!(open_of(&["-"]), Ok(Some("-".into())));
    assert_eq!(
        open_of(&["--open", "-dash.mcrab"]),
        Ok(Some("-dash.mcrab".into()))
    );
    assert_eq!(open_of(&["--open", "--"]), Ok(Some("--".into())));
    assert_eq!(open_of(&["--open=a=b.mcrab"]), Ok(Some("a=b.mcrab".into())));
    assert_eq!(open_of(&["--open==x"]), Ok(Some("=x".into())));
    assert_eq!(
        open_of(&["--open", "dir with spaces/Ünïcode π.mcrab"]),
        Ok(Some("dir with spaces/Ünïcode π.mcrab".into()))
    );
}

#[test]
fn startup_rejects_missing_empty_duplicate_and_unknown_arguments() {
    for args in [
        &["--open"][..],
        &["--open="],
        &["--open", ""],
        &[""],
        &["--open", "a", "--open", "b"],
        &["--open", "a", "--open", "a"],
        &["--open=a", "b"],
        &["a", "--open", "b"],
        &["a", "--open=b"],
        &["-x"],
        &["--help"],
        &["--open-file", "a"],
        &["--OPEN", "a"],
        &["-o", "a"],
    ] {
        assert!(open_of(args).is_err(), "{args:?} must be rejected");
    }
    let message = open_of(&["--bogus"]).unwrap_err();
    assert!(message.contains("--bogus"), "{message}");
    let message = open_of(&["a", "b"]).unwrap_err();
    assert!(message.contains("at most one"), "{message}");
    let message = open_of(&["--open", ""]).unwrap_err();
    assert!(message.contains("empty"), "{message}");
    assert_eq!(
        parse_args(Vec::<OsString>::new()),
        Ok(StartupOptions::default())
    );
}

#[cfg(unix)]
#[test]
fn startup_preserves_non_utf8_paths_for_positional_and_open_flag() {
    use std::os::unix::ffi::{OsStrExt, OsStringExt};
    let raw = b"/tmp/sheet-\xff\xfe-\x80.mcrab".to_vec();
    let path = OsString::from_vec(raw.clone());

    let positional = parse_args([path.clone()]).unwrap().open.unwrap();
    assert_eq!(positional.as_os_str().as_bytes(), raw.as_slice());

    let flagged = parse_args([OsString::from("--open"), path.clone()])
        .unwrap()
        .open
        .unwrap();
    assert_eq!(flagged.as_os_str().as_bytes(), raw.as_slice());

    let after_separator = parse_args([OsString::from("--"), path])
        .unwrap()
        .open
        .unwrap();
    assert_eq!(after_separator.as_os_str().as_bytes(), raw.as_slice());
}

/// Spec: `parse_args` "preserves OsString path handling" for every accepted
/// form. The `--open=<path>` form currently decodes the argument lossily, so
/// a non-UTF-8 path opens a different (U+FFFD-substituted) file name.
#[cfg(unix)]
#[test]
fn startup_preserves_non_utf8_paths_in_open_equals_form() {
    use std::os::unix::ffi::{OsStrExt, OsStringExt};
    let raw_path = b"/tmp/sheet-\xff.mcrab".to_vec();
    let mut argument = b"--open=".to_vec();
    argument.extend_from_slice(&raw_path);
    let open = parse_args([OsString::from_vec(argument)])
        .expect("--open=<non-UTF-8 path> is accepted")
        .open
        .unwrap();
    assert_eq!(
        open.as_os_str().as_bytes(),
        raw_path.as_slice(),
        "expected the exact bytes after --open=, got {open:?}"
    );
}

#[cfg(windows)]
#[test]
fn startup_preserves_unpaired_surrogate_paths_on_windows() {
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    let wide: Vec<u16> = "C:\\sheets\\a"
        .encode_utf16()
        .chain([0xD800])
        .chain(".mcrab".encode_utf16())
        .collect();
    let path = OsString::from_wide(&wide);
    let positional = parse_args([path.clone()]).unwrap().open.unwrap();
    assert_eq!(
        positional.as_os_str().encode_wide().collect::<Vec<_>>(),
        wide
    );
    let flagged = parse_args([OsString::from("--open"), path])
        .unwrap()
        .open
        .unwrap();
    assert_eq!(flagged.as_os_str().encode_wide().collect::<Vec<_>>(), wide);
}

// ---------------------------------------------------------------------------
// Platform hooks (never spawned here)
// ---------------------------------------------------------------------------

#[test]
fn platform_hooks_exist_on_every_target_with_the_same_signature() {
    // Compile-time gate: both hooks resolve on every target configuration.
    type PathHook = fn(&Path) -> Result<(), PlatformError>;
    let hooks: [PathHook; 2] = [platform::open_file, platform::print_file];
    assert_eq!(hooks.len(), 2);

    fn assert_error<T: std::error::Error + Send + Sync + 'static>() {}
    assert_error::<PlatformError>();
}

#[test]
fn platform_errors_describe_the_failure_and_expose_the_spawn_source() {
    use std::error::Error as _;
    let unsupported = PlatformError::Unsupported;
    assert_eq!(unsupported.to_string(), "not supported on this platform");
    assert!(unsupported.source().is_none());

    let spawn = PlatformError::Spawn {
        program: "xdg-open",
        source: std::io::Error::new(std::io::ErrorKind::NotFound, "helper missing"),
    };
    let message = spawn.to_string();
    assert!(message.contains("xdg-open"), "{message}");
    assert!(message.contains("helper missing"), "{message}");
    let source = spawn.source().expect("spawn source");
    let io = source
        .downcast_ref::<std::io::Error>()
        .expect("io::Error source");
    assert_eq!(io.kind(), std::io::ErrorKind::NotFound);
    assert!(format!("{spawn:?}").contains("Spawn"));
}

#[cfg(target_arch = "wasm32")]
#[test]
fn platform_hooks_are_unsupported_on_wasm() {
    assert!(matches!(
        platform::open_file(Path::new("x.pdf")),
        Err(PlatformError::Unsupported)
    ));
    assert!(matches!(
        platform::print_file(Path::new("x.pdf")),
        Err(PlatformError::Unsupported)
    ));
}

// ---------------------------------------------------------------------------
// Headless GUI scenarios
// ---------------------------------------------------------------------------

fn assert_error_banner(harness: &Harness<'static, MathcrabApp>, fragment: &str) {
    let banner = harness.get_by_label_contains(fragment);
    let value = banner.accesskit_node().value().unwrap_or_default();
    assert!(value.contains("Error:"), "banner value: {value}");
}

#[test]
fn malformed_startup_files_show_an_error_banner_and_keep_a_blank_document() {
    let dir = temp_dir("malformed");
    let valid = to_mcrab_string(&geometry_worksheet()).unwrap();
    let as_dir = dir.join("directory.mcrab");
    fs::create_dir_all(&as_dir).unwrap();
    let cases: Vec<(&str, Vec<u8>)> = vec![
        ("empty.mcrab", Vec::new()),
        ("binary.mcrab", vec![0, 159, 146, 150, 0xff, 0xfe, 0, 1]),
        ("latin1.mcrab", b"{\"title\": \"caf\xe9\"}".to_vec()),
        (
            "truncated.mcrab",
            valid.as_bytes()[..valid.len() / 2].to_vec(),
        ),
        (
            "wrong-format.mcrab",
            br#"{"format": "something.else", "version": 0}"#.to_vec(),
        ),
        (
            "future-version.mcrab",
            valid
                .replace("\"version\": 0", "\"version\": 999")
                .into_bytes(),
        ),
        ("deep.mcrab", "[".repeat(50_000).into_bytes()),
        ("nul-bytes.mcrab", b"\0\0\0\0".to_vec()),
    ];
    let mut paths: Vec<PathBuf> = cases
        .iter()
        .map(|(name, bytes)| {
            let path = dir.join(name);
            fs::write(&path, bytes).unwrap();
            path
        })
        .collect();
    paths.push(as_dir);

    for path in paths {
        let app = app_in(&dir, Some(path.clone()));
        let error = app
            .status_error()
            .unwrap_or_else(|| panic!("{} must fail to open", path.display()))
            .to_string();
        assert!(error.starts_with("Failed to open"), "{error}");
        assert!(app.document().worksheet.regions().is_empty());
        assert!(app.document().path.is_none(), "no partial document");
        assert!(app.document().window_title().starts_with("Untitled"));

        let mut harness = build_harness(app);
        assert_error_banner(&harness, "Failed to open");
        assert_eq!(harness.state().sheet().regions.len(), 0);
        // Long messages (the path appears twice) can push the Dismiss button
        // past the window edge, so dismiss through the accessibility action
        // that keyboard and screen-reader users have.
        harness.get_by_label("Dismiss").click_accesskit();
        harness.run();
        assert!(
            harness.state().status_error().is_none(),
            "{}: {:?}",
            path.display(),
            harness.state().status_error()
        );
    }
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn opening_a_malformed_file_over_a_loaded_document_keeps_it_and_shows_the_banner() {
    let dir = temp_dir("keep-loaded");
    let source = dir.join("sheet.mcrab");
    fs::copy(fixture_path(), &source).unwrap();
    let broken = dir.join("broken.mcrab");
    fs::write(&broken, b"{ not a worksheet").unwrap();
    let mut harness = build_harness(app_in(&dir, Some(source.clone())));
    assert_eq!(harness.state().sheet().regions.len(), 8);

    assert!(!harness.state_mut().open_path(&broken));
    harness.run();
    assert_error_banner(&harness, "broken.mcrab");
    assert_eq!(harness.state().sheet().regions.len(), 8);
    assert_eq!(
        harness.state().document().path.as_deref(),
        Some(source.as_path())
    );
    assert!(
        !harness
            .state()
            .preferences()
            .recent_files
            .iter()
            .any(|recent| recent == &broken),
        "failed opens are not added to recent files"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[derive(Debug)]
struct TestDrop(PathBuf);

impl egui::DroppedFile for TestDrop {
    fn path(&self) -> &Path {
        &self.0
    }

    fn bytes(&self) -> Result<Vec<u8>, String> {
        fs::read(&self.0).map_err(|error| error.to_string())
    }
}

fn drop_file(harness: &mut Harness<'static, MathcrabApp>, path: PathBuf) {
    harness
        .input_mut()
        .dropped_files
        .push(Arc::new(TestDrop(path)));
    harness.run();
}

#[test]
fn dropped_files_open_worksheets_and_reject_other_files_with_a_banner() {
    let dir = temp_dir("drop");
    let notes = dir.join("notes.txt");
    fs::write(&notes, b"plain text").unwrap();
    let sheet = dir.join("UPPER.MCRAB");
    fs::copy(fixture_path(), &sheet).unwrap();
    let mut harness = build_harness(app_in(&dir, None));

    drop_file(&mut harness, notes);
    assert_error_banner(&harness, "Unsupported dropped file");
    assert!(harness.state().sheet().regions.is_empty());

    drop_file(&mut harness, sheet.clone());
    assert!(harness.state().status_error().is_none());
    assert_eq!(harness.state().sheet().regions.len(), 8);
    assert_eq!(
        harness.state().document().path.as_deref(),
        Some(sheet.as_path())
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn print_flow_reports_export_failures_without_spawning_or_leaving_files() {
    let dir = temp_dir("print-fail");
    let source = dir.join("tp11printfail.mcrab");
    fs::copy(fixture_path(), &source).unwrap();
    let mut harness = build_harness(app_in(&dir, Some(source)));

    // The export step fails (page out of range) before any helper process
    // could be spawned, so this is safe to run anywhere.
    assert!(
        !harness
            .state_mut()
            .print_or_open_pdf(PageSelection::SinglePage(99))
    );
    harness.run();
    assert!(harness.state().status_notice().is_none());
    let error = harness.state().status_error().unwrap().to_string();
    assert!(error.contains("Failed to export PDF"), "{error}");
    assert!(error.contains("page 100"), "{error}");
    assert_error_banner(&harness, "Failed to export PDF");

    let prefix = format!("mathcrab-tp11printfail-{}-", std::process::id());
    let leftovers: Vec<String> = fs::read_dir(std::env::temp_dir())
        .unwrap()
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name.starts_with(&prefix))
        .collect();
    assert!(leftovers.is_empty(), "temporary PDFs left: {leftovers:?}");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn app_export_errors_and_extension_defaulting_are_reported_in_the_status_bar() {
    let dir = temp_dir("app-export");
    let source = dir.join("sheet.mcrab");
    fs::copy(fixture_path(), &source).unwrap();
    let mut harness = build_harness(app_in(&dir, Some(source)));

    // Out-of-range selection: error banner, no file, previous file intact.
    let target = dir.join("keep.pdf");
    fs::write(&target, b"keep me").unwrap();
    assert!(
        !harness
            .state_mut()
            .export_pdf_to_path(&target, PageSelection::SinglePage(7))
    );
    harness.run();
    assert_eq!(fs::read(&target).unwrap(), b"keep me");
    assert!(harness.state().status_notice().is_none());
    assert_error_banner(&harness, "Failed to export PDF");

    // Byte export surfaces the error to the caller without touching status.
    harness.get_by_label("Dismiss").click();
    harness.run();
    assert!(matches!(
        harness
            .state_mut()
            .export_pdf_bytes(PageSelection::SinglePage(2)),
        Err(ExportError::PageOutOfRange {
            requested: 2,
            available: 2
        })
    ));
    assert!(harness.state().status_error().is_none());

    // A dialog/override path without an extension gets `.pdf` appended.
    let stem = dir.join("report");
    harness
        .state_mut()
        .set_export_path_override(Some(stem.clone()));
    harness.get_by_label("File").click();
    harness.run();
    harness.get_by_label("Export PDF…").click();
    harness.run();
    assert!(!stem.exists());
    let written = dir.join("report.pdf");
    let pdf = parse_pdf(fs::read(&written).expect("report.pdf written"));
    assert_eq!(pdf.declared_page_count(), 2);
    let notice = harness.state().status_notice().unwrap().to_string();
    assert!(notice.contains("report.pdf"), "{notice}");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn export_uses_live_unsaved_edits_and_leaves_the_document_dirty() {
    let dir = temp_dir("live-export");
    let source = dir.join("sheet.mcrab");
    fs::copy(fixture_path(), &source).unwrap();
    let mut harness = build_harness(app_in(&dir, Some(source.clone())));
    let on_disk = fs::read(&source).unwrap();

    // Text region 5 is on page 1; edit it through the keyboard.
    assert!(harness.state_mut().select_region(5));
    assert!(harness.state_mut().edit_selected());
    harness.run();
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    harness.event(egui::Event::Text("Live edit marker".into()));
    harness.run();
    harness.key_press(egui::Key::Escape);
    harness.run();
    assert!(harness.state().document().dirty);

    let bytes = harness
        .state_mut()
        .export_pdf_bytes(PageSelection::SinglePage(0))
        .unwrap();
    let pdf = parse_pdf(bytes);
    let text = pdf.pages()[0].content.joined_text();
    assert!(text.contains("Live edit marker"), "{text:?}");
    assert!(!text.contains("Synthetic Mathcrab worksheet"), "{text:?}");
    assert!(harness.state().document().dirty, "export is not a save");
    assert_eq!(fs::read(&source).unwrap(), on_disk, "source file untouched");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn toolbar_buttons_expose_roles_descriptions_and_enabled_state() {
    let dir = temp_dir("toolbar-a11y");
    let mut harness = build_harness(app_in(&dir, None));
    // Always-visible Row 1 & status bar buttons.
    for label in ["Undo", "Redo", "Zoom −", "Zoom +"] {
        let node = harness.get_by_label(label);
        assert_eq!(
            node.accesskit_node().role(),
            egui::accesskit::Role::Button,
            "{label} role"
        );
        let description = node.accesskit_node().description().unwrap_or_default();
        assert!(
            !description.trim().is_empty(),
            "{label} needs a description"
        );
    }
    // File menu buttons.
    harness.get_by_label("File").click();
    harness.run();
    for label in ["Open…", "New", "Save", "Save as…", "Export PDF…"] {
        let node = harness.get_by_label(label);
        assert_eq!(
            node.accesskit_node().role(),
            egui::accesskit::Role::Button,
            "{label} role"
        );
        let description = node.accesskit_node().description().unwrap_or_default();
        assert!(
            !description.trim().is_empty(),
            "{label} needs a description"
        );
    }
    // Document tab buttons.
    harness.get_by_label("Page").click();
    harness.run();
    for label in [
        "New page",
        "Remove page",
        "Prev page",
        "Next page",
        "Page setup…",
        "Display…",
    ] {
        let node = harness.get_by_label(label);
        assert_eq!(
            node.accesskit_node().role(),
            egui::accesskit::Role::Button,
            "{label} role"
        );
        let description = node.accesskit_node().description().unwrap_or_default();
        assert!(
            !description.trim().is_empty(),
            "{label} needs a description"
        );
    }

    // A fresh single-page document has nothing to undo, redo or remove.
    for label in ["Undo", "Redo", "Remove page", "Prev page", "Next page"] {
        assert!(
            harness.get_by_label(label).accesskit_node().is_disabled(),
            "{label} starts disabled"
        );
    }
    harness.get_by_label("New page").click();
    harness.run();
    assert_eq!(harness.state().page_count(), 2);
    for label in ["Undo", "Remove page", "Prev page"] {
        assert!(
            !harness.get_by_label(label).accesskit_node().is_disabled(),
            "{label} enabled after adding a page"
        );
    }
    assert!(harness.get_by_label("Redo").accesskit_node().is_disabled());
    harness.get_by_label("Undo").click();
    harness.run();
    assert_eq!(harness.state().page_count(), 1);
    assert!(!harness.get_by_label("Redo").accesskit_node().is_disabled());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn toolbar_theme_button_cycles_system_light_dark_and_persists_each_step() {
    let dir = temp_dir("theme-cycle");
    let prefs_path = dir.join("preferences.conf");
    save_preferences(
        &prefs_path,
        &Preferences {
            theme: ThemePreference::System,
            ..Preferences::default()
        },
    )
    .unwrap();
    let mut harness = build_harness(app_in(&dir, None));
    harness.input_mut().system_theme = Some(egui::Theme::Dark);
    harness.run();
    assert_eq!(harness.ctx.theme(), egui::Theme::Dark);

    harness.get_by_label("Page").click();
    harness.run();
    for (label, next, theme) in [
        ("Theme: system", ThemePreference::Light, egui::Theme::Light),
        ("Theme: light", ThemePreference::Dark, egui::Theme::Dark),
        ("Theme: dark", ThemePreference::System, egui::Theme::Dark),
    ] {
        harness.get_by_label(label).click();
        harness.run();
        assert_eq!(harness.state().preferences().theme, next, "after {label}");
        assert_eq!(
            load_preferences(&prefs_path).theme,
            next,
            "persisted after {label}"
        );
        assert_eq!(harness.ctx.theme(), theme, "applied after {label}");
    }
    // Back on System, the OS theme drives the UI again.
    harness.input_mut().system_theme = Some(egui::Theme::Light);
    harness.run();
    assert_eq!(harness.ctx.theme(), egui::Theme::Light);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn page_setup_window_cancels_resets_and_refuses_impossible_margins() {
    let dir = temp_dir("page-setup-dialog");
    let prefs_path = dir.join("preferences.conf");
    let mut harness = build_harness(app_in(&dir, None));

    // Cancel discards a changed draft.
    harness.get_by_label("Page").click();
    harness.run();
    harness.get_by_label("Page setup…").click();
    harness.run();
    harness.get_by_label("A4").click();
    harness.run();
    assert!(harness.query_by_label_contains("A4 portrait").is_some());
    harness.get_by_label("Cancel").click();
    harness.run();
    assert!(!harness.state().page_setup_dialog_open());
    assert_eq!(
        harness.state().preferences().page_setup,
        PageSetup::default()
    );

    // Reset restores Letter, portrait and normal margins in the draft.
    harness.get_by_label("Page setup…").click();
    harness.run();
    harness.get_by_label("A4").click();
    harness.run();
    harness.get_by_label("Landscape").click();
    harness.run();
    harness.get_by_label("Reset").click();
    harness.run();
    assert!(harness.query_by_label_contains("Letter portrait").is_some());

    // A margin that is too large is refused and the last good one stays.
    for value in ["1.5", "90"] {
        harness
            .get_by_role_and_label(egui::accesskit::Role::TextInput, "Left margin")
            .click();
        harness.run();
        harness.event(egui::Event::Text(value.to_owned()));
        harness.run();
        harness.key_press(egui::Key::Enter);
        harness.run();
    }
    harness.get_by_label("Apply").click();
    harness.run();
    assert!(!harness.state().page_setup_dialog_open());
    let applied = harness.state().preferences().page_setup;
    assert_eq!(applied.margins.left, 108.0, "{applied:?}");
    assert_eq!(load_preferences(&prefs_path).page_setup, applied);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn programmatic_page_setup_sanitizes_hostile_values_before_persisting() {
    let dir = temp_dir("page-setup-api");
    let prefs_path = dir.join("preferences.conf");
    let mut harness = build_harness(app_in(&dir, None));
    let hostile = PageSetup {
        size: PageSize::A4,
        orientation: PageOrientation::Landscape,
        margins: Margins {
            top: f32::NAN,
            right: -50.0,
            bottom: f32::INFINITY,
            left: 1.0e12,
        },
    };
    // A pristine blank document adopts the new geometry without getting dirty.
    assert!(harness.state_mut().update_page_setup(hostile, false));
    harness.run();
    let applied = harness.state().preferences().page_setup;
    assert_eq!(applied, hostile.sanitized());
    for margin in [
        applied.margins.top,
        applied.margins.right,
        applied.margins.bottom,
        applied.margins.left,
    ] {
        assert!(
            margin.is_finite() && (0.0..=144.0).contains(&margin),
            "{applied:?}"
        );
    }
    assert_eq!(load_preferences(&prefs_path).page_setup, applied);
    assert!(!harness.state().document().dirty);
    assert_eq!(
        harness.state().document().worksheet.pages[0],
        applied.page()
    );

    let pdf = parse_pdf(
        harness
            .state_mut()
            .export_pdf_bytes(PageSelection::AllPages)
            .unwrap(),
    );
    let (width, height) = applied.page_dimensions_pt();
    let media = pdf.pages()[0].media;
    assert!(close(media.0, width) && close(media.1, height), "{media:?}");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn shortcuts_and_about_dialogs_close_with_buttons_and_escape() {
    let dir = temp_dir("dialogs");
    let mut harness = build_harness(app_in(&dir, None));

    harness.key_press(egui::Key::F1);
    harness.run();
    assert!(harness.state().shortcuts_dialog_open());
    for shortcut in [
        "Save: Ctrl+S",
        "Export PDF: Ctrl+Alt+E",
        "Page setup: Ctrl+Shift+P",
        "Undo: Ctrl+Z",
    ] {
        assert!(
            harness.query_by_label_contains(shortcut).is_some(),
            "shortcuts dialog lists {shortcut}"
        );
    }
    harness.get_by_label("Close").click();
    harness.run();
    assert!(!harness.state().shortcuts_dialog_open());

    harness.state_mut().open_about_dialog();
    harness.run();
    assert!(harness.state().about_dialog_open());
    harness.key_press(egui::Key::Escape);
    harness.run();
    assert!(!harness.state().about_dialog_open(), "Esc closes About");

    // Opening one dialog closes any other.
    harness.state_mut().open_display_dialog();
    harness.state_mut().open_page_setup_dialog();
    harness.run();
    assert!(harness.state().page_setup_dialog_open());
    assert!(!harness.state().display_dialog_open());
    harness.key_press(egui::Key::Escape);
    harness.run();
    assert!(!harness.state().page_setup_dialog_open());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn wp173_pdf_export_honors_formatted_aligned_header_footer_paragraphs() {
    use mathcrab_document::{
        HeaderFooterField, HeaderFooterItem, HeaderFooterRichText, HeaderFooterRun,
        HeaderFooterRunContent, HeaderFooterSet, TextAlignment, TextRunStyle,
    };

    let mut ws = Worksheet::new("Formatted header PDF");
    ws.header_footer = HeaderFooterSet {
        header: vec![HeaderFooterItem::rich_text(HeaderFooterRichText::new(
            TextAlignment::Center,
            vec![
                HeaderFooterRun::new(
                    HeaderFooterRunContent::Text("CenterBanner".into()),
                    TextRunStyle {
                        bold: true,
                        font_size: Some(14.0),
                        color: Some("#c00000".into()),
                        ..TextRunStyle::default()
                    },
                ),
                HeaderFooterRun::new(
                    HeaderFooterRunContent::Field(HeaderFooterField::PageNumber),
                    TextRunStyle {
                        italic: true,
                        ..TextRunStyle::default()
                    },
                ),
            ],
        ))],
        footer: vec![HeaderFooterItem::rich_text(HeaderFooterRichText::new(
            TextAlignment::Right,
            vec![HeaderFooterRun::new(
                HeaderFooterRunContent::Text("RightFooter".into()),
                TextRunStyle {
                    underline: true,
                    ..TextRunStyle::default()
                },
            )],
        ))],
        ..HeaderFooterSet::default()
    };
    let bytes = export_worksheet_pdf(&ws, PageSelection::AllPages).unwrap();
    let pdf = parse_pdf(bytes);
    let runs = &pdf.pages()[0].content.runs;
    let header = runs
        .iter()
        .find(|run| run.text.contains("CenterBanner"))
        .expect("formatted header run");
    assert!((header.size - 14.0).abs() < 0.1, "{header:?}");
    assert!(
        header.x > 200.0 && header.x < 350.0,
        "centered header expected near page center, got {header:?}"
    );
    assert!(header.y > 0.0 && header.y < 72.0, "{header:?}");
    let page_field = runs
        .iter()
        .find(|run| run.text.trim() == "1")
        .expect("inline page field");
    assert!(page_field.x > header.x, "{page_field:?}");
    let footer = runs
        .iter()
        .find(|run| run.text.contains("RightFooter"))
        .expect("right-aligned footer run");
    assert!(
        footer.x > 450.0,
        "right-aligned footer expected near right margin, got {footer:?}"
    );
    assert!(footer.y > 720.0 && footer.y < 792.0, "{footer:?}");
}

#[test]
fn wp173_pdf_header_footer_zones_share_a_row_and_images_stay_in_their_bands() {
    use mathcrab_document::{
        HeaderFooterItem, HeaderFooterRichText, HeaderFooterRun, HeaderFooterSet, ImageContent,
        ImageFormat, ImageSource, TextAlignment,
    };

    let logo = |height: f32| {
        HeaderFooterItem::image(ImageContent {
            source: ImageSource::Embedded {
                format: ImageFormat::Png,
                base64: "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=".into(),
            },
            display_width: 40.0,
            display_height: height,
            preserve_aspect_ratio: true,
        })
    };
    let zone = |alignment, text: &str| {
        HeaderFooterItem::rich_text(HeaderFooterRichText::new(
            alignment,
            vec![HeaderFooterRun::plain_text(text)],
        ))
    };
    let mut ws = Worksheet::new("Zones");
    ws.header_footer = HeaderFooterSet {
        header: vec![
            zone(TextAlignment::Left, "LeftTitle"),
            zone(TextAlignment::Center, "MiddleNote"),
            zone(TextAlignment::Right, "RightPage"),
            logo(30.0),
        ],
        footer: vec![logo(47.0), zone(TextAlignment::Right, "FooterPage")],
        ..HeaderFooterSet::default()
    };
    let pdf = parse_pdf(export_worksheet_pdf(&ws, PageSelection::AllPages).unwrap());
    let content = &pdf.pages()[0].content;
    let run = |text: &str| {
        content
            .runs
            .iter()
            .find(|run| run.text == text)
            .unwrap_or_else(|| panic!("missing {text}"))
    };
    let (left, middle, right) = (run("LeftTitle"), run("MiddleNote"), run("RightPage"));
    assert!(close(left.y, middle.y) && close(left.y, right.y));
    assert!(left.x < middle.x && middle.x < right.x);

    // Image matrices start at the left margin and measure y from the page
    // bottom to the image bottom.
    let tops: Vec<f32> = content
        .matrices
        .iter()
        .filter(|m| close(m[4], 72.0))
        .map(|m| 792.0 - m[5] - m[3])
        .collect();
    let [header_top, footer_top] = tops[..] else {
        panic!("two image placements expected: {:?}", content.matrices);
    };
    assert!(header_top > left.y && header_top + 30.0 <= 72.0, "{tops:?}");
    assert!(
        footer_top >= 720.0 && footer_top + 47.0 <= 792.0,
        "{tops:?}"
    );
    let footer = run("FooterPage");
    assert!(footer.y > footer_top && footer.y < footer_top + 47.0);
}

#[test]
fn placed_header_footer_items_are_exported_at_their_coordinates() {
    use mathcrab_document::{
        HeaderFooterField, HeaderFooterItem, HeaderFooterSet, ImageContent, ImageFormat,
        ImageSource,
    };

    let mut ws = Worksheet::new("Placed");
    let logo = ImageContent {
        source: ImageSource::Embedded {
            format: ImageFormat::Png,
            base64: "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=".into(),
        },
        display_width: 40.0,
        display_height: 30.0,
        preserve_aspect_ratio: true,
    };
    let fraction = mathcrab_parser::parse_statement("a/b").unwrap();
    ws.header_footer = HeaderFooterSet {
        header: vec![
            HeaderFooterItem::text("HighTitle").at(133.0, 12.0),
            HeaderFooterItem::text("LowTitle").at(133.0, 45.0),
            HeaderFooterItem::image(logo).at(400.0, 21.0),
            HeaderFooterItem::math(fraction).at(300.0, 20.0),
        ],
        footer: vec![HeaderFooterItem::field(HeaderFooterField::TotalPages).at(250.0, 33.0)],
        ..HeaderFooterSet::default()
    };
    let pdf = parse_pdf(export_worksheet_pdf(&ws, PageSelection::AllPages).unwrap());
    let content = &pdf.pages()[0].content;
    let run = |text: &str| {
        content
            .runs
            .iter()
            .find(|run| run.text == text)
            .unwrap_or_else(|| panic!("missing {text}: {:?}", content.texts()))
    };
    let (high, low, total) = (run("HighTitle"), run("LowTitle"), run("1"));
    assert!(close(high.x, 133.0) && close(low.x, 133.0), "{high:?}");
    assert!(close(low.y - high.y, 33.0), "{high:?} {low:?}");
    assert!(high.y > 12.0 && high.y < 12.0 + 9.0 * 1.4, "{high:?}");
    // The footer band starts 72 points above the page bottom.
    assert!(close(total.x, 250.0), "{total:?}");
    assert!(close(total.y - 720.0 - 33.0, high.y - 12.0), "{total:?}");
    // Math is typeset in two dimensions: the numerator is above.
    let (a, b) = (run("a"), run("b"));
    assert!(a.y + 4.0 < b.y && a.x > 300.0 && a.x < 310.0, "{a:?} {b:?}");
    assert!(
        content
            .matrices
            .iter()
            .any(|m| close(m[4], 400.0) && close(792.0 - m[5] - m[3], 21.0) && close(m[0], 40.0)),
        "{:?}",
        content.matrices
    );
}
