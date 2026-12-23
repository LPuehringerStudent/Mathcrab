//! Installed system font discovery, style matching and on-demand loading.
//!
//! Mathcad Prime fills its font list from `Fonts.SystemFontFamilies` plus the
//! faces it ships, sorted by name (`LocalizedFontNameConverter`). This module
//! does the same without a toolkit: [`FontCatalog::scan`] walks the font
//! folders and reads only each file's naming and style tables, and
//! [`FontCatalog::resolve`] loads a file the first time a run needs it.
//!
//! A family that is not installed keeps its name in the document and renders
//! in a similar installed font, or in bundled Liberation Sans or Serif.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use skrifa::charmap::Charmap;
use skrifa::instance::{Location, LocationRef, Size};
use skrifa::metrics::GlyphMetrics;
use skrifa::raw::TableProvider;
use skrifa::string::StringId;
use skrifa::{FontRef, MetadataProvider, Tag};

use crate::export::{
    FONT_BOLD_BYTES, FONT_ITALIC_BYTES, FONT_REGULAR_BYTES, MATH_FONT_BOLD_BYTES,
    MATH_FONT_BOLD_ITALIC_BYTES, MATH_FONT_ITALIC_BYTES, MATH_FONT_REGULAR_BYTES,
};
use crate::rich_text_editor::{DeterministicRichTextMeasurer, RichTextMeasurer, RunFont};

/// Family used by text runs that do not name one.
pub const DEFAULT_TEXT_FAMILY: &str = "Liberation Sans";

/// Bundled serif family, always available.
pub const BUNDLED_SERIF_FAMILY: &str = "Liberation Serif";

/// Extra stroke width, in em, that thickens a family without a bold face.
pub const SYNTHETIC_BOLD_EM: f32 = 0.03;

/// Horizontal shear that slants a family without an italic face, matching
/// egui's own synthetic italics.
pub const SYNTHETIC_ITALIC_SHEAR: f32 = 0.25;

const MAX_SCAN_DEPTH: usize = 8;
const MAX_SCAN_ENTRIES: usize = 50_000;
const MAX_COLLECTION_FACES: u32 = 256;
const MAX_FONT_TABLES: u16 = 512;
const MAX_METADATA_TABLE_BYTES: u32 = 4 * 1024 * 1024;

const REGULAR_WEIGHT: f32 = 400.0;
const BOLD_WEIGHT: f32 = 700.0;
/// Lightest weight that still reads as bold next to regular text.
const MIN_BOLD_WEIGHT: f32 = 600.0;

/// Shared bytes of one font file.
pub type FontBytes = Arc<dyn AsRef<[u8]> + Send + Sync>;

/// Substitutes for common fonts that ship with other systems or with Office,
/// best match first. Carlito, Caladea, Gelasio and the Liberation fonts have
/// the same widths as the fonts they replace.
const SUBSTITUTES: &[(&str, &[&str])] = &[
    ("arial", &["Liberation Sans"]),
    ("calibri", &["Carlito"]),
    ("cambria", &["Caladea", "Liberation Serif"]),
    ("consolas", MONOSPACE_FALLBACKS),
    ("courier", MONOSPACE_FALLBACKS),
    ("courier new", MONOSPACE_FALLBACKS),
    ("georgia", &["Gelasio", "Liberation Serif"]),
    ("helvetica", &["Liberation Sans"]),
    ("mathcad unimath", &["Liberation Serif"]),
    ("mathcad unimath prime", &["Liberation Serif"]),
    ("menlo", MONOSPACE_FALLBACKS),
    ("monaco", MONOSPACE_FALLBACKS),
    ("segoe ui", &["Selawik", "Open Sans", "Noto Sans"]),
    ("tahoma", &["DejaVu Sans", "Noto Sans"]),
    ("times", &["Liberation Serif"]),
    ("times new roman", &["Liberation Serif"]),
    ("verdana", &["DejaVu Sans", "Noto Sans"]),
];

const MONOSPACE_FALLBACKS: &[&str] = &[
    "Liberation Mono",
    "Cousine",
    "DejaVu Sans Mono",
    "Noto Sans Mono",
    "Courier New",
    "Menlo",
];

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum FaceSource {
    Bundled(&'static [u8]),
    File { path: PathBuf, index: u32 },
}

/// Style and location of one face, read without loading the whole file.
#[derive(Debug, Clone)]
struct Face {
    source: FaceSource,
    /// Weights the face can render; equal ends for a static font.
    weights: (f32, f32),
    variable_weight: bool,
    italic: bool,
    stretch: f32,
}

impl Face {
    fn weight_for(&self, target: f32) -> f32 {
        target.max(self.weights.0).min(self.weights.1)
    }

    /// Distance from the requested style; lower is better.
    fn mismatch(&self, bold: bool, italic: bool) -> f32 {
        let target = target_weight(bold);
        let slant = match (italic, self.italic) {
            // Never show italics for upright text if an upright face exists.
            (false, true) => 10_000.0,
            // A regular face can be slanted, so prefer that to a wrong weight.
            (true, false) => 150.0,
            _ => 0.0,
        };
        (self.stretch - 1.0).abs() * 100_000.0 + (self.weight_for(target) - target).abs() + slant
    }
}

fn target_weight(bold: bool) -> f32 {
    if bold { BOLD_WEIGHT } else { REGULAR_WEIGHT }
}

#[derive(Debug, Clone)]
struct Family {
    name: String,
    /// Families known only by a legacy per-weight name ("Noto Sans Light")
    /// resolve in documents but are not offered in the font list.
    listed: bool,
    faces: Vec<Face>,
}

/// A face loaded for one requested family and style.
#[derive(Clone)]
pub struct ResolvedFont {
    /// Family that is actually rendered.
    pub family: String,
    /// Bytes of the font file.
    pub data: FontBytes,
    /// Face index within a font collection.
    pub index: u32,
    /// Position on the `wght` axis for variable fonts.
    pub weight_axis: Option<f32>,
    /// The family has no bold face, so the renderer must thicken this one.
    pub synthetic_bold: bool,
    /// The family has no italic face, so the renderer must slant this one.
    pub synthetic_italic: bool,
    /// Identifies the file, face and weight, for renderer caches.
    pub key: String,
    bundled: Option<&'static [u8]>,
    location: Location,
}

impl std::fmt::Debug for ResolvedFont {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ResolvedFont")
            .field("family", &self.family)
            .field("key", &self.key)
            .field("synthetic_bold", &self.synthetic_bold)
            .field("synthetic_italic", &self.synthetic_italic)
            .finish_non_exhaustive()
    }
}

impl ResolvedFont {
    /// The font file if it is one of the bundled ones.
    pub(crate) fn bundled_bytes(&self) -> Option<&'static [u8]> {
        self.bundled
    }

    /// Glyph coverage and advance widths of this face.
    pub fn metrics(&self) -> Option<FaceMetrics<'_>> {
        let font = FontRef::from_index((*self.data).as_ref(), self.index).ok()?;
        Some(FaceMetrics::new(&font, LocationRef::from(&self.location)))
    }
}

/// Glyph coverage and advance widths of one face.
#[derive(Clone)]
pub struct FaceMetrics<'a> {
    charmap: Charmap<'a>,
    glyphs: GlyphMetrics<'a>,
    units_per_em: f32,
    /// Advance widths in font units of the ASCII characters the face covers.
    ascii: Option<Arc<[Option<f32>; 128]>>,
}

impl<'a> FaceMetrics<'a> {
    /// Metrics of a static font file's first face.
    pub fn parse(data: &'a [u8]) -> Option<Self> {
        let font = FontRef::from_index(data, 0).ok()?;
        Some(Self::new(&font, LocationRef::default()))
    }

    fn new(font: &FontRef<'a>, location: LocationRef<'a>) -> Self {
        let units_per_em = f32::from(font.metrics(Size::unscaled(), location).units_per_em);
        Self {
            charmap: font.charmap(),
            glyphs: font.glyph_metrics(Size::unscaled(), location),
            units_per_em: if units_per_em > 0.0 {
                units_per_em
            } else {
                1000.0
            },
            ascii: None,
        }
    }

    /// Look the ASCII characters up once, for a face that measures many runs.
    pub fn with_ascii_table(mut self) -> Self {
        let table = std::array::from_fn(|code| {
            let ch = char::from(code as u8);
            self.has_glyph(ch).then(|| self.advance(ch))
        });
        self.ascii = Some(Arc::new(table));
        self
    }

    fn ascii_advance(&self, ch: char) -> Option<Option<f32>> {
        self.ascii.as_ref()?.get(ch as usize).copied()
    }

    /// Advance width of `ch` in font units.
    fn advance(&self, ch: char) -> f32 {
        if let Some(Some(advance)) = self.ascii_advance(ch) {
            return advance;
        }
        let glyph = self.charmap.map(ch).unwrap_or_default();
        self.glyphs.advance_width(glyph).unwrap_or(0.0)
    }

    /// Advance width of `ch` in points at `font_size`.
    pub fn char_width(&self, ch: char, font_size: f32) -> f32 {
        if !font_size.is_finite() || font_size <= 0.0 {
            return 0.0;
        }
        self.advance(ch) * font_size / self.units_per_em
    }

    /// Whether the face has a glyph for `ch`.
    pub fn has_glyph(&self, ch: char) -> bool {
        if let Some(advance) = self.ascii_advance(ch) {
            return advance.is_some();
        }
        self.charmap
            .map(ch)
            .is_some_and(|glyph| glyph.to_u32() != 0)
    }

    /// Sum of the advance widths of `text` in points at `font_size`.
    pub fn measure_width(&self, text: &str, font_size: f32) -> f32 {
        if !font_size.is_finite() || font_size <= 0.0 {
            return 0.0;
        }
        let units: f32 = text.chars().map(|ch| self.advance(ch)).sum();
        units * font_size / self.units_per_em
    }
}

impl std::fmt::Debug for FaceMetrics<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FaceMetrics")
            .field("units_per_em", &self.units_per_em)
            .finish_non_exhaustive()
    }
}

impl std::fmt::Debug for FontCatalog {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FontCatalog")
            .field("names", &self.names)
            .finish_non_exhaustive()
    }
}

/// Font families installed on this machine plus the bundled ones.
pub struct FontCatalog {
    /// Keyed by lowercase name.
    families: BTreeMap<String, Family>,
    names: Vec<String>,
    files: Mutex<HashMap<PathBuf, Option<FontBytes>>>,
}

impl FontCatalog {
    /// Catalog containing only the bundled Liberation families.
    pub fn bundled() -> Self {
        Self::scan(&[])
    }

    /// Index every TrueType and OpenType font below `dirs`.
    ///
    /// Unreadable folders and damaged files are skipped. When two files
    /// provide the same style of a family, the earlier directory wins.
    pub fn scan(dirs: &[PathBuf]) -> Self {
        let mut families = BTreeMap::new();
        add_bundled_faces(&mut families);
        for path in font_files(dirs) {
            for found in read_faces(&path).unwrap_or_default() {
                // Bundled faces keep worksheets identical across machines.
                let bundled = [DEFAULT_TEXT_FAMILY, BUNDLED_SERIF_FAMILY]
                    .iter()
                    .any(|name| name.eq_ignore_ascii_case(&found.family));
                if bundled {
                    continue;
                }
                if let Some(legacy) = &found.legacy_family {
                    add_face(&mut families, legacy, false, found.face.clone());
                }
                add_face(&mut families, &found.family, true, found.face);
            }
        }
        let mut names: Vec<String> = families
            .values()
            .filter(|family| family.listed)
            .map(|family| family.name.clone())
            .collect();
        names.sort_by_cached_key(|name| name.to_lowercase());
        Self {
            families,
            names,
            files: Mutex::default(),
        }
    }

    /// Names of the available families in alphabetical order.
    pub fn family_names(&self) -> &[String] {
        &self.names
    }

    /// Available families whose name contains every word of `query`,
    /// ignoring case.
    pub fn matching_families(&self, query: &str) -> Vec<&str> {
        let query = query.to_lowercase();
        let words: Vec<&str> = query.split_whitespace().collect();
        self.names
            .iter()
            .filter(|name| {
                let name = name.to_lowercase();
                words.iter().all(|word| name.contains(word))
            })
            .map(String::as_str)
            .collect()
    }

    /// Whether a document's `family` is available without substitution.
    pub fn is_installed(&self, family: &str) -> bool {
        requested_names(family).any(|name| self.family(name).is_some())
    }

    fn family(&self, name: &str) -> Option<&Family> {
        self.families.get(&name.to_lowercase())
    }

    /// Load the face that renders `family` in the requested style.
    ///
    /// Falls back to a similar installed family, then to a bundled one, when
    /// the family is missing or its file cannot be read.
    pub fn resolve(&self, family: Option<&str>, bold: bool, italic: bool) -> ResolvedFont {
        let requested = family.unwrap_or(DEFAULT_TEXT_FAMILY);
        requested_names(requested)
            .chain(
                requested_names(requested)
                    .flat_map(|name| substitutes(name).map(|name: &str| name)),
            )
            .chain([DEFAULT_TEXT_FAMILY])
            .filter_map(|name| self.family(name))
            .find_map(|family| self.load(family, bold, italic))
            .expect("the bundled default family always loads")
    }

    fn load(&self, family: &Family, bold: bool, italic: bool) -> Option<ResolvedFont> {
        let mut candidates: Vec<&Face> = family.faces.iter().collect();
        candidates.sort_by(|a, b| {
            a.mismatch(bold, italic)
                .total_cmp(&b.mismatch(bold, italic))
        });
        candidates.into_iter().find_map(|face| {
            let (data, index, file) = match &face.source {
                FaceSource::Bundled(bytes) => {
                    let data: FontBytes = Arc::new(*bytes);
                    (data, 0, format!("bundled:{:p}", bytes.as_ptr()))
                }
                FaceSource::File { path, index } => {
                    (self.file(path)?, *index, path.display().to_string())
                }
            };
            let weight = face.weight_for(target_weight(bold));
            let weight_axis = face.variable_weight.then_some(weight);
            let location = {
                let font = FontRef::from_index((*data).as_ref(), index).ok()?;
                font.axes()
                    .location(weight_axis.map(|value| ("wght", value)))
            };
            Some(ResolvedFont {
                family: family.name.clone(),
                data,
                index,
                weight_axis,
                synthetic_bold: bold && weight < MIN_BOLD_WEIGHT,
                synthetic_italic: italic && !face.italic,
                key: format!("{file}#{index}@{}", weight_axis.unwrap_or(0.0)),
                bundled: match face.source {
                    FaceSource::Bundled(bytes) => Some(bytes),
                    FaceSource::File { .. } => None,
                },
                location,
            })
        })
    }

    fn file(&self, path: &Path) -> Option<FontBytes> {
        self.files
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .entry(path.to_path_buf())
            .or_insert_with(|| {
                let bytes = std::fs::read(path).ok()?;
                Some(Arc::new(bytes))
            })
            .clone()
    }
}

/// Catalog of this machine's fonts, scanned once on first use.
pub fn system_fonts() -> &'static FontCatalog {
    static CATALOG: OnceLock<FontCatalog> = OnceLock::new();
    CATALOG.get_or_init(|| FontCatalog::scan(&system_font_dirs()))
}

/// Start scanning on a background thread so the first use does not wait.
pub fn preload_system_fonts() {
    // Without the thread the first caller scans instead.
    let _ = std::thread::Builder::new()
        .name("font-scan".to_string())
        .spawn(system_fonts);
}

/// Font folders of the current operating system, user folders first.
pub fn system_font_dirs() -> Vec<PathBuf> {
    let home = directories::BaseDirs::new().map(|dirs| dirs.home_dir().to_path_buf());
    let env_dir = |name: &str| {
        std::env::var_os(name)
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
    };
    let mut dirs = Vec::new();
    if cfg!(target_os = "windows") {
        dirs.extend(env_dir("LOCALAPPDATA").map(|dir| dir.join(r"Microsoft\Windows\Fonts")));
        dirs.push(
            env_dir("WINDIR")
                .unwrap_or_else(|| PathBuf::from(r"C:\Windows"))
                .join("Fonts"),
        );
    } else if cfg!(target_os = "macos") {
        dirs.extend(home.map(|home| home.join("Library/Fonts")));
        dirs.push(PathBuf::from("/Library/Fonts"));
        dirs.push(PathBuf::from("/System/Library/Fonts"));
    } else {
        dirs.extend(
            env_dir("XDG_DATA_HOME")
                .or_else(|| home.as_ref().map(|home| home.join(".local/share")))
                .map(|dir| dir.join("fonts")),
        );
        dirs.extend(home.map(|home| home.join(".fonts")));
        if let Some(shared) = std::env::var_os("XDG_DATA_DIRS") {
            dirs.extend(
                std::env::split_paths(&shared)
                    .filter(|dir| dir.is_absolute())
                    .map(|dir| dir.join("fonts")),
            );
        }
        dirs.push(PathBuf::from("/usr/local/share/fonts"));
        dirs.push(PathBuf::from("/usr/share/fonts"));
    }
    dirs
}

fn bundled_default_text_metrics() -> &'static FaceMetrics<'static> {
    static METRICS: OnceLock<FaceMetrics<'static>> = OnceLock::new();
    METRICS.get_or_init(|| {
        FaceMetrics::parse(FONT_REGULAR_BYTES)
            .expect("bundled Liberation Sans font parses")
            .with_ascii_table()
    })
}

/// Advance width of default worksheet text (`Liberation Sans` regular) using
/// the same bundled face the canvas and PDF export load.
pub fn measure_default_text_width(text: &str, font_size: f32) -> f32 {
    if text.is_empty() || !font_size.is_finite() || font_size <= 0.0 {
        return 0.0;
    }
    bundled_default_text_metrics().measure_width(text, font_size)
}

/// Real font-metric measurer for plain text region bounds and wrapping.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemTextMeasurer;

impl crate::text_layout::TextMeasurer for SystemTextMeasurer {
    fn measure_width(&self, text: &str, font_size: f32) -> f32 {
        measure_default_text_width(text, font_size)
    }
}

/// Rich text measurer for region bounds and canvas layout computed without a
/// painter. Uses the resolved face's real advance widths for every run,
/// including the default sans face, so bounds match the painted wrap.
#[derive(Debug, Clone, Copy, Default)]
pub struct CatalogTextMeasurer;

impl RichTextMeasurer for CatalogTextMeasurer {
    fn measure_text(&self, text: &str, font: &RunFont<'_>) -> f32 {
        if text.is_empty() || !font.size_pt.is_finite() || font.size_pt <= 0.0 {
            return 0.0;
        }
        if font.family.is_none() && !font.bold && !font.italic {
            return measure_default_text_width(text, font.size_pt);
        }
        let resolved = system_fonts().resolve(font.family, font.bold, font.italic);
        resolved.metrics().map_or_else(
            || DeterministicRichTextMeasurer.measure_text(text, font),
            |metrics| metrics.measure_width(text, font.size_pt),
        )
    }

    fn measure_embedded_math(
        &self,
        statement: &mathcrab_core::Statement,
        result_text: Option<&str>,
        base_font_size: f32,
    ) -> crate::rich_text_editor::EmbeddedMathMetrics {
        let style = mathcrab_render::LayoutStyle::new(base_font_size);
        let unit_pred = |name: &str| mathcrab_core::lookup_unit_info(name).is_some();
        let layout = mathcrab_render::layout_statement_with_options(
            statement,
            &style,
            &crate::export::MathFontShaper,
            mathcrab_render::LayoutOptions::with_unit_predicate(&unit_pred),
        );
        let result = result_text.filter(|text| !text.is_empty()).map(|text| {
            crate::formatting::embedded_result_layout(text, &style, &crate::export::MathFontShaper)
        });
        crate::rich_text_editor::EmbeddedMathMetrics::around(
            &layout,
            result.as_ref(),
            base_font_size,
        )
    }
}

/// Family names in a document's font attribute. XAML allows a comma-separated
/// fallback list and prefixes embedded fonts with a location and `#`.
fn requested_names(family: &str) -> impl Iterator<Item = &str> {
    family
        .split(',')
        .map(|name| name.rsplit('#').next().unwrap_or(name).trim())
        .filter(|name| !name.is_empty())
}

fn substitutes(family: &str) -> impl Iterator<Item = &'static str> + use<> {
    let name = family.to_lowercase();
    let known = SUBSTITUTES
        .iter()
        .find(|(missing, _)| *missing == name)
        .map_or(&[][..], |(_, fonts)| fonts);
    let similar: &[&str] = if ["mono", "courier", "code", "typewriter"]
        .iter()
        .any(|word| name.contains(word))
    {
        MONOSPACE_FALLBACKS
    } else if !name.contains("sans")
        && [
            "serif", "roman", "garamond", "palatino", "bookman", "antiqua",
        ]
        .iter()
        .any(|word| name.contains(word))
    {
        &[BUNDLED_SERIF_FAMILY]
    } else {
        &[]
    };
    known.iter().chain(similar).copied()
}

fn add_face(families: &mut BTreeMap<String, Family>, name: &str, listed: bool, face: Face) {
    let family = families
        .entry(name.to_lowercase())
        .or_insert_with(|| Family {
            name: name.to_string(),
            listed,
            faces: Vec::new(),
        });
    family.listed |= listed;
    let duplicate = family.faces.iter().any(|known| {
        known.weights == face.weights
            && known.italic == face.italic
            && known.stretch == face.stretch
    });
    if !duplicate {
        family.faces.push(face);
    }
}

fn add_bundled_faces(families: &mut BTreeMap<String, Family>) {
    for (name, bytes, bold, italic) in [
        (DEFAULT_TEXT_FAMILY, FONT_REGULAR_BYTES, false, false),
        (DEFAULT_TEXT_FAMILY, FONT_ITALIC_BYTES, false, true),
        (DEFAULT_TEXT_FAMILY, FONT_BOLD_BYTES, true, false),
        (BUNDLED_SERIF_FAMILY, MATH_FONT_REGULAR_BYTES, false, false),
        (BUNDLED_SERIF_FAMILY, MATH_FONT_ITALIC_BYTES, false, true),
        (BUNDLED_SERIF_FAMILY, MATH_FONT_BOLD_BYTES, true, false),
        (
            BUNDLED_SERIF_FAMILY,
            MATH_FONT_BOLD_ITALIC_BYTES,
            true,
            true,
        ),
    ] {
        let weight = target_weight(bold);
        let face = Face {
            source: FaceSource::Bundled(bytes),
            weights: (weight, weight),
            variable_weight: false,
            italic,
            stretch: 1.0,
        };
        add_face(families, name, true, face);
    }
}

/// Font files below `dirs`, in directory order and sorted within each folder.
fn font_files(dirs: &[PathBuf]) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let mut visited = HashSet::new();
    let mut budget = MAX_SCAN_ENTRIES;
    for dir in dirs {
        collect_font_files(dir, 0, &mut visited, &mut budget, &mut files);
    }
    files
}

fn collect_font_files(
    dir: &Path,
    depth: usize,
    visited: &mut HashSet<PathBuf>,
    budget: &mut usize,
    files: &mut Vec<PathBuf>,
) {
    // Canonical paths stop symlink cycles and overlapping font folders.
    let Ok(canonical) = dir.canonicalize() else {
        return;
    };
    if depth > MAX_SCAN_DEPTH || !visited.insert(canonical) {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries
        .take(*budget)
        .flatten()
        .map(|entry| entry.path())
        .collect();
    *budget -= paths.len();
    paths.sort();
    for path in paths {
        let is_font = path
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| {
                ["ttf", "otf", "ttc", "otc"]
                    .iter()
                    .any(|known| extension.eq_ignore_ascii_case(known))
            });
        // Checked for fonts too: opening a pipe named `x.ttf` would block.
        match std::fs::metadata(&path) {
            Ok(metadata) if metadata.is_dir() => {
                collect_font_files(&path, depth + 1, visited, budget, files);
            }
            Ok(metadata) if is_font && metadata.is_file() => files.push(path),
            _ => {}
        }
    }
}

struct FoundFace {
    family: String,
    legacy_family: Option<String>,
    face: Face,
}

fn read_faces(path: &Path) -> io::Result<Vec<FoundFace>> {
    let mut file = File::open(path)?;
    let mut header = [0u8; 12];
    file.read_exact(&mut header)?;
    let offsets = if header.starts_with(b"ttcf") {
        let count = be_u32(&header, 8).min(MAX_COLLECTION_FACES);
        let mut offsets = vec![0u8; count as usize * 4];
        file.read_exact(&mut offsets)?;
        (0..count as usize)
            .map(|index| be_u32(&offsets, index * 4))
            .collect()
    } else {
        vec![0]
    };
    Ok(offsets
        .into_iter()
        .zip(0..)
        .filter_map(|(offset, index)| {
            let tables = read_metadata_tables(&mut file, offset).ok()??;
            describe_face(&tables, path, index)
        })
        .collect())
}

/// Copy the tables that name and classify a face into a small standalone
/// font, so scanning never reads glyph data. `None` for bitmap-only fonts.
fn read_metadata_tables(file: &mut File, offset: u32) -> io::Result<Option<Vec<u8>>> {
    file.seek(SeekFrom::Start(u64::from(offset)))?;
    let mut header = [0u8; 12];
    file.read_exact(&mut header)?;
    let count = u16::from_be_bytes([header[4], header[5]]);
    if count > MAX_FONT_TABLES {
        return Ok(None);
    }
    let mut directory = vec![0u8; usize::from(count) * 16];
    file.read_exact(&mut directory)?;
    let records = || directory.as_chunks::<16>().0.iter();
    if !records().any(|record| matches!(&record[..4], b"glyf" | b"CFF " | b"CFF2")) {
        return Ok(None);
    }
    let wanted: Vec<&[u8; 16]> = records()
        .filter(|record| {
            matches!(
                &record[..4],
                b"OS/2" | b"fvar" | b"head" | b"name" | b"post"
            )
        })
        .filter(|record| be_u32(*record, 12) <= MAX_METADATA_TABLE_BYTES)
        .collect();

    let mut font = header.to_vec();
    font[4..6].copy_from_slice(&(wanted.len() as u16).to_be_bytes());
    let mut data = Vec::new();
    let data_start = font.len() + wanted.len() * 16;
    for record in wanted {
        let length = be_u32(record, 12);
        file.seek(SeekFrom::Start(u64::from(be_u32(record, 8))))?;
        let start = data.len();
        data.resize(start + length as usize, 0);
        file.read_exact(&mut data[start..])?;
        font.extend_from_slice(&record[..8]);
        font.extend_from_slice(&((data_start + start) as u32).to_be_bytes());
        font.extend_from_slice(&length.to_be_bytes());
    }
    font.extend(data);
    Ok(Some(font))
}

fn describe_face(tables: &[u8], path: &Path, index: u32) -> Option<FoundFace> {
    let font = FontRef::from_index(tables, 0).ok()?;
    let name = |id| {
        let name: String = font
            .localized_strings(id)
            .english_or_first()?
            .chars()
            .collect();
        let name = name.trim();
        // macOS hides system faces behind a leading dot.
        let usable = !name.is_empty()
            && !name.starts_with('.')
            && name.len() <= mathcrab_document::MAX_FONT_FAMILY_BYTES
            && !name.chars().any(char::is_control);
        usable.then(|| name.to_string())
    };
    let legacy = name(StringId::FAMILY_NAME);
    let family = name(StringId::TYPOGRAPHIC_FAMILY_NAME).or_else(|| legacy.clone())?;
    let attributes = font.attributes();
    let axis = font.axes().get_by_tag(Tag::new(b"wght"));
    let weight = attributes.weight.value();
    // Some italics (Red Hat Display) set only the angle, not the style flag.
    let slanted = font
        .post()
        .is_ok_and(|post| post.italic_angle().to_f64() != 0.0);
    Some(FoundFace {
        legacy_family: legacy.filter(|legacy| *legacy != family),
        family,
        face: Face {
            source: FaceSource::File {
                path: path.to_path_buf(),
                index,
            },
            weights: axis.as_ref().map_or((weight, weight), |axis| {
                (axis.min_value(), axis.max_value())
            }),
            variable_weight: axis.is_some(),
            italic: slanted || attributes.style != skrifa::attribute::Style::Normal,
            stretch: attributes.stretch.ratio(),
        },
    })
}

/// Big-endian `u32` at `offset`, which the caller has bounds-checked.
fn be_u32(bytes: &[u8], offset: usize) -> u32 {
    let mut value = [0u8; 4];
    value.copy_from_slice(&bytes[offset..offset + 4]);
    u32::from_be_bytes(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEST_FAMILY: &str = "Testerface Serif";

    /// Scratch font folder, removed on drop.
    struct FontDir(PathBuf);

    impl FontDir {
        fn new(label: &str) -> Self {
            let dir =
                std::env::temp_dir().join(format!("mathcrab-fonts-{label}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn write(&self, name: &str, bytes: &[u8]) -> PathBuf {
            let path = self.0.join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, bytes).unwrap();
            path
        }

        fn scan(&self) -> FontCatalog {
            FontCatalog::scan(std::slice::from_ref(&self.0))
        }
    }

    impl Drop for FontDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// A real font renamed from "Liberation Serif", since the catalog reserves
    /// that name for the bundled faces.
    fn renamed(font: &[u8]) -> Vec<u8> {
        let utf16 =
            |text: &str| -> Vec<u8> { text.encode_utf16().flat_map(u16::to_be_bytes).collect() };
        let mut font = font.to_vec();
        for (from, to) in [
            (utf16("Liberation Serif"), utf16(TEST_FAMILY)),
            (
                b"Liberation Serif".to_vec(),
                TEST_FAMILY.as_bytes().to_vec(),
            ),
        ] {
            let mut at = 0;
            while let Some(found) = font[at..].windows(from.len()).position(|w| w == from) {
                at += found;
                font[at..at + to.len()].copy_from_slice(&to);
                at += to.len();
            }
        }
        font
    }

    /// Join fonts into a TrueType collection by shifting their table offsets.
    fn collection(fonts: &[&[u8]]) -> Vec<u8> {
        let mut out = b"ttcf\0\x01\0\0".to_vec();
        out.extend((fonts.len() as u32).to_be_bytes());
        let mut start = out.len() + fonts.len() * 4;
        for font in fonts {
            out.extend((start as u32).to_be_bytes());
            start += font.len();
        }
        for font in fonts {
            let base = out.len() as u32;
            let mut font = font.to_vec();
            let tables = usize::from(u16::from_be_bytes([font[4], font[5]]));
            for table in 0..tables {
                let at = 12 + table * 16 + 8;
                let offset = be_u32(&font, at) + base;
                font[at..at + 4].copy_from_slice(&offset.to_be_bytes());
            }
            out.extend(font);
        }
        out
    }

    fn path_of(font: &ResolvedFont) -> &str {
        font.key.split('#').next().unwrap()
    }

    #[test]
    fn scan_finds_families_in_nested_folders_and_matches_styles() {
        let dir = FontDir::new("styles");
        let regular = dir.write("a/regular.ttf", &renamed(MATH_FONT_REGULAR_BYTES));
        let bold = dir.write("a/b/bold.TTF", &renamed(MATH_FONT_BOLD_BYTES));
        let italic = dir.write("italic.ttf", &renamed(MATH_FONT_ITALIC_BYTES));
        let both = dir.write("both.ttf", &renamed(MATH_FONT_BOLD_ITALIC_BYTES));
        dir.write("copy/regular-again.ttf", &renamed(MATH_FONT_REGULAR_BYTES));

        let catalog = dir.scan();
        assert_eq!(
            catalog.family_names(),
            ["Liberation Sans", "Liberation Serif", TEST_FAMILY]
        );
        for (is_bold, is_italic, path) in [
            (false, false, &regular),
            (true, false, &bold),
            (false, true, &italic),
            (true, true, &both),
        ] {
            let font = catalog.resolve(Some("testerface serif"), is_bold, is_italic);
            assert_eq!(font.family, TEST_FAMILY);
            assert_eq!(Path::new(path_of(&font)), path);
            assert!(!font.synthetic_bold && !font.synthetic_italic);
        }
    }

    #[test]
    fn italics_are_recognized_by_angle_without_the_style_flag() {
        let mut italic = renamed(MATH_FONT_ITALIC_BYTES);
        let table = |tag: &[u8]| {
            let record = italic[12..].chunks(16).find(|r| r.starts_with(tag));
            be_u32(record.unwrap(), 8) as usize
        };
        let (os2, head) = (table(b"OS/2"), table(b"head"));
        italic[os2 + 62..os2 + 64].copy_from_slice(&0x40_u16.to_be_bytes());
        italic[head + 44..head + 46].fill(0);

        let dir = FontDir::new("angle");
        // Sorts first, so it would win a tie against the upright face.
        dir.write("a.ttf", &italic);
        let upright = dir.write("b.ttf", &renamed(MATH_FONT_REGULAR_BYTES));
        let font = dir.scan().resolve(Some(TEST_FAMILY), false, false);
        assert_eq!(Path::new(path_of(&font)), upright);
    }

    #[test]
    fn missing_styles_are_synthesized_from_the_same_family() {
        let dir = FontDir::new("synthetic");
        dir.write("regular.ttf", &renamed(MATH_FONT_REGULAR_BYTES));
        let font = dir.scan().resolve(Some(TEST_FAMILY), true, true);
        assert_eq!(font.family, TEST_FAMILY);
        assert!(font.synthetic_bold && font.synthetic_italic);
    }

    #[test]
    fn collections_expose_every_face() {
        let dir = FontDir::new("collection");
        dir.write(
            "both.ttc",
            &collection(&[
                &renamed(MATH_FONT_REGULAR_BYTES),
                &renamed(MATH_FONT_BOLD_BYTES),
            ]),
        );
        let catalog = dir.scan();
        let regular = catalog.resolve(Some(TEST_FAMILY), false, false);
        let bold = catalog.resolve(Some(TEST_FAMILY), true, false);
        assert_eq!((regular.index, bold.index), (0, 1));
        let width = |font: &ResolvedFont| font.metrics().unwrap().measure_width("about", 10.0);
        assert!(width(&bold) > width(&regular));
    }

    #[test]
    fn damaged_files_are_skipped() {
        let dir = FontDir::new("damaged");
        dir.write("empty.ttf", b"");
        dir.write("text.otf", b"this is not a font file at all");
        dir.write("cut.ttf", &renamed(MATH_FONT_REGULAR_BYTES)[..400]);
        dir.write("collection.ttc", b"ttcf\0\x01\0\0\xff\xff\xff\xff");
        assert_eq!(dir.scan().family_names().len(), 2);
    }

    #[test]
    fn a_font_deleted_after_the_scan_falls_back() {
        let dir = FontDir::new("deleted");
        let path = dir.write("regular.ttf", &renamed(MATH_FONT_REGULAR_BYTES));
        let catalog = dir.scan();
        std::fs::remove_file(path).unwrap();
        let font = catalog.resolve(Some(TEST_FAMILY), false, false);
        assert_eq!(font.family, BUNDLED_SERIF_FAMILY);
    }

    #[cfg(unix)]
    #[test]
    fn symlink_cycles_end() {
        let dir = FontDir::new("cycle");
        dir.write("regular.ttf", &renamed(MATH_FONT_REGULAR_BYTES));
        std::os::unix::fs::symlink(&dir.0, dir.0.join("again")).unwrap();
        assert_eq!(font_files(std::slice::from_ref(&dir.0)).len(), 1);
    }

    #[test]
    fn no_font_is_listed_unless_it_is_installed_or_bundled() {
        let catalog = FontCatalog::bundled();
        assert_eq!(
            catalog.family_names(),
            ["Liberation Sans", "Liberation Serif"]
        );
        for name in ["Arial", "Calibri", "Tahoma", "Times New Roman"] {
            assert!(!catalog.is_installed(name));
        }
    }

    #[test]
    fn missing_families_use_a_similar_font() {
        let catalog = FontCatalog::bundled();
        let shown = |name| catalog.resolve(Some(name), false, false).family;
        assert_eq!(shown("Calibri"), "Liberation Sans");
        assert_eq!(shown("Times New Roman"), "Liberation Serif");
        assert_eq!(shown("Adobe Garamond Pro"), "Liberation Serif");
        assert_eq!(shown("Missing, Liberation Serif"), "Liberation Serif");
        assert_eq!(shown("./Fonts/#Liberation Serif"), "Liberation Serif");
        assert_eq!(shown(""), "Liberation Sans");
    }

    #[test]
    fn search_matches_every_word_in_any_case() {
        let catalog = FontCatalog::bundled();
        assert_eq!(catalog.matching_families("SERIF lib"), ["Liberation Serif"]);
        assert_eq!(catalog.matching_families(" ").len(), 2);
        assert!(catalog.matching_families("calibri").is_empty());
    }
}
