//! Archive-preserving `.mcdx` writer.
//!
//! An `.mcdx` file is an Open Packaging Conventions ZIP archive. Saving a
//! document that was opened from `.mcdx` updates the worksheet and settings
//! parts while keeping every unrelated package part from the original archive
//! (embedded media, Excel/OLE payloads, document properties, relationships
//! and content-type entries). This module deliberately lives apart from the
//! `.mcdx` importer so the two can evolve independently.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt::Write as _;
use std::fs::{self, OpenOptions};
use std::io::{self, Cursor, Read, Write};
use std::path::Path;

use mathcrab_core::{
    BinOp, CompareOp, ConditionalBranchKind, Expr, IntegralAlgorithm, IterationBounds,
    LimitDirection, LogicalOp, ProgramStep, Statement, SymbolicSpec,
};
use mathcrab_plot::PlotKind;
use roxmltree::Document;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use crate::mcdx::McdxError;
use crate::richtext::{
    InlineNode, ListKind, NamedTextStyle, Paragraph, RichTextDocument, TextAlignment, TextRunStyle,
    TextScript,
};
use crate::settings::{NumberStyle, ResultFormatOverride};
use crate::{
    Area, HeaderFooterContent, HeaderFooterField, HeaderFooterItem, HeaderFooterRunContent,
    HeaderFooterSet, ImageContent, ImageFormat, ImageSource, IncludeWorksheet, PageMargins,
    PlotRegion, Position, Region, RegionKind, SolveBlockRole, TableData, Worksheet,
};

const WORKSHEET_PART: &str = "mathcad/worksheet.xml";
const CALCULATION_PART: &str = "mathcad/settings/calculation.xml";
const PRESENTATION_PART: &str = "mathcad/settings/presentation.xml";
const HEADER_PART: &str = "mathcad/header.xml";
const FOOTER_PART: &str = "mathcad/footer.xml";
const HEADERS_PART: &str = "mathcad/headers.xml";
const FOOTERS_PART: &str = "mathcad/footers.xml";
const CONTENT_TYPES_PART: &str = "[Content_Types].xml";

const OFFICE_DOCUMENT_REL: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument";
const IMAGE_REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/image";
const CORE_PROPERTIES_REL: &str =
    "http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties";

const MAIN_CONTENT_TYPE: &str =
    "application/vnd.openxmlformats-officedocument.mathprocessingml.mathcad.main+xml";
const PRESENTATION_CONTENT_TYPE: &str = "application/vnd.openxmlformats-officedocument.mathprocessingml.mathcad.settings.presentation+xml";
const CALCULATION_CONTENT_TYPE: &str = "application/vnd.openxmlformats-officedocument.mathprocessingml.mathcad.settings.calculation+xml";

const POINTS_PER_DIP: f32 = 72.0 / 96.0;
const PLACEHOLDER_TOKEN: &str = "__mathcrab_placeholder__";
const AREA_BODY_TOP_PT: f32 = 24.0;
const PRIME_AREA_HEADER_PT: f32 = 13.87 * POINTS_PER_DIP;

/// Write an updated `.mcdx` archive from `worksheet`.
///
/// When `original_archive_bytes` is `Some`, unrelated entries of the original
/// archive are copied into the result unchanged (content types and the
/// relationship parts are merged rather than dropped). Entries that this
/// writer regenerates (`worksheet.xml`, calculation/presentation settings and
/// header/footer parts) replace the original versions.
///
/// Returns the complete `.mcdx` ZIP bytes.
pub fn write_mcdx_preserving_archive(
    worksheet: &Worksheet,
    original_archive_bytes: Option<&[u8]>,
) -> Result<Vec<u8>, McdxError> {
    let mut package = PackageBuilder::new(original_archive_bytes)?;
    let original_xml = package
        .original_bytes(&normalize_part(WORKSHEET_PART))
        .map(|bytes| String::from_utf8_lossy(bytes).into_owned());
    let original_regions = OriginalRegions::new(original_xml.as_deref());

    let worksheet_xml = write_worksheet_xml(worksheet, &original_regions, &mut package)?;
    package.override_part(WORKSHEET_PART, worksheet_xml.into_bytes());
    package.override_part(
        CALCULATION_PART,
        write_calculation_xml(worksheet).into_bytes(),
    );
    package.override_part(
        PRESENTATION_PART,
        write_presentation_xml(worksheet).into_bytes(),
    );

    let header_footer = &worksheet.header_footer;
    let has_header = !header_footer.header.is_empty() || package.original_has(HEADER_PART);
    let has_footer = !header_footer.footer.is_empty() || package.original_has(FOOTER_PART);
    let needs_split_parts = header_footer.different_first_page
        || !header_footer.first_page_header.is_empty()
        || !header_footer.first_page_footer.is_empty()
        || package.original_has(HEADERS_PART)
        || package.original_has(FOOTERS_PART);

    if has_header {
        let xml = write_header_footer_part(
            "header",
            &header_footer.header,
            worksheet,
            &mut package,
            HEADER_PART,
        )?;
        package.override_part(HEADER_PART, xml.into_bytes());
    }
    if has_footer {
        let xml = write_header_footer_part(
            "footer",
            &header_footer.footer,
            worksheet,
            &mut package,
            FOOTER_PART,
        )?;
        package.override_part(FOOTER_PART, xml.into_bytes());
    }
    if needs_split_parts {
        let headers =
            write_headers_containers(header_footer, worksheet, &mut package, HEADERS_PART, true)?;
        package.override_part(HEADERS_PART, headers.into_bytes());
        let footers =
            write_headers_containers(header_footer, worksheet, &mut package, FOOTERS_PART, false)?;
        package.override_part(FOOTERS_PART, footers.into_bytes());
    }

    package.finish()
}

/// Write `worksheet` to the `.mcdx` file at `path`, preserving unrelated
/// entries from `original_archive_bytes` when given.
///
/// The file is replaced atomically through a temporary sibling so a failed
/// write leaves any previous file untouched. Returns the bytes written.
pub fn write_mcdx_path_preserving(
    path: impl AsRef<Path>,
    worksheet: &Worksheet,
    original_archive_bytes: Option<&[u8]>,
) -> Result<Vec<u8>, McdxError> {
    let path = path.as_ref();
    let bytes = write_mcdx_preserving_archive(worksheet, original_archive_bytes)?;
    write_atomic(path, &bytes)?;
    Ok(bytes)
}

fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), McdxError> {
    if let Some(parent) = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        fs::create_dir_all(parent)?;
    }
    let file_name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "worksheet.mcdx".to_string());
    let temp = path.with_file_name(format!(
        ".{file_name}.tmp-{}-{}",
        std::process::id(),
        next_local_counter()
    ));
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp)?;
    let write_result = (|| -> io::Result<()> {
        file.write_all(bytes)?;
        file.sync_all()
    })();
    drop(file);
    if let Err(error) = write_result {
        let _ = fs::remove_file(&temp);
        return Err(McdxError::Io(error));
    }
    if let Err(error) = fs::rename(&temp, path) {
        let _ = fs::remove_file(&temp);
        return Err(McdxError::Io(error));
    }
    Ok(())
}

fn next_local_counter() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    COUNTER.fetch_add(1, Ordering::Relaxed)
}

// ---------------------------------------------------------------------------
// Archive merge
// ---------------------------------------------------------------------------

fn normalize_part(name: &str) -> String {
    let normalized = name.replace('\\', "/");
    let trimmed = normalized.trim_start_matches('/');
    if trimmed.eq_ignore_ascii_case(CONTENT_TYPES_PART) {
        CONTENT_TYPES_PART.to_string()
    } else {
        trimmed.to_string()
    }
}

fn normalized_key(name: &str) -> String {
    normalize_part(name).to_ascii_lowercase()
}

struct PackageBuilder {
    original_entries: Vec<(String, Vec<u8>)>,
    original_by_key: HashMap<String, usize>,
    overrides: BTreeMap<String, Vec<u8>>,
    additions: Vec<(String, Vec<u8>)>,
    added_keys: HashSet<String>,
    relationships: BTreeMap<String, Vec<(String, String, String)>>,
    media_counter: usize,
    relationship_counter: usize,
}

impl PackageBuilder {
    fn new(original_archive_bytes: Option<&[u8]>) -> Result<Self, McdxError> {
        let mut original_entries = Vec::new();
        let mut original_by_key = HashMap::new();
        if let Some(bytes) = original_archive_bytes {
            let mut archive = ZipArchive::new(Cursor::new(bytes)).map_err(McdxError::Zip)?;
            for index in 0..archive.len() {
                let mut file = archive.by_index(index).map_err(McdxError::Zip)?;
                if file.is_dir() {
                    continue;
                }
                let name = file
                    .name()
                    .map(|name| name.into_owned())
                    .map_err(McdxError::Zip)?;
                let mut data = Vec::with_capacity(usize::try_from(file.size()).unwrap_or(0));
                file.read_to_end(&mut data)?;
                let key = normalized_key(&name);
                if original_by_key.contains_key(&key) {
                    continue;
                }
                original_by_key.insert(key, original_entries.len());
                original_entries.push((name, data));
            }
        }
        Ok(Self {
            original_entries,
            original_by_key,
            overrides: BTreeMap::new(),
            additions: Vec::new(),
            added_keys: HashSet::new(),
            relationships: BTreeMap::new(),
            media_counter: 0,
            relationship_counter: 0,
        })
    }

    fn original_bytes(&self, key: &str) -> Option<&[u8]> {
        self.original_by_key
            .get(key)
            .and_then(|&index| self.original_entries.get(index))
            .map(|(_, data)| data.as_slice())
    }

    fn original_has(&self, part: &str) -> bool {
        self.original_by_key.contains_key(&normalized_key(part))
    }

    fn override_part(&mut self, part: &str, bytes: Vec<u8>) {
        self.overrides.insert(normalized_key(part), bytes);
    }

    fn add_part(&mut self, part: &str, bytes: Vec<u8>) {
        let key = normalized_key(part);
        if self.added_keys.insert(key) {
            self.additions.push((normalize_part(part), bytes));
        }
    }

    fn has_original_or_added(&self, part: &str) -> bool {
        let key = normalized_key(part);
        self.original_by_key.contains_key(&key) || self.added_keys.contains(&key)
    }

    fn add_media(
        &mut self,
        owner_part: &str,
        image: &ImageContent,
    ) -> Result<Option<String>, McdxError> {
        let ImageSource::Embedded { format, base64 } = &image.source else {
            return Ok(None);
        };
        let bytes = decode_base64(base64)?;
        let extension = match format {
            ImageFormat::Png => "png",
            ImageFormat::Jpeg => "jpg",
        };
        let (name, part) = loop {
            self.media_counter += 1;
            let candidate = format!(
                "mathcad/media/mathcrab-image-{}.{extension}",
                self.media_counter
            );
            if !self.has_original_or_added(&candidate) {
                break (
                    format!("mathcrab-image-{}.{extension}", self.media_counter),
                    candidate,
                );
            }
        };
        self.add_part(&format!("mathcad/media/{name}"), bytes);
        self.relationship_counter += 1;
        let id = format!("rIdMathcrabImage{}", self.relationship_counter);
        let rels_part = relationships_part(owner_part);
        self.relationships
            .entry(normalized_key(&rels_part))
            .or_default()
            .push((
                id.clone(),
                IMAGE_REL.to_string(),
                format!("/mathcad/media/{name}"),
            ));
        let _ = part;
        Ok(Some(id))
    }

    fn finish(mut self) -> Result<Vec<u8>, McdxError> {
        // Merge relationship parts with any original relationships.
        let rel_keys: Vec<String> = self.relationships.keys().cloned().collect();
        for rels_key in rel_keys {
            let new_rels = self.relationships.remove(&rels_key).unwrap_or_default();
            let original = self.original_bytes(&rels_key).map(<[u8]>::to_vec);
            let merged = merge_relationships(original.as_deref(), &new_rels);
            self.overrides.insert(rels_key, merged);
        }

        // Ensure package relationships exist for a newly generated archive.
        if !self.original_has("_rels/.rels")
            && !self.overrides.contains_key(&normalized_key("_rels/.rels"))
        {
            let rels = format!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
                 <Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
                 <Relationship Id=\"rId1\" Type=\"{OFFICE_DOCUMENT_REL}\" Target=\"mathcad/worksheet.xml\"/>\
                 <Relationship Id=\"rId2\" Type=\"{CORE_PROPERTIES_REL}\" Target=\"docProps/core.xml\"/>\
                 </Relationships>"
            );
            self.overrides
                .insert(normalized_key("_rels/.rels"), rels.into_bytes());
        }

        // Build the content types part preserving original entries.
        let original_content_types = self
            .original_bytes(&normalized_key(CONTENT_TYPES_PART))
            .map(<[u8]>::to_vec);
        let mut parts_written: Vec<String> = vec![
            WORKSHEET_PART.to_string(),
            CALCULATION_PART.to_string(),
            PRESENTATION_PART.to_string(),
        ];
        for part in [HEADER_PART, FOOTER_PART, HEADERS_PART, FOOTERS_PART] {
            if self.overrides.contains_key(&normalized_key(part)) {
                parts_written.push(part.to_string());
            }
        }
        let mut need_png = false;
        let mut need_jpg = false;
        for (name, _) in self.original_entries.iter().chain(self.additions.iter()) {
            let lower = name.to_ascii_lowercase();
            if lower.starts_with("mathcad/media/") && lower.ends_with(".png") {
                need_png = true;
            }
            if lower.starts_with("mathcad/media/")
                && (lower.ends_with(".jpg") || lower.ends_with(".jpeg"))
            {
                need_jpg = true;
            }
        }
        let content_types = merge_content_types(
            original_content_types.as_deref(),
            &parts_written,
            need_png,
            need_jpg,
        );
        self.overrides
            .insert(normalized_key(CONTENT_TYPES_PART), content_types);

        let mut cursor = Cursor::new(Vec::new());
        {
            let mut writer = ZipWriter::new(&mut cursor);
            let options =
                SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
            let mut written_keys: HashSet<String> = HashSet::new();

            for (name, data) in &self.original_entries {
                let key = normalized_key(name);
                if self.overrides.contains_key(&key) {
                    continue;
                }
                if !written_keys.insert(key) {
                    continue;
                }
                writer.start_file(name.as_str(), options)?;
                writer.write_all(data)?;
            }
            for (name, data) in &self.overrides {
                if !written_keys.insert(name.clone()) {
                    continue;
                }
                // Use a normalized display name; overrides are keyed lower-case.
                let display = display_part_name(name);
                writer.start_file(display, options)?;
                writer.write_all(data)?;
            }
            for (name, data) in &self.additions {
                let key = normalized_key(name);
                if self.overrides.contains_key(&key) || !written_keys.insert(key) {
                    continue;
                }
                writer.start_file(name.as_str(), options)?;
                writer.write_all(data)?;
            }
            writer.finish()?;
        }
        Ok(cursor.into_inner())
    }
}

fn display_part_name(key: &str) -> String {
    if key.eq_ignore_ascii_case(CONTENT_TYPES_PART) {
        CONTENT_TYPES_PART.to_string()
    } else {
        key.to_string()
    }
}

fn relationships_part(owner_part: &str) -> String {
    let owner = normalize_part(owner_part);
    match owner.rsplit_once('/') {
        Some((folder, file)) => format!("{folder}/_rels/{file}.rels"),
        None => format!("_rels/{owner}.rels"),
    }
}

fn merge_relationships(original: Option<&[u8]>, new_rels: &[(String, String, String)]) -> Vec<u8> {
    let mut entries: Vec<Vec<(String, String)>> = Vec::new();
    if let Some(bytes) = original {
        let text = String::from_utf8_lossy(bytes);
        if let Ok(doc) = Document::parse(&text) {
            let root = doc.root_element();
            if root.tag_name().name() == "Relationships" {
                for child in root.children().filter(|node| node.is_element()) {
                    if child.tag_name().name() != "Relationship" {
                        continue;
                    }
                    let attrs = child
                        .attributes()
                        .map(|attr| (attr.name().to_string(), attr.value().to_string()))
                        .collect::<Vec<_>>();
                    entries.push(attrs);
                }
            }
        }
    }
    let mut existing_ids: HashSet<String> = HashSet::new();
    for attrs in &entries {
        if let Some((_, id)) = attrs.iter().find(|(name, _)| name == "Id") {
            existing_ids.insert(id.clone());
        }
    }
    for (id, rel_type, target) in new_rels {
        if existing_ids.contains(id) {
            continue;
        }
        existing_ids.insert(id.clone());
        entries.push(vec![
            ("Id".to_string(), id.clone()),
            ("Type".to_string(), rel_type.clone()),
            ("Target".to_string(), target.clone()),
        ]);
    }
    let mut xml = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
         <Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">",
    );
    for attrs in entries {
        xml.push_str("<Relationship");
        for (name, value) in attrs {
            let _ = write!(xml, " {name}=\"{}\"", escape_attr(&value));
        }
        xml.push_str("/>");
    }
    xml.push_str("</Relationships>");
    xml.into_bytes()
}

type ContentTypeEntry = (Option<String>, Option<String>, Vec<(String, String)>);

fn content_type_has_default(defaults: &[ContentTypeEntry], extension: &str) -> bool {
    defaults.iter().any(|(ext, _, _)| {
        ext.as_deref()
            .is_some_and(|value| value.eq_ignore_ascii_case(extension))
    })
}

fn merge_content_types(
    original: Option<&[u8]>,
    parts: &[String],
    need_png: bool,
    need_jpg: bool,
) -> Vec<u8> {
    let mut defaults: Vec<ContentTypeEntry> = Vec::new();
    let mut overrides: Vec<ContentTypeEntry> = Vec::new();
    if let Some(bytes) = original {
        let text = String::from_utf8_lossy(bytes);
        if let Ok(doc) = Document::parse(&text) {
            let root = doc.root_element();
            if root.tag_name().name() == "Types" {
                for child in root.children().filter(|node| node.is_element()) {
                    let attrs = child
                        .attributes()
                        .map(|attr| (attr.name().to_string(), attr.value().to_string()))
                        .collect::<Vec<_>>();
                    let get = |name: &str| {
                        attrs
                            .iter()
                            .find(|(key, _)| key.eq_ignore_ascii_case(name))
                            .map(|(_, value)| value.clone())
                    };
                    match child.tag_name().name() {
                        "Default" => defaults.push((get("Extension"), get("ContentType"), attrs)),
                        "Override" => overrides.push((get("PartName"), get("ContentType"), attrs)),
                        _ => {}
                    }
                }
            }
        }
    }
    for (extension, content_type) in [
        (
            "rels",
            "application/vnd.openxmlformats-package.relationships+xml",
        ),
        ("xml", "application/xml"),
    ] {
        let missing = !content_type_has_default(&defaults, extension);
        if missing {
            defaults.push((
                Some(extension.to_string()),
                Some(content_type.to_string()),
                vec![
                    ("Extension".to_string(), extension.to_string()),
                    ("ContentType".to_string(), content_type.to_string()),
                ],
            ));
        }
    }
    if need_png && !content_type_has_default(&defaults, "png") {
        defaults.push((
            Some("png".to_string()),
            Some("image/png".to_string()),
            vec![
                ("Extension".to_string(), "png".to_string()),
                ("ContentType".to_string(), "image/png".to_string()),
            ],
        ));
    }
    if need_jpg {
        for (extension, content_type) in [("jpg", "image/jpeg"), ("jpeg", "image/jpeg")] {
            if !content_type_has_default(&defaults, extension) {
                defaults.push((
                    Some(extension.to_string()),
                    Some(content_type.to_string()),
                    vec![
                        ("Extension".to_string(), extension.to_string()),
                        ("ContentType".to_string(), content_type.to_string()),
                    ],
                ));
            }
        }
    }
    let mut need_override = |part: &str, content_type: &str| {
        let part_name = format!("/{}", normalize_part(part));
        let exists = overrides.iter().any(|(name, _, _)| {
            name.as_deref().is_some_and(|value| {
                value
                    .trim_start_matches('/')
                    .eq_ignore_ascii_case(part_name.trim_start_matches('/'))
            })
        });
        if !exists {
            overrides.push((
                Some(part_name.clone()),
                Some(content_type.to_string()),
                vec![
                    ("PartName".to_string(), part_name),
                    ("ContentType".to_string(), content_type.to_string()),
                ],
            ));
        }
    };
    for part in parts {
        let content_type = if matches!(
            part.as_str(),
            WORKSHEET_PART | HEADER_PART | FOOTER_PART | HEADERS_PART | FOOTERS_PART
        ) {
            MAIN_CONTENT_TYPE
        } else if part == PRESENTATION_PART {
            PRESENTATION_CONTENT_TYPE
        } else if part == CALCULATION_PART {
            CALCULATION_CONTENT_TYPE
        } else {
            continue;
        };
        need_override(part, content_type);
    }
    let mut xml = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
         <Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">",
    );
    for (_, _, attrs) in defaults {
        xml.push_str("<Default");
        for (name, value) in attrs {
            let _ = write!(xml, " {name}=\"{}\"", escape_attr(&value));
        }
        xml.push_str("/>");
    }
    for (_, _, attrs) in overrides {
        xml.push_str("<Override");
        for (name, value) in attrs {
            let _ = write!(xml, " {name}=\"{}\"", escape_attr(&value));
        }
        xml.push_str("/>");
    }
    xml.push_str("</Types>");
    xml.into_bytes()
}

// ---------------------------------------------------------------------------
// Original region preservation (for complex region kinds)
// ---------------------------------------------------------------------------

struct OriginalRegions {
    inner_by_id: HashMap<String, String>,
}

impl OriginalRegions {
    fn new(worksheet_xml: Option<&str>) -> Self {
        let mut inner_by_id = HashMap::new();
        let Some(xml) = worksheet_xml else {
            return Self { inner_by_id };
        };
        let Ok(doc) = Document::parse(xml) else {
            return Self { inner_by_id };
        };
        for node in doc.descendants() {
            if !node.is_element() || node.tag_name().name() != "region" {
                continue;
            }
            let Some(id) = node
                .attributes()
                .find(|attr| attr.name().eq_ignore_ascii_case("region-id"))
                .map(|attr| attr.value().to_string())
            else {
                continue;
            };
            let range = node.range();
            let Some(slice) = xml.get(range) else {
                continue;
            };
            if let Some(open_end) = slice.find('>') {
                if slice[..open_end].ends_with('/') {
                    continue;
                }
                if let Some(close_start) = slice.rfind("</region>")
                    && close_start > open_end
                {
                    inner_by_id.insert(id, slice[open_end + 1..close_start].to_string());
                }
            }
        }
        Self { inner_by_id }
    }

    fn inner(&self, id: u64) -> Option<&str> {
        self.inner_by_id.get(&id.to_string()).map(String::as_str)
    }
}

// ---------------------------------------------------------------------------
// XML helpers
// ---------------------------------------------------------------------------

fn escape_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            _ => out.push(ch),
        }
    }
    out
}

fn escape_attr(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\n' => out.push_str("&#10;"),
            '\r' => out.push_str("&#13;"),
            '\t' => out.push_str("&#9;"),
            _ => out.push(ch),
        }
    }
    out
}

fn format_number(value: f32) -> String {
    let value = if value == 0.0 { 0.0 } else { value };
    if value.is_finite() && value.fract() == 0.0 && value.abs() < 1e12 {
        format!("{}", value as i64)
    } else {
        format!("{value}")
    }
}

fn format_f64(value: f64) -> String {
    let value = if value == 0.0 { 0.0 } else { value };
    if value.is_finite() && value.fract() == 0.0 && value.abs() < 1e15 {
        format!("{}", value as i64)
    } else {
        format!("{value}")
    }
}

fn points_to_dips(points: f32) -> String {
    format_number(points / POINTS_PER_DIP)
}

fn bool_attr(value: bool) -> &'static str {
    if value { "true" } else { "false" }
}

fn push_attr(out: &mut String, name: &str, value: &str) {
    let _ = write!(out, " {name}=\"{}\"", escape_attr(value));
}

/// Root element attributes shared by worksheet/header/footer parts.
const WORKSHEET_NS: &str = "http://schemas.mathsoft.com/worksheet50";
const MATH_NS: &str = "http://schemas.mathsoft.com/math50";
const UNITS_NS: &str = "http://schemas.mathsoft.com/units10";

fn write_namespaces(out: &mut String) {
    let _ = write!(
        out,
        " xmlns=\"{WORKSHEET_NS}\" xmlns:ml=\"{MATH_NS}\" xmlns:u=\"{UNITS_NS}\""
    );
}

// ---------------------------------------------------------------------------
// Worksheet XML
// ---------------------------------------------------------------------------

fn write_worksheet_xml(
    worksheet: &Worksheet,
    original: &OriginalRegions,
    package: &mut PackageBuilder,
) -> Result<String, McdxError> {
    let mut out = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<worksheet");
    write_namespaces(&mut out);
    out.push_str(">\n<regions>\n");

    let page = worksheet.pages.first().copied().unwrap_or_default();
    let margins = worksheet.page_margins.unwrap_or(PageMargins::uniform(48.0));
    let body = (page.height - margins.top - margins.bottom).max(0.0);
    let mut ordered: Vec<&Region> = worksheet.regions().iter().collect();
    ordered.sort_by_key(|region| region.id);
    for region in ordered {
        let page_index = worksheet.region_page(region.id).unwrap_or(0);
        let top = margins.top + region.pos.y + page_index as f32 * body;
        let left = margins.left + region.pos.x;
        write_region(
            &mut out,
            worksheet,
            region,
            Some((top, left)),
            false,
            None,
            original,
            package,
            WORKSHEET_PART,
        )?;
    }
    out.push_str("</regions>\n</worksheet>\n");
    Ok(out)
}

fn write_region_attrs(
    out: &mut String,
    worksheet: &Worksheet,
    region: &Region,
    top_left: Option<(f32, f32)>,
) {
    push_attr(out, "region-id", &region.id.to_string());
    if let Some((top, left)) = top_left {
        push_attr(out, "top", &points_to_dips(top));
        push_attr(out, "left", &points_to_dips(left));
    }
    if let Some(size) = worksheet.region_size(region.id) {
        push_attr(out, "width", &points_to_dips(size.width));
        push_attr(out, "height", &points_to_dips(size.height));
    }
    if region.disable_calc {
        push_attr(out, "disable-calc", "true");
    }
    if region.show_border {
        push_attr(out, "show-border", "true");
    }
    if let Some(tag) = region
        .tag
        .as_deref()
        .map(str::trim)
        .filter(|tag| !tag.is_empty())
    {
        push_attr(out, "tag", tag);
    }
}

#[allow(clippy::too_many_arguments)]
fn write_region(
    out: &mut String,
    worksheet: &Worksheet,
    region: &Region,
    top_left: Option<(f32, f32)>,
    nested: bool,
    solve_role: Option<SolveBlockRole>,
    original: &OriginalRegions,
    package: &mut PackageBuilder,
    owner_part: &str,
) -> Result<(), McdxError> {
    out.push_str("<region");
    write_region_attrs(out, worksheet, region, top_left);
    if let Some(role) = solve_role {
        let token = match role {
            SolveBlockRole::Guess => "guess-value",
            SolveBlockRole::Constraint => "constraint",
            SolveBlockRole::Solver => "solver",
        };
        push_attr(out, "solve-block-category", token);
    }
    out.push('>');

    match &region.kind {
        RegionKind::Math(statement) => {
            write_math_region(
                out,
                region,
                statement,
                if matches!(statement, Statement::Evaluate(_)) {
                    region.display_unit.as_deref()
                } else {
                    None
                },
            );
        }
        RegionKind::Text(text) => {
            write_text_region(out, text, region, worksheet);
        }
        RegionKind::RichText(document) => {
            write_rich_text_region(out, document, region, worksheet);
        }
        RegionKind::Area(area) => {
            write_area_content(out, worksheet, area, original, package)?;
        }
        RegionKind::Image(image) => {
            write_picture_content(out, image, package, owner_part)?;
        }
        RegionKind::Table(table) => {
            write_table_content(out, table);
        }
        RegionKind::SolveBlock(block) => {
            out.push_str("<solveblock><regions>");
            for child in &block.children {
                let top_left = Some((child.region.pos.y, child.region.pos.x));
                write_region(
                    out,
                    worksheet,
                    &child.region,
                    top_left,
                    true,
                    Some(child.role),
                    original,
                    package,
                    owner_part,
                )?;
            }
            out.push_str("</regions></solveblock>");
        }
        RegionKind::Include(include) => {
            write_include_content(out, include);
        }
        RegionKind::Control(_) => {
            // Mathcrab-only interactive controls have no .mcdx representation.
        }
        RegionKind::Plot(plot) => {
            if let Some(inner) = original.inner(region.id) {
                out.push_str(inner);
            } else {
                write_plot_content(out, plot);
            }
        }
    }
    let _ = nested;
    out.push_str("</region>\n");
    Ok(())
}

fn write_math_region(
    out: &mut String,
    region: &Region,
    statement: &Statement,
    evaluate_display_unit: Option<&str>,
) {
    out.push_str("<math");
    if region.optimize {
        push_attr(out, "optimize", "true");
    }
    out.push('>');
    let unit = evaluate_display_unit.or(region.display_unit.as_deref());
    write_statement_xml(out, statement, unit);
    if let Some(override_format) = &region.result_format {
        write_result_format_override(out, override_format);
    }
    if !region.math_format.is_default() {
        write_math_formatting_override(out, &region.math_format);
    }
    out.push_str("</math>");
}

fn write_math_formatting_override(out: &mut String, format: &crate::MathFormat) {
    out.push_str("<formattingOverride");
    if let Some(family) = &format.font_family {
        push_attr(out, "FontFamily", family);
    }
    if let Some(size) = format.font_size {
        push_attr(out, "FontSize", &format_number(size));
    }
    if let Some(value) = format.bold {
        push_attr(out, "Bold", bool_attr(value));
    }
    if let Some(value) = format.italic {
        push_attr(out, "Italic", bool_attr(value));
    }
    if let Some(value) = format.underline {
        push_attr(out, "Underline", bool_attr(value));
    }
    if let Some(color) = &format.color {
        push_attr(out, "ForegroundColor", color);
    }
    if let Some(color) = &format.highlight {
        push_attr(out, "BackgroundColor", color);
    }
    out.push_str("/>");
}

fn write_result_format_attrs(out: &mut String, format: &ResultFormatOverride) {
    if let Some(value) = format.precision {
        push_attr(out, "precision", &value.to_string());
    }
    if let Some(value) = format.show_trailing_zeros {
        push_attr(out, "show-trailing-zeros", bool_attr(value));
    }
    if let Some(value) = format.use_e_notation {
        push_attr(out, "use-e-notation", bool_attr(value));
    }
    if let Some(value) = format.use_mixed_numbers {
        push_attr(out, "use-mixed-numbers", bool_attr(value));
    }
    if let Some(value) = format.radix {
        push_attr(out, "radix", value.as_str());
    }
    if let Some(value) = format.complex_display {
        push_attr(out, "imaginary-value", value.as_str());
    }
    if let Some(value) = format.exponential_threshold {
        push_attr(out, "exponential-threshold", &value.to_string());
    }
    if let Some(value) = format.zero_threshold {
        push_attr(out, "zero-threshold", &value.to_string());
    }
    if let Some(value) = format.complex_threshold {
        push_attr(out, "complex-threshold", &value.to_string());
    }
}

fn number_style_element(style: NumberStyle) -> &'static str {
    match style {
        NumberStyle::General => "general",
        NumberStyle::Decimal => "decimal",
        NumberStyle::Scientific => "scientific",
        NumberStyle::Engineering => "engineering",
        NumberStyle::Fraction => "fraction",
        NumberStyle::Percent => "percent",
    }
}

fn write_result_format_override(out: &mut String, format: &ResultFormatOverride) {
    out.push_str("<resultFormat");
    let style_child = format.number_style.is_some();
    if !style_child {
        write_result_format_attrs(out, format);
    }
    if !style_child && format.matrix.is_none() && format.unit.is_none() {
        out.push_str("/>");
        return;
    }
    out.push('>');
    if let Some(style) = format.number_style {
        let _ = write!(out, "<{}", number_style_element(style));
        write_result_format_attrs(out, format);
        let _ = write!(out, "/>");
    }
    if let Some(matrix) = &format.matrix {
        let mut attrs = String::new();
        if let Some(value) = matrix.expand_nested_arrays {
            push_attr(&mut attrs, "expand-nested-arrays", bool_attr(value));
        }
        if let Some(value) = matrix.show_indices {
            push_attr(&mut attrs, "show-indices", bool_attr(value));
        }
        if let Some(offset) = matrix.offset {
            let raw = format!("{},{}", offset.row, offset.column);
            push_attr(&mut attrs, "offset", &raw);
        }
        if let Some(size) = matrix.size {
            let raw = format!("{},{}", size.rows, size.columns);
            push_attr(&mut attrs, "size", &raw);
        }
        let _ = write!(out, "<matrix{attrs}/>");
    }
    if let Some(unit) = &format.unit {
        let mut attrs = String::new();
        if let Some(value) = unit.format_units {
            push_attr(&mut attrs, "format-units", bool_attr(value));
        }
        if let Some(value) = unit.simplify_units {
            push_attr(&mut attrs, "simplify-units", bool_attr(value));
        }
        if let Some(value) = unit.fractional_unit_exponent {
            push_attr(&mut attrs, "fractional-unit-exponent", bool_attr(value));
        }
        let _ = write!(out, "<unit{attrs}/>");
    }
    out.push_str("</resultFormat>");
}

// ---------------------------------------------------------------------------
// Text / rich text XAML
// ---------------------------------------------------------------------------

fn write_text_region(out: &mut String, text: &str, region: &Region, worksheet: &Worksheet) {
    out.push_str("<text");
    if region.show_border || region.disable_calc {
        if region.disable_calc {
            push_attr(out, "disable-calc", "true");
        }
        if region.show_border {
            push_attr(out, "show-border", "true");
        }
    }
    out.push('>');
    let document = RichTextDocument::from_plain_text(text);
    write_flow_document(out, &document, worksheet);
    out.push_str("</text>");
}

fn write_rich_text_region(
    out: &mut String,
    document: &RichTextDocument,
    region: &Region,
    worksheet: &Worksheet,
) {
    out.push_str("<text>");
    let mut embedded: Vec<(u64, Statement, bool)> = Vec::new();
    let mut offsets: Vec<usize> = Vec::new();
    write_flow_document_with_math(out, document, worksheet, &mut embedded, &mut offsets);
    let embedded_count = embedded.len();
    if !embedded.is_empty() {
        out.push_str("<regions>");
        for (offset, (id, statement, display_only)) in embedded.into_iter().enumerate() {
            let _ = write!(
                out,
                "<region region-id=\"{id}\" text-caret-position=\"{}\">",
                offset.max(1) + embedded_count
            );
            out.push_str("<math>");
            if display_only {
                if let Statement::Evaluate(expr) = &statement {
                    write_expr_xml(out, expr);
                } else {
                    write_statement_body(out, &statement, None);
                }
            } else {
                write_statement_body(out, &statement, None);
            }
            out.push_str("</math></region>");
        }
        out.push_str("</regions>");
    }
    out.push_str("</text>");
    let _ = region;
}

fn write_flow_document(out: &mut String, document: &RichTextDocument, worksheet: &Worksheet) {
    let mut embedded = Vec::new();
    let mut offsets = Vec::new();
    write_flow_document_with_math(out, document, worksheet, &mut embedded, &mut offsets);
}

fn paragraph_style_name(style: NamedTextStyle, worksheet: &Worksheet) -> String {
    match style {
        NamedTextStyle::Normal => "Normal".to_string(),
        NamedTextStyle::Title => "Title".to_string(),
        NamedTextStyle::Subtitle => "Subtitle".to_string(),
        NamedTextStyle::Heading1 => "Heading 1".to_string(),
        NamedTextStyle::Heading2 => "Heading 2".to_string(),
        NamedTextStyle::Heading3 => "Heading 3".to_string(),
        NamedTextStyle::Custom(id) => {
            let name = worksheet.text_styles.get(style).name;
            if name.trim().is_empty() {
                format!("Style {id}")
            } else {
                name
            }
        }
    }
}

fn write_flow_document_with_math(
    out: &mut String,
    document: &RichTextDocument,
    worksheet: &Worksheet,
    embedded: &mut Vec<(u64, Statement, bool)>,
    _offsets: &mut Vec<usize>,
) {
    out.push_str(
        "<FlowDocument xmlns=\"http://schemas.microsoft.com/winfx/2006/xaml/presentation\"",
    );
    if let Some(background) = &document.background {
        push_attr(out, "Background", background);
    }
    out.push('>');
    let mut index = 0usize;
    while index < document.paragraphs.len() {
        let paragraph = &document.paragraphs[index];
        if paragraph.style.list_kind != ListKind::None {
            let kind = paragraph.style.list_kind;
            let marker = if kind == ListKind::Numbered {
                "Decimal"
            } else {
                "Bullet"
            };
            let start = index;
            let mut end = index + 1;
            while end < document.paragraphs.len()
                && document.paragraphs[end].style.list_kind == kind
            {
                end += 1;
            }
            let _ = write!(out, "<List MarkerStyle=\"{marker}\">");
            for item in &document.paragraphs[start..end] {
                out.push_str("<ListItem>");
                write_paragraph(out, item, worksheet, embedded, None);
                out.push_str("</ListItem>");
            }
            out.push_str("</List>");
            index = end;
        } else {
            write_paragraph(out, paragraph, worksheet, embedded, None);
            index += 1;
        }
    }
    out.push_str("</FlowDocument>");
}

fn write_paragraph(
    out: &mut String,
    paragraph: &Paragraph,
    worksheet: &Worksheet,
    embedded: &mut Vec<(u64, Statement, bool)>,
    list_kind: Option<ListKind>,
) {
    out.push_str("<Paragraph");
    if paragraph.style.alignment != TextAlignment::Left {
        push_attr(
            out,
            "TextAlignment",
            alignment_token(paragraph.style.alignment),
        );
    }
    if paragraph.style.left_indent_pt != 0.0 {
        let margin = format!("{},0,0,0", points_to_dips(paragraph.style.left_indent_pt));
        push_attr(out, "Margin", &margin);
    }
    if paragraph.style.text_indent_pt != 0.0 {
        push_attr(
            out,
            "TextIndent",
            &points_to_dips(paragraph.style.text_indent_pt),
        );
    }
    let style_name = paragraph_style_name(paragraph.style.style_name, worksheet);
    if paragraph.style.style_name != NamedTextStyle::Normal {
        push_attr(out, "Style", &style_name);
    }
    let _ = list_kind;
    out.push('>');
    for inline in &paragraph.inlines {
        match inline {
            InlineNode::Run { text, style } => {
                write_xaml_run(out, text, style);
            }
            InlineNode::Hyperlink { url, runs } => {
                out.push_str("<Hyperlink");
                push_attr(out, "NavigateUri", url);
                out.push('>');
                for run in runs {
                    write_xaml_run(out, &run.text, &run.style);
                }
                out.push_str("</Hyperlink>");
            }
            InlineNode::EmbeddedMath {
                id,
                statement,
                display_only,
            } => {
                out.push_str("<Run> </Run>");
                embedded.push((*id, statement.clone(), *display_only));
            }
        }
    }
    out.push_str("</Paragraph>");
}

fn alignment_token(alignment: TextAlignment) -> &'static str {
    match alignment {
        TextAlignment::Left => "Left",
        TextAlignment::Center => "Center",
        TextAlignment::Right => "Right",
        TextAlignment::Justify => "Justify",
    }
}

fn run_style_attrs(style: &TextRunStyle) -> String {
    let mut attrs = String::new();
    if let Some(family) = &style.font_family {
        push_attr(&mut attrs, "FontFamily", family);
    }
    if let Some(size) = style.font_size {
        push_attr(
            &mut attrs,
            "FontSize",
            &format_number(size / POINTS_PER_DIP),
        );
    }
    if style.bold {
        push_attr(&mut attrs, "FontWeight", "Bold");
    }
    if style.italic {
        push_attr(&mut attrs, "FontStyle", "Italic");
    }
    let mut decorations = Vec::new();
    if style.underline {
        decorations.push("Underline");
    }
    if style.strikethrough {
        decorations.push("Strikethrough");
    }
    if !decorations.is_empty() {
        push_attr(&mut attrs, "TextDecorations", &decorations.join(" "));
    }
    if let Some(color) = &style.color {
        push_attr(&mut attrs, "Foreground", color);
    }
    if let Some(color) = &style.highlight {
        push_attr(&mut attrs, "Background", color);
    }
    attrs
}

fn write_xaml_run(out: &mut String, text: &str, style: &TextRunStyle) {
    let attrs = run_style_attrs(style);
    let script = style.script;
    let open_tag = match script {
        TextScript::Normal => "Run",
        TextScript::Subscript => "SubscriptRun",
        TextScript::Superscript => "SuperscriptRun",
    };
    if script == TextScript::Normal {
        let _ = write!(out, "<Run{attrs}>");
        out.push_str(&escape_text(text));
        out.push_str("</Run>");
    } else {
        let _ = write!(out, "<{open_tag}><Run{attrs}>");
        out.push_str(&escape_text(text));
        let _ = write!(out, "</Run></{open_tag}>");
    }
}

// ---------------------------------------------------------------------------
// Other region content
// ---------------------------------------------------------------------------

fn write_picture_content(
    out: &mut String,
    image: &ImageContent,
    package: &mut PackageBuilder,
    owner_part: &str,
) -> Result<(), McdxError> {
    let Some(id) = package.add_media(owner_part, image)? else {
        // Relative path images cannot be embedded in .mcdx without reading
        // the referenced file; leave the placeholder empty.
        out.push_str("<picture/>");
        return Ok(());
    };
    let (tag, format) = match &image.source {
        ImageSource::Embedded { format, .. } => match format {
            ImageFormat::Png => ("png", ImageFormat::Png),
            ImageFormat::Jpeg => ("jpg", ImageFormat::Jpeg),
        },
        ImageSource::Path(_) => ("png", ImageFormat::Png),
    };
    let _ = format;
    let _ = write!(out, "<picture><{tag}");
    push_attr(out, "item-idref", &id);
    push_attr(out, "display-width", &points_to_dips(image.display_width));
    push_attr(out, "display-height", &points_to_dips(image.display_height));
    let _ = write!(out, "/></picture>");
    Ok(())
}

fn write_area_content(
    out: &mut String,
    worksheet: &Worksheet,
    area: &Area,
    original: &OriginalRegions,
    package: &mut PackageBuilder,
) -> Result<(), McdxError> {
    let area_height = area.height - PRIME_AREA_HEADER_PT;
    out.push_str("<Area");
    push_attr(out, "IsCollapsed", bool_attr(area.collapsed));
    push_attr(out, "IsBorderVisible", bool_attr(area.show_border));
    push_attr(out, "AreaHeight", &points_to_dips(area_height.max(0.0)));
    out.push_str("><regions>");
    for child in &area.children {
        let top = child.pos.y - AREA_BODY_TOP_PT;
        let left = child.pos.x;
        write_region(
            out,
            worksheet,
            child,
            Some((top, left)),
            true,
            None,
            original,
            package,
            WORKSHEET_PART,
        )?;
    }
    out.push_str("</regions>");
    if area.locked || area.protection_hash.is_some() {
        out.push_str("<ProtectionData");
        if let Some(hash) = &area.protection_hash {
            push_attr(out, "Password", hash);
        }
        if area.locked {
            push_attr(out, "ProtectionLevel", "Selection");
        }
        out.push_str("/>");
    }
    out.push_str("</Area>");
    Ok(())
}

fn write_table_content(out: &mut String, table: &TableData) {
    out.push_str("<spec-table>");
    let rows = table.rows.len();
    for (column_index, column) in table.columns.iter().enumerate() {
        out.push_str("<math><ml:define><ml:id>");
        out.push_str(&escape_identifier(&column.name));
        out.push_str("</ml:id><ml:matrix");
        let matrix_rows = rows.max(1);
        push_attr(out, "rows", &matrix_rows.to_string());
        push_attr(out, "cols", "1");
        out.push('>');
        if rows == 0 {
            out.push_str("<ml:real>0</ml:real>");
        } else {
            for row in &table.rows {
                let value = row.get(column_index).copied().unwrap_or(0.0);
                let _ = write!(out, "<ml:real>{}</ml:real>", format_f64(value));
            }
        }
        out.push_str("</ml:matrix></ml:define></math>");
    }
    out.push_str("</spec-table>");
}

fn write_include_content(out: &mut String, include: &IncludeWorksheet) {
    out.push_str("<reference");
    push_attr(out, "href", &include.path);
    out.push_str("/>");
}

fn write_plot_content(out: &mut String, plot: &PlotRegion) {
    // Minimal plot serialization for newly created plots. Existing imported
    // plots are preserved verbatim by `OriginalRegions`.
    let kind_node = match plot.plot.kind {
        PlotKind::Xy => "xyPlot",
        PlotKind::Polar => "polarPlot",
        PlotKind::Contour => "contourPlot",
        PlotKind::Plot3D => "plot3D",
    };
    out.push_str("<plot");
    push_attr(
        out,
        "show-axis-expressions",
        bool_attr(plot.show_axis_expressions),
    );
    let _ = write!(out, "><{kind_node}");
    push_attr(out, "equal-scale", bool_attr(plot.equal_scale));
    if !plot.plot.title.is_empty() {
        out.push_str("<title><math><ml:eval><ml:str>");
        out.push_str(&escape_text(&plot.plot.title));
        out.push_str("</ml:str></ml:eval></math></title>");
    }
    let _ = write!(out, "</{kind_node}></plot>");
}

// ---------------------------------------------------------------------------
// Math XML serialization
// ---------------------------------------------------------------------------

/// Escape an identifier for an `<ml:id>` element, restoring literal
/// underscores escaped internally as `__`.
fn escape_identifier(name: &str) -> String {
    escape_text(&mathcrab_core::literal_identifier_text(name))
}

fn write_statement_xml(out: &mut String, statement: &Statement, evaluate_unit: Option<&str>) {
    write_statement_body(out, statement, evaluate_unit);
}

fn write_statement_body(out: &mut String, statement: &Statement, evaluate_unit: Option<&str>) {
    match statement {
        Statement::Evaluate(expr) => {
            write_eval_wrapper(out, expr, None, evaluate_unit);
        }
        Statement::Define { name, expr } => {
            write_define_like(out, "define", Some(name), expr, None, None, None);
        }
        Statement::GlobalDefine { name, expr } => {
            write_define_like(out, "globalDefine", Some(name), expr, None, None, None);
        }
        Statement::DefineElements { target, expr } => {
            write_define_target_like(out, "define", target, expr, None, None, None);
        }
        Statement::DefineDestructure { target, expr } => {
            write_define_target_like(out, "define", target, expr, None, None, None);
        }
        Statement::GlobalDefineDestructure { target, expr } => {
            write_define_target_like(out, "globalDefine", target, expr, None, None, None);
        }
        Statement::DefineFunction { name, params, body } => {
            out.push_str("<ml:define><ml:function><ml:id>");
            out.push_str(&escape_identifier(name));
            out.push_str("</ml:id><ml:boundVars>");
            for param in params {
                if param == PLACEHOLDER_TOKEN {
                    out.push_str("<ml:placeholder/>");
                } else {
                    let _ = write!(out, "<ml:id>{}</ml:id>", escape_identifier(param));
                }
            }
            out.push_str("</ml:boundVars></ml:function>");
            write_expr_xml(out, body);
            out.push_str("</ml:define>");
        }
        Statement::SymbolicEval {
            expr,
            keywords,
            hide_lhs,
            hide_keywords,
        } => {
            write_sym_eval(
                out,
                expr,
                &SymbolicSpec {
                    keywords: keywords.clone(),
                    hide_lhs: *hide_lhs,
                    hide_keywords: *hide_keywords,
                },
                None,
            );
        }
        Statement::SymbolicChain {
            base,
            symbolic,
            numeric,
        } => {
            write_statement_with_tail(out, base, Some(symbolic), numeric.as_ref());
        }
        Statement::ShownDefinition { base, numeric } => {
            write_statement_with_tail(out, base, None, Some(numeric));
        }
    }
}

fn write_statement_with_tail(
    out: &mut String,
    base: &Statement,
    symbolic: Option<&SymbolicSpec>,
    numeric: Option<&mathcrab_core::NumericEval>,
) {
    let unit = numeric.and_then(|numeric| numeric.unit.as_ref());
    match base {
        Statement::Evaluate(expr) => match symbolic {
            Some(spec) => write_sym_eval(out, expr, spec, unit),
            None => write_eval_wrapper(out, expr, None, None),
        },
        Statement::Define { name, expr } => {
            write_define_like(out, "define", Some(name), expr, symbolic, numeric, unit);
        }
        Statement::GlobalDefine { name, expr } => {
            write_define_like(
                out,
                "globalDefine",
                Some(name),
                expr,
                symbolic,
                numeric,
                unit,
            );
        }
        Statement::DefineFunction { name, params, body } => {
            out.push_str("<ml:define><ml:function><ml:id>");
            out.push_str(&escape_identifier(name));
            out.push_str("</ml:id><ml:boundVars>");
            for param in params {
                if param == PLACEHOLDER_TOKEN {
                    out.push_str("<ml:placeholder/>");
                } else {
                    let _ = write!(out, "<ml:id>{}</ml:id>", escape_identifier(param));
                }
            }
            out.push_str("</ml:boundVars></ml:function>");
            write_value_with_tail(out, body, symbolic, unit);
            out.push_str("</ml:define>");
        }
        Statement::DefineElements { target, expr }
        | Statement::DefineDestructure { target, expr } => {
            write_define_target_like(out, "define", target, expr, symbolic, numeric, unit);
        }
        Statement::GlobalDefineDestructure { target, expr } => {
            write_define_target_like(out, "globalDefine", target, expr, symbolic, numeric, unit);
        }
        other => write_statement_body(out, other, None),
    }
}

fn write_define_like(
    out: &mut String,
    tag: &str,
    name: Option<&str>,
    expr: &Expr,
    symbolic: Option<&SymbolicSpec>,
    _numeric: Option<&mathcrab_core::NumericEval>,
    unit: Option<&Expr>,
) {
    let _ = write!(out, "<ml:{tag}>");
    if let Some(name) = name {
        if name == PLACEHOLDER_TOKEN {
            out.push_str("<ml:placeholder/>");
        } else {
            let _ = write!(out, "<ml:id>{}</ml:id>", escape_identifier(name));
        }
    } else {
        out.push_str("<ml:id></ml:id>");
    }
    write_value_with_tail(out, expr, symbolic, unit);
    let _ = write!(out, "</ml:{tag}>");
}

fn write_define_target_like(
    out: &mut String,
    tag: &str,
    target: &Expr,
    expr: &Expr,
    symbolic: Option<&SymbolicSpec>,
    _numeric: Option<&mathcrab_core::NumericEval>,
    unit: Option<&Expr>,
) {
    let _ = write!(out, "<ml:{tag}>");
    write_expr_xml(out, target);
    write_value_with_tail(out, expr, symbolic, unit);
    let _ = write!(out, "</ml:{tag}>");
}

fn write_value_with_tail(
    out: &mut String,
    expr: &Expr,
    symbolic: Option<&SymbolicSpec>,
    unit: Option<&Expr>,
) {
    if let Some(spec) = symbolic {
        write_sym_eval(out, expr, spec, unit);
    } else if let Some(unit) = unit {
        out.push_str("<ml:eval>");
        write_expr_xml(out, expr);
        write_unit_override(out, Some(unit));
        out.push_str("</ml:eval>");
    } else {
        write_expr_xml(out, expr);
    }
}

fn write_eval_wrapper(
    out: &mut String,
    expr: &Expr,
    sym: Option<(&SymbolicSpec, Option<&Expr>)>,
    unit: Option<&str>,
) {
    out.push_str("<ml:eval>");
    match sym {
        Some((spec, sym_unit)) => {
            write_sym_eval_inner(out, expr, spec, sym_unit);
        }
        None => write_expr_xml(out, expr),
    }
    if let Some(unit) = unit {
        write_unit_override_text(out, Some(unit));
    } else if let Some((_, Some(unit))) = sym {
        write_unit_override(out, Some(unit));
    }
    out.push_str("</ml:eval>");
}

fn write_sym_eval(out: &mut String, expr: &Expr, spec: &SymbolicSpec, unit: Option<&Expr>) {
    if unit.is_some() {
        out.push_str("<ml:eval>");
        write_sym_eval_inner(out, expr, spec, None);
        write_unit_override(out, unit);
        out.push_str("</ml:eval>");
    } else {
        write_sym_eval_inner(out, expr, spec, None);
    }
}

fn write_sym_eval_inner(out: &mut String, expr: &Expr, spec: &SymbolicSpec, _unit: Option<&Expr>) {
    out.push_str("<ml:symEval");
    if spec.hide_lhs {
        push_attr(out, "hide-lhs", "true");
    }
    if spec.hide_keywords {
        push_attr(out, "hide-keywords", "true");
    }
    out.push('>');
    write_expr_xml(out, expr);
    for keyword in &spec.keywords {
        out.push_str("<ml:command>");
        let _ = write!(out, "<ml:id>{}</ml:id>", escape_text(&keyword.name));
        for argument in &keyword.arguments {
            write_expr_xml(out, argument);
        }
        out.push_str("</ml:command>");
    }
    out.push_str("</ml:symEval>");
}

fn write_unit_override_text(out: &mut String, unit: Option<&str>) {
    if let Some(unit) = unit {
        let unit = unit.trim();
        if !unit.is_empty() {
            out.push_str("<ml:unitOverride>");
            write_unit_text_expr(out, unit);
            out.push_str("</ml:unitOverride>");
        }
    }
}

fn write_unit_override(out: &mut String, unit: Option<&Expr>) {
    if let Some(unit) = unit {
        out.push_str("<ml:unitOverride>");
        write_expr_xml(out, unit);
        out.push_str("</ml:unitOverride>");
    }
}

/// Write a display-unit string such as `kN·m/s^2` as a product/quotient of
/// unit identifiers so the importer recovers the same unit text.
fn write_unit_text_expr(out: &mut String, unit: &str) {
    let unit = unit.trim();
    if let Some((lhs, rhs)) = unit.split_once('/') {
        out.push_str("<ml:apply><ml:div/>");
        write_unit_factor(out, lhs.trim());
        write_unit_factor(out, rhs.trim());
        out.push_str("</ml:apply>");
    } else {
        write_unit_factor(out, unit);
    }
}

fn write_unit_factor(out: &mut String, factor: &str) {
    let parts: Vec<&str> = factor
        .split(['·', '*', '⋅'])
        .filter(|part| !part.is_empty())
        .collect();
    if parts.len() <= 1 {
        write_unit_atom(out, factor);
    } else {
        let mut iter = parts.into_iter();
        if let Some(first) = iter.next() {
            let mut acc = format_unit_atom(first);
            for part in iter {
                acc = format!(
                    "<ml:apply><ml:mult/>{acc}{}</ml:apply>",
                    format_unit_atom(part)
                );
            }
            out.push_str(&acc);
        }
    }
}

fn format_unit_atom(atom: &str) -> String {
    if let Some((base, exponent)) = atom.split_once('^') {
        format!(
            "<ml:apply><ml:pow/><ml:id>{}</ml:id><ml:real>{}</ml:real></ml:apply>",
            escape_text(base.trim()),
            escape_text(exponent.trim())
        )
    } else {
        format!("<ml:id>{}</ml:id>", escape_text(atom.trim()))
    }
}

fn write_unit_atom(out: &mut String, atom: &str) {
    out.push_str(&format_unit_atom(atom));
}

fn write_expr_xml(out: &mut String, expr: &Expr) {
    match expr {
        Expr::Number(value) => {
            let _ = write!(out, "<ml:real>{}</ml:real>", format_f64(*value));
        }
        Expr::Bool(value) => {
            let _ = write!(out, "<ml:real>{}</ml:real>", if *value { 1 } else { 0 });
        }
        Expr::String(text) => {
            let _ = write!(out, "<ml:str>{}</ml:str>", escape_text(text));
        }
        Expr::AffineQuantity { value, unit } => {
            let _ = write!(
                out,
                "<ml:unitedValue><ml:real>{}</ml:real><u:unitMonomial><u:unitReference",
                format_f64(*value)
            );
            push_attr(out, "unit", unit);
            out.push_str("/></u:unitMonomial></ml:unitedValue>");
        }
        Expr::Ident(name) => {
            if name == PLACEHOLDER_TOKEN {
                out.push_str("<ml:placeholder/>");
            } else {
                let _ = write!(out, "<ml:id>{}</ml:id>", escape_identifier(name));
            }
        }
        Expr::Neg(inner) => {
            out.push_str("<ml:apply><ml:neg/>");
            write_expr_xml(out, inner);
            out.push_str("</ml:apply>");
        }
        Expr::Not(inner) => {
            out.push_str("<ml:apply><ml:not/>");
            write_expr_xml(out, inner);
            out.push_str("</ml:apply>");
        }
        Expr::Call { name, args } => {
            write_call_xml(out, name, args);
        }
        Expr::Binary { op, lhs, rhs } => {
            let op = match op {
                BinOp::Add => "plus",
                BinOp::Sub => "minus",
                BinOp::Mul => "mult",
                BinOp::Div => "div",
                BinOp::Pow => "pow",
            };
            let _ = write!(out, "<ml:apply><ml:{op}/>");
            write_expr_xml(out, lhs);
            write_expr_xml(out, rhs);
            out.push_str("</ml:apply>");
        }
        Expr::Compare { op, lhs, rhs } => {
            let op = match op {
                CompareOp::Eq => "equal",
                CompareOp::Ne => "notEqual",
                CompareOp::Lt => "lessThan",
                CompareOp::Le => "lessOrEqual",
                CompareOp::Gt => "greaterThan",
                CompareOp::Ge => "greaterOrEqual",
            };
            let _ = write!(out, "<ml:apply><ml:{op}/>");
            write_expr_xml(out, lhs);
            write_expr_xml(out, rhs);
            out.push_str("</ml:apply>");
        }
        Expr::Logical { op, lhs, rhs } => {
            let op = match op {
                LogicalOp::And => "and",
                LogicalOp::Or => "or",
            };
            let _ = write!(out, "<ml:apply><ml:{op}/>");
            write_expr_xml(out, lhs);
            write_expr_xml(out, rhs);
            out.push_str("</ml:apply>");
        }
        Expr::Vector(items) => {
            // math50 matrices are column-major; a vector literal is an Mx1
            // column in the serialized model.
            let rows = items.len().max(1);
            let _ = write!(out, "<ml:matrix rows=\"{rows}\" cols=\"1\">");
            for item in items {
                write_expr_xml(out, item);
            }
            out.push_str("</ml:matrix>");
        }
        Expr::Matrix { rows, cols, data } => {
            let _ = write!(out, "<ml:matrix rows=\"{rows}\" cols=\"{cols}\">");
            for col in 0..*cols {
                for row in 0..*rows {
                    if let Some(item) = data.get(row * cols + col) {
                        write_expr_xml(out, item);
                    }
                }
            }
            out.push_str("</ml:matrix>");
        }
        Expr::Range { start, next, end } => {
            out.push_str("<ml:range>");
            if let Some(next) = next {
                out.push_str("<ml:sequence>");
                write_expr_xml(out, start);
                write_expr_xml(out, next);
                out.push_str("</ml:sequence>");
            } else {
                write_expr_xml(out, start);
            }
            write_expr_xml(out, end);
            out.push_str("</ml:range>");
        }
        Expr::Index { target, indices } => {
            out.push_str("<ml:apply><ml:indexer/>");
            write_expr_xml(out, target);
            if indices.len() == 1 {
                write_expr_xml(out, &indices[0]);
            } else {
                out.push_str("<ml:sequence>");
                for index in indices {
                    write_expr_xml(out, index);
                }
                out.push_str("</ml:sequence>");
            }
            out.push_str("</ml:apply>");
        }
        Expr::Derivative { var, order, body } => {
            write_derivative(out, "derivative", var, order.as_deref(), body);
        }
        Expr::PartialDerivative { var, order, body } => {
            write_derivative(out, "partDerivative", var, order.as_deref(), body);
        }
        Expr::Integral {
            var,
            lower,
            upper,
            body,
            algorithm,
        } => {
            out.push_str("<ml:apply><ml:integral/>");
            write_lambda(out, var, body);
            out.push_str("<ml:lowerBound>");
            write_expr_xml(out, lower);
            out.push_str("</ml:lowerBound><ml:upperBound>");
            write_expr_xml(out, upper);
            out.push_str("</ml:upperBound><ml:algorithm>");
            out.push_str(match algorithm {
                IntegralAlgorithm::Auto => "",
                IntegralAlgorithm::Adaptive => "adaptive",
                IntegralAlgorithm::Romberg => "romberg",
                IntegralAlgorithm::Infinite => "infinite",
            });
            out.push_str("</ml:algorithm></ml:apply>");
        }
        Expr::Summation { var, bounds, body } => {
            write_iteration(out, "summation", var, bounds, body);
        }
        Expr::Product { var, bounds, body } => {
            write_iteration(out, "product", var, bounds, body);
        }
        Expr::Gradient { vars, body } => {
            out.push_str("<ml:apply><ml:gradient/><ml:sequence>");
            for var in vars {
                let _ = write!(out, "<ml:id>{}</ml:id>", escape_identifier(var));
            }
            out.push_str("</ml:sequence>");
            write_expr_xml(out, body);
            out.push_str("</ml:apply>");
        }
        Expr::Limit {
            var,
            target,
            direction,
            body,
        } => {
            out.push_str("<ml:apply><ml:limit");
            match direction {
                LimitDirection::TwoSided => {}
                LimitDirection::Left => push_attr(out, "direction", "left"),
                LimitDirection::Right => push_attr(out, "direction", "right"),
            }
            out.push_str("/>");
            write_lambda(out, var, body);
            write_expr_xml(out, target);
            out.push_str("</ml:apply>");
        }
        Expr::Program(steps) => {
            out.push_str("<ml:program>");
            for step in steps {
                write_program_step(out, step);
            }
            out.push_str("</ml:program>");
        }
    }
}

fn write_call_xml(out: &mut String, name: &str, args: &[Expr]) {
    let operator_unary = match name {
        "factorial" => Some("factorial"),
        "percent" => Some("percent"),
        "conjugate" => Some("conjugate"),
        "transpose" => Some("transpose"),
        "det" => Some("determinant"),
        "vectorize" => Some("vectorize"),
        "vector_sum" => Some("vectorSum"),
        _ => None,
    };
    if let Some(op) = operator_unary
        && args.len() == 1
    {
        let _ = write!(out, "<ml:apply><ml:{op}/>");
        write_expr_xml(out, &args[0]);
        out.push_str("</ml:apply>");
        return;
    }
    let operator_binary = match name {
        "matrow" => Some("matrow"),
        "matcol" => Some("matcol"),
        "polar" => Some("polar"),
        "xor" => Some("xor"),
        "element_of" => Some("elementOf"),
        "cross" => Some("crossProduct"),
        _ => None,
    };
    if let Some(op) = operator_binary
        && args.len() == 2
    {
        let _ = write!(out, "<ml:apply><ml:{op}/>");
        write_expr_xml(out, &args[0]);
        write_expr_xml(out, &args[1]);
        out.push_str("</ml:apply>");
        return;
    }
    out.push_str("<ml:apply><ml:id>");
    out.push_str(&escape_identifier(name));
    out.push_str("</ml:id>");
    for arg in args {
        write_expr_xml(out, arg);
    }
    out.push_str("</ml:apply>");
}

fn write_derivative(out: &mut String, tag: &str, var: &str, order: Option<&Expr>, body: &Expr) {
    let _ = write!(out, "<ml:apply><ml:{tag}/>");
    write_lambda(out, var, body);
    if let Some(order) = order {
        out.push_str("<ml:degree>");
        write_expr_xml(out, order);
        out.push_str("</ml:degree>");
    }
    out.push_str("</ml:apply>");
}

fn write_lambda(out: &mut String, var: &str, body: &Expr) {
    out.push_str("<ml:lambda><ml:boundVars>");
    if var == PLACEHOLDER_TOKEN {
        out.push_str("<ml:placeholder/>");
    } else {
        let _ = write!(out, "<ml:id>{}</ml:id>", escape_identifier(var));
    }
    out.push_str("</ml:boundVars>");
    write_expr_xml(out, body);
    out.push_str("</ml:lambda>");
}

fn write_iteration(out: &mut String, tag: &str, var: &str, bounds: &IterationBounds, body: &Expr) {
    let _ = write!(out, "<ml:apply><ml:{tag}/>");
    write_lambda(out, var, body);
    match bounds {
        IterationBounds::Bounds { lower, upper } => {
            out.push_str("<ml:lowerBound>");
            write_expr_xml(out, lower);
            out.push_str("</ml:lowerBound><ml:upperBound>");
            write_expr_xml(out, upper);
            out.push_str("</ml:upperBound>");
        }
        IterationBounds::Range(range) => {
            out.push_str("<ml:upperBound>");
            write_expr_xml(out, range);
            out.push_str("</ml:upperBound>");
        }
    }
    out.push_str("</ml:apply>");
}

fn write_program_step(out: &mut String, step: &ProgramStep) {
    match step {
        ProgramStep::LocalAssign { target, expr }
        | ProgramStep::LocalDestructure { target, expr } => {
            out.push_str("<ml:localDefine>");
            write_expr_xml(out, target);
            write_expr_xml(out, expr);
            out.push_str("</ml:localDefine>");
        }
        ProgramStep::If {
            condition,
            then_body,
            branches,
            else_body,
        } => {
            out.push_str("<ml:if><ml:test>");
            write_expr_xml(out, condition);
            out.push_str("</ml:test><ml:then>");
            write_program_container(out, then_body);
            out.push_str("</ml:then>");
            for branch in branches {
                let tag = match branch.kind {
                    ConditionalBranchKind::ElseIf => "elseif",
                    ConditionalBranchKind::AlsoIf => "alsoif",
                };
                let _ = write!(out, "<ml:{tag}><ml:test>");
                write_expr_xml(out, &branch.condition);
                out.push_str("</ml:test><ml:then>");
                write_program_container(out, &branch.body);
                out.push_str("</ml:then>");
                let _ = write!(out, "</ml:{tag}>");
            }
            if let Some(else_body) = else_body {
                out.push_str("<ml:else>");
                write_program_container(out, else_body);
                out.push_str("</ml:else>");
            }
            out.push_str("</ml:if>");
        }
        ProgramStep::For {
            var,
            iterable,
            body,
        } => {
            let _ = write!(out, "<ml:for><ml:id>{}</ml:id>", escape_identifier(var));
            write_expr_xml(out, iterable);
            write_program_container(out, body);
            out.push_str("</ml:for>");
        }
        ProgramStep::While { condition, body } => {
            out.push_str("<ml:while>");
            write_expr_xml(out, condition);
            write_program_container(out, body);
            out.push_str("</ml:while>");
        }
        ProgramStep::Try { body, on_error } => {
            out.push_str("<ml:tryCatch>");
            write_program_container(out, body);
            write_program_container(out, on_error);
            out.push_str("</ml:tryCatch>");
        }
        ProgramStep::Break => out.push_str("<ml:break/>"),
        ProgramStep::Continue => out.push_str("<ml:continue/>"),
        ProgramStep::Return(expr) => {
            out.push_str("<ml:return>");
            write_expr_xml(out, expr);
            out.push_str("</ml:return>");
        }
        ProgramStep::Expr(expr) => write_expr_xml(out, expr),
    }
}

fn write_program_container(out: &mut String, steps: &[ProgramStep]) {
    if steps.is_empty() {
        out.push_str("<ml:program/>");
        return;
    }
    out.push_str("<ml:program>");
    for step in steps {
        write_program_step(out, step);
    }
    out.push_str("</ml:program>");
}

// ---------------------------------------------------------------------------
// Settings XML
// ---------------------------------------------------------------------------

fn write_calculation_xml(worksheet: &Worksheet) -> String {
    let calc = worksheet.calculation;
    let mut out = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<calculation");
    out.push_str(" xmlns=\"http://schemas.ptc.com/mathcad/settings/calculation10\"");
    out.push_str(" cache-worksheet=\"true\">\n");
    out.push_str("<builtInVariables");
    push_attr(&mut out, "array-origin", &calc.origin.to_string());
    push_attr(&mut out, "convergence-tolerance", &format_f64(calc.tol));
    push_attr(&mut out, "constraint-tolerance", &format_f64(calc.ctol));
    push_attr(&mut out, "random-seed", &calc.random_seed.to_string());
    out.push_str("/>\n<calculationBehavior");
    push_attr(
        &mut out,
        "automatic-recalculation",
        bool_attr(calc.auto_recalculate),
    );
    push_attr(
        &mut out,
        "matrix-strict-singularity-check",
        bool_attr(calc.strict_singularity_check),
    );
    push_attr(&mut out, "exact-boolean", bool_attr(calc.exact_boolean));
    push_attr(
        &mut out,
        "strings-use-origin",
        bool_attr(calc.strings_use_origin),
    );
    push_attr(
        &mut out,
        "units-in-symbolics",
        bool_attr(calc.units_in_symbolics),
    );
    push_attr(
        &mut out,
        "constants-in-symbolics",
        bool_attr(calc.constants_in_symbolics),
    );
    push_attr(
        &mut out,
        "zero-over-zero",
        match calc.zero_over_zero {
            crate::ZeroOverZeroPolicy::Zero => "0",
            crate::ZeroOverZeroPolicy::Error => "error",
        },
    );
    out.push_str("/>\n<units><currentUnitSystem");
    push_attr(
        &mut out,
        "name",
        match worksheet.settings.unit_system {
            crate::UnitSystem::Si => "si",
            crate::UnitSystem::Us => "us",
            crate::UnitSystem::Cgs => "cgs",
        },
    );
    out.push_str("/></units>\n</calculation>\n");
    out
}

fn write_presentation_xml(worksheet: &Worksheet) -> String {
    let page = worksheet.pages.first().copied().unwrap_or_default();
    let margins = worksheet.page_margins.unwrap_or(PageMargins::uniform(48.0));
    let mut out = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<presentation");
    out.push_str(" xmlns=\"http://schemas.ptc.com/mathcad/settings/presentation10\">\n");
    out.push_str("<pageModel");
    let paper = paper_code(page);
    push_attr(&mut out, "paper-code", paper);
    push_attr(
        &mut out,
        "orientation",
        if page.width > page.height {
            "Landscape"
        } else {
            "Portrait"
        },
    );
    push_attr(&mut out, "page-width", &format_number(page.width));
    push_attr(&mut out, "page-height", &format_number(page.height));
    push_attr(&mut out, "margin-type", "Custom");
    let margin_text = format!(
        "{},{},{},{}",
        points_to_dips(margins.left),
        points_to_dips(margins.top),
        points_to_dips(margins.right),
        points_to_dips(margins.bottom)
    );
    push_attr(&mut out, "page-margin", &margin_text);
    push_attr(
        &mut out,
        "grid-size",
        match worksheet.page_presentation.grid_size {
            crate::GridSize::Standard => "Standard",
            crate::GridSize::Fine => "Fine",
        },
    );
    push_attr(
        &mut out,
        "show-page-frame",
        bool_attr(worksheet.page_presentation.show_page_frame),
    );
    push_attr(
        &mut out,
        "show-hf-grid",
        bool_attr(worksheet.page_presentation.show_hf_grid),
    );
    push_attr(
        &mut out,
        "useMajorGridLines",
        bool_attr(worksheet.page_presentation.show_major_grid),
    );
    if let Some(background) = worksheet.page_presentation.background {
        push_attr(
            &mut out,
            "page-background-color",
            &format!(
                "#{:02x}{:02x}{:02x}",
                background[0], background[1], background[2]
            ),
        );
    }
    push_attr(
        &mut out,
        "spell-check-enabled",
        bool_attr(worksheet.spelling.enabled),
    );
    push_attr(
        &mut out,
        "starting-page-number",
        &worksheet.header_footer.starting_page_number.to_string(),
    );
    push_attr(
        &mut out,
        "total-pages-offset",
        &worksheet.header_footer.total_pages_offset.to_string(),
    );
    push_attr(
        &mut out,
        "is-first-page-header-footer-different",
        bool_attr(worksheet.header_footer.different_first_page),
    );
    out.push_str("/>\n<textRendering");
    if let Some(language) = &worksheet.spelling.language {
        push_attr(&mut out, "ProofingLanguage", language);
    }
    out.push('>');
    write_text_default_style(
        &mut out,
        "areaLayoutStyle",
        &worksheet.text_defaults.style,
        worksheet.text_defaults.background.as_deref(),
        None,
    );
    for style in worksheet.text_styles.own() {
        let name = match style.id {
            NamedTextStyle::Custom(_) => style.name.as_str(),
            _ => style.name.as_str(),
        };
        write_text_style_element(&mut out, style, name);
    }
    out.push_str("</textRendering>\n<mathRendering>");
    write_math_format_element(&mut out, "formatting", &worksheet.math_format);
    out.push_str("<results>");
    let format = worksheet.result_format;
    let _ = write!(out, "<{}", number_style_element(format.number_style));
    push_attr(&mut out, "precision", &format.precision.to_string());
    push_attr(
        &mut out,
        "show-trailing-zeros",
        bool_attr(format.show_trailing_zeros),
    );
    push_attr(&mut out, "use-e-notation", bool_attr(format.use_e_notation));
    push_attr(
        &mut out,
        "use-mixed-numbers",
        bool_attr(format.use_mixed_numbers),
    );
    push_attr(&mut out, "radix", format.radix.as_str());
    push_attr(&mut out, "imaginary-value", format.complex_display.as_str());
    push_attr(
        &mut out,
        "exponential-threshold",
        &format.exponential_threshold.to_string(),
    );
    push_attr(
        &mut out,
        "zero-threshold",
        &format.zero_threshold.to_string(),
    );
    push_attr(
        &mut out,
        "complex-threshold",
        &format.complex_threshold.to_string(),
    );
    out.push_str("/>");
    out.push_str("<matrix");
    push_attr(
        &mut out,
        "expand-nested-arrays",
        bool_attr(format.matrix.expand_nested_arrays),
    );
    push_attr(
        &mut out,
        "show-indices",
        bool_attr(format.matrix.show_indices),
    );
    let offset = format!(
        "{},{}",
        format.matrix.offset.row, format.matrix.offset.column
    );
    push_attr(&mut out, "offset", &offset);
    let size = format!("{},{}", format.matrix.size.rows, format.matrix.size.columns);
    push_attr(&mut out, "size", &size);
    out.push_str("/>");
    out.push_str("<unit");
    push_attr(
        &mut out,
        "format-units",
        bool_attr(format.unit.format_units),
    );
    push_attr(
        &mut out,
        "simplify-units",
        bool_attr(format.unit.simplify_units),
    );
    push_attr(
        &mut out,
        "fractional-unit-exponent",
        bool_attr(format.unit.fractional_unit_exponent),
    );
    out.push_str("/></results></mathRendering>\n</presentation>\n");
    out
}

fn paper_code(page: crate::Page) -> &'static str {
    let (short, long) = if page.width <= page.height {
        (page.width, page.height)
    } else {
        (page.height, page.width)
    };
    let matches =
        |width: f32, height: f32| (short - width).abs() < 1.0 && (long - height).abs() < 1.0;
    if matches(612.0, 792.0) {
        "Letter"
    } else if matches(612.0, 1008.0) {
        "Legal"
    } else if matches(792.0, 1224.0) {
        "Ledger"
    } else if matches(595.276, 841.89) {
        "A4"
    } else if matches(841.89, 1190.55) {
        "A3"
    } else if matches(1190.55, 1683.78) {
        "A2"
    } else if matches(1683.78, 2383.94) {
        "A1"
    } else if matches(419.53, 595.28) {
        "A5"
    } else {
        "Letter"
    }
}

fn write_text_default_style(
    out: &mut String,
    key: &str,
    style: &TextRunStyle,
    background: Option<&str>,
    text_align: Option<TextAlignment>,
) {
    out.push_str("<textStyle");
    push_attr(out, "name", key);
    push_attr(out, "style-key", key);
    if let Some(family) = &style.font_family {
        push_attr(out, "font-family", family);
    }
    if let Some(size) = style.font_size {
        push_attr(out, "font-size", &format_number(size));
    }
    let weight = if style.bold { "Bold" } else { "Normal" };
    push_attr(out, "font-weight", weight);
    let font_style = if style.italic { "Italic" } else { "Normal" };
    push_attr(out, "font-style", font_style);
    if let Some(color) = &style.color {
        push_attr(out, "foreground", color);
    }
    if let Some(color) = background.or(style.highlight.as_deref()) {
        push_attr(out, "background", color);
    }
    if let Some(alignment) = text_align {
        let token = match alignment {
            TextAlignment::Left => "Left",
            TextAlignment::Center => "Center",
            TextAlignment::Right => "Right",
            TextAlignment::Justify => "Justify",
        };
        push_attr(out, "text-align", token);
    }
    if style.underline || style.strikethrough {
        push_attr(out, "underline", bool_attr(style.underline));
        push_attr(out, "strikethrough", bool_attr(style.strikethrough));
    }
    out.push_str("/>");
}

fn write_text_style_element(out: &mut String, style: &crate::TextStyle, name: &str) {
    let mut element = String::new();
    write_text_default_style(
        &mut element,
        name,
        &style.format,
        None,
        Some(style.alignment),
    );
    // Add marker list style attribute where needed.
    if style.list_kind != ListKind::None {
        let marker = if style.list_kind == ListKind::Numbered {
            "Decimal"
        } else {
            "Bullet"
        };
        element = element.replacen("/>", &format!(" marker-style=\"{marker}\"/>"), 1);
    }
    out.push_str(&element);
}

fn write_math_format_element(out: &mut String, tag: &str, format: &crate::MathFormat) {
    let _ = write!(out, "<{tag}");
    if let Some(family) = &format.font_family {
        push_attr(out, "FontFamily", family);
    }
    if let Some(size) = format.font_size {
        push_attr(out, "FontSize", &format_number(size));
    }
    if let Some(value) = format.bold {
        push_attr(out, "Bold", bool_attr(value));
    }
    if let Some(value) = format.italic {
        push_attr(out, "Italic", bool_attr(value));
    }
    if let Some(value) = format.underline {
        push_attr(out, "Underline", bool_attr(value));
    }
    if let Some(color) = &format.color {
        push_attr(out, "ForegroundColor", color);
    }
    if let Some(color) = &format.highlight {
        push_attr(out, "BackgroundColor", color);
    }
    let _ = write!(out, "/>");
}

// ---------------------------------------------------------------------------
// Header / footer parts
// ---------------------------------------------------------------------------

fn header_footer_origin(page: crate::Page) -> Position {
    if crate::is_us_paper(page) {
        Position { x: 18.0, y: 9.0 }
    } else {
        Position {
            x: 0.5 * 72.0 / 2.54,
            y: 0.25 * 72.0 / 2.54,
        }
    }
}

fn write_header_footer_part(
    kind: &str,
    items: &[HeaderFooterItem],
    worksheet: &Worksheet,
    package: &mut PackageBuilder,
    owner_part: &str,
) -> Result<String, McdxError> {
    let mut out = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<");
    out.push_str(kind);
    write_namespaces(&mut out);
    out.push_str("><regions>");
    let page = worksheet.pages.first().copied().unwrap_or_default();
    let origin = header_footer_origin(page);
    let mut next_id = 1u64;
    for item in items {
        write_header_footer_item(
            &mut out,
            item,
            origin,
            &mut next_id,
            worksheet,
            package,
            owner_part,
        )?;
    }
    out.push_str("</regions></");
    out.push_str(kind);
    out.push('>');
    Ok(out)
}

#[allow(clippy::too_many_arguments)]
fn write_header_footer_item(
    out: &mut String,
    item: &HeaderFooterItem,
    origin: Position,
    next_id: &mut u64,
    worksheet: &Worksheet,
    package: &mut PackageBuilder,
    owner_part: &str,
) -> Result<(), McdxError> {
    let id = *next_id;
    *next_id += 1;
    out.push_str("<region");
    push_attr(out, "region-id", &id.to_string());
    if let Some(position) = item.position {
        push_attr(out, "left", &points_to_dips(position.x - origin.x));
        push_attr(out, "top", &points_to_dips(position.y - origin.y));
    }
    if let Some(size) = item.size {
        push_attr(out, "width", &points_to_dips(size.width));
        push_attr(out, "height", &points_to_dips(size.height));
    }
    out.push('>');
    match &item.content {
        HeaderFooterContent::Text(text) => {
            write_header_footer_text(out, text);
        }
        HeaderFooterContent::Math(statement) => {
            out.push_str("<math>");
            write_statement_body(out, statement, None);
            out.push_str("</math>");
        }
        HeaderFooterContent::RichText(rich) => {
            let has_field = rich
                .runs
                .iter()
                .any(|run| matches!(run.content, HeaderFooterRunContent::Field(_)));
            if has_field {
                write_header_footer_rich_with_fields(out, rich);
            } else {
                let mut document = RichTextDocument::new(vec![Paragraph::new(
                    crate::richtext::ParagraphStyle {
                        alignment: rich.alignment,
                        ..Default::default()
                    },
                    rich.runs
                        .iter()
                        .map(|run| match &run.content {
                            HeaderFooterRunContent::Text(text) => InlineNode::Run {
                                text: text.clone(),
                                style: run.style.clone(),
                            },
                            HeaderFooterRunContent::Math(statement) => InlineNode::EmbeddedMath {
                                id: 0,
                                statement: statement.clone(),
                                display_only: false,
                            },
                            HeaderFooterRunContent::Field(_) => InlineNode::plain_run(""),
                        })
                        .collect(),
                )]);
                write_flow_document(out, &document, worksheet);
                let _ = &mut document;
            }
        }
        HeaderFooterContent::Image(image) => {
            write_picture_content(out, image, package, owner_part)?;
        }
        HeaderFooterContent::Field(field) => {
            write_header_footer_field(out, *field, None);
        }
    }
    out.push_str("</region>");
    Ok(())
}

fn write_header_footer_text(out: &mut String, text: &str) {
    out.push_str(
        "<text><FlowDocument xmlns=\"http://schemas.microsoft.com/winfx/2006/xaml/presentation\">",
    );
    for line in text.split('\n') {
        out.push_str("<Paragraph><Run>");
        out.push_str(&escape_text(line));
        out.push_str("</Run></Paragraph>");
    }
    out.push_str("</FlowDocument></text>");
}

fn write_header_footer_field(out: &mut String, field: HeaderFooterField, template: Option<&str>) {
    out.push_str("<fieldText>");
    write_header_footer_text(out, "1");
    match field {
        HeaderFooterField::PageNumber => {
            out.push_str("<pageNumber");
            push_attr(out, "template", template.unwrap_or("(@PageNo)"));
            out.push_str("/>");
        }
        HeaderFooterField::TotalPages => {
            out.push_str("<pageNumber");
            push_attr(out, "template", template.unwrap_or("@PagesTotal"));
            out.push_str("/>");
        }
        HeaderFooterField::FileName => out.push_str("<fileName/>"),
        HeaderFooterField::FilePath => out.push_str("<filePath/>"),
        HeaderFooterField::SavedDate => out.push_str("<dateSaved/>"),
    }
    out.push_str("</fieldText>");
}

fn write_header_footer_rich_with_fields(out: &mut String, rich: &crate::HeaderFooterRichText) {
    let has_total_pages = rich.runs.iter().any(|run| {
        matches!(
            run.content,
            HeaderFooterRunContent::Field(HeaderFooterField::TotalPages)
        )
    });
    if has_total_pages {
        // Page-number template carrying both PageNo and PagesTotal.
        let mut template = String::new();
        for run in &rich.runs {
            match &run.content {
                HeaderFooterRunContent::Text(text) => template.push_str(text),
                HeaderFooterRunContent::Field(HeaderFooterField::PageNumber) => {
                    template.push_str("@PageNo")
                }
                HeaderFooterRunContent::Field(HeaderFooterField::TotalPages) => {
                    template.push_str("@PagesTotal")
                }
                _ => {}
            }
        }
        out.push_str("<fieldText>");
        write_header_footer_text(out, "1");
        out.push_str("<pageNumber");
        push_attr(out, "template", &template);
        out.push_str("/></fieldText>");
        return;
    }
    let field_index = rich
        .runs
        .iter()
        .position(|run| matches!(run.content, HeaderFooterRunContent::Field(_)));
    let Some(index) = field_index else {
        let text: String = rich
            .runs
            .iter()
            .map(|run| match &run.content {
                HeaderFooterRunContent::Text(text) => text.clone(),
                _ => String::new(),
            })
            .collect();
        write_header_footer_text(out, &text);
        return;
    };
    let field = match &rich.runs[index].content {
        HeaderFooterRunContent::Field(field) => *field,
        _ => unreachable!(),
    };
    let before: String = rich.runs[..index]
        .iter()
        .map(|run| match &run.content {
            HeaderFooterRunContent::Text(text) => text.clone(),
            _ => String::new(),
        })
        .collect();
    let after_nonempty = rich.runs[index + 1..]
        .iter()
        .any(|run| matches!(&run.content, HeaderFooterRunContent::Text(text) if !text.is_empty()));
    out.push_str("<fieldText>");
    if !after_nonempty && !before.is_empty() && before.ends_with(char::is_whitespace) {
        write_header_footer_text(out, &before);
    } else if before.is_empty() && !after_nonempty {
        write_header_footer_text(out, "1");
    } else {
        write_header_footer_text(out, &before);
    }
    match field {
        HeaderFooterField::PageNumber => out.push_str("<pageNumber/>"),
        HeaderFooterField::TotalPages => out.push_str("<pageNumber template=\"@PagesTotal\"/>"),
        HeaderFooterField::FileName => out.push_str("<fileName/>"),
        HeaderFooterField::FilePath => out.push_str("<filePath/>"),
        HeaderFooterField::SavedDate => out.push_str("<dateSaved/>"),
    }
    out.push_str("</fieldText>");
}

fn write_headers_containers(
    set: &HeaderFooterSet,
    worksheet: &Worksheet,
    package: &mut PackageBuilder,
    owner_part: &str,
    headers: bool,
) -> Result<String, McdxError> {
    let (root, regular_tag, first_tag, regular, first) = if headers {
        (
            "headers",
            "header",
            "first-page-header",
            &set.header,
            &set.first_page_header,
        )
    } else {
        (
            "footers",
            "footer",
            "first-page-footer",
            &set.footer,
            &set.first_page_footer,
        )
    };
    let mut out = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<");
    out.push_str(root);
    write_namespaces(&mut out);
    out.push('>');
    let page = worksheet.pages.first().copied().unwrap_or_default();
    let origin = header_footer_origin(page);
    let mut next_id = 1000u64;
    let mut write_group =
        |tag: &str, items: &[HeaderFooterItem], out: &mut String| -> Result<(), McdxError> {
            let _ = write!(out, "<{tag}><regions>");
            for item in items {
                write_header_footer_item(
                    out,
                    item,
                    origin,
                    &mut next_id,
                    worksheet,
                    package,
                    owner_part,
                )?;
            }
            let _ = write!(out, "</regions></{tag}>");
            Ok(())
        };
    write_group(regular_tag, regular, &mut out)?;
    if set.different_first_page || !first.is_empty() {
        write_group(first_tag, first, &mut out)?;
    }
    let _ = write!(out, "</{root}>");
    Ok(out)
}

// ---------------------------------------------------------------------------
// Base64
// ---------------------------------------------------------------------------

fn decode_base64(text: &str) -> Result<Vec<u8>, McdxError> {
    let bytes = text.as_bytes();
    if bytes.is_empty() || !bytes.len().is_multiple_of(4) {
        return Err(McdxError::Invalid(
            "invalid embedded image base64 length".to_string(),
        ));
    }
    fn value(byte: u8) -> Option<u8> {
        match byte {
            b'A'..=b'Z' => Some(byte - b'A'),
            b'a'..=b'z' => Some(byte - b'a' + 26),
            b'0'..=b'9' => Some(byte - b'0' + 52),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    }
    let mut out = Vec::with_capacity(bytes.len() / 4 * 3);
    let mut index = 0usize;
    while index < bytes.len() {
        let chunk = &bytes[index..index + 4];
        let pad = chunk.iter().filter(|&&b| b == b'=').count();
        if pad > 2 || (pad > 0 && index + 4 != bytes.len()) {
            return Err(McdxError::Invalid(
                "invalid embedded image base64 padding".to_string(),
            ));
        }
        let mut values = [0u8; 4];
        for (slot, &byte) in values.iter_mut().zip(chunk.iter()) {
            if byte == b'=' {
                continue;
            }
            *slot = value(byte).ok_or_else(|| {
                McdxError::Invalid("invalid embedded image base64 character".to_string())
            })?;
        }
        out.push((values[0] << 2) | (values[1] >> 4));
        if pad < 2 {
            out.push((values[1] << 4) | (values[2] >> 2));
        }
        if pad < 1 {
            out.push((values[2] << 6) | values[3]);
        }
        index += 4;
    }
    Ok(out)
}
