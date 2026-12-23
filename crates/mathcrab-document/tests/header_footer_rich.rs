//! Header/footer rich-text model round-trip and formatted HTML/RTF export.

use mathcrab_core::{Expr, Statement};
use mathcrab_document::{
    ExportContext, HeaderFooterField, HeaderFooterItem, HeaderFooterRichText, HeaderFooterRun,
    HeaderFooterRunContent, HeaderFooterSet, Page, TextAlignment, TextRunStyle, Worksheet,
    from_mcrab_str, to_mcrab_string, worksheet_to_html_with_context, worksheet_to_rtf_with_context,
};

fn styled_text(text: &str, style: TextRunStyle) -> HeaderFooterRun {
    HeaderFooterRun::new(HeaderFooterRunContent::Text(text.into()), style)
}

fn formatted_fixture() -> Worksheet {
    let bold = TextRunStyle {
        bold: true,
        font_size: Some(14.0),
        color: Some("#c00000".into()),
        ..TextRunStyle::default()
    };
    let italic_underline = TextRunStyle {
        italic: true,
        underline: true,
        font_family: Some("Tahoma".into()),
        ..TextRunStyle::default()
    };
    let mut ws = Worksheet::new("Formatted Header Footer");
    ws.pages = vec![Page::default(), Page::default()];
    ws.header_footer = HeaderFooterSet {
        header: vec![HeaderFooterItem::RichText(HeaderFooterRichText::new(
            TextAlignment::Center,
            vec![
                styled_text("Beam report · ", bold),
                HeaderFooterRun::new(
                    HeaderFooterRunContent::Field(HeaderFooterField::PageNumber),
                    italic_underline.clone(),
                ),
            ],
        ))],
        footer: vec![HeaderFooterItem::RichText(HeaderFooterRichText::new(
            TextAlignment::Right,
            vec![
                styled_text("Page ", italic_underline.clone()),
                HeaderFooterRun::new(
                    HeaderFooterRunContent::Field(HeaderFooterField::PageNumber),
                    italic_underline.clone(),
                ),
                styled_text(" of ", italic_underline.clone()),
                HeaderFooterRun::new(
                    HeaderFooterRunContent::Field(HeaderFooterField::TotalPages),
                    italic_underline,
                ),
            ],
        ))],
        first_page_header: vec![HeaderFooterItem::RichText(HeaderFooterRichText::new(
            TextAlignment::Left,
            vec![
                styled_text("Title: ", TextRunStyle::default()),
                HeaderFooterRun::new(
                    HeaderFooterRunContent::Math(Statement::Evaluate(Expr::Number(7.0))),
                    TextRunStyle::default(),
                ),
            ],
        ))],
        different_first_page: true,
        starting_page_number: 3,
        total_pages_offset: -1,
        first_page_footer: vec![],
    };
    ws
}

#[test]
fn formatted_header_footer_round_trips_through_mcrab() {
    let ws = formatted_fixture();
    let canonical = to_mcrab_string(&ws).unwrap();
    assert!(canonical.contains("\"kind\": \"rich_text\""), "{canonical}");
    assert!(
        canonical.contains("\"alignment\": \"center\""),
        "{canonical}"
    );
    assert!(
        canonical.contains("\"alignment\": \"right\""),
        "{canonical}"
    );
    assert!(
        canonical.contains("\"font_family\": \"Tahoma\""),
        "{canonical}"
    );
    assert!(canonical.contains("\"font_size\": 14"), "{canonical}");
    assert!(canonical.contains("\"bold\": true"), "{canonical}");
    assert!(canonical.contains("\"italic\": true"), "{canonical}");
    assert!(canonical.contains("\"underline\": true"), "{canonical}");
    assert!(canonical.contains("\"color\": \"#c00000\""), "{canonical}");
    let loaded = from_mcrab_str(&canonical).unwrap();
    assert_eq!(loaded.header_footer, ws.header_footer);
    assert_eq!(
        loaded
            .header_footer
            .header
            .first()
            .and_then(|item| match item {
                HeaderFooterItem::RichText(rich) => Some(rich.alignment),
                _ => None,
            }),
        Some(TextAlignment::Center)
    );
}

#[test]
fn formatted_header_footer_rejects_invalid_runs_and_alignment() {
    let ws = formatted_fixture();
    let canonical = to_mcrab_string(&ws).unwrap();
    let bad_alignment = canonical.replacen(
        "\"alignment\": \"center\"",
        "\"alignment\": \"sideways\"",
        1,
    );
    let error = from_mcrab_str(&bad_alignment).unwrap_err().to_string();
    assert!(
        error.contains("header_footer.header[0].alignment"),
        "{error}"
    );

    let bad_kind = canonical.replacen("\"kind\": \"field\"", "\"kind\": \"bogus\"", 1);
    let error = from_mcrab_str(&bad_kind).unwrap_err().to_string();
    assert!(
        error.contains("header_footer.header[0].runs[1].kind"),
        "{error}"
    );

    let bad_style = canonical.replacen("\"color\": \"#c00000\"", "\"color\": \"red\"", 1);
    let error = from_mcrab_str(&bad_style).unwrap_err().to_string();
    assert!(
        error.contains("header_footer.header[0].runs[0].style.color"),
        "{error}"
    );
}

#[test]
fn formatted_header_footer_html_and_rtf_honor_alignment_styles_and_slots() {
    let ws = formatted_fixture();
    let context = ExportContext {
        file_name: "beam.mcrab".into(),
        file_path: "/tmp/beam.mcrab".into(),
        saved_date: "2026-12-23".into(),
    };
    let html = worksheet_to_html_with_context(&ws, &context);
    assert!(
        html.contains(
            "<div class=\"hf-paragraph\" style=\"text-align:center\"><span style=\"font-size:14pt;font-weight:bold;color:#c00000;\">Beam report · </span><span style=\"font-family:Tahoma;font-style:italic;text-decoration:underline;\">4</span></div>"
        ),
        "{html}"
    );
    assert!(
        html.contains("<span class=\"inline-math\">") && html.contains("Title: "),
        "{html}"
    );
    assert!(html.contains("text-align:right"), "{html}");
    // First-page header only appears once, while regular header appears on page 2.
    assert_eq!(html.matches("Beam report · ").count(), 1, "{html}");
    assert_eq!(html.matches("Title: ").count(), 1, "{html}");

    let rtf = worksheet_to_rtf_with_context(&ws, &context);
    assert!(rtf.contains("\\qc"), "{rtf}");
    assert!(rtf.contains("\\qr"), "{rtf}");
    assert!(rtf.contains("\\fs28"), "{rtf}");
    assert!(rtf.contains("\\b"), "{rtf}");
    assert!(rtf.contains("\\i"), "{rtf}");
    assert!(rtf.contains("\\ul"), "{rtf}");
    assert!(rtf.contains("\\cf2"), "{rtf}");
    // Balanced RTF group tree with formatted header/footer groups present.
    let mut depth = 0i32;
    let mut escaped = false;
    for ch in rtf.chars() {
        if escaped {
            escaped = false;
            continue;
        }
        match ch {
            '\\' => escaped = true,
            '{' => depth += 1,
            '}' => depth -= 1,
            _ => {}
        }
        assert!(depth >= 0, "unbalanced closing brace in {rtf}");
    }
    assert_eq!(depth, 0, "unbalanced RTF in {rtf}");
    assert!(rtf.contains("{\\headerf "), "{rtf}");
    assert!(rtf.contains("{\\header "), "{rtf}");
}

#[test]
fn different_alignments_share_one_row_in_html_and_rtf() {
    let zone = |alignment, text: &str| {
        HeaderFooterItem::RichText(HeaderFooterRichText::new(
            alignment,
            vec![styled_text(text, TextRunStyle::default())],
        ))
    };
    let mut ws = Worksheet::new("Zones");
    ws.header_footer = HeaderFooterSet {
        // An unformatted title shares the row with a formatted page number.
        header: vec![
            HeaderFooterItem::Text("Title".into()),
            zone(TextAlignment::Right, "Page 1"),
        ],
        footer: vec![
            zone(TextAlignment::Left, "L"),
            zone(TextAlignment::Center, "C"),
            zone(TextAlignment::Right, "R"),
            zone(TextAlignment::Right, "next"),
            zone(TextAlignment::Left, &"long ".repeat(60)),
        ],
        ..HeaderFooterSet::default()
    };
    let context = ExportContext::for_worksheet(&ws);
    let html = worksheet_to_html_with_context(&ws, &context);
    assert!(
        html.contains(
            "<div class=\"hf-row\"><div class=\"hf-paragraph hf-left\" style=\"text-align:left\">Title</div><div class=\"hf-paragraph hf-right\" style=\"text-align:right\">Page 1</div></div>"
        ),
        "{html}"
    );
    assert_eq!(html.matches("<div class=\"hf-row").count(), 2, "{html}");
    assert_eq!(html.matches("hf-row hf-row-centered\">").count(), 1);
    assert!(html.contains("<div class=\"hf-paragraph\" style=\"text-align:right\">next</div>"));

    // 612 pt page with 72 pt margins: tab stops at 234 pt and 468 pt.
    let rtf = worksheet_to_rtf_with_context(&ws, &context);
    assert!(
        rtf.contains("\\ql\\tqr\\tx9360 Title\\tab Page 1\\par "),
        "{rtf}"
    );
    assert!(
        rtf.contains("\\ql\\tqc\\tx4680\\tqr\\tx9360 L\\tab C\\tab R\\par "),
        "{rtf}"
    );
    assert!(rtf.contains("\\qr next\\par "), "{rtf}");
}
