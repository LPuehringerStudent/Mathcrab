//! Checks that the canvas and the PDF exporter paint the document alike.
//!
//! The comparison looks at what each path really paints: the shapes egui
//! receives from the canvas painter and the operators in the PDF page content.

use std::io::Read;

use egui_kittest::Harness;
use mathcrab_document::{
    HeaderFooterSet, ImageContent, ImageFormat, ImageSource, Page, Position, RegionKind,
    SolveBlockRole, TableColumn, TableData, Worksheet,
};

use super::*;
use crate::controls::{new_control, slider_control};
use crate::document_regions::{DocumentLayout, append_solve_block_child, insert_solve_block};
use crate::include_sheets::IncludeStatus;

type Rgb = [u8; 3];

/// Colours one path paints, by what they are used for.
#[derive(Debug, Default)]
struct Painted {
    fills: Vec<Rgb>,
    lines: Vec<Rgb>,
    text: Vec<Rgb>,
}

fn record(colors: &mut Vec<Rgb>, color: Rgb) {
    if !colors.iter().any(|known| same_color(*known, color)) {
        colors.push(color);
    }
}

/// Equal up to the rounding of premultiplied and PDF component values.
fn same_color(a: Rgb, b: Rgb) -> bool {
    a.iter().zip(b).all(|(a, b)| a.abs_diff(b) <= 2)
}

/// Colours of `wanted` that are missing from `available`.
fn missing(wanted: &[Rgb], available: &[Rgb]) -> Vec<Rgb> {
    wanted
        .iter()
        .copied()
        .filter(|color| !available.iter().any(|other| same_color(*color, *other)))
        .collect()
}

fn rgb_of(color: Color32) -> Option<Rgb> {
    let [r, g, b, a] = color.to_srgba_unmultiplied();
    (a > 0).then_some([r, g, b])
}

fn collect_shape(shape: &egui::Shape, painted: &mut Painted) {
    let mut line = |stroke: &Stroke| {
        if stroke.width > 0.0
            && let Some(color) = rgb_of(stroke.color)
        {
            record(&mut painted.lines, color);
        }
    };
    match shape {
        egui::Shape::Vec(shapes) => {
            for shape in shapes {
                collect_shape(shape, painted);
            }
        }
        egui::Shape::LineSegment { stroke, .. } => line(stroke),
        egui::Shape::Rect(rect) => {
            line(&rect.stroke);
            if let Some(color) = rgb_of(rect.fill) {
                record(&mut painted.fills, color);
            }
        }
        egui::Shape::Circle(circle) => {
            line(&circle.stroke);
            if let Some(color) = rgb_of(circle.fill) {
                record(&mut painted.fills, color);
            }
        }
        egui::Shape::Path(path) => {
            if let egui::epaint::ColorMode::Solid(color) = path.stroke.color {
                line(&Stroke::new(path.stroke.width, color));
            }
            if let Some(color) = rgb_of(path.fill) {
                record(&mut painted.fills, color);
            }
        }
        egui::Shape::Text(text) if !text.galley.is_empty() => {
            for section in &text.galley.job.sections {
                let color = match text.override_text_color {
                    Some(color) => color,
                    None if section.format.color == Color32::PLACEHOLDER => text.fallback_color,
                    None => section.format.color,
                };
                if let Some(color) = rgb_of(color) {
                    record(&mut painted.text, color);
                }
            }
        }
        _ => {}
    }
}

fn find(bytes: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    bytes[from..]
        .windows(needle.len())
        .position(|window| window == needle)
        .map(|at| at + from)
}

/// Decompressed content stream of the only page of `pdf`.
fn page_content(pdf: &[u8]) -> Vec<u8> {
    let at = find(pdf, b"/Contents ", 0).expect("page content") + b"/Contents ".len();
    let id: String = pdf[at..]
        .iter()
        .take_while(|byte| byte.is_ascii_digit())
        .map(|byte| char::from(*byte))
        .collect();
    let object = find(pdf, format!("\n{id} 0 obj").as_bytes(), 0).expect("content object");
    let start = find(pdf, b"stream\n", object).expect("stream") + b"stream\n".len();
    let mut content = Vec::new();
    flate2::read::ZlibDecoder::new(&pdf[start..])
        .read_to_end(&mut content)
        .expect("deflated page content");
    content
}

/// Split page content into tokens, reading every string as one `()` token.
fn content_tokens(content: &[u8]) -> Vec<String> {
    let mut tokens = vec![String::new()];
    let mut bytes = content.iter().copied();
    while let Some(byte) = bytes.next() {
        match byte {
            b'(' => {
                let mut depth = 1;
                while depth > 0 {
                    match bytes.next().expect("closed string") {
                        b'\\' => {
                            bytes.next();
                        }
                        b'(' => depth += 1,
                        b')' => depth -= 1,
                        _ => {}
                    }
                }
                tokens.push("()".to_owned());
                tokens.push(String::new());
            }
            b'[' | b']' | b'<' | b'>' => tokens.push(String::new()),
            byte if byte.is_ascii_whitespace() => tokens.push(String::new()),
            byte => tokens
                .last_mut()
                .expect("token list starts non-empty")
                .push(char::from(byte)),
        }
    }
    tokens.retain(|token| !token.is_empty());
    tokens
}

/// Colours painted by the only page of `pdf`.
fn pdf_colors(pdf: &[u8]) -> Painted {
    let tokens = content_tokens(&page_content(pdf));
    let components = |at: usize| -> Rgb {
        let mut color = [0; 3];
        for (slot, token) in color.iter_mut().zip(&tokens[at - 3..at]) {
            let value: f32 = token.parse().expect("RGB component");
            *slot = (value * 255.0).round() as u8;
        }
        color
    };
    let mut painted = Painted::default();
    let mut state = ([0; 3], [0; 3]);
    let mut stack = Vec::new();
    for (at, token) in tokens.iter().enumerate() {
        match token.as_str() {
            "q" => stack.push(state),
            "Q" => state = stack.pop().expect("balanced graphics state"),
            "rg" | "sc" | "scn" => state.0 = components(at),
            "RG" | "SC" | "SCN" => state.1 = components(at),
            "f" | "f*" => record(&mut painted.fills, state.0),
            "S" | "s" => record(&mut painted.lines, state.1),
            "B" | "B*" | "b" | "b*" => {
                record(&mut painted.fills, state.0);
                record(&mut painted.lines, state.1);
            }
            "Tj" | "TJ" => record(&mut painted.text, state.0),
            _ => {}
        }
    }
    painted
}

/// One sample per block kind and per state that changes its colours.
fn block_samples() -> (Vec<(&'static str, DocumentRegionDisplay)>, DocumentLayout) {
    let mut worksheet = Worksheet::new("blocks");
    let solve_id = insert_solve_block(&mut worksheet, 0, Position { x: 72.0, y: 72.0 })
        .expect("solve block fits on the page");
    // A filled band has no empty-slot marker, which only the canvas shows.
    for role in [
        SolveBlockRole::Guess,
        SolveBlockRole::Constraint,
        SolveBlockRole::Solver,
    ] {
        let text = RegionKind::Text("x".into());
        append_solve_block_child(&mut worksheet, solve_id, role, text).expect("child");
    }
    let layout = crate::domain::worksheet_displays(&worksheet, Margins::uniform(72.0)).layout;
    assert!(layout.solve_block(solve_id).is_some());

    let area = |collapsed| DocumentRegionKind::Area {
        collapsed,
        show_border: true,
        locked: false,
        height: 120.0,
        child_count: 2,
        has_errors: false,
    };
    let image = |source| DocumentRegionKind::Image {
        content: ImageContent {
            source,
            display_width: 200.0,
            display_height: 120.0,
            preserve_aspect_ratio: true,
        },
    };
    let embedded = ImageSource::Embedded {
        format: ImageFormat::Png,
        base64: crate::document_regions::encode_base64(crate::branding::APP_ICON_PNG),
    };
    let solve = |result| DocumentRegionKind::SolveBlock {
        sections: Default::default(),
        result,
    };
    let include = |status| DocumentRegionKind::Include {
        path: "parts.mcrab".into(),
        status,
    };
    let control = |error| DocumentRegionKind::Control {
        control: slider_control("k", "Gain", 0.0, 10.0, 1.0, 4.0, None),
        error,
    };
    let table = DocumentRegionKind::Table {
        table: TableData {
            columns: ["x", "y"]
                .map(|name| TableColumn {
                    name: name.into(),
                    unit: Some("m".into()),
                })
                .into(),
            rows: vec![vec![1.0, 2.5], vec![3.0, 4.0]],
        },
    };
    let every_control = InputControlTool::ALL.iter().map(|&tool| {
        let mut control = new_control(tool);
        control.variable = "k".into();
        control.label = "Gain".into();
        let kind = DocumentRegionKind::Control {
            control,
            error: None,
        };
        (tool.label(), kind)
    });
    let samples = [
        ("expanded area", area(false)),
        ("collapsed area", area(true)),
        ("image", image(embedded)),
        (
            "missing image",
            image(ImageSource::Path("missing.png".into())),
        ),
        ("table", table),
        ("solve block", solve(None)),
        (
            "failed solve block",
            solve(Some(Err("no solution".to_owned()))),
        ),
        (
            "include",
            include(IncludeStatus::Loaded {
                files: 1,
                definitions: 3,
                warnings: Vec::new(),
            }),
        ),
        ("disabled include", include(IncludeStatus::Disabled)),
        (
            "missing include",
            include(IncludeStatus::Missing {
                path: "parts.mcrab".into(),
                message: "file not found".into(),
            }),
        ),
        ("control", control(None)),
        ("failed control", control(Some("invalid value".into()))),
    ];
    let samples = samples
        .into_iter()
        .chain(every_control)
        .map(|(name, kind)| {
            let region = DocumentRegionDisplay {
                id: solve_id,
                page: 0,
                pos: Position { x: 72.0, y: 72.0 },
                bounds: crate::domain::Size {
                    width: 320.0,
                    height: 150.0,
                },
                kind,
            };
            (name, region)
        });
    (samples.collect(), layout)
}

fn canvas_block_colors(
    region: &DocumentRegionDisplay,
    layout: &DocumentLayout,
    dark: bool,
) -> Painted {
    let ctx = egui::Context::default();
    let mut textures = HashMap::new();
    if matches!(
        &region.kind,
        DocumentRegionKind::Image { content } if matches!(content.source, ImageSource::Embedded { .. })
    ) {
        let pixel = egui::ColorImage::filled([1, 1], Color32::WHITE);
        textures.insert(
            region.id,
            ctx.load_texture("sample", pixel, egui::TextureOptions::LINEAR),
        );
    }
    let mut view = ViewState::default();
    view.set_zoom(1.0);
    let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
        if let DocumentRegionKind::Control { control, error } = &region.kind {
            let place = control_block::ControlPlace {
                id: region.id,
                block: DocRect::new(
                    region.pos.x,
                    region.pos.y,
                    region.bounds.width,
                    region.bounds.height,
                ),
                view: &view,
                canvas_min: Pos2::ZERO,
                clip: egui::Rect::EVERYTHING,
                enabled: true,
            };
            let palette = Palette::for_theme(dark);
            let output = &mut Default::default();
            control_block::show_control(ui, control, error.as_deref(), &place, palette, output);
            return;
        }
        paint_document_region(
            ui.painter(),
            region,
            DocRect::new(
                region.pos.x,
                region.pos.y,
                region.bounds.width,
                region.bounds.height,
            ),
            Pos2::ZERO,
            &view,
            Palette::for_theme(dark),
            &textures,
            false,
            layout,
            None,
        );
    });
    output.textures_delta.clear();
    let mut painted = Painted::default();
    for clipped in &output.shapes {
        collect_shape(&clipped.shape, &mut painted);
    }
    painted
}

fn exported_block_colors(region: &DocumentRegionDisplay) -> Painted {
    let pdf = export_pdf_with_presentation(
        "blocks",
        &[Page::default()],
        &[],
        std::slice::from_ref(region),
        &HeaderFooterSet::default(),
        &HeaderFooterExportContext::default(),
        PageSelection::AllPages,
        None,
    )
    .expect("export");
    pdf_colors(&pdf)
}

#[test]
fn canvas_and_pdf_paint_every_block_in_the_same_colors() {
    let (samples, layout) = block_samples();
    for (name, region) in &samples {
        let mut screen = canvas_block_colors(region, &layout, false);
        let pdf = exported_block_colors(region);
        if matches!(region.kind, DocumentRegionKind::Include { .. }) {
            // The round ends of icon lines are small dots on the canvas.
            let fills = std::mem::take(&mut screen.fills);
            let is_line = |fill: &Rgb| pdf.lines.iter().any(|line| same_color(*line, *fill));
            screen.fills = fills.into_iter().filter(|fill| !is_line(fill)).collect();
        }
        for (what, screen, pdf) in [
            ("fills", &screen.fills, &pdf.fills),
            ("lines", &screen.lines, &pdf.lines),
            ("text", &screen.text, &pdf.text),
        ] {
            assert_eq!(
                (missing(screen, pdf), missing(pdf, screen)),
                (vec![], vec![]),
                "{name}: {what} only on screen, only in the PDF (screen {screen:?}, PDF {pdf:?})"
            );
        }
        // A raster image is painted as an image XObject, so it has no PDF
        // colour operators to compare against the canvas texture.
        let raster_only = matches!(
            &region.kind,
            DocumentRegionKind::Image { content }
                if matches!(content.source, ImageSource::Embedded { .. })
        );
        assert!(
            raster_only || !pdf.text.is_empty() || !pdf.lines.is_empty(),
            "{name}: nothing compared"
        );
    }
}

#[test]
fn exported_solve_block_is_orange_and_errors_are_red() {
    let (samples, _) = block_samples();
    let colors = |wanted: &str| {
        let (_, region) = samples.iter().find(|(name, _)| *name == wanted).unwrap();
        exported_block_colors(region)
    };
    let light = DocumentColors::LIGHT;
    let rgb = |color: DocColor| [color.r, color.g, color.b];
    let solve = colors("solve block");
    assert_eq!(solve.fills, [rgb(light.solve_panel)]);
    assert_eq!(solve.lines, [rgb(light.solve_border)]);
    assert_eq!(solve.text, [rgb(light.solve_border)]);
    for name in ["failed solve block", "missing include"] {
        assert!(
            colors(name).lines.contains(&rgb(light.error)),
            "{name} needs a red border"
        );
    }
    assert!(colors("failed control").text.contains(&rgb(light.error)));
}

/// A worksheet with every document colour outside blocks: plain ink, units,
/// constants, links and an error.
fn colored_worksheet() -> Worksheet {
    let mut worksheet = Worksheet::new("colors");
    let mut y = 80.0;
    for source in ["L := 5*m", "2*π =", "1/0 ="] {
        let statement = mathcrab_parser::parse_statement(source).expect(source);
        worksheet.add(Position { x: 80.0, y }, RegionKind::Math(statement));
        y += 50.0;
    }
    let mut paragraph = mathcrab_document::Paragraph::plain("See the ");
    paragraph
        .inlines
        .push(mathcrab_document::InlineNode::Hyperlink {
            url: "https://example.com".into(),
            runs: vec![mathcrab_document::TextRun::plain("reference")],
        });
    let link = mathcrab_document::RichTextDocument::new(vec![paragraph]);
    worksheet.add(Position { x: 80.0, y }, RegionKind::RichText(link));
    insert_solve_block(&mut worksheet, 0, Position { x: 80.0, y: 300.0 }).expect("solve block");
    worksheet
}

fn open_in_app(worksheet: &Worksheet, theme: ThemePreference) -> Harness<'static, MathcrabApp> {
    // Tests run at the same time, so every call needs its own file.
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let number = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let mut app = MathcrabApp::with_preferences_path(StartupOptions::default(), None);
    app.preferences.theme = theme;
    let path = std::env::temp_dir().join(format!(
        "mathcrab-document-colors-{}-{number}.mcrab",
        std::process::id()
    ));
    let source = mathcrab_document::to_mcrab_string(worksheet).expect("serialize");
    std::fs::write(&path, source).expect("write worksheet");
    let opened = app.open_path(&path);
    let _ = std::fs::remove_file(&path);
    assert!(opened, "worksheet opens");
    let mut harness = Harness::builder()
        .with_size(egui::vec2(1280.0, 1000.0))
        .with_max_steps(20)
        .allow_missing_glyphs()
        .build_ui_state(|ui, app: &mut MathcrabApp| app.show(ui), app);
    harness.run();
    harness
}

#[test]
fn canvas_and_pdf_print_text_and_math_in_the_same_colors() {
    let mut harness = open_in_app(&colored_worksheet(), ThemePreference::Light);
    let pdf = harness
        .state_mut()
        .export_pdf_bytes(PageSelection::AllPages)
        .expect("export");
    let mut pdf = pdf_colors(&pdf);
    let mut screen = Painted::default();
    for clipped in &harness.output().shapes {
        collect_shape(&clipped.shape, &mut screen);
    }
    // A failed equation has a red frame in both.
    pdf.text.append(&mut pdf.lines);
    screen.text.append(&mut screen.lines);
    let light = DocumentColors::LIGHT;
    let document = [
        light.ink,
        light.unit,
        light.constant,
        light.link,
        light.error,
    ]
    .map(|color| [color.r, color.g, color.b]);
    assert_eq!(missing(&document, &pdf.text), Vec::<Rgb>::new(), "PDF");
    assert_eq!(
        missing(&document, &screen.text),
        Vec::<Rgb>::new(),
        "canvas"
    );
    assert_eq!(missing(&pdf.text, &screen.text), Vec::<Rgb>::new());
}

#[test]
fn dark_theme_does_not_change_the_export() {
    let worksheet = colored_worksheet();
    let [light, dark] = [ThemePreference::Light, ThemePreference::Dark].map(|theme| {
        let mut harness = open_in_app(&worksheet, theme);
        let expected = match theme {
            ThemePreference::Dark => egui::Theme::Dark,
            _ => egui::Theme::Light,
        };
        assert_eq!(harness.ctx.theme(), expected);
        let pdf = harness
            .state_mut()
            .export_pdf_bytes(PageSelection::AllPages)
            .expect("export");
        page_content(&pdf)
    });
    assert!(light == dark, "page content differs between themes");
}

/// Every colour in the exporter comes from the shared document colours, a
/// user's own text colour or a plot scene; none is written out in place.
#[test]
fn exporter_has_no_hardcoded_colors() {
    let source = include_str!("../export.rs");
    let source = source.split("#[cfg(test)]").next().unwrap_or(source);
    for constructor in ["Color::new(", "DocColor::rgb(", "DocColor::rgba(", "luma::"] {
        for (at, _) in source.match_indices(constructor) {
            let arguments = &source[at + constructor.len()..];
            let arguments = &arguments[..arguments.find(')').unwrap_or(arguments.len())];
            assert!(
                !arguments
                    .split(',')
                    .any(|argument| argument.trim().starts_with(|c: char| c.is_ascii_digit())),
                "hardcoded colour in the exporter: {constructor}{arguments})"
            );
        }
    }
}
