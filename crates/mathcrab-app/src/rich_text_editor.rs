//! Toolkit-free rich text editing, inline embedded math, hyperlinks and
//! proportional layout.
//!
//! The module operates directly on the persisted
//! [`mathcrab_document::RichTextDocument`] model (WP-38) while adding the
//! interactive state needed by the worksheet text editor: a multi-paragraph
//! caret/selection, run splitting and merging, character/paragraph formatting,
//! hyperlink dialogs, inline embedded math editing with live parsing, bounded
//! undo/redo and exact proportional glyph layout.
//!
//! No `egui`/`eframe` types appear here. The GUI adapter implements
//! [`RichTextMeasurer`] on top of real font shaping metrics while tests and
//! headless bounds use [`DeterministicRichTextMeasurer`].

use std::collections::BTreeMap;

use mathcrab_core::Statement;
use mathcrab_document::{
    InlineNode, ListKind, MAX_FONT_SIZE_PT, MAX_INDENT_LEVEL, NamedTextStyle, Paragraph,
    ParagraphStyle, RichTextDocument, TextAlignment, TextDefaults, TextRun, TextRunStyle,
    TextScript, TextStyle, TextStyles,
};
use mathcrab_render::{LayoutBox, LayoutStyle, layout_statement};

use crate::editor::{
    grapheme_boundaries, next_grapheme_boundary, prev_grapheme_boundary, snap_grapheme_boundary,
};
use crate::render_bridge::{Point, Rect};
use crate::struct_editor::{
    MathEditAction, MathEditNode, MathEditOutcome, MathEditStmt, StructEditor,
};

/// Virtual replacement character used for embedded math markers in flattened
/// paragraph text. Real persisted text never contains markers; positions are
/// explicitly tracked per inline node so collisions cannot occur.
pub const EMBEDDED_MATH_MARKER: char = '\u{FFFC}';

/// Byte width of [`EMBEDDED_MATH_MARKER`] in UTF-8.
pub const EMBEDDED_MATH_MARKER_LEN: usize = 3;

/// Scale applied to sub/superscript runs (Mathcad's `ScriptFontSizeRatio`).
pub const SCRIPT_FONT_SCALE: f32 = 0.66;

/// Upward baseline shift of a superscript as a fraction of the original font
/// size.
pub const SUPERSCRIPT_SHIFT: f32 = 0.35;

/// Downward baseline shift of a subscript as a fraction of the original font
/// size.
pub const SUBSCRIPT_SHIFT: f32 = 0.22;

/// Horizontal padding on each side of an inline embedded math box.
pub const EMBEDDED_MATH_PAD_X: f32 = 2.0;

/// Vertical padding above and below an inline embedded math box.
pub const EMBEDDED_MATH_PAD_Y: f32 = 2.0;

/// Gap between an embedded math expression and its live `= result` text.
pub const EMBEDDED_MATH_RESULT_GAP: f32 = 5.0;

/// Horizontal indentation per paragraph indent level.
pub const INDENT_STEP_PT: f32 = 18.0;

/// Extra indentation reserved for list markers.
pub const LIST_INDENT_PT: f32 = 18.0;

/// Default body font size in points for rich text.
pub const DEFAULT_RICH_TEXT_FONT_SIZE: f32 = 12.0;

/// Maximum retained undo snapshots in a [`RichTextEditor`].
pub const MAX_RICH_TEXT_UNDO: usize = 256;

/// Maximum size in bytes of one rich text run accepted by the editor.
pub const MAX_RICH_TEXT_RUN_BYTES: usize = 1_048_576;

/// Maximum size in bytes of one hyperlink URL.
pub const MAX_HYPERLINK_URL_BYTES: usize = 8_192;

/// Supported hyperlink URL schemes (mirrors `.mcrab` validation).
const SUPPORTED_HYPERLINK_SCHEMES: &[&str] = &[
    "about", "blob", "callto", "ed2k", "file", "ftp", "git", "http", "https", "mailto", "ms-help",
    "news", "nntp", "res", "sftp", "sip", "sips", "skype", "snmp", "spotify", "ssh", "svn", "tag",
    "tel", "telnet", "tftp", "urn",
];

/// Character formatting command grouped for toolbar/ribbon dispatch.
#[derive(Debug, Clone, PartialEq)]
pub enum TextFormatAction {
    /// Toggle bold over the selection (or typing style at a collapsed caret).
    ToggleBold,
    /// Toggle italic.
    ToggleItalic,
    /// Toggle underline.
    ToggleUnderline,
    /// Toggle strikethrough.
    ToggleStrikethrough,
    /// Toggle subscript.
    ToggleSubscript,
    /// Toggle superscript.
    ToggleSuperscript,
    /// Set the font family name (`None` clears to the default family).
    SetFontFamily(Option<String>),
    /// Set the font size in points (`None` clears to the default size).
    SetFontSize(Option<f32>),
    /// Set the foreground color in `#rgb`, `#rrggbb`, or `#aarrggbb` form.
    SetColor(Option<String>),
    /// Set the highlight color (`None` clears the highlight).
    SetHighlight(Option<String>),
    /// Set the color behind the whole text block (`None` is transparent).
    SetBackground(Option<String>),
    /// Set paragraph alignment.
    SetAlignment(TextAlignment),
    /// Toggle a bullet or numbered list on selected paragraphs.
    ToggleList(ListKind),
    /// Increase paragraph indentation.
    IncreaseIndent,
    /// Decrease paragraph indentation.
    DecreaseIndent,
    /// Give paragraphs a named style, which the styles of the worksheet
    /// describe.
    SetNamedStyle(NamedTextStyle, TextStyles),
    /// Clear character and paragraph formatting.
    ClearFormatting,
}

impl TextFormatAction {
    /// Human-readable action label used for undo transaction names.
    pub fn label(&self) -> &'static str {
        match self {
            Self::ToggleBold => "toggle bold",
            Self::ToggleItalic => "toggle italic",
            Self::ToggleUnderline => "toggle underline",
            Self::ToggleStrikethrough => "toggle strikethrough",
            Self::ToggleSubscript => "toggle subscript",
            Self::ToggleSuperscript => "toggle superscript",
            Self::SetFontFamily(_) => "set font family",
            Self::SetFontSize(_) => "set font size",
            Self::SetColor(_) => "set font color",
            Self::SetHighlight(_) => "set highlight color",
            Self::SetBackground(_) => "set background color",
            Self::SetAlignment(_) => "set alignment",
            Self::ToggleList(_) => "toggle list",
            Self::IncreaseIndent => "increase indent",
            Self::DecreaseIndent => "decrease indent",
            Self::SetNamedStyle(..) => "apply text style",
            Self::ClearFormatting => "clear formatting",
        }
    }
}

/// Resolved character format read from the caret/selection for Ribbon state.
#[derive(Debug, Clone, PartialEq)]
pub struct CurrentTextFormat {
    /// Font family at the caret/selection.
    pub font_family: Option<String>,
    /// Font size at the caret/selection in points.
    pub font_size: Option<f32>,
    /// Bold state.
    pub bold: bool,
    /// Italic state.
    pub italic: bool,
    /// Underline state.
    pub underline: bool,
    /// Strikethrough state.
    pub strikethrough: bool,
    /// Script state.
    pub script: TextScript,
    /// Foreground color.
    pub color: Option<String>,
    /// Highlight color.
    pub highlight: Option<String>,
    /// Color behind the whole text block.
    pub background: Option<String>,
    /// Paragraph alignment at the caret/selection start.
    pub alignment: TextAlignment,
    /// List kind at the caret/selection start.
    pub list_kind: ListKind,
    /// Indent level at the caret/selection start.
    pub indent_level: u8,
    /// Named paragraph style at the caret/selection start.
    pub style_name: NamedTextStyle,
    /// Hyperlink URL containing the caret, if any.
    pub hyperlink: Option<String>,
}

impl CurrentTextFormat {
    /// The character formatting without anything about the paragraph.
    pub fn run_style(&self) -> TextRunStyle {
        TextRunStyle {
            font_family: self.font_family.clone(),
            font_size: self.font_size,
            bold: self.bold,
            italic: self.italic,
            underline: self.underline,
            strikethrough: self.strikethrough,
            script: self.script,
            color: self.color.clone(),
            highlight: self.highlight.clone(),
        }
    }
}

/// A caret/selection position in a rich text document.
///
/// `offset` is a UTF-8 byte offset into the paragraph's flattened text, where
/// each inline embedded math node contributes one [`EMBEDDED_MATH_MARKER`]
/// character. Offsets are always snapped to grapheme boundaries.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub struct RichTextPosition {
    /// Zero-based paragraph index.
    pub paragraph: usize,
    /// UTF-8 byte offset into the paragraph's flattened text.
    pub offset: usize,
}

impl RichTextPosition {
    /// Construct a document position.
    pub const fn new(paragraph: usize, offset: usize) -> Self {
        Self { paragraph, offset }
    }

    /// Position of the byte `offset` of `text` once its lines are paragraphs.
    pub fn at_plain_offset(text: &str, offset: usize) -> Self {
        let before = text.get(..offset).unwrap_or(text);
        Self {
            paragraph: before.matches('\n').count(),
            offset: before.len() - before.rfind('\n').map_or(0, |line_end| line_end + 1),
        }
    }
}

/// Anchor/focus selection in a rich text document.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RichTextSelection {
    /// Fixed end of the selection.
    pub anchor: RichTextPosition,
    /// Moving caret end of the selection.
    pub focus: RichTextPosition,
}

impl RichTextSelection {
    /// Collapsed caret selection at `position`.
    pub const fn caret(position: RichTextPosition) -> Self {
        Self {
            anchor: position,
            focus: position,
        }
    }

    /// Selection between `anchor` and `focus`.
    pub const fn range(anchor: RichTextPosition, focus: RichTextPosition) -> Self {
        Self { anchor, focus }
    }

    /// True when no text is selected.
    pub fn is_empty(&self) -> bool {
        self.anchor == self.focus
    }

    /// Earlier document position of a normalized selection.
    pub fn start(&self) -> RichTextPosition {
        self.anchor.min(self.focus)
    }

    /// Later document position of a normalized selection.
    pub fn end(&self) -> RichTextPosition {
        self.anchor.max(self.focus)
    }
}

/// State of the pure hyperlink dialog model (Ctrl+K / Ribbon Link).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HyperlinkDialog {
    /// Destination URL being edited.
    pub url: String,
    /// Display text shown for the link.
    pub text: String,
    /// Whether the display text field can be modified.
    pub can_edit_text: bool,
    /// Existing destination when editing an existing hyperlink.
    pub original_url: Option<String>,
    /// Current validation error, if any.
    pub error: Option<String>,
}

/// Link operation chosen by the hyperlink dialog.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HyperlinkOperation {
    /// No valid operation (empty address on a new link).
    None,
    /// Insert a new hyperlink.
    Insert,
    /// Edit an existing hyperlink.
    Edit,
    /// Remove an existing hyperlink.
    Delete,
}

impl HyperlinkDialog {
    /// Construct a dialog for inserting a new hyperlink.
    pub fn new_insert(context_text: &str) -> Self {
        Self {
            url: String::new(),
            text: context_text.to_string(),
            can_edit_text: true,
            original_url: None,
            error: None,
        }
    }

    /// Construct a dialog for editing an existing hyperlink.
    pub fn new_edit(url: &str, text: &str) -> Self {
        Self {
            url: url.to_string(),
            text: text.to_string(),
            can_edit_text: true,
            original_url: Some(url.to_string()),
            error: None,
        }
    }

    /// Determine the operation the dialog would perform.
    pub fn operation(&self) -> HyperlinkOperation {
        let trimmed = self.url.trim();
        if trimmed.is_empty() {
            if self.original_url.is_some() {
                HyperlinkOperation::Delete
            } else {
                HyperlinkOperation::None
            }
        } else if self.original_url.is_some() {
            HyperlinkOperation::Edit
        } else {
            HyperlinkOperation::Insert
        }
    }

    /// Validate the dialog state and update [`Self::error`].
    pub fn validate(&mut self) -> bool {
        if self.operation() == HyperlinkOperation::Delete {
            self.error = None;
            return true;
        }
        match validate_hyperlink_url(self.url.trim()) {
            Ok(()) => {
                self.text = self.text.trim().to_string();
                if self.can_edit_text && self.text.is_empty() {
                    self.text = self.url.trim().to_string();
                }
                self.error = None;
                true
            }
            Err(error) => {
                self.error = Some(error);
                false
            }
        }
    }
}

/// Validate a hyperlink URL with the same rules as `.mcrab` serialization.
pub fn validate_hyperlink_url(url: &str) -> Result<(), String> {
    if url.is_empty() {
        return Err("Enter a hyperlink address".to_string());
    }
    if url.len() > MAX_HYPERLINK_URL_BYTES {
        return Err("Hyperlink address is too long".to_string());
    }
    if url.chars().any(char::is_control) {
        return Err("Hyperlink address must not contain control characters".to_string());
    }
    if url.chars().any(|character| character.is_ascii_whitespace()) {
        return Err("Hyperlink address must not contain whitespace".to_string());
    }
    if url.starts_with('#') {
        return if url.len() > 1 {
            Ok(())
        } else {
            Err("Hyperlink anchor is missing a target".to_string())
        };
    }
    if url.starts_with(':') {
        return Err("Hyperlink address is missing a scheme".to_string());
    }
    if let Some(colon) = url.find(':') {
        let prefix = &url[..colon];
        let scheme_like = !prefix.is_empty()
            && prefix.as_bytes()[0].is_ascii_alphabetic()
            && prefix
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'-' | b'.'));
        if scheme_like {
            let rest = &url[colon + 1..];
            let is_windows_drive_path =
                prefix.len() == 1 && (rest.starts_with('/') || rest.starts_with('\\'));
            if !is_windows_drive_path {
                let lowered = prefix.to_ascii_lowercase();
                if !SUPPORTED_HYPERLINK_SCHEMES.contains(&lowered.as_str()) {
                    return Err(format!("Unsupported hyperlink scheme '{prefix}:'"));
                }
                if rest.is_empty() {
                    return Err("Hyperlink address is missing a destination".to_string());
                }
                if matches!(lowered.as_str(), "http" | "https" | "ftp") {
                    let Some(authority_and_path) = rest.strip_prefix("//") else {
                        return Err(format!("{lowered}: link must start with //"));
                    };
                    let authority = authority_and_path
                        .split(['/', '?', '#'])
                        .next()
                        .unwrap_or("");
                    if authority.is_empty() {
                        return Err("Hyperlink address is missing a host".to_string());
                    }
                }
                validate_percent_escapes(url)?;
                return Ok(());
            }
        }
    }
    validate_percent_escapes(url)?;
    Ok(())
}

fn validate_percent_escapes(url: &str) -> Result<(), String> {
    let bytes = url.as_bytes();
    let mut index = 0usize;
    while index < bytes.len() {
        if bytes[index] == b'%'
            && (index + 2 >= bytes.len()
                || !bytes[index + 1].is_ascii_hexdigit()
                || !bytes[index + 2].is_ascii_hexdigit())
        {
            return Err("Hyperlink address contains an invalid % escape".to_string());
        }
        index += 1;
    }
    Ok(())
}

/// Black or white, whichever is easier to read on top of `background`.
/// `None` for a transparent or invalid color.
pub fn readable_ink(background: &str) -> Option<[u8; 3]> {
    let [r, g, b, a] = parse_html_color(background)?;
    if a == 0 {
        return None;
    }
    let brightness = 0.299 * f32::from(r) + 0.587 * f32::from(g) + 0.114 * f32::from(b);
    Some(if brightness > 128.0 { [0; 3] } else { [255; 3] })
}

/// Parse an HTML color (`#rgb`, `#rrggbb`, `#aarrggbb`) into `(r, g, b, a)`.
pub fn parse_html_color(value: &str) -> Option<[u8; 4]> {
    let hex = value.strip_prefix('#')?;
    match hex.len() {
        3 => {
            let mut out = [0u8; 4];
            for (index, ch) in hex.chars().enumerate() {
                let nibble = ch.to_digit(16)? as u8;
                out[index] = nibble * 17;
            }
            out[3] = 255;
            Some(out)
        }
        6 => {
            let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
            let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
            let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
            Some([r, g, b, 255])
        }
        8 => {
            let a = u8::from_str_radix(&hex[0..2], 16).ok()?;
            let r = u8::from_str_radix(&hex[2..4], 16).ok()?;
            let g = u8::from_str_radix(&hex[4..6], 16).ok()?;
            let b = u8::from_str_radix(&hex[6..8], 16).ok()?;
            Some([r, g, b, a])
        }
        _ => None,
    }
}

/// Resolved font properties used for rich text measurement.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RunFont<'a> {
    /// Requested font family name, if set.
    pub family: Option<&'a str>,
    /// Effective font size in points (already scaled for scripts).
    pub size_pt: f32,
    /// Bold weight flag.
    pub bold: bool,
    /// Italic flag.
    pub italic: bool,
}

/// Measured geometry of one inline embedded math box.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct EmbeddedMathMetrics {
    /// Total box width including padding and optional result text.
    pub width: f32,
    /// Total box height.
    pub height: f32,
    /// Distance from the top of the box to its baseline.
    pub baseline: f32,
}

impl EmbeddedMathMetrics {
    /// Reserve the padded box around typeset `math` and its optional
    /// `= value` suffix, sharing one baseline.
    pub fn around(math: &LayoutBox, result: Option<&LayoutBox>, base_font_size: f32) -> Self {
        let mut ascent = math.baseline().0.max(base_font_size * 0.8);
        let mut descent = (math.height().0 - math.baseline().0).max(0.0);
        let mut width = EMBEDDED_MATH_PAD_X * 2.0 + math.width().0.max(0.0);
        if let Some(result) = result {
            width += EMBEDDED_MATH_RESULT_GAP + result.width().0.max(0.0);
            ascent = ascent.max(result.baseline().0);
            descent = descent.max(result.height().0 - result.baseline().0);
        }
        Self {
            width,
            height: (ascent + descent + EMBEDDED_MATH_PAD_Y * 2.0).max(base_font_size * 1.2),
            baseline: ascent + EMBEDDED_MATH_PAD_Y,
        }
    }
}

/// Font-metric measurement interface for rich text layout.
pub trait RichTextMeasurer {
    /// Measure the horizontal advance width of `text` using `font`.
    fn measure_text(&self, text: &str, font: &RunFont<'_>) -> f32;

    /// Measure one inline embedded math box, optionally including its live
    /// `= result` suffix.
    fn measure_embedded_math(
        &self,
        statement: &Statement,
        result_text: Option<&str>,
        base_font_size: f32,
    ) -> EmbeddedMathMetrics {
        let style = LayoutStyle::new(base_font_size);
        let layout = layout_statement(statement, &style);
        let math_width = layout.width().0.max(0.0);
        let math_height = layout.height().0.max(base_font_size * 0.8);
        let math_baseline = layout.baseline().0.max(base_font_size * 0.8);
        let result_width = result_text
            .filter(|text| !text.is_empty())
            .map_or(0.0, |text| {
                EMBEDDED_MATH_RESULT_GAP
                    + self.measure_text(
                        text,
                        &RunFont {
                            family: None,
                            size_pt: base_font_size,
                            bold: false,
                            italic: false,
                        },
                    )
            });
        EmbeddedMathMetrics {
            width: EMBEDDED_MATH_PAD_X * 2.0 + math_width + result_width,
            height: (math_height + EMBEDDED_MATH_PAD_Y * 2.0).max(base_font_size * 1.2),
            baseline: math_baseline + EMBEDDED_MATH_PAD_Y,
        }
    }
}

/// Deterministic fixed-advance measurer for headless bounds and tests.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DeterministicRichTextMeasurer;

impl RichTextMeasurer for DeterministicRichTextMeasurer {
    fn measure_text(&self, text: &str, font: &RunFont<'_>) -> f32 {
        let advance = if font.size_pt.is_finite() && font.size_pt > 0.0 {
            font.size_pt * crate::text_layout::TEXT_ADVANCE_EM
        } else {
            0.0
        };
        text.chars().count() as f32 * advance
    }
}

/// Live metrics override for the inline embedded math box currently being
/// edited with the 2-D structural editor.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ActiveEmbeddedMath {
    /// Stable id of the embedded math node being edited.
    pub id: u64,
    /// Measured 2-D layout box metrics (width, height and baseline).
    pub metrics: EmbeddedMathMetrics,
}

/// Rich text layout options controlling embedded math measurements.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RichTextLayoutOptions {
    /// Live `= result` strings keyed by embedded math id.
    pub embedded_results: BTreeMap<u64, String>,
    /// Active embedded math edit metrics when editing inline math in 2-D.
    pub active_embedded: Option<ActiveEmbeddedMath>,
    /// Leave out the caret stops that only editing, hit testing and selection
    /// need. Lines, positions and widths stay the same, but
    /// [`RichTextSegment::x_at`] finds no position inside most text.
    pub skip_caret_stops: bool,
}

/// A list marker placed before a paragraph's first visual line.
#[derive(Debug, Clone, PartialEq)]
pub struct ListMarker {
    /// Marker text (`•` or `N.`).
    pub text: String,
    /// Left x coordinate in content-local points.
    pub x: f32,
    /// Measured marker width.
    pub width: f32,
}

/// One measured caret stop within a text segment.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RichTextBoundary {
    /// Paragraph flat byte offset of this boundary.
    pub flat_offset: usize,
    /// Width from the segment start to this boundary without justification.
    pub rel_x: f32,
    /// Number of whitespace graphemes before this boundary.
    pub spaces_before: usize,
}

/// Content payload of one layout segment on a visual line.
#[derive(Debug, Clone, PartialEq)]
pub enum RichTextSegmentKind {
    /// Styled text chunk belonging to a run or hyperlink run.
    Text {
        /// Inline node index within the paragraph.
        inline: usize,
        /// Run index inside a hyperlink, or `None` for a top-level run.
        run: Option<usize>,
        /// Text chunk rendered on this line.
        text: String,
        /// Character style for this chunk.
        style: TextRunStyle,
        /// Hyperlink URL when this chunk is inside a hyperlink.
        url: Option<String>,
    },
    /// Atomic inline embedded math box.
    EmbeddedMath {
        /// Paragraph flat byte offset of the marker start.
        flat_start: usize,
        /// Inline node index within the paragraph.
        inline: usize,
        /// Stable embedded math id.
        id: u64,
        /// Current statement AST.
        statement: Statement,
        /// Live formatted evaluation result text (e.g. `= 20`).
        result_text: Option<String>,
        /// Measured box metrics.
        metrics: EmbeddedMathMetrics,
    },
}

/// One positioned segment on a visual line.
#[derive(Debug, Clone, PartialEq)]
pub struct RichTextSegment {
    /// Segment content and styling.
    pub kind: RichTextSegmentKind,
    /// Start byte offset in paragraph flat text.
    pub flat_start: usize,
    /// End byte offset in paragraph flat text.
    pub flat_end: usize,
    /// Left x coordinate in content-local points.
    pub x: f32,
    /// Measured width in points.
    pub width: f32,
    /// Effective font size in points (for text segments).
    pub font_size: f32,
    /// Baseline y coordinate in content-local points.
    pub baseline: f32,
    /// Extra spacing per whitespace glyph added by justification.
    pub extra_space: f32,
    /// Measured caret stops for text segments.
    boundaries: Vec<RichTextBoundary>,
}

impl RichTextSegment {
    /// Width occupied by this segment including justification spacing after
    /// its whitespace clusters.
    pub fn visual_width(&self) -> f32 {
        let spaces = self
            .boundaries
            .last()
            .map_or(0, |boundary| boundary.spaces_before);
        self.width + self.extra_space.max(0.0) * spaces as f32
    }

    /// X coordinate for a paragraph flat offset within or at the edge of this
    /// segment.
    pub fn x_at(&self, flat_offset: usize) -> Option<f32> {
        if flat_offset < self.flat_start || flat_offset > self.flat_end {
            return None;
        }
        match &self.kind {
            RichTextSegmentKind::Text { .. } => {
                if let Some(boundary) = self
                    .boundaries
                    .iter()
                    .find(|boundary| boundary.flat_offset == flat_offset)
                {
                    return Some(
                        self.x + boundary.rel_x + boundary.spaces_before as f32 * self.extra_space,
                    );
                }
                // Nearest boundary (positions are snapped before layout use).
                let mut best = self.boundaries.first()?;
                let mut best_dist = usize::MAX;
                for boundary in &self.boundaries {
                    let dist = boundary.flat_offset.abs_diff(flat_offset);
                    if dist <= best_dist {
                        best_dist = dist;
                        best = boundary;
                    }
                }
                Some(self.x + best.rel_x + best.spaces_before as f32 * self.extra_space)
            }
            RichTextSegmentKind::EmbeddedMath { .. } => {
                if flat_offset <= self.flat_start {
                    Some(self.x)
                } else {
                    Some(self.x + self.width)
                }
            }
        }
    }

    /// Hyperlink URL for text segments inside a hyperlink.
    pub fn url(&self) -> Option<&str> {
        match &self.kind {
            RichTextSegmentKind::Text { url, .. } => url.as_deref(),
            RichTextSegmentKind::EmbeddedMath { .. } => None,
        }
    }

    /// Horizontal chunks of this text segment with justification spacing
    /// applied after whitespace graphemes.
    ///
    /// Each entry is `(dx, text)` relative to the segment's left edge `x`.
    /// Non-text segments and segments without justification spacing yield a
    /// single chunk (or none for embedded math).
    pub fn justified_chunks(&self) -> Vec<(f32, &str)> {
        let RichTextSegmentKind::Text { text, .. } = &self.kind else {
            return Vec::new();
        };
        if text.is_empty() {
            return Vec::new();
        }
        if self.extra_space.abs() <= f32::EPSILON || self.boundaries.len() < 2 {
            return vec![(0.0, text.as_str())];
        }
        let mut chunks = Vec::new();
        let last = self.boundaries.len() - 1;
        let mut index = 0usize;
        while index < last {
            let start = self.boundaries[index];
            let spaces = start.spaces_before;
            let mut end_index = index + 1;
            while end_index < last && self.boundaries[end_index].spaces_before == spaces {
                end_index += 1;
            }
            let end = self.boundaries[end_index];
            let local_start = start.flat_offset.saturating_sub(self.flat_start);
            let local_end = end.flat_offset.saturating_sub(self.flat_start);
            if local_start < local_end
                && local_end <= text.len()
                && text.is_char_boundary(local_start)
                && text.is_char_boundary(local_end)
            {
                chunks.push((
                    start.rel_x + spaces as f32 * self.extra_space,
                    &text[local_start..local_end],
                ));
            }
            index = end_index;
        }
        if chunks.is_empty() {
            vec![(0.0, text.as_str())]
        } else {
            chunks
        }
    }
}

/// One visual line of a rich text paragraph.
#[derive(Debug, Clone, PartialEq)]
pub struct RichTextLine {
    /// Paragraph index this line belongs to.
    pub paragraph: usize,
    /// Top y coordinate in content-local points.
    pub top: f32,
    /// Line height in points.
    pub height: f32,
    /// Distance from line top to baseline in points.
    pub ascent: f32,
    /// Distance from baseline to line bottom in points.
    pub descent: f32,
    /// Baseline y coordinate in content-local points.
    pub baseline: f32,
    /// Left x coordinate where text content starts (after alignment).
    pub text_x: f32,
    /// Left x coordinate before alignment / indentation.
    pub paragraph_left: f32,
    /// Measured content width excluding list marker.
    pub width: f32,
    /// Available wrapping width for this line.
    pub available_width: f32,
    /// Flat byte start covered by this line.
    pub flat_start: usize,
    /// Flat byte end covered by this line.
    pub flat_end: usize,
    /// Optional list marker for the first line of a list item.
    pub marker: Option<ListMarker>,
    /// Positioned content segments in visual order.
    pub segments: Vec<RichTextSegment>,
}

impl RichTextLine {
    /// Left and right end of the part of a paragraph range that is on this
    /// line, `None` without one. The layout needs caret stops.
    pub fn span(&self, range: &std::ops::Range<usize>) -> Option<(f32, f32)> {
        let on_line = |segment: &&RichTextSegment| {
            segment.flat_start < range.end && range.start < segment.flat_end
        };
        let mut segments = self.segments.iter().filter(on_line);
        let first = segments.next()?;
        let last = segments.next_back().unwrap_or(first);
        let left = first.x_at(range.start.max(first.flat_start))?;
        let right = last.x_at(range.end.min(last.flat_end))?;
        (left < right).then_some((left, right))
    }
}

/// Caret geometry in content-local points.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RichTextCaret {
    /// Caret x coordinate.
    pub x: f32,
    /// Caret top y coordinate.
    pub top: f32,
    /// Caret height.
    pub height: f32,
    /// Baseline y coordinate.
    pub baseline: f32,
}

/// Full laid-out rich text document.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct RichTextLayout {
    /// Wrapped visual lines in paragraph order.
    pub lines: Vec<RichTextLine>,
    /// Total content width in points.
    pub width: f32,
    /// Total content height in points.
    pub height: f32,
    /// Base font size used for unstyled runs.
    pub base_font_size: f32,
}

/// Effective font size for a run style, applying the script scale.
pub fn effective_font_size(style: &TextRunStyle, base_font_size: f32) -> f32 {
    let base = style
        .font_size
        .filter(|size| size.is_finite() && *size > 0.0)
        .unwrap_or(base_font_size)
        .clamp(1.0, MAX_FONT_SIZE_PT);
    if style.script == TextScript::Normal {
        base
    } else {
        base * SCRIPT_FONT_SCALE
    }
}

/// Baseline shift in points (positive raises the run for superscripts).
pub fn script_baseline_shift(style: &TextRunStyle, base_font_size: f32) -> f32 {
    let original = style
        .font_size
        .filter(|size| size.is_finite() && *size > 0.0)
        .unwrap_or(base_font_size);
    match style.script {
        TextScript::Normal => 0.0,
        TextScript::Superscript => original * SUPERSCRIPT_SHIFT,
        TextScript::Subscript => -original * SUBSCRIPT_SHIFT,
    }
}

/// Return the plain text of an inline node (empty for embedded math).
pub fn inline_plain_text(inline: &InlineNode) -> String {
    match inline {
        InlineNode::Run { text, .. } => text.clone(),
        InlineNode::Hyperlink { runs, .. } => runs.iter().map(|run| run.text.as_str()).collect(),
        InlineNode::EmbeddedMath { .. } => String::new(),
    }
}

/// Flat byte length of an inline node in paragraph position space.
pub fn inline_flat_len(inline: &InlineNode) -> usize {
    match inline {
        InlineNode::Run { text, .. } => text.len(),
        InlineNode::Hyperlink { runs, .. } => runs.iter().map(|run| run.text.len()).sum(),
        InlineNode::EmbeddedMath { .. } => EMBEDDED_MATH_MARKER_LEN,
    }
}

/// Flattened plain text of a paragraph including embedded math markers.
///
/// Each embedded math node contributes one [`EMBEDDED_MATH_MARKER`] character
/// (three UTF-8 bytes) so caret offsets span both text and atomic math boxes.
pub fn paragraph_flat_text(paragraph: &Paragraph) -> String {
    let mut out = String::new();
    for inline in &paragraph.inlines {
        match inline {
            InlineNode::Run { text, .. } => out.push_str(text),
            InlineNode::Hyperlink { runs, .. } => {
                for run in runs {
                    out.push_str(&run.text);
                }
            }
            InlineNode::EmbeddedMath { .. } => out.push(EMBEDDED_MATH_MARKER),
        }
    }
    out
}

/// Total flat byte length of a paragraph.
pub fn paragraph_flat_len(paragraph: &Paragraph) -> usize {
    paragraph.inlines.iter().map(inline_flat_len).sum()
}

/// Snap an offset to a grapheme boundary in a paragraph's flattened text.
pub fn snap_paragraph_offset(paragraph: &Paragraph, offset: usize) -> usize {
    let flat = paragraph_flat_text(paragraph);
    snap_grapheme_boundary(&flat, offset.min(flat.len()))
}

/// Split a hyperlink's runs at a UTF-8 byte offset, returning left and right
/// runs (either side may be empty).
fn split_runs_at(runs: &[TextRun], offset: usize) -> (Vec<TextRun>, Vec<TextRun>) {
    let mut left = Vec::new();
    let mut right = Vec::new();
    let mut consumed = 0usize;
    for run in runs {
        let run_start = consumed;
        let run_end = consumed + run.text.len();
        if offset >= run_end {
            left.push(run.clone());
        } else if offset <= run_start {
            right.push(run.clone());
        } else {
            let local = offset - run_start;
            let local = snap_grapheme_boundary(&run.text, local);
            if local > 0 {
                left.push(TextRun::new(
                    run.text[..local].to_string(),
                    run.style.clone(),
                ));
            }
            if local < run.text.len() {
                right.push(TextRun::new(
                    run.text[local..].to_string(),
                    run.style.clone(),
                ));
            }
        }
        consumed = run_end;
    }
    (left, right)
}

/// Ensure an inline boundary exists at `offset` in `paragraph`.
fn ensure_paragraph_boundary(paragraph: &mut Paragraph, offset: usize) {
    if offset == 0 || offset >= paragraph_flat_len(paragraph) {
        return;
    }
    let mut running = 0usize;
    let mut index = 0usize;
    while index < paragraph.inlines.len() {
        let len = inline_flat_len(&paragraph.inlines[index]);
        let start = running;
        let end = running + len;
        if offset == start || offset == end {
            return;
        }
        if start < offset && offset < end {
            let local = offset - start;
            match &paragraph.inlines[index] {
                InlineNode::Run { text, style } => {
                    let split = snap_grapheme_boundary(text, local);
                    let left_text = text[..split].to_string();
                    let right_text = text[split..].to_string();
                    let style = style.clone();
                    let mut replacement = Vec::with_capacity(2);
                    if !left_text.is_empty() {
                        replacement.push(InlineNode::run(left_text, style.clone()));
                    }
                    if !right_text.is_empty() {
                        replacement.push(InlineNode::run(right_text, style));
                    }
                    paragraph.inlines.splice(index..=index, replacement);
                    return;
                }
                InlineNode::Hyperlink { url, runs } => {
                    let split = snap_grapheme_boundary(
                        &inline_plain_text(&paragraph.inlines[index]),
                        local,
                    );
                    let (left_runs, right_runs) = split_runs_at(runs, split);
                    let url = url.clone();
                    let mut replacement = Vec::with_capacity(2);
                    if !left_runs.is_empty() {
                        replacement.push(InlineNode::hyperlink(url.clone(), left_runs));
                    }
                    if !right_runs.is_empty() {
                        replacement.push(InlineNode::hyperlink(url, right_runs));
                    }
                    paragraph.inlines.splice(index..=index, replacement);
                    return;
                }
                InlineNode::EmbeddedMath { .. } => return,
            }
        }
        running = end;
        index += 1;
    }
}

/// Merge adjacent runs with identical styles and adjacent hyperlinks with the
/// same URL. Empty runs/hyperlinks are removed.
pub fn merge_adjacent_runs(paragraph: &mut Paragraph) {
    let mut merged: Vec<InlineNode> = Vec::with_capacity(paragraph.inlines.len());
    for inline in paragraph.inlines.drain(..) {
        match inline {
            InlineNode::Run { text, style } => {
                if text.is_empty() {
                    continue;
                }
                if let Some(InlineNode::Run {
                    text: previous_text,
                    style: previous_style,
                }) = merged.last_mut()
                    && *previous_style == style
                {
                    previous_text.push_str(&text);
                    continue;
                }
                merged.push(InlineNode::Run { text, style });
            }
            InlineNode::Hyperlink { url, runs } => {
                let runs = merge_runs(&runs);
                if runs.is_empty() {
                    continue;
                }
                if let Some(InlineNode::Hyperlink {
                    url: previous_url,
                    runs: previous_runs,
                }) = merged.last_mut()
                    && *previous_url == url
                {
                    previous_runs.extend(runs);
                    *previous_runs = merge_runs(previous_runs);
                    continue;
                }
                merged.push(InlineNode::Hyperlink { url, runs });
            }
            InlineNode::EmbeddedMath {
                id,
                statement,
                display_only,
            } => {
                merged.push(InlineNode::EmbeddedMath {
                    id,
                    statement,
                    display_only,
                });
            }
        }
    }
    paragraph.inlines = merged;
}

fn merge_runs(runs: &[TextRun]) -> Vec<TextRun> {
    let mut merged: Vec<TextRun> = Vec::with_capacity(runs.len());
    for run in runs {
        if run.text.is_empty() {
            continue;
        }
        if let Some(previous) = merged.last_mut()
            && previous.style == run.style
        {
            previous.text.push_str(&run.text);
            continue;
        }
        merged.push(run.clone());
    }
    merged
}

/// Delete a flat byte range inside one paragraph (caller ensures boundaries).
fn delete_paragraph_range(paragraph: &mut Paragraph, start: usize, end: usize) {
    if start >= end {
        return;
    }
    ensure_paragraph_boundary(paragraph, start);
    ensure_paragraph_boundary(paragraph, end);
    let mut running = 0usize;
    let mut kept = Vec::with_capacity(paragraph.inlines.len());
    for inline in paragraph.inlines.drain(..) {
        let len = inline_flat_len(&inline);
        let inline_start = running;
        let inline_end = running + len;
        running = inline_end;
        if inline_start >= start && inline_end <= end {
            continue;
        }
        kept.push(inline);
    }
    paragraph.inlines = kept;
    merge_adjacent_runs(paragraph);
}

/// Split `paragraph_index` at `offset`, inserting a new paragraph after it and
/// returning the new paragraph index.
fn split_paragraph(
    document: &mut RichTextDocument,
    paragraph_index: usize,
    offset: usize,
) -> usize {
    ensure_paragraph_boundary(&mut document.paragraphs[paragraph_index], offset);
    let mut before = Vec::new();
    let mut after = Vec::new();
    let mut running = 0usize;
    let mut split_done = false;
    for inline in document.paragraphs[paragraph_index].inlines.drain(..) {
        let len = inline_flat_len(&inline);
        if !split_done && running >= offset {
            split_done = true;
        }
        if !split_done {
            if running + len <= offset {
                before.push(inline);
            } else {
                // Should not happen after ensure_paragraph_boundary.
                after.push(inline);
                split_done = true;
            }
        } else {
            after.push(inline);
        }
        running += len;
    }
    document.paragraphs[paragraph_index].inlines = before;
    merge_adjacent_runs(&mut document.paragraphs[paragraph_index]);
    let style = document.paragraphs[paragraph_index].style;
    let new_paragraph = Paragraph::new(style, after);
    let insert_at = paragraph_index + 1;
    document.paragraphs.insert(insert_at, new_paragraph);
    insert_at
}

/// Return the style of the character immediately before or after a position.
fn style_at_paragraph_offset(paragraph: &Paragraph, offset: usize) -> Option<TextRunStyle> {
    let mut running = 0usize;
    let mut after_style = None;
    for inline in &paragraph.inlines {
        let len = inline_flat_len(inline);
        let start = running;
        let end = running + len;
        match inline {
            InlineNode::Run { style, .. } => {
                if offset > start && offset <= end {
                    return Some(style.clone());
                }
                if offset == start && after_style.is_none() {
                    after_style = Some(style.clone());
                }
            }
            InlineNode::Hyperlink { runs, .. } => {
                let mut run_running = start;
                for run in runs {
                    let run_end = run_running + run.text.len();
                    if offset > run_running && offset <= run_end {
                        return Some(run.style.clone());
                    }
                    if offset == run_running && after_style.is_none() {
                        after_style = Some(run.style.clone());
                    }
                    run_running = run_end;
                }
            }
            InlineNode::EmbeddedMath { .. } => {}
        }
        running = end;
    }
    after_style
}

/// Inline embedded math edit state backed by the live 2-D structural editor.
#[derive(Debug, Clone, PartialEq)]
pub struct InlineMathEdit {
    /// Stable id of the embedded math node being edited.
    pub id: u64,
    /// Live 2-D structural math editor for this inline expression.
    pub editor: StructEditor,
    /// Parse diagnostic when a source string could not be entered into the
    /// structural editor (retained for API compatibility/diagnostics).
    pub parse_error: Option<String>,
    /// Whether Ctrl+A / select-all is active over the whole expression.
    select_all: bool,
    initial_statement: Statement,
    last_valid_statement: Statement,
    initial_incomplete_source: Option<String>,
}

impl InlineMathEdit {
    /// Canonical linear source of the current structural expression.
    pub fn source(&self) -> String {
        self.editor.to_canonical_source()
    }

    /// Last successfully completed statement (retained while the structural
    /// expression still has unfilled placeholders).
    pub fn last_valid_statement(&self) -> &Statement {
        &self.last_valid_statement
    }

    /// Whether the whole expression is currently selected.
    pub fn select_all(&self) -> bool {
        self.select_all
    }
}

/// Snapshot used by rich text undo/redo.
#[derive(Debug, Clone, PartialEq)]
struct RichTextSnapshot {
    document: RichTextDocument,
    incomplete_embedded: BTreeMap<u64, String>,
    selection: RichTextSelection,
    typing_style: TextRunStyle,
}

/// Replace a plain-text range completely inside one hyperlink inline while
/// preserving the hyperlink URL and the style at the replacement start.
fn replace_within_hyperlink(
    paragraph: &mut Paragraph,
    start: usize,
    end: usize,
    replacement: &str,
    fallback_style: &TextRunStyle,
) -> bool {
    if start >= end {
        return false;
    }
    let mut running = 0usize;
    let mut target_index = None;
    let mut local_start = 0usize;
    let mut local_end = 0usize;
    for (index, inline) in paragraph.inlines.iter().enumerate() {
        let len = inline_flat_len(inline);
        let inline_start = running;
        let inline_end = running + len;
        running = inline_end;
        if let InlineNode::Hyperlink { .. } = inline
            && inline_start <= start
            && end <= inline_end
        {
            target_index = Some(index);
            local_start = start - inline_start;
            local_end = end - inline_start;
            break;
        }
    }
    let Some(index) = target_index else {
        return false;
    };
    {
        let InlineNode::Hyperlink { runs, .. } = &mut paragraph.inlines[index] else {
            return false;
        };
        let flat: String = runs.iter().map(|run| run.text.as_str()).collect();
        if !flat.is_char_boundary(local_start) || !flat.is_char_boundary(local_end) {
            return false;
        }
        let style = {
            let mut consumed = 0usize;
            let mut chosen = None;
            for run in runs.iter() {
                let run_end = consumed + run.text.len();
                if local_start >= consumed && local_start < run_end {
                    chosen = Some(run.style.clone());
                    break;
                }
                if local_start == run_end && !run.text.is_empty() {
                    chosen = Some(run.style.clone());
                }
                consumed = run_end;
            }
            chosen.unwrap_or_else(|| fallback_style.clone())
        };
        let mut next_runs: Vec<TextRun> = Vec::new();
        let mut consumed = 0usize;
        let mut inserted = false;
        for run in runs.drain(..) {
            let run_start = consumed;
            let run_end = consumed + run.text.len();
            consumed = run_end;
            if run_end <= local_start {
                next_runs.push(run);
                continue;
            }
            if run_start >= local_end {
                if !inserted {
                    if !replacement.is_empty() {
                        next_runs.push(TextRun::new(replacement.to_string(), style.clone()));
                    }
                    inserted = true;
                }
                next_runs.push(run);
                continue;
            }
            let left_end = snap_grapheme_boundary(
                &run.text,
                local_start.saturating_sub(run_start).min(run.text.len()),
            );
            let right_start = snap_grapheme_boundary(
                &run.text,
                local_end.saturating_sub(run_start).min(run.text.len()),
            );
            if left_end > 0 {
                next_runs.push(TextRun::new(
                    run.text[..left_end].to_string(),
                    run.style.clone(),
                ));
            }
            if !inserted {
                if !replacement.is_empty() {
                    next_runs.push(TextRun::new(replacement.to_string(), style.clone()));
                }
                inserted = true;
            }
            if right_start < run.text.len() {
                next_runs.push(TextRun::new(
                    run.text[right_start..].to_string(),
                    run.style.clone(),
                ));
            }
        }
        if !inserted && !replacement.is_empty() {
            next_runs.push(TextRun::new(replacement.to_string(), style));
        }
        *runs = merge_runs(&next_runs);
    }
    merge_adjacent_runs(paragraph);
    true
}

/// Pure rich text editor for one `RichTextDocument`.
#[derive(Debug, Clone, PartialEq)]
pub struct RichTextEditor {
    document: RichTextDocument,
    incomplete_embedded: BTreeMap<u64, String>,
    selection: RichTextSelection,
    typing_style: TextRunStyle,
    embedded_edit: Option<InlineMathEdit>,
    undo_stack: Vec<RichTextSnapshot>,
    redo_stack: Vec<RichTextSnapshot>,
    coalesce_typing: bool,
}

impl RichTextEditor {
    /// Create an editor around an existing document, normalizing an empty
    /// paragraph list to one empty paragraph.
    pub fn new(mut document: RichTextDocument) -> Self {
        if document.paragraphs.is_empty() {
            document.paragraphs.push(Paragraph::default());
        }
        let mut editor = Self {
            document,
            incomplete_embedded: BTreeMap::new(),
            selection: RichTextSelection::caret(RichTextPosition::default()),
            typing_style: TextRunStyle::default(),
            embedded_edit: None,
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            coalesce_typing: false,
        };
        editor.sync_typing_style_from_caret();
        editor
    }

    /// Editor of an empty text block with the look of new ones.
    pub fn for_new_block(defaults: &TextDefaults) -> Self {
        let mut editor = Self::new(defaults.empty_document());
        editor.start_empty_with(&defaults.style);
        editor
    }

    /// Type with `style` if there is no content yet that sets another one.
    pub fn start_empty_with(&mut self, style: &TextRunStyle) {
        let paragraphs = &self.document.paragraphs;
        if self.typing_style.is_default()
            && paragraphs.len() <= 1
            && paragraphs.iter().all(|p| p.inlines.is_empty())
        {
            self.typing_style.clone_from(style);
        }
    }

    /// Whether all marked text already has what the toggle `action` adds.
    /// `false` for actions that are not toggles.
    pub fn is_on(&self, action: &TextFormatAction) -> bool {
        match action {
            TextFormatAction::ToggleBold => self.selection_styles_all(|s| s.bold),
            TextFormatAction::ToggleItalic => self.selection_styles_all(|s| s.italic),
            TextFormatAction::ToggleUnderline => self.selection_styles_all(|s| s.underline),
            TextFormatAction::ToggleStrikethrough => self.selection_styles_all(|s| s.strikethrough),
            TextFormatAction::ToggleSubscript => {
                self.selection_styles_all(|s| s.script == TextScript::Subscript)
            }
            TextFormatAction::ToggleSuperscript => {
                self.selection_styles_all(|s| s.script == TextScript::Superscript)
            }
            TextFormatAction::ToggleList(kind) => {
                let paragraphs = &self.document.paragraphs;
                paragraphs.iter().all(|p| p.style.list_kind == *kind)
            }
            _ => false,
        }
    }

    /// Borrow the underlying document.
    pub fn document(&self) -> &RichTextDocument {
        &self.document
    }

    /// Consume the editor, returning the edited document.
    pub fn into_document(self) -> RichTextDocument {
        self.document
    }

    /// Current caret/selection.
    pub fn selection(&self) -> RichTextSelection {
        self.selection
    }

    /// Whether the document holds nothing: one line without text or math.
    pub fn is_blank(&self) -> bool {
        matches!(self.document.paragraphs.as_slice(), [] | [_])
            && self
                .document
                .paragraphs
                .iter()
                .all(|paragraph| paragraph_flat_len(paragraph) == 0)
    }

    /// Current paragraph flattened plain text (for labels and accessibility).
    pub fn plain_text(&self) -> String {
        self.document.plain_text()
    }

    /// Borrow the active inline embedded math edit state, if any.
    pub fn embedded_edit(&self) -> Option<&InlineMathEdit> {
        self.embedded_edit.as_ref()
    }

    /// Stable id of the embedded math node currently being edited.
    pub fn active_embedded_math_id(&self) -> Option<u64> {
        self.embedded_edit.as_ref().map(|edit| edit.id)
    }

    /// True when any rich text edit is pending.
    pub fn dirty(&self) -> bool {
        !self.undo_stack.is_empty() || !self.redo_stack.is_empty()
    }

    /// Whether undo has a snapshot.
    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    /// Whether redo has a snapshot.
    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    /// Number of undo snapshots.
    pub fn undo_len(&self) -> usize {
        self.undo_stack.len()
    }

    /// Number of redo snapshots.
    pub fn redo_len(&self) -> usize {
        self.redo_stack.len()
    }

    fn snapshot(&self) -> RichTextSnapshot {
        RichTextSnapshot {
            document: self.document.clone(),
            incomplete_embedded: self.incomplete_embedded.clone(),
            selection: self.selection,
            typing_style: self.typing_style.clone(),
        }
    }

    fn prune_incomplete_embedded(&mut self) {
        if self.incomplete_embedded.is_empty() {
            return;
        }
        let ids: std::collections::BTreeSet<u64> = self
            .document
            .embedded_math()
            .map(|embedded| embedded.id)
            .collect();
        self.incomplete_embedded.retain(|id, _| ids.contains(id));
    }

    fn commit(&mut self, before: RichTextSnapshot, typing: bool) -> bool {
        self.prune_incomplete_embedded();
        let after = self.snapshot();
        if before == after {
            return false;
        }
        if !(typing && self.coalesce_typing) {
            self.undo_stack.push(before);
            if self.undo_stack.len() > MAX_RICH_TEXT_UNDO {
                self.undo_stack.remove(0);
            }
        }
        self.redo_stack.clear();
        self.coalesce_typing = typing;
        true
    }

    /// Record an undo snapshot taken by the caller.
    fn commit_document(&mut self, before: RichTextDocument, typing: bool) -> bool {
        let snapshot = RichTextSnapshot {
            document: before,
            incomplete_embedded: self.incomplete_embedded.clone(),
            selection: self.selection,
            typing_style: self.typing_style.clone(),
        };
        self.commit(snapshot, typing)
    }

    /// Whether the last change was typing.
    pub fn is_typing(&self) -> bool {
        self.coalesce_typing
    }

    /// Prevent the next typing edit from coalescing with the previous one.
    pub fn break_coalescing(&mut self) {
        self.coalesce_typing = false;
    }

    /// Undo the latest rich text edit.
    pub fn undo(&mut self) -> bool {
        let Some(snapshot) = self.undo_stack.pop() else {
            return false;
        };
        let current = self.snapshot();
        self.redo_stack.push(current);
        self.document = snapshot.document;
        self.incomplete_embedded = snapshot.incomplete_embedded;
        self.selection = snapshot.selection;
        self.typing_style = snapshot.typing_style;
        self.embedded_edit = None;
        self.coalesce_typing = false;
        true
    }

    /// Redo the latest undone rich text edit.
    pub fn redo(&mut self) -> bool {
        let Some(snapshot) = self.redo_stack.pop() else {
            return false;
        };
        let current = self.snapshot();
        self.undo_stack.push(current);
        self.document = snapshot.document;
        self.incomplete_embedded = snapshot.incomplete_embedded;
        self.selection = snapshot.selection;
        self.typing_style = snapshot.typing_style;
        self.embedded_edit = None;
        self.coalesce_typing = false;
        true
    }

    fn clamp_position(&self, position: RichTextPosition) -> RichTextPosition {
        if self.document.paragraphs.is_empty() {
            return RichTextPosition::default();
        }
        let paragraph = position
            .paragraph
            .min(self.document.paragraphs.len().saturating_sub(1));
        let offset = snap_paragraph_offset(&self.document.paragraphs[paragraph], position.offset);
        RichTextPosition { paragraph, offset }
    }

    fn clamp_selection(&self, selection: RichTextSelection) -> RichTextSelection {
        RichTextSelection {
            anchor: self.clamp_position(selection.anchor),
            focus: self.clamp_position(selection.focus),
        }
    }

    fn set_selection_internal(&mut self, selection: RichTextSelection) {
        self.selection = self.clamp_selection(selection);
        if self.selection.is_empty() {
            self.sync_typing_style_from_caret();
        } else {
            let start = self.selection.start();
            if let Some(style) = self
                .document
                .paragraphs
                .get(start.paragraph)
                .and_then(|paragraph| style_at_paragraph_offset(paragraph, start.offset))
            {
                self.typing_style = style;
            }
        }
    }

    fn sync_typing_style_from_caret(&mut self) {
        let caret = self.clamp_position(self.selection.focus);
        if let Some(style) = self
            .document
            .paragraphs
            .get(caret.paragraph)
            .and_then(|paragraph| style_at_paragraph_offset(paragraph, caret.offset))
        {
            self.typing_style = style;
        }
    }

    /// Place a collapsed caret at `position`.
    pub fn set_caret(&mut self, position: RichTextPosition) -> bool {
        let clamped = self.clamp_position(position);
        let next = RichTextSelection::caret(clamped);
        if next == self.selection {
            return false;
        }
        self.set_selection_internal(next);
        self.break_coalescing();
        true
    }

    /// Set an anchor/focus selection.
    pub fn set_selection(&mut self, anchor: RichTextPosition, focus: RichTextPosition) -> bool {
        let next = self.clamp_selection(RichTextSelection::range(anchor, focus));
        if next == self.selection {
            return false;
        }
        self.set_selection_internal(next);
        self.break_coalescing();
        true
    }

    /// Collapse any active selection to a caret at its focus end.
    ///
    /// Called when leaving edit mode so a hidden select-all (for example
    /// Ctrl+A then Escape) cannot make the next typed character replace the
    /// entire rich text document.
    pub fn collapse_selection_to_caret(&mut self) -> bool {
        if self.selection.is_empty() {
            return false;
        }
        let focus = self.clamp_position(self.selection.focus);
        self.selection = self.clamp_selection(RichTextSelection::caret(focus));
        self.sync_typing_style_from_caret();
        self.break_coalescing();
        true
    }

    /// Select the whole document.
    pub fn select_all(&mut self) -> bool {
        let last_paragraph = self.document.paragraphs.len().saturating_sub(1);
        let last_offset = self
            .document
            .paragraphs
            .get(last_paragraph)
            .map_or(0, paragraph_flat_len);
        self.set_selection(
            RichTextPosition::new(0, 0),
            RichTextPosition::new(last_paragraph, last_offset),
        )
    }

    /// Select the word around `position`.
    pub fn select_word_at(&mut self, position: RichTextPosition) -> bool {
        let pos = self.clamp_position(position);
        let Some(paragraph) = self.document.paragraphs.get(pos.paragraph) else {
            return false;
        };
        let flat = paragraph_flat_text(paragraph);
        if flat.is_empty() {
            return self.set_caret(pos);
        }
        let is_word = |ch: char| ch.is_alphanumeric() || ch == '_' || ch == EMBEDDED_MATH_MARKER;
        let mut start = pos.offset.min(flat.len());
        let mut end = start;
        while start > 0 {
            let prev = prev_grapheme_boundary(&flat, start);
            let ch = flat[prev..start].chars().next().unwrap_or(' ');
            if !is_word(ch) {
                break;
            }
            start = prev;
        }
        while end < flat.len() {
            let next = next_grapheme_boundary(&flat, end);
            let ch = flat[end..next].chars().next().unwrap_or(' ');
            if !is_word(ch) {
                break;
            }
            end = next;
        }
        if start == end {
            return self.set_caret(pos);
        }
        self.set_selection(
            RichTextPosition::new(pos.paragraph, start),
            RichTextPosition::new(pos.paragraph, end),
        )
    }

    /// Move the caret left by one grapheme (crossing paragraph boundaries).
    pub fn move_left(&mut self, extend: bool) -> bool {
        let focus = self.clamp_position(self.selection.focus);
        let next = if focus.offset > 0 {
            let paragraph = &self.document.paragraphs[focus.paragraph];
            let flat = paragraph_flat_text(paragraph);
            RichTextPosition::new(focus.paragraph, prev_grapheme_boundary(&flat, focus.offset))
        } else if focus.paragraph > 0 {
            let previous = focus.paragraph - 1;
            let len = paragraph_flat_len(&self.document.paragraphs[previous]);
            RichTextPosition::new(previous, len)
        } else {
            focus
        };
        self.move_focus_to(next, extend)
    }

    /// Move the caret right by one grapheme (crossing paragraph boundaries).
    pub fn move_right(&mut self, extend: bool) -> bool {
        let focus = self.clamp_position(self.selection.focus);
        let paragraph = &self.document.paragraphs[focus.paragraph];
        let flat = paragraph_flat_text(paragraph);
        let next = if focus.offset < flat.len() {
            RichTextPosition::new(focus.paragraph, next_grapheme_boundary(&flat, focus.offset))
        } else if focus.paragraph + 1 < self.document.paragraphs.len() {
            RichTextPosition::new(focus.paragraph + 1, 0)
        } else {
            focus
        };
        self.move_focus_to(next, extend)
    }

    /// Move the caret up one paragraph.
    pub fn move_up(&mut self, extend: bool) -> bool {
        let focus = self.clamp_position(self.selection.focus);
        let next = if focus.paragraph > 0 {
            let target = focus.paragraph - 1;
            let offset = focus
                .offset
                .min(paragraph_flat_len(&self.document.paragraphs[target]));
            RichTextPosition::new(target, offset)
        } else {
            focus
        };
        self.move_focus_to(next, extend)
    }

    /// Move the caret down one paragraph.
    pub fn move_down(&mut self, extend: bool) -> bool {
        let focus = self.clamp_position(self.selection.focus);
        let next = if focus.paragraph + 1 < self.document.paragraphs.len() {
            let target = focus.paragraph + 1;
            let offset = focus
                .offset
                .min(paragraph_flat_len(&self.document.paragraphs[target]));
            RichTextPosition::new(target, offset)
        } else {
            focus
        };
        self.move_focus_to(next, extend)
    }

    /// Move the caret to the start of its paragraph.
    pub fn move_home(&mut self, extend: bool) -> bool {
        let focus = self.clamp_position(self.selection.focus);
        self.move_focus_to(RichTextPosition::new(focus.paragraph, 0), extend)
    }

    /// Move the caret to the end of its paragraph.
    pub fn move_end(&mut self, extend: bool) -> bool {
        let focus = self.clamp_position(self.selection.focus);
        let len = paragraph_flat_len(&self.document.paragraphs[focus.paragraph]);
        self.move_focus_to(RichTextPosition::new(focus.paragraph, len), extend)
    }

    /// Move the caret to the document start.
    pub fn move_document_start(&mut self, extend: bool) -> bool {
        self.move_focus_to(RichTextPosition::new(0, 0), extend)
    }

    /// Move the caret to the document end.
    pub fn move_document_end(&mut self, extend: bool) -> bool {
        let last = self.document.paragraphs.len().saturating_sub(1);
        let len = paragraph_flat_len(&self.document.paragraphs[last]);
        self.move_focus_to(RichTextPosition::new(last, len), extend)
    }

    fn move_focus_to(&mut self, next: RichTextPosition, extend: bool) -> bool {
        let next = self.clamp_position(next);
        let next_selection = if extend {
            RichTextSelection::range(self.selection.anchor, next)
        } else {
            RichTextSelection::caret(next)
        };
        if next_selection == self.selection {
            return false;
        }
        self.set_selection_internal(next_selection);
        self.break_coalescing();
        true
    }

    /// Selected plain text (paragraphs joined with `\n`), omitting embedded
    /// math markers.
    pub fn selected_text(&self) -> String {
        if self.selection.is_empty() {
            return String::new();
        }
        let range = self.selection;
        let start = range.start();
        let end = range.end();
        let mut out = String::new();
        for paragraph_index in start.paragraph..=end.paragraph {
            let Some(paragraph) = self.document.paragraphs.get(paragraph_index) else {
                break;
            };
            let flat = paragraph_flat_text(paragraph);
            let from = if paragraph_index == start.paragraph {
                start.offset
            } else {
                0
            };
            let to = if paragraph_index == end.paragraph {
                end.offset
            } else {
                flat.len()
            };
            let from = from.min(flat.len());
            let to = to.min(flat.len()).max(from);
            if paragraph_index > start.paragraph {
                out.push('\n');
            }
            for ch in flat[from..to].chars() {
                if ch != EMBEDDED_MATH_MARKER {
                    out.push(ch);
                }
            }
        }
        out
    }

    /// Copy the selected plain text.
    pub fn copy_selection(&self) -> Option<String> {
        let text = self.selected_text();
        (!text.is_empty()).then_some(text)
    }

    /// Cut the selection, returning the removed plain text.
    pub fn cut_selection(&mut self) -> Option<String> {
        let text = self.copy_selection()?;
        self.delete_selection();
        Some(text)
    }

    /// Delete the active selection without recording a separate undo snapshot.
    fn delete_selection_raw(&mut self) -> bool {
        if self.selection.is_empty() {
            return false;
        }
        let start = self.selection.start();
        let end = self.selection.end();
        if start.paragraph == end.paragraph {
            let paragraph = &mut self.document.paragraphs[start.paragraph];
            delete_paragraph_range(paragraph, start.offset, end.offset);
        } else {
            let start_len = paragraph_flat_len(&self.document.paragraphs[start.paragraph]);
            let start_offset = start.offset.min(start_len);
            let end_paragraph = &mut self.document.paragraphs[end.paragraph];
            let end_offset = end.offset.min(paragraph_flat_len(end_paragraph));
            delete_paragraph_range(end_paragraph, 0, end_offset);
            let tail = std::mem::take(&mut end_paragraph.inlines);
            let start_paragraph = &mut self.document.paragraphs[start.paragraph];
            delete_paragraph_range(start_paragraph, start_offset, start_len);
            start_paragraph.inlines.extend(tail);
            merge_adjacent_runs(start_paragraph);
            for _ in start.paragraph + 1..=end.paragraph {
                self.document.paragraphs.remove(start.paragraph + 1);
            }
        }
        self.selection =
            RichTextSelection::caret(RichTextPosition::new(start.paragraph, start.offset));
        self.selection = self.clamp_selection(self.selection);
        self.sync_typing_style_from_caret();
        true
    }

    /// Delete the selected range as one undoable edit.
    pub fn delete_selection(&mut self) -> bool {
        let before = self.snapshot();
        if !self.delete_selection_raw() {
            return false;
        }
        self.commit(before, false)
    }

    fn insert_text_in_paragraph(
        &mut self,
        paragraph_index: usize,
        offset: usize,
        text: &str,
        style: &TextRunStyle,
    ) {
        if text.is_empty() {
            return;
        }
        let paragraph = &mut self.document.paragraphs[paragraph_index];
        // Handle insertion strictly inside a hyperlink or run so existing
        // styling is preserved without splitting the container.
        let mut running = 0usize;
        for index in 0..paragraph.inlines.len() {
            let len = inline_flat_len(&paragraph.inlines[index]);
            let start = running;
            let end = running + len;
            if start < offset && offset < end {
                let inline_offset = offset - start;
                match &mut paragraph.inlines[index] {
                    InlineNode::Run {
                        text: run_text,
                        style: run_style,
                    } => {
                        let split = snap_grapheme_boundary(run_text, inline_offset);
                        if *run_style == *style {
                            run_text.insert_str(split, text);
                            return;
                        }
                        let right = run_text[split..].to_string();
                        run_text.truncate(split);
                        let left_empty = run_text.is_empty();
                        let mut replacement = Vec::with_capacity(3);
                        if !left_empty {
                            replacement.push(InlineNode::run(run_text.clone(), run_style.clone()));
                        }
                        replacement.push(InlineNode::run(text, style.clone()));
                        if !right.is_empty() {
                            replacement.push(InlineNode::run(right, run_style.clone()));
                        }
                        paragraph.inlines.splice(index..=index, replacement);
                        return;
                    }
                    InlineNode::Hyperlink { runs, .. } => {
                        let mut run_start = 0usize;
                        let mut inserted = false;
                        let mut new_runs = Vec::new();
                        for mut run in runs.drain(..) {
                            let run_end = run_start + run.text.len();
                            if !inserted && inline_offset >= run_start && inline_offset <= run_end {
                                let run_local = (inline_offset - run_start).min(run.text.len());
                                let run_local = snap_grapheme_boundary(&run.text, run_local);
                                let right = run.text[run_local..].to_string();
                                run.text.truncate(run_local);
                                if !run.text.is_empty() {
                                    new_runs.push(run.clone());
                                }
                                if run.style == *style {
                                    let mut merged = TextRun::new(
                                        format!("{}{}", run.text, text),
                                        run.style.clone(),
                                    );
                                    merged.text.push_str(&right);
                                    if !new_runs.last().is_some_and(|r: &TextRun| {
                                        r.text == merged.text && r.style == merged.style
                                    }) {
                                        new_runs.push(merged);
                                    }
                                    // Avoid duplicating left run when merged above.
                                    if new_runs.len() >= 2
                                        && new_runs[new_runs.len() - 2].style == run.style
                                    {
                                        new_runs.remove(new_runs.len() - 2);
                                    }
                                } else {
                                    new_runs.push(TextRun::new(text, style.clone()));
                                    if !right.is_empty() {
                                        new_runs.push(TextRun::new(right, run.style.clone()));
                                    }
                                }
                                inserted = true;
                            } else {
                                new_runs.push(run);
                            }
                            run_start = run_end;
                        }
                        if !inserted {
                            new_runs.push(TextRun::new(text, style.clone()));
                        }
                        *runs = new_runs;
                        return;
                    }
                    InlineNode::EmbeddedMath { .. } => {}
                }
            }
            running += len;
        }
        // Boundary insertion: locate the inline index at `offset`.
        let mut running = 0usize;
        let mut inline_index = paragraph.inlines.len();
        for (index, inline) in paragraph.inlines.iter().enumerate() {
            if running == offset {
                inline_index = index;
                break;
            }
            running += inline_flat_len(inline);
        }
        let next_is_embedded = matches!(
            paragraph.inlines.get(inline_index),
            Some(InlineNode::EmbeddedMath { .. })
        );
        if !next_is_embedded
            && let Some(index) = inline_index.checked_sub(1)
            && let Some(InlineNode::Run {
                text: previous_text,
                style: previous_style,
            }) = paragraph.inlines.get_mut(index)
            && *previous_style == *style
        {
            previous_text.push_str(text);
            return;
        }
        if let Some(InlineNode::Run {
            text: next_text,
            style: next_style,
        }) = paragraph.inlines.get_mut(inline_index)
            && *next_style == *style
        {
            next_text.insert_str(0, text);
            return;
        }
        paragraph
            .inlines
            .insert(inline_index, InlineNode::run(text, style.clone()));
    }

    /// Insert plain text at the caret, replacing any selection.
    ///
    /// Newline characters split the current paragraph. The insertion inherits
    /// the current typing style (updated from adjacent runs and formatting
    /// commands). Single-character typing coalesces into one undo entry.
    pub fn insert_text(&mut self, text: &str) -> bool {
        if text.is_empty() {
            return false;
        }
        let before = self.snapshot();
        self.delete_selection_raw();
        let start = self.clamp_position(self.selection.focus);
        let mut paragraph_index = start.paragraph;
        let mut offset = start.offset;
        let style = self.typing_style.clone();
        let mut lines = text.split('\n');
        if let Some(first) = lines.next()
            && !first.is_empty()
        {
            self.insert_text_in_paragraph(paragraph_index, offset, first, &style);
            offset += first.len();
        }
        for line in lines {
            let new_paragraph = split_paragraph(&mut self.document, paragraph_index, offset);
            paragraph_index = new_paragraph;
            offset = 0;
            if !line.is_empty() {
                self.insert_text_in_paragraph(paragraph_index, 0, line, &style);
                offset = line.len();
            }
        }
        merge_adjacent_runs(&mut self.document.paragraphs[paragraph_index]);
        let caret = RichTextPosition::new(paragraph_index, offset);
        self.selection = self.clamp_selection(RichTextSelection::caret(caret));
        let typing = text.chars().count() == 1 && !text.contains('\n');
        self.commit(before, typing)
    }

    /// Insert a line break at the caret.
    pub fn insert_newline(&mut self) -> bool {
        self.insert_text("\n")
    }

    /// Replace the selection with explicit text using a specific run style.
    pub fn replace_selection_with_style(&mut self, text: &str, style: TextRunStyle) -> bool {
        let saved = self.typing_style.clone();
        self.typing_style = style;
        let changed = self.insert_text(text);
        self.typing_style = saved;
        changed
    }

    /// Delete the selection or one grapheme before the caret.
    pub fn backspace(&mut self) -> bool {
        let before = self.snapshot();
        if !self.selection.is_empty() {
            self.delete_selection_raw();
            return self.commit(before, false);
        }
        let caret = self.clamp_position(self.selection.focus);
        let paragraph = &self.document.paragraphs[caret.paragraph];
        let flat = paragraph_flat_text(paragraph);
        if caret.offset > 0 {
            let previous = prev_grapheme_boundary(&flat, caret.offset);
            delete_paragraph_range(
                &mut self.document.paragraphs[caret.paragraph],
                previous,
                caret.offset,
            );
            self.selection =
                RichTextSelection::caret(RichTextPosition::new(caret.paragraph, previous));
            self.selection = self.clamp_selection(self.selection);
            self.sync_typing_style_from_caret();
            return self.commit(before, false);
        }
        if caret.paragraph > 0 {
            let previous = caret.paragraph - 1;
            let previous_len = paragraph_flat_len(&self.document.paragraphs[previous]);
            let current_inlines =
                std::mem::take(&mut self.document.paragraphs[caret.paragraph].inlines);
            let previous_paragraph = &mut self.document.paragraphs[previous];
            previous_paragraph.inlines.extend(current_inlines);
            merge_adjacent_runs(previous_paragraph);
            self.document.paragraphs.remove(caret.paragraph);
            self.selection =
                RichTextSelection::caret(RichTextPosition::new(previous, previous_len));
            self.selection = self.clamp_selection(self.selection);
            self.sync_typing_style_from_caret();
            return self.commit(before, false);
        }
        false
    }

    /// Delete the selection or one grapheme after the caret.
    pub fn delete(&mut self) -> bool {
        let before = self.snapshot();
        if !self.selection.is_empty() {
            self.delete_selection_raw();
            return self.commit(before, false);
        }
        let caret = self.clamp_position(self.selection.focus);
        let paragraph = &self.document.paragraphs[caret.paragraph];
        let flat = paragraph_flat_text(paragraph);
        if caret.offset < flat.len() {
            let next = next_grapheme_boundary(&flat, caret.offset);
            delete_paragraph_range(
                &mut self.document.paragraphs[caret.paragraph],
                caret.offset,
                next,
            );
            self.selection = self.clamp_selection(RichTextSelection::caret(caret));
            self.sync_typing_style_from_caret();
            return self.commit(before, false);
        }
        if caret.paragraph + 1 < self.document.paragraphs.len() {
            let next_inlines =
                std::mem::take(&mut self.document.paragraphs[caret.paragraph + 1].inlines);
            let paragraph = &mut self.document.paragraphs[caret.paragraph];
            paragraph.inlines.extend(next_inlines);
            merge_adjacent_runs(paragraph);
            self.document.paragraphs.remove(caret.paragraph + 1);
            self.selection = self.clamp_selection(RichTextSelection::caret(caret));
            return self.commit(before, false);
        }
        false
    }

    /// Paste plain text at the caret as one undoable edit.
    pub fn paste(&mut self, text: &str) -> bool {
        if text.is_empty() {
            return false;
        }
        let before = self.snapshot();
        self.delete_selection_raw();
        self.insert_text_merged(text);
        self.commit(before, false)
    }

    fn insert_text_merged(&mut self, text: &str) {
        let start = self.clamp_position(self.selection.focus);
        let style = self.typing_style.clone();
        let mut paragraph_index = start.paragraph;
        let mut offset = start.offset;
        let mut lines = text.split('\n');
        if let Some(first) = lines.next()
            && !first.is_empty()
        {
            self.insert_text_in_paragraph(paragraph_index, offset, first, &style);
            offset += first.len();
        }
        for line in lines {
            let new_paragraph = split_paragraph(&mut self.document, paragraph_index, offset);
            paragraph_index = new_paragraph;
            offset = 0;
            if !line.is_empty() {
                self.insert_text_in_paragraph(paragraph_index, 0, line, &style);
                offset = line.len();
            }
        }
        if let Some(paragraph) = self.document.paragraphs.get_mut(paragraph_index) {
            merge_adjacent_runs(paragraph);
        }
        self.selection = self.clamp_selection(RichTextSelection::caret(RichTextPosition::new(
            paragraph_index,
            offset,
        )));
    }

    /// Current formatting at the caret/selection start.
    pub fn current_format(&self) -> CurrentTextFormat {
        let position = self.selection.start();
        let paragraph = self.document.paragraphs.get(position.paragraph);
        let paragraph_style = paragraph.map_or_else(ParagraphStyle::default, |p| p.style);
        let style = if self.selection.is_empty() {
            self.typing_style.clone()
        } else {
            paragraph
                .and_then(|paragraph| style_at_paragraph_offset(paragraph, position.offset))
                .unwrap_or_else(|| self.typing_style.clone())
        };
        CurrentTextFormat {
            font_family: style.font_family,
            font_size: style.font_size,
            bold: style.bold,
            italic: style.italic,
            underline: style.underline,
            strikethrough: style.strikethrough,
            script: style.script,
            color: style.color,
            highlight: style.highlight,
            background: self.document.background.clone(),
            alignment: paragraph_style.alignment,
            list_kind: paragraph_style.list_kind,
            indent_level: paragraph_style.indent_level,
            style_name: paragraph_style.style_name,
            hyperlink: paragraph
                .and_then(|paragraph| Self::hyperlink_at_offset(paragraph, position.offset)),
        }
    }

    fn selection_paragraph_range(&self) -> (usize, usize) {
        let start = self.selection.start();
        let end = self.selection.end();
        if self.document.paragraphs.is_empty() {
            return (0, 0);
        }
        let last = self.document.paragraphs.len() - 1;
        (start.paragraph.min(last), end.paragraph.min(last))
    }

    fn apply_run_style_transform<F: Fn(&mut TextRunStyle)>(
        &mut self,
        transform: F,
        label: &str,
    ) -> bool {
        let _ = label;
        if self.selection.is_empty() {
            let before_style = self.typing_style.clone();
            transform(&mut self.typing_style);
            return before_style != self.typing_style;
        }
        let before_doc = self.document.clone();
        let before_sel = self.selection;
        let start = self.selection.start();
        let end = self.selection.end();
        for paragraph_index in start.paragraph..=end.paragraph {
            if paragraph_index >= self.document.paragraphs.len() {
                break;
            }
            let from = if paragraph_index == start.paragraph {
                start.offset
            } else {
                0
            };
            let to = if paragraph_index == end.paragraph {
                end.offset
            } else {
                paragraph_flat_len(&self.document.paragraphs[paragraph_index])
            };
            if from >= to {
                continue;
            }
            self.transform_paragraph_range(paragraph_index, from, to, &transform);
        }
        // Preserve selection endpoints (text length unchanged).
        self.selection = self.clamp_selection(before_sel);
        self.sync_typing_style_from_caret();
        self.commit_document(before_doc, false)
    }

    fn transform_paragraph_range<F: Fn(&mut TextRunStyle)>(
        &mut self,
        paragraph_index: usize,
        from: usize,
        to: usize,
        transform: &F,
    ) {
        let Some(paragraph) = self.document.paragraphs.get_mut(paragraph_index) else {
            return;
        };
        ensure_paragraph_boundary(paragraph, from);
        ensure_paragraph_boundary(paragraph, to);
        let mut running = 0usize;
        for inline in &mut paragraph.inlines {
            let len = inline_flat_len(inline);
            let start = running;
            let end = running + len;
            running = end;
            if start < from || end > to {
                continue;
            }
            match inline {
                InlineNode::Run { style, .. } => transform(style),
                InlineNode::Hyperlink { runs, .. } => {
                    for run in runs {
                        transform(&mut run.style);
                    }
                }
                InlineNode::EmbeddedMath { .. } => {}
            }
        }
        merge_adjacent_runs(paragraph);
    }

    fn selection_has_runs(&self) -> bool {
        let start = self.selection.start();
        let end = self.selection.end();
        for paragraph_index in start.paragraph..=end.paragraph {
            let Some(paragraph) = self.document.paragraphs.get(paragraph_index) else {
                continue;
            };
            let from = if paragraph_index == start.paragraph {
                start.offset
            } else {
                0
            };
            let to = if paragraph_index == end.paragraph {
                end.offset
            } else {
                paragraph_flat_len(paragraph)
            };
            if from >= to {
                continue;
            }
            let mut running = 0usize;
            for inline in &paragraph.inlines {
                let len = inline_flat_len(inline);
                let inline_start = running;
                let inline_end = running + len;
                running = inline_end;
                if inline_start >= from && inline_end <= to {
                    match inline {
                        InlineNode::Run { .. } | InlineNode::Hyperlink { .. } => return true,
                        InlineNode::EmbeddedMath { .. } => {}
                    }
                }
            }
        }
        false
    }

    fn selection_styles_all<F: Fn(&TextRunStyle) -> bool>(&self, predicate: F) -> bool {
        if self.selection.is_empty() || !self.selection_has_runs() {
            return predicate(&self.typing_style);
        }
        let start = self.selection.start();
        let end = self.selection.end();
        let mut found = false;
        for paragraph_index in start.paragraph..=end.paragraph {
            let Some(paragraph) = self.document.paragraphs.get(paragraph_index) else {
                continue;
            };
            let from = if paragraph_index == start.paragraph {
                start.offset
            } else {
                0
            };
            let to = if paragraph_index == end.paragraph {
                end.offset
            } else {
                paragraph_flat_len(paragraph)
            };
            if from >= to {
                continue;
            }
            let mut running = 0usize;
            for inline in &paragraph.inlines {
                let len = inline_flat_len(inline);
                let inline_start = running;
                let inline_end = running + len;
                running = inline_end;
                if inline_start < from || inline_end > to {
                    continue;
                }
                match inline {
                    InlineNode::Run { style, .. } => {
                        found = true;
                        if !predicate(style) {
                            return false;
                        }
                    }
                    InlineNode::Hyperlink { runs, .. } => {
                        for run in runs {
                            found = true;
                            if !predicate(&run.style) {
                                return false;
                            }
                        }
                    }
                    InlineNode::EmbeddedMath { .. } => {}
                }
            }
        }
        found
    }

    /// Toggle bold over the selection or typing style.
    pub fn toggle_bold(&mut self) -> bool {
        let all = self.selection_styles_all(|style| style.bold);
        self.apply_run_style_transform(|style| style.bold = !all, "toggle bold")
    }

    /// Toggle italic over the selection or typing style.
    pub fn toggle_italic(&mut self) -> bool {
        let all = self.selection_styles_all(|style| style.italic);
        self.apply_run_style_transform(|style| style.italic = !all, "toggle italic")
    }

    /// Toggle underline over the selection or typing style.
    pub fn toggle_underline(&mut self) -> bool {
        let all = self.selection_styles_all(|style| style.underline);
        self.apply_run_style_transform(|style| style.underline = !all, "toggle underline")
    }

    /// Toggle strikethrough over the selection or typing style.
    pub fn toggle_strikethrough(&mut self) -> bool {
        let all = self.selection_styles_all(|style| style.strikethrough);
        self.apply_run_style_transform(|style| style.strikethrough = !all, "toggle strikethrough")
    }

    fn toggle_script(&mut self, script: TextScript) -> bool {
        let all = self.selection_styles_all(|style| style.script == script);
        let target = if all { TextScript::Normal } else { script };
        self.apply_run_style_transform(move |style| style.script = target, "toggle script")
    }

    /// Toggle subscript script formatting.
    pub fn toggle_subscript(&mut self) -> bool {
        self.toggle_script(TextScript::Subscript)
    }

    /// Toggle superscript script formatting.
    pub fn toggle_superscript(&mut self) -> bool {
        self.toggle_script(TextScript::Superscript)
    }

    /// Set the font family for selected runs or typing style.
    pub fn set_font_family(&mut self, family: Option<String>) -> bool {
        let family = family.filter(|name| !name.trim().is_empty());
        self.apply_run_style_transform(move |style| style.font_family = family.clone(), "font")
    }

    /// Set the font size in points for selected runs or typing style.
    pub fn set_font_size(&mut self, size: Option<f32>) -> bool {
        let size = size
            .filter(|size| size.is_finite() && *size > 0.0)
            .map(|size| size.min(MAX_FONT_SIZE_PT));
        self.apply_run_style_transform(move |style| style.font_size = size, "font size")
    }

    /// Set the foreground color for selected runs or typing style.
    pub fn set_color(&mut self, color: Option<String>) -> bool {
        self.apply_run_style_transform(move |style| style.color = color.clone(), "color")
    }

    /// Set the highlight color for selected runs or typing style.
    pub fn set_highlight(&mut self, highlight: Option<String>) -> bool {
        self.apply_run_style_transform(
            move |style| style.highlight = highlight.clone(),
            "highlight",
        )
    }

    fn update_paragraphs<F: Fn(&mut ParagraphStyle)>(&mut self, transform: F) -> bool {
        if self.document.paragraphs.is_empty() {
            return false;
        }
        let before = self.document.clone();
        let (start, end) = self.selection_paragraph_range();
        for paragraph_index in start..=end {
            if let Some(paragraph) = self.document.paragraphs.get_mut(paragraph_index) {
                transform(&mut paragraph.style);
            }
        }
        self.commit_document(before, false)
    }

    /// Set alignment on selected paragraphs.
    pub fn set_alignment(&mut self, alignment: TextAlignment) -> bool {
        self.update_paragraphs(move |style| style.alignment = alignment)
    }

    /// Toggle a bullet or numbered list on selected paragraphs.
    pub fn toggle_list(&mut self, kind: ListKind) -> bool {
        if kind == ListKind::None {
            return self.update_paragraphs(|style| style.list_kind = ListKind::None);
        }
        let (start, end) = self.selection_paragraph_range();
        let all_match = self
            .document
            .paragraphs
            .get(start..=end)
            .is_some_and(|paragraphs| {
                !paragraphs.is_empty() && paragraphs.iter().all(|p| p.style.list_kind == kind)
            });
        let target = if all_match { ListKind::None } else { kind };
        self.update_paragraphs(move |style| style.list_kind = target)
    }

    /// Increase indentation of selected paragraphs.
    pub fn increase_indent(&mut self) -> bool {
        self.update_paragraphs(|style| {
            style.indent_level = style.indent_level.saturating_add(1).min(MAX_INDENT_LEVEL);
        })
    }

    /// Decrease indentation of selected paragraphs.
    pub fn decrease_indent(&mut self) -> bool {
        self.update_paragraphs(|style| style.indent_level = style.indent_level.saturating_sub(1))
    }

    /// Give the marked paragraphs, or the one with the caret, the style
    /// `named` of `styles`.
    pub fn set_named_style(&mut self, named: NamedTextStyle, styles: &TextStyles) -> bool {
        let before = self.document.clone();
        let (start, end) = self.selection_paragraph_range();
        let new = styles.get(named);
        for paragraph in (self.document.paragraphs.iter_mut())
            .take(end + 1)
            .skip(start)
        {
            let old = styles.get(paragraph.style.style_name);
            new.apply(paragraph, &old);
            merge_adjacent_runs(paragraph);
        }
        let script = self.typing_style.script;
        self.typing_style = TextRunStyle {
            script,
            ..new.format
        };
        self.commit_document(before, false)
    }

    /// Set the color behind the whole text block.
    pub fn set_background(&mut self, color: Option<String>) -> bool {
        let before = self.document.clone();
        self.document.background = color;
        self.commit_document(before, false)
    }

    /// Clear character and paragraph formatting across the selection, and the
    /// background once no other paragraph keeps its formatting.
    pub fn clear_formatting(&mut self) -> bool {
        let before = self.document.clone();
        let (start, end) = self.selection_paragraph_range();
        for paragraph_index in start..=end {
            let Some(paragraph) = self.document.paragraphs.get_mut(paragraph_index) else {
                continue;
            };
            paragraph.style = ParagraphStyle::default();
            for inline in &mut paragraph.inlines {
                match inline {
                    InlineNode::Run { style, .. } => *style = TextRunStyle::default(),
                    InlineNode::Hyperlink { runs, .. } => {
                        for run in runs {
                            run.style = TextRunStyle::default();
                        }
                    }
                    InlineNode::EmbeddedMath { .. } => {}
                }
            }
            merge_adjacent_runs(paragraph);
        }
        if start == 0 && end + 1 >= self.document.paragraphs.len() {
            self.document.background = None;
        }
        self.typing_style = TextRunStyle::default();
        self.selection = self.clamp_selection(self.selection);
        self.commit_document(before, false)
    }

    /// Dispatch a formatting action.
    pub fn apply_action(&mut self, action: &TextFormatAction) -> bool {
        match action {
            TextFormatAction::ToggleBold => self.toggle_bold(),
            TextFormatAction::ToggleItalic => self.toggle_italic(),
            TextFormatAction::ToggleUnderline => self.toggle_underline(),
            TextFormatAction::ToggleStrikethrough => self.toggle_strikethrough(),
            TextFormatAction::ToggleSubscript => self.toggle_subscript(),
            TextFormatAction::ToggleSuperscript => self.toggle_superscript(),
            TextFormatAction::SetFontFamily(family) => self.set_font_family(family.clone()),
            TextFormatAction::SetFontSize(size) => self.set_font_size(*size),
            TextFormatAction::SetColor(color) => self.set_color(color.clone()),
            TextFormatAction::SetHighlight(highlight) => self.set_highlight(highlight.clone()),
            TextFormatAction::SetBackground(color) => self.set_background(color.clone()),
            TextFormatAction::SetAlignment(alignment) => self.set_alignment(*alignment),
            TextFormatAction::ToggleList(kind) => self.toggle_list(*kind),
            TextFormatAction::IncreaseIndent => self.increase_indent(),
            TextFormatAction::DecreaseIndent => self.decrease_indent(),
            TextFormatAction::SetNamedStyle(style, styles) => self.set_named_style(*style, styles),
            TextFormatAction::ClearFormatting => self.clear_formatting(),
        }
    }

    /// Find the embedded math node id at `position` (adjacent to its marker).
    pub fn embedded_math_id_at(&self, position: RichTextPosition) -> Option<u64> {
        let position = self.clamp_position(position);
        let paragraph = self.document.paragraphs.get(position.paragraph)?;
        let mut running = 0usize;
        for inline in &paragraph.inlines {
            let len = inline_flat_len(inline);
            if let InlineNode::EmbeddedMath { id, .. } = inline
                && (position.offset == running || position.offset == running + len)
            {
                return Some(*id);
            }
            running += len;
        }
        None
    }

    /// Locate an embedded math node by id -> `(paragraph, inline, flat_start)`.
    fn find_embedded_math(&self, id: u64) -> Option<(usize, usize, usize)> {
        for (paragraph_index, paragraph) in self.document.paragraphs.iter().enumerate() {
            let mut running = 0usize;
            for (inline_index, inline) in paragraph.inlines.iter().enumerate() {
                let len = inline_flat_len(inline);
                if let InlineNode::EmbeddedMath { id: node_id, .. } = inline
                    && *node_id == id
                {
                    return Some((paragraph_index, inline_index, running));
                }
                running += len;
            }
        }
        None
    }

    /// Insert a new inline embedded math node at the caret, replacing any
    /// selection.
    pub fn insert_embedded_math(&mut self, id: u64, statement: Statement) -> bool {
        if self.find_embedded_math(id).is_some() {
            return false;
        }
        self.incomplete_embedded.remove(&id);
        let before = self.snapshot();
        self.delete_selection_raw();
        let caret = self.clamp_position(self.selection.focus);
        ensure_paragraph_boundary(&mut self.document.paragraphs[caret.paragraph], caret.offset);
        let paragraph = &mut self.document.paragraphs[caret.paragraph];
        let mut running = 0usize;
        let mut inline_index = paragraph.inlines.len();
        for (index, inline) in paragraph.inlines.iter().enumerate() {
            if running == caret.offset {
                inline_index = index;
                break;
            }
            running += inline_flat_len(inline);
        }
        paragraph.inlines.insert(
            inline_index,
            InlineNode::EmbeddedMath {
                id,
                statement,
                display_only: false,
            },
        );
        let after = RichTextPosition::new(caret.paragraph, caret.offset + EMBEDDED_MATH_MARKER_LEN);
        self.selection = self.clamp_selection(RichTextSelection::caret(after));
        self.sync_typing_style_from_caret();
        self.commit(before, false)
    }

    /// Insert an inline embedded math node and immediately enter its source
    /// editor with `source` selected.
    pub fn insert_embedded_math_with_source(
        &mut self,
        id: u64,
        statement: Statement,
        source: &str,
    ) -> bool {
        if !self.insert_embedded_math(id, statement.clone()) {
            return false;
        }
        self.enter_embedded_math_edit(id, source, true)
    }

    /// Insert an empty inline embedded math node and immediately activate the
    /// live 2-D structural editor on its placeholder slot.
    pub fn insert_empty_embedded_math(&mut self, id: u64, fallback: Statement) -> bool {
        if !self.insert_embedded_math(id, fallback.clone()) {
            return false;
        }
        self.embedded_edit = Some(InlineMathEdit {
            id,
            editor: StructEditor::new_empty(),
            parse_error: None,
            select_all: false,
            initial_statement: fallback.clone(),
            last_valid_statement: fallback,
            initial_incomplete_source: None,
        });
        true
    }

    /// Enter source editing for an embedded math node.
    pub fn enter_embedded_math_at_caret(&mut self) -> bool {
        let Some(id) = self.embedded_math_id_at(self.selection.focus) else {
            return false;
        };
        self.enter_embedded_math_edit_from_statement(id, true)
    }

    /// Enter editing for a specific embedded math node from its current
    /// statement, preserving its full 2-D structure.
    pub fn enter_embedded_math_edit_from_statement(&mut self, id: u64, select_all: bool) -> bool {
        let Some(statement) = self
            .document
            .embedded_math()
            .find(|item| item.id == id)
            .map(|item| item.statement.clone())
        else {
            return false;
        };
        let editor = self
            .incomplete_embedded
            .get(&id)
            .and_then(|source| StructEditor::from_source(source).ok())
            .unwrap_or_else(|| StructEditor::from_statement(&statement));
        self.begin_inline_math_edit(id, editor, select_all, statement, None)
    }

    /// Enter editing for a specific embedded math node.
    pub fn enter_embedded_math_edit(&mut self, id: u64, source: &str, select_all: bool) -> bool {
        let Some(statement) = self
            .document
            .embedded_math()
            .find(|item| item.id == id)
            .map(|item| item.statement.clone())
        else {
            return false;
        };
        let (editor, parse_error) = if source.trim().is_empty() {
            (StructEditor::new_empty(), None)
        } else {
            match StructEditor::from_source(source) {
                Ok(editor) => (editor, None),
                Err(error) => (
                    StructEditor::from_statement(&statement),
                    Some(format!("parse error at {}: {}", error.pos, error.message)),
                ),
            }
        };
        self.begin_inline_math_edit(id, editor, select_all, statement, parse_error)
    }

    fn begin_inline_math_edit(
        &mut self,
        id: u64,
        editor: StructEditor,
        select_all: bool,
        statement: Statement,
        parse_error: Option<String>,
    ) -> bool {
        if self.find_embedded_math(id).is_none() {
            return false;
        }
        let initial_incomplete_source = self.incomplete_embedded.get(&id).cloned();
        self.embedded_edit = Some(InlineMathEdit {
            id,
            editor,
            parse_error,
            select_all,
            initial_statement: statement.clone(),
            last_valid_statement: statement,
            initial_incomplete_source,
        });
        true
    }

    /// Borrow the live structural editor for the active inline embedded math.
    pub fn embedded_struct_editor(&self) -> Option<&StructEditor> {
        self.embedded_edit.as_ref().map(|edit| &edit.editor)
    }

    /// Mutably borrow the live structural editor for the active inline
    /// embedded math.
    pub fn embedded_struct_editor_mut(&mut self) -> Option<&mut StructEditor> {
        self.embedded_edit.as_mut().map(|edit| &mut edit.editor)
    }

    /// Exit embedded math editing, committing the last valid structural
    /// statement and moving the text caret after the embedded box.
    pub fn commit_embedded_edit(&mut self) -> bool {
        let Some(edit) = self.embedded_edit.take() else {
            return false;
        };
        let committed = if let Some(statement) = edit.editor.to_statement() {
            self.incomplete_embedded.remove(&edit.id);
            Some(statement)
        } else if let Some(statement) = edit.editor.to_statement_with_placeholders() {
            self.incomplete_embedded
                .insert(edit.id, edit.editor.to_canonical_source());
            Some(statement)
        } else {
            None
        };
        if let Some((paragraph, inline, start)) = self.find_embedded_math(edit.id) {
            if let InlineNode::EmbeddedMath { statement, .. } =
                &mut self.document.paragraphs[paragraph].inlines[inline]
            {
                *statement = committed.unwrap_or(edit.last_valid_statement);
            }
            self.selection = self.clamp_selection(RichTextSelection::caret(RichTextPosition::new(
                paragraph,
                start + EMBEDDED_MATH_MARKER_LEN,
            )));
        }
        self.break_coalescing();
        true
    }

    /// Cancel embedded math editing, restoring the statement that existed
    /// before editing began.
    pub fn cancel_embedded_edit(&mut self) -> bool {
        let Some(edit) = self.embedded_edit.take() else {
            return false;
        };
        match edit.initial_incomplete_source {
            Some(source) => {
                self.incomplete_embedded.insert(edit.id, source);
            }
            None => {
                self.incomplete_embedded.remove(&edit.id);
            }
        }
        if let Some((paragraph, inline, start)) = self.find_embedded_math(edit.id)
            && let InlineNode::EmbeddedMath { statement, .. } =
                &mut self.document.paragraphs[paragraph].inlines[inline]
        {
            *statement = edit.initial_statement;
            self.selection = self.clamp_selection(RichTextSelection::caret(RichTextPosition::new(
                paragraph,
                start + EMBEDDED_MATH_MARKER_LEN,
            )));
        }
        self.break_coalescing();
        true
    }

    /// Replace an embedded math node's statement (used by Find/Replace and
    /// programmatic edits).
    pub fn set_embedded_math_statement(&mut self, id: u64, statement: Statement) -> bool {
        if let Some((paragraph, inline, _)) = self.find_embedded_math(id)
            && let InlineNode::EmbeddedMath {
                statement: current, ..
            } = &mut self.document.paragraphs[paragraph].inlines[inline]
        {
            if *current == statement {
                return false;
            }
            *current = statement;
            self.incomplete_embedded.remove(&id);
            return true;
        }
        false
    }

    /// Canonical source retained for an inline embedded math node whose
    /// current structure still contains unfilled placeholder slots.
    pub fn incomplete_embedded_source(&self, id: u64) -> Option<&str> {
        self.incomplete_embedded.get(&id).map(String::as_str)
    }

    /// Apply a live 2-D structural math action to the inline embedded math
    /// being edited. Returns `true` when the embedded edit state changed (so
    /// callers record one undo step and refresh the live result).
    pub fn apply_embedded_math_action(&mut self, action: MathEditAction) -> bool {
        let (id, new_statement) = {
            let Some(edit) = self.embedded_edit.as_mut() else {
                return false;
            };
            let replacing_all = edit.select_all;
            edit.select_all = false;
            let outcome = if replacing_all
                && matches!(action, MathEditAction::Backspace | MathEditAction::Delete)
            {
                edit.editor = StructEditor::new_empty();
                MathEditOutcome::Changed
            } else {
                if replacing_all && matches!(action, MathEditAction::InsertChar(_)) {
                    edit.editor = StructEditor::new_empty();
                }
                edit.editor.apply(action)
            };
            if outcome == MathEditOutcome::NoOp && !replacing_all {
                return false;
            }
            let id = edit.id;
            match edit.editor.to_statement() {
                Some(statement) => {
                    edit.last_valid_statement = statement.clone();
                    edit.parse_error = None;
                    (id, Some(statement))
                }
                None => (id, None),
            }
        };
        if let Some(statement) = new_statement {
            self.set_embedded_math_statement(id, statement);
        }
        true
    }

    /// Insert text into the inline embedded math being edited using the 2-D
    /// structural editor's character triggers (`x^2=`, `/`, Ctrl+G, etc.).
    pub fn apply_embedded_math_text(&mut self, text: &str) -> bool {
        if text.is_empty() {
            return false;
        }
        let multi = text.chars().count() > 1;
        if multi {
            let can_replace = self.embedded_edit.as_ref().is_some_and(|edit| {
                edit.select_all
                    || matches!(
                        edit.editor.stmt(),
                        MathEditStmt::Bare(MathEditNode::Placeholder)
                    )
            });
            if can_replace
                && let Ok(parsed) =
                    StructEditor::from_source(&crate::struct_editor::raised_digits_as_powers(text))
            {
                let (id, new_statement) = {
                    let Some(edit) = self.embedded_edit.as_mut() else {
                        return false;
                    };
                    edit.select_all = false;
                    edit.editor = parsed;
                    let statement = edit.editor.to_statement();
                    if let Some(statement) = &statement {
                        edit.last_valid_statement = statement.clone();
                        edit.parse_error = None;
                    }
                    (edit.id, statement)
                };
                if let Some(statement) = new_statement {
                    self.set_embedded_math_statement(id, statement);
                }
                return true;
            }
        }
        let mut changed = false;
        for ch in text.chars() {
            if ch == '\n' || ch == '\r' || (multi && ch.is_whitespace()) {
                continue;
            }
            if self.apply_embedded_math_action(MathEditAction::InsertChar(ch)) {
                changed = true;
            }
        }
        changed
    }

    /// Compatibility alias for inserting text into the active inline embedded
    /// math editor.
    pub fn insert_embedded_edit_text(&mut self, text: &str) -> bool {
        self.apply_embedded_math_text(text)
    }

    /// Delete backward inside the active embedded math structural editor.
    pub fn backspace_embedded_edit(&mut self) -> bool {
        self.apply_embedded_math_action(MathEditAction::Backspace)
    }

    /// Delete forward inside the active embedded math structural editor.
    pub fn delete_embedded_edit(&mut self) -> bool {
        self.apply_embedded_math_action(MathEditAction::Delete)
    }

    /// Move the embedded math caret left.
    pub fn move_embedded_edit_left(&mut self, _extend: bool) -> bool {
        let Some(edit) = self.embedded_edit.as_mut() else {
            return false;
        };
        edit.select_all = false;
        edit.editor.apply(MathEditAction::MoveLeft) != MathEditOutcome::NoOp
    }

    /// Move the embedded math caret right.
    pub fn move_embedded_edit_right(&mut self, _extend: bool) -> bool {
        let Some(edit) = self.embedded_edit.as_mut() else {
            return false;
        };
        edit.select_all = false;
        edit.editor.apply(MathEditAction::MoveRight) != MathEditOutcome::NoOp
    }

    /// Move the embedded math caret up through structural slots / lines.
    pub fn move_embedded_edit_up(&mut self, _extend: bool) -> bool {
        let Some(edit) = self.embedded_edit.as_mut() else {
            return false;
        };
        edit.select_all = false;
        edit.editor.apply(MathEditAction::MoveUp) != MathEditOutcome::NoOp
    }

    /// Move the embedded math caret down through structural slots / lines.
    pub fn move_embedded_edit_down(&mut self, _extend: bool) -> bool {
        let Some(edit) = self.embedded_edit.as_mut() else {
            return false;
        };
        edit.select_all = false;
        edit.editor.apply(MathEditAction::MoveDown) != MathEditOutcome::NoOp
    }

    /// Select all source inside the active embedded math editor.
    pub fn select_all_embedded_edit(&mut self) -> bool {
        let Some(edit) = self.embedded_edit.as_mut() else {
            return false;
        };
        while edit.editor.apply(MathEditAction::ShrinkSelection) == MathEditOutcome::Changed {}
        edit.select_all = true;
        true
    }

    /// Selected text inside the active embedded math editor.
    pub fn embedded_selected_source(&self) -> Option<String> {
        let edit = self.embedded_edit.as_ref()?;
        if edit.select_all {
            return Some(edit.editor.to_canonical_source());
        }
        if !edit.editor.cursor().has_selection() {
            return None;
        }
        let path = edit.editor.selected_path();
        edit.editor
            .node_at(&path)
            .map(|node| node.to_canonical_source())
    }

    /// Cut the selected text from the active embedded math editor.
    pub fn cut_embedded_selection(&mut self) -> Option<String> {
        let copied = self.embedded_selected_source()?;
        let select_all = self
            .embedded_edit
            .as_ref()
            .is_some_and(|edit| edit.select_all);
        if select_all {
            let Some(edit) = self.embedded_edit.as_mut() else {
                return Some(copied);
            };
            edit.select_all = false;
            edit.editor = StructEditor::new_empty();
            return Some(copied);
        }
        self.apply_embedded_math_action(MathEditAction::Backspace);
        Some(copied)
    }

    /// Set the caret in the active embedded math editor (`0` = start, any
    /// other value = end).
    pub fn set_embedded_edit_caret(&mut self, offset: usize) -> bool {
        let Some(edit) = self.embedded_edit.as_mut() else {
            return false;
        };
        edit.select_all = false;
        let action = if offset == 0 {
            MathEditAction::MoveLeft
        } else {
            MathEditAction::MoveRight
        };
        let mut changed = false;
        while edit.editor.apply(action) != MathEditOutcome::NoOp {
            changed = true;
        }
        changed
    }

    /// Move the caret in the active embedded math editor to a clicked layout
    /// point (in the embedded box's local layout coordinates).
    pub fn place_embedded_cursor_at_point(
        &mut self,
        point: Point,
        slot_map: &crate::struct_editor::SlotMap,
        shaper: &dyn mathcrab_render::TextShaper,
    ) -> bool {
        let Some(edit) = self.embedded_edit.as_mut() else {
            return false;
        };
        edit.select_all = false;
        edit.editor.place_cursor_at_point(point, slot_map, shaper)
    }

    fn hyperlink_at_offset(paragraph: &Paragraph, offset: usize) -> Option<String> {
        let mut running = 0usize;
        for inline in &paragraph.inlines {
            let len = inline_flat_len(inline);
            let start = running;
            let end = running + len;
            if let InlineNode::Hyperlink { url, .. } = inline
                && offset >= start
                && offset <= end
            {
                return Some(url.clone());
            }
            running = end;
        }
        None
    }

    /// Range of the existing hyperlink touched by the current selection or
    /// caret, together with its URL, expanded to cover a partial selection
    /// inside the link.
    pub fn hyperlink_edit_target(&self) -> Option<(String, RichTextPosition, RichTextPosition)> {
        let start = self.selection.start();
        let end = self.selection.end();
        if start.paragraph != end.paragraph {
            return None;
        }
        let paragraph = self.document.paragraphs.get(start.paragraph)?;
        let mut running = 0usize;
        for inline in &paragraph.inlines {
            let len = inline_flat_len(inline);
            let inline_start = running;
            let inline_end = running + len;
            running = inline_end;
            if let InlineNode::Hyperlink { url, .. } = inline {
                let hit = if self.selection.is_empty() {
                    start.offset >= inline_start && start.offset <= inline_end
                } else {
                    start.offset < inline_end && end.offset > inline_start
                };
                if hit {
                    let from = start.offset.min(inline_start);
                    let to = end.offset.max(inline_end);
                    return Some((
                        url.clone(),
                        RichTextPosition::new(start.paragraph, from),
                        RichTextPosition::new(start.paragraph, to),
                    ));
                }
            }
        }
        None
    }

    /// Existing hyperlink `(url, text)` at the caret/selection start, if any.
    pub fn hyperlink_at_caret(&self) -> Option<(String, String)> {
        let pos = self.selection.start();
        let paragraph = self.document.paragraphs.get(pos.paragraph)?;
        let mut running = 0usize;
        for inline in &paragraph.inlines {
            let len = inline_flat_len(inline);
            let start = running;
            let end = running + len;
            if let InlineNode::Hyperlink { url, runs } = inline
                && pos.offset >= start
                && pos.offset <= end
            {
                let text: String = runs.iter().map(|run| run.text.as_str()).collect();
                return Some((url.clone(), text));
            }
            running = end;
        }
        None
    }

    /// Apply a hyperlink to the selection (or insert a link at a collapsed
    /// caret). Returns `Ok` on success.
    pub fn apply_hyperlink(&mut self, url: &str, display_text: Option<&str>) -> Result<(), String> {
        let url = url.trim();
        validate_hyperlink_url(url)?;
        if self.embedded_edit.is_some() {
            return Err("Finish editing embedded math before inserting a link".to_string());
        }
        let before = self.document.clone();
        if self.selection.is_empty() {
            let caret = self.clamp_position(self.selection.focus);
            let text = display_text
                .map(str::to_string)
                .filter(|text| !text.is_empty())
                .unwrap_or_else(|| url.to_string());
            ensure_paragraph_boundary(&mut self.document.paragraphs[caret.paragraph], caret.offset);
            let paragraph = &mut self.document.paragraphs[caret.paragraph];
            let mut running = 0usize;
            let mut inline_index = paragraph.inlines.len();
            for (index, inline) in paragraph.inlines.iter().enumerate() {
                if running == caret.offset {
                    inline_index = index;
                    break;
                }
                running += inline_flat_len(inline);
            }
            let run = TextRun::new(text.clone(), self.typing_style.clone());
            paragraph.inlines.insert(
                inline_index,
                InlineNode::hyperlink(url.to_string(), vec![run]),
            );
            merge_adjacent_runs(paragraph);
            let after = RichTextPosition::new(caret.paragraph, caret.offset + text.len());
            self.selection = self.clamp_selection(RichTextSelection::caret(after));
            self.commit_document(before, false);
            return Ok(());
        }
        let start = self.selection.start();
        let end = self.selection.end();
        if start.paragraph != end.paragraph {
            return Err("Hyperlinks cannot span multiple paragraphs".to_string());
        }
        let paragraph = &self.document.paragraphs[start.paragraph];
        let flat = paragraph_flat_text(paragraph);
        let from = start.offset.min(flat.len());
        let to = end.offset.min(flat.len());
        if from >= to {
            return Err("Select text to link".to_string());
        }
        if flat[from..to].contains(EMBEDDED_MATH_MARKER) {
            return Err("Hyperlinks cannot include embedded math".to_string());
        }
        let selected = flat[from..to].to_string();
        let replacement = display_text
            .map(str::to_string)
            .filter(|text| !text.is_empty() && *text != selected);
        let style_at_start = style_at_paragraph_offset(paragraph, from).unwrap_or_default();
        let saved_typing = self.typing_style.clone();
        if let Some(text) = replacement {
            let next_len = text.len();
            self.selection = RichTextSelection::range(
                RichTextPosition::new(start.paragraph, from),
                RichTextPosition::new(start.paragraph, to),
            );
            self.delete_selection_raw();
            self.typing_style = style_at_start;
            self.insert_text_merged(&text);
            self.selection = RichTextSelection::range(
                RichTextPosition::new(start.paragraph, from),
                RichTextPosition::new(start.paragraph, from + next_len),
            );
        } else {
            self.selection = RichTextSelection::range(
                RichTextPosition::new(start.paragraph, from),
                RichTextPosition::new(start.paragraph, to),
            );
        }
        self.typing_style = saved_typing;
        self.wrap_selection_in_hyperlink(url);
        self.commit_document(before, false);
        Ok(())
    }

    fn wrap_selection_in_hyperlink(&mut self, url: &str) {
        let start = self.selection.start();
        let end = self.selection.end();
        if start.paragraph != end.paragraph {
            return;
        }
        let paragraph_index = start.paragraph;
        let paragraph = &mut self.document.paragraphs[paragraph_index];
        let from = start.offset;
        let to = end.offset;
        ensure_paragraph_boundary(paragraph, from);
        ensure_paragraph_boundary(paragraph, to);
        let mut running = 0usize;
        let mut selected_runs: Vec<TextRun> = Vec::new();
        let mut kept: Vec<InlineNode> = Vec::new();
        let mut insert_at: Option<usize> = None;
        for inline in paragraph.inlines.drain(..) {
            let len = inline_flat_len(&inline);
            let inline_start = running;
            let inline_end = running + len;
            running = inline_end;
            if inline_start >= from && inline_end <= to {
                if insert_at.is_none() {
                    insert_at = Some(kept.len());
                }
                match inline {
                    InlineNode::Run { text, style } => {
                        selected_runs.push(TextRun::new(text, style));
                    }
                    InlineNode::Hyperlink { url: old_url, runs } => {
                        // Re-wrap runs under the new URL.
                        let _ = old_url;
                        selected_runs.extend(runs);
                    }
                    InlineNode::EmbeddedMath { .. } => {}
                }
            } else {
                kept.push(inline);
            }
        }
        if !selected_runs.is_empty() {
            let at = insert_at.unwrap_or(kept.len());
            kept.insert(
                at.min(kept.len()),
                InlineNode::hyperlink(url.to_string(), merge_runs(&selected_runs)),
            );
        }
        paragraph.inlines = kept;
        merge_adjacent_runs(paragraph);
        self.selection = self.clamp_selection(RichTextSelection::caret(end));
    }

    /// Remove hyperlinks intersecting the selection or at the caret.
    pub fn remove_hyperlink(&mut self) -> bool {
        let before = self.document.clone();
        let (paragraph_index, mut from, mut to) = if self.selection.is_empty() {
            let pos = self.clamp_position(self.selection.focus);
            let Some(paragraph) = self.document.paragraphs.get(pos.paragraph) else {
                return false;
            };
            let mut running = 0usize;
            let mut found = None;
            for inline in &paragraph.inlines {
                let len = inline_flat_len(inline);
                if matches!(inline, InlineNode::Hyperlink { .. })
                    && pos.offset >= running
                    && pos.offset <= running + len
                {
                    found = Some((running, running + len));
                    break;
                }
                running += len;
            }
            let Some((from, to)) = found else {
                return false;
            };
            (pos.paragraph, from, to)
        } else {
            let start = self.selection.start();
            let end = self.selection.end();
            if start.paragraph != end.paragraph {
                return false;
            }
            (start.paragraph, start.offset, end.offset)
        };
        if from >= to {
            return false;
        }
        let paragraph = &mut self.document.paragraphs[paragraph_index];
        ensure_paragraph_boundary(paragraph, from);
        ensure_paragraph_boundary(paragraph, to);
        from = from.min(paragraph_flat_len(paragraph));
        to = to.min(paragraph_flat_len(paragraph));
        let mut running = 0usize;
        let mut changed = false;
        let mut kept: Vec<InlineNode> = Vec::new();
        for inline in paragraph.inlines.drain(..) {
            let len = inline_flat_len(&inline);
            let inline_start = running;
            let inline_end = running + len;
            running = inline_end;
            if inline_start >= from
                && inline_end <= to
                && let InlineNode::Hyperlink { runs, .. } = inline
            {
                changed = true;
                for run in runs {
                    kept.push(InlineNode::Run {
                        text: run.text,
                        style: run.style,
                    });
                }
            } else {
                kept.push(inline);
            }
        }
        paragraph.inlines = kept;
        merge_adjacent_runs(paragraph);
        if changed {
            self.selection = self.clamp_selection(RichTextSelection::caret(RichTextPosition::new(
                paragraph_index,
                from,
            )));
            self.commit_document(before, false)
        } else {
            false
        }
    }

    /// Allocate the next free embedded math id in this document.
    pub fn next_embedded_math_id(&self) -> u64 {
        self.document
            .embedded_math()
            .map(|item| item.id)
            .max()
            .unwrap_or(0)
            .saturating_add(1)
    }

    /// Replace an arbitrary normalized range with plain text (used by Find &
    /// Replace). Preserves the style of the run at the range start.
    pub fn replace_range(
        &mut self,
        start: RichTextPosition,
        end: RichTextPosition,
        replacement: &str,
    ) -> bool {
        let start = self.clamp_position(start);
        let end = self.clamp_position(end);
        if start >= end {
            return false;
        }
        let before = self.document.clone();
        if start.paragraph == end.paragraph
            && !replacement.contains('\n')
            && let Some(paragraph) = self.document.paragraphs.get_mut(start.paragraph)
            && replace_within_hyperlink(
                paragraph,
                start.offset,
                end.offset,
                replacement,
                &self.typing_style,
            )
        {
            let caret = RichTextPosition::new(start.paragraph, start.offset + replacement.len());
            self.selection = self.clamp_selection(RichTextSelection::caret(caret));
            self.sync_typing_style_from_caret();
            return self.commit_document(before, false);
        }
        let style = self
            .document
            .paragraphs
            .get(start.paragraph)
            .and_then(|paragraph| style_at_paragraph_offset(paragraph, start.offset))
            .unwrap_or_else(|| self.typing_style.clone());
        self.selection = RichTextSelection::range(start, end);
        let saved_typing = self.typing_style.clone();
        self.delete_selection_raw();
        self.typing_style = style;
        self.insert_text_merged(replacement);
        self.typing_style = saved_typing;
        self.commit_document(before, false)
    }

    /// Replace a flat byte range inside one paragraph with plain text,
    /// preserving the style at the range start.
    pub fn replace_paragraph_range(
        &mut self,
        paragraph: usize,
        start: usize,
        end: usize,
        replacement: &str,
    ) -> bool {
        self.replace_range(
            RichTextPosition::new(paragraph, start),
            RichTextPosition::new(paragraph, end),
            replacement,
        )
    }
}

impl Default for RichTextEditor {
    fn default() -> Self {
        Self::new(RichTextDocument::from_plain_text(""))
    }
}

// ---------------------------------------------------------------------------
// Proportional layout
// ---------------------------------------------------------------------------

struct TextPiece {
    inline: usize,
    run: Option<usize>,
    flat_start: usize,
    text: String,
    style: TextRunStyle,
    url: Option<String>,
}

enum Piece {
    Text(TextPiece),
    LineBreak {
        flat_start: usize,
    },
    Embedded {
        inline: usize,
        flat_start: usize,
        id: u64,
        statement: Statement,
        result_text: Option<String>,
        metrics: EmbeddedMathMetrics,
    },
}

fn push_text_pieces(
    pieces: &mut Vec<Piece>,
    inline: usize,
    run: Option<usize>,
    text: &str,
    style: TextRunStyle,
    url: Option<String>,
    flat_start: usize,
) {
    let mut cursor = 0usize;
    loop {
        let newline = text[cursor..].find('\n').map(|offset| cursor + offset);
        let end = newline.unwrap_or(text.len());
        if end > cursor {
            pieces.push(Piece::Text(TextPiece {
                inline,
                run,
                flat_start: flat_start + cursor,
                text: text[cursor..end].to_string(),
                style: style.clone(),
                url: url.clone(),
            }));
        }
        match newline {
            Some(at) => {
                pieces.push(Piece::LineBreak {
                    flat_start: flat_start + at,
                });
                cursor = at + 1;
            }
            None => break,
        }
    }
}

struct RawSegment {
    kind: RichTextSegmentKind,
    flat_start: usize,
    flat_end: usize,
    x: f32,
    width: f32,
    font_size: f32,
    ascent: f32,
    descent: f32,
    baseline_shift: f32,
    boundaries: Vec<RichTextBoundary>,
    spaces_total: usize,
}

impl RawSegment {
    fn as_segment(&self, baseline: f32, extra_space: f32) -> RichTextSegment {
        RichTextSegment {
            kind: self.kind.clone(),
            flat_start: self.flat_start,
            flat_end: self.flat_end,
            x: self.x,
            width: self.width,
            font_size: self.font_size,
            baseline: baseline - self.baseline_shift,
            extra_space,
            boundaries: self.boundaries.clone(),
        }
    }
}

struct RawLine {
    segments: Vec<RawSegment>,
    ascent: f32,
    descent: f32,
    spaces_total: usize,
    flat_start: usize,
    flat_end: usize,
    width: f32,
}

impl RawLine {
    fn new() -> Self {
        Self {
            segments: Vec::new(),
            ascent: 0.0,
            descent: 0.0,
            spaces_total: 0,
            flat_start: 0,
            flat_end: 0,
            width: 0.0,
        }
    }
}

fn resolve_run_font<'a>(style: &'a TextRunStyle, base_font_size: f32) -> RunFont<'a> {
    RunFont {
        family: style.font_family.as_deref(),
        size_pt: effective_font_size(style, base_font_size),
        bold: style.bold,
        italic: style.italic,
    }
}

fn measure_text_chunk(
    measurer: &dyn RichTextMeasurer,
    text: &str,
    style: &TextRunStyle,
    base_font_size: f32,
) -> f32 {
    let value = measurer.measure_text(text, &resolve_run_font(style, base_font_size));
    if value.is_finite() {
        value.max(0.0)
    } else {
        0.0
    }
}

fn build_text_segment(
    measurer: &dyn RichTextMeasurer,
    piece: &TextPiece,
    chunk_start: usize,
    chunk_end: usize,
    x: f32,
    base_font_size: f32,
    caret_stops: bool,
) -> RawSegment {
    let chunk = &piece.text[chunk_start..chunk_end];
    let font = resolve_run_font(&piece.style, base_font_size);
    let width = measure_text_chunk(measurer, chunk, &piece.style, base_font_size);
    let mut boundaries = Vec::new();
    let mut spaces = 0usize;
    let mut previous = 0usize;
    for boundary in grapheme_boundaries(chunk) {
        let cluster = &chunk[previous..boundary];
        if !cluster.is_empty() && cluster.chars().all(char::is_whitespace) {
            spaces += 1;
        }
        previous = boundary;
        if !caret_stops {
            continue;
        }
        let rel_x = if boundary == 0 {
            0.0
        } else {
            measure_text_chunk(measurer, &chunk[..boundary], &piece.style, base_font_size)
        };
        boundaries.push(RichTextBoundary {
            flat_offset: piece.flat_start + chunk_start + boundary,
            rel_x,
            spaces_before: spaces,
        });
    }
    let original_size = piece
        .style
        .font_size
        .filter(|size| size.is_finite() && *size > 0.0)
        .unwrap_or(base_font_size);
    let shift = script_baseline_shift(&piece.style, base_font_size);
    let shift_abs = shift.abs();
    let ascent = font.size_pt * 0.8 + if shift > 0.0 { shift_abs } else { 0.0 };
    let descent = font.size_pt * 0.2 + if shift < 0.0 { shift_abs } else { 0.0 };
    let _ = original_size;
    RawSegment {
        kind: RichTextSegmentKind::Text {
            inline: piece.inline,
            run: piece.run,
            text: chunk.to_string(),
            style: piece.style.clone(),
            url: piece.url.clone(),
        },
        flat_start: piece.flat_start + chunk_start,
        flat_end: piece.flat_start + chunk_end,
        x,
        width,
        font_size: font.size_pt,
        ascent,
        descent,
        baseline_shift: shift,
        boundaries,
        spaces_total: spaces,
    }
}

/// End of the longest run of `graphemes` after `start` that surely fits into
/// `limit`, found with few measurements.
///
/// Kerning and ligatures can make a longer text slightly narrower, so the run
/// ends one em early and the caller measures the graphemes after it.
fn surely_fitting_end(
    measurer: &dyn RichTextMeasurer,
    piece: &TextPiece,
    graphemes: &[usize],
    start: usize,
    limit: f32,
    base_font_size: f32,
) -> usize {
    let limit = limit - resolve_run_font(&piece.style, base_font_size).size_pt;
    let fits = |end: usize| {
        measure_text_chunk(
            measurer,
            &piece.text[start..end],
            &piece.style,
            base_font_size,
        ) <= limit
    };
    if fits(piece.text.len()) {
        return piece.text.len();
    }
    let ends = &graphemes[graphemes.partition_point(|&end| end <= start)..];
    match ends.partition_point(|&end| fits(end)) {
        0 => start,
        count => ends[count - 1],
    }
}

/// Lay out a rich text document with exact proportional glyph metrics.
pub fn layout_rich_text(
    document: &RichTextDocument,
    wrap_width: f32,
    base_font_size: f32,
    measurer: &dyn RichTextMeasurer,
    options: &RichTextLayoutOptions,
) -> RichTextLayout {
    let base_font_size = if base_font_size.is_finite() && base_font_size > 0.0 {
        base_font_size
    } else {
        DEFAULT_RICH_TEXT_FONT_SIZE
    };
    let wrap_width = if wrap_width.is_finite() && wrap_width > 0.0 {
        wrap_width
    } else {
        f32::MAX
    };
    let mut lines: Vec<RichTextLine> = Vec::new();
    let mut y = 0.0_f32;
    let mut max_width = 0.0_f32;
    let mut number_counters: BTreeMap<u8, usize> = BTreeMap::new();

    for (paragraph_index, paragraph) in document.paragraphs.iter().enumerate() {
        // Justification spreads words using the stops at their edges.
        let caret_stops =
            !options.skip_caret_stops || paragraph.style.alignment == TextAlignment::Justify;
        // Numbered/bullet marker.
        let marker_text = match paragraph.style.list_kind {
            ListKind::Bullet => {
                number_counters.clear();
                Some("•".to_string())
            }
            ListKind::Numbered => {
                let counter = number_counters
                    .entry(paragraph.style.indent_level)
                    .or_insert(0);
                *counter += 1;
                Some(format!("{counter}."))
            }
            ListKind::None => {
                number_counters.clear();
                None
            }
        };
        let paragraph_left = paragraph.style.left_indent_pt.max(0.0)
            + paragraph.style.indent_level as f32 * INDENT_STEP_PT;
        let text_left = if marker_text.is_some() {
            paragraph_left + LIST_INDENT_PT
        } else {
            paragraph_left
        };
        let available = (wrap_width - text_left).max(1.0);

        // Runs without their own size inherit the paragraph's named style, as
        // the HTML and RTF exports do.
        let look = TextStyle::built_in(paragraph.style.style_name);
        let base_font_size = look.format.font_size.unwrap_or(base_font_size);
        let resolve = |style: &TextRunStyle| {
            let mut style = style.clone();
            look.complete(&mut style);
            style
        };

        // Build inline pieces.
        let mut pieces: Vec<Piece> = Vec::new();
        let mut running = 0usize;
        for (inline_index, inline) in paragraph.inlines.iter().enumerate() {
            match inline {
                InlineNode::Run { text, style } => {
                    if !text.is_empty() {
                        push_text_pieces(
                            &mut pieces,
                            inline_index,
                            None,
                            text,
                            resolve(style),
                            None,
                            running,
                        );
                    }
                    running += text.len();
                }
                InlineNode::Hyperlink { url, runs } => {
                    for (run_index, run) in runs.iter().enumerate() {
                        if !run.text.is_empty() {
                            push_text_pieces(
                                &mut pieces,
                                inline_index,
                                Some(run_index),
                                &run.text,
                                resolve(&run.style),
                                Some(url.clone()),
                                running,
                            );
                        }
                        running += run.text.len();
                    }
                }
                InlineNode::EmbeddedMath { id, statement, .. } => {
                    let result_text = options.embedded_results.get(id).cloned();
                    // The result text brings its own equals sign.
                    let statement = &match statement {
                        Statement::SymbolicChain { base, symbolic, .. } => {
                            base.as_ref().clone().with_symbolic(symbolic.clone(), None)
                        }
                        Statement::ShownDefinition { base, .. } => base.as_ref().clone(),
                        other => other.clone(),
                    };
                    let mut metrics = measurer.measure_embedded_math(
                        statement,
                        result_text.as_deref(),
                        base_font_size,
                    );
                    if let Some(active) = &options.active_embedded
                        && active.id == *id
                    {
                        metrics = active.metrics;
                    }
                    pieces.push(Piece::Embedded {
                        inline: inline_index,
                        flat_start: running,
                        id: *id,
                        statement: statement.clone(),
                        result_text,
                        metrics,
                    });
                    running += EMBEDDED_MATH_MARKER_LEN;
                }
            }
        }

        // Wrap pieces into raw lines.
        let mut raw_lines: Vec<RawLine> = Vec::new();
        let mut current = RawLine::new();
        let mut current_x = 0.0_f32;
        let mut current_has_content = false;

        let flush_line = |current: &mut RawLine,
                          current_x: &mut f32,
                          current_has_content: &mut bool,
                          raw_lines: &mut Vec<RawLine>| {
            let mut line = std::mem::replace(current, RawLine::new());
            if line.ascent < base_font_size * 0.82 {
                line.ascent = base_font_size * 0.82;
            }
            if line.descent < base_font_size * 0.25 {
                line.descent = base_font_size * 0.25;
            }
            raw_lines.push(line);
            *current_x = 0.0;
            *current_has_content = false;
        };

        for piece in &pieces {
            match piece {
                Piece::Text(text_piece) => {
                    let style = &text_piece.style;
                    let graphemes = grapheme_boundaries(&text_piece.text);
                    if graphemes.len() <= 1 {
                        continue;
                    }
                    let mut chunk_start = 0usize;
                    let mut last_space_end: Option<usize> = None;
                    let fitting_end = |start: usize, x: f32| {
                        surely_fitting_end(
                            measurer,
                            text_piece,
                            &graphemes,
                            start,
                            available - x,
                            base_font_size,
                        )
                    };
                    let mut fits_until = fitting_end(chunk_start, current_x);
                    for window in graphemes.windows(2) {
                        let g_start = window[0];
                        let g_end = window[1];
                        let grapheme = &text_piece.text[g_start..g_end];
                        let has_content = current_has_content || g_start > chunk_start;
                        let overflows = || {
                            let candidate_width = measure_text_chunk(
                                measurer,
                                &text_piece.text[chunk_start..g_end],
                                style,
                                base_font_size,
                            );
                            current_x + candidate_width > available
                        };
                        if g_end > fits_until && has_content && overflows() {
                            let break_at = last_space_end
                                .take()
                                .filter(|end| *end > chunk_start)
                                .unwrap_or(g_start);
                            if break_at > chunk_start {
                                let segment = build_text_segment(
                                    measurer,
                                    text_piece,
                                    chunk_start,
                                    break_at,
                                    current_x,
                                    base_font_size,
                                    caret_stops,
                                );
                                if !current_has_content {
                                    current.flat_start = segment.flat_start;
                                } else {
                                    current.flat_start = current.flat_start.min(segment.flat_start);
                                }
                                current.flat_end = current.flat_end.max(segment.flat_end);
                                current.ascent = current.ascent.max(segment.ascent);
                                current.descent = current.descent.max(segment.descent);
                                current.spaces_total += segment.spaces_total;
                                current_x += segment.width;
                                current.width = current_x;
                                current.segments.push(segment);
                                current_has_content = true;
                            }
                            flush_line(
                                &mut current,
                                &mut current_x,
                                &mut current_has_content,
                                &mut raw_lines,
                            );
                            chunk_start = break_at;
                            last_space_end = None;
                            fits_until = fitting_end(chunk_start, current_x);
                        }
                        if grapheme.chars().all(char::is_whitespace) && g_end > chunk_start {
                            last_space_end = Some(g_end);
                        }
                    }
                    if text_piece.text.len() > chunk_start {
                        let segment = build_text_segment(
                            measurer,
                            text_piece,
                            chunk_start,
                            text_piece.text.len(),
                            current_x,
                            base_font_size,
                            caret_stops,
                        );
                        if !current_has_content {
                            current.flat_start = segment.flat_start;
                        } else {
                            current.flat_start = current.flat_start.min(segment.flat_start);
                        }
                        current.flat_end = current.flat_end.max(segment.flat_end);
                        current.ascent = current.ascent.max(segment.ascent);
                        current.descent = current.descent.max(segment.descent);
                        current.spaces_total += segment.spaces_total;
                        current_x += segment.width;
                        current.width = current_x;
                        current.segments.push(segment);
                        current_has_content = true;
                    }
                }
                Piece::LineBreak { flat_start } => {
                    if current.segments.is_empty() {
                        current.flat_start = *flat_start;
                        current.flat_end = *flat_start;
                        current.width = 0.0;
                    }
                    flush_line(
                        &mut current,
                        &mut current_x,
                        &mut current_has_content,
                        &mut raw_lines,
                    );
                }
                Piece::Embedded {
                    inline,
                    flat_start,
                    id,
                    statement,
                    result_text,
                    metrics,
                } => {
                    if current_has_content && current_x + metrics.width > available {
                        flush_line(
                            &mut current,
                            &mut current_x,
                            &mut current_has_content,
                            &mut raw_lines,
                        );
                    }
                    if !current_has_content {
                        current.flat_start = *flat_start;
                    } else {
                        current.flat_start = current.flat_start.min(*flat_start);
                    }
                    current.flat_end = current.flat_end.max(*flat_start + EMBEDDED_MATH_MARKER_LEN);
                    let ascent = metrics.baseline.max(base_font_size * 0.82);
                    let descent = (metrics.height - metrics.baseline).max(base_font_size * 0.25);
                    current.ascent = current.ascent.max(ascent);
                    current.descent = current.descent.max(descent);
                    current.segments.push(RawSegment {
                        kind: RichTextSegmentKind::EmbeddedMath {
                            flat_start: *flat_start,
                            inline: *inline,
                            id: *id,
                            statement: statement.clone(),
                            result_text: result_text.clone(),
                            metrics: *metrics,
                        },
                        flat_start: *flat_start,
                        flat_end: *flat_start + EMBEDDED_MATH_MARKER_LEN,
                        x: current_x,
                        width: metrics.width,
                        font_size: base_font_size,
                        ascent,
                        descent,
                        baseline_shift: 0.0,
                        boundaries: Vec::new(),
                        spaces_total: 0,
                    });
                    current_x += metrics.width;
                    current.width = current_x;
                    current_has_content = true;
                }
            }
        }
        if current_has_content || current.segments.is_empty() {
            flush_line(
                &mut current,
                &mut current_x,
                &mut current_has_content,
                &mut raw_lines,
            );
        }
        if raw_lines.is_empty() {
            raw_lines.push(RawLine::new());
        }

        let marker_width = marker_text.as_deref().map_or(0.0, |marker| {
            measure_text_chunk(
                measurer,
                marker,
                &TextRunStyle {
                    bold: true,
                    ..TextRunStyle::default()
                },
                base_font_size,
            )
        });
        let line_count = raw_lines.len();
        for (line_index, mut raw) in raw_lines.into_iter().enumerate() {
            let is_last = line_index + 1 == line_count;
            let line_width = raw.width;
            let line_left = if line_index == 0 {
                text_left + paragraph.style.text_indent_pt
            } else {
                text_left
            };
            let (align_x, extra_space) = match paragraph.style.alignment {
                TextAlignment::Left => (line_left, 0.0),
                TextAlignment::Center => {
                    (line_left + ((available - line_width).max(0.0) / 2.0), 0.0)
                }
                TextAlignment::Right => (line_left + (available - line_width).max(0.0), 0.0),
                TextAlignment::Justify => {
                    if !is_last && raw.spaces_total > 0 && available > line_width {
                        let extra = (available - line_width) / raw.spaces_total as f32;
                        for segment in &mut raw.segments {
                            segment.x += line_left;
                            // Extra spacing is carried in the segment's
                            // `extra_space` field below.
                            let _ = segment;
                        }
                        // Rebuild x offsets with extra spacing applied below.
                        let mut x = line_left;
                        for segment in &mut raw.segments {
                            segment.x = x;
                            let extra_total = match &segment.kind {
                                RichTextSegmentKind::Text { .. } => segment
                                    .boundaries
                                    .last()
                                    .map_or(0.0, |b| b.spaces_before as f32 * extra),
                                RichTextSegmentKind::EmbeddedMath { .. } => 0.0,
                            };
                            x += segment.width + extra_total;
                        }
                        (line_left, extra)
                    } else {
                        (line_left, 0.0)
                    }
                }
            };
            if paragraph.style.alignment != TextAlignment::Justify || extra_space == 0.0 {
                for segment in &mut raw.segments {
                    segment.x += align_x;
                }
            }
            let ascent = raw.ascent.max(base_font_size * 0.82);
            let descent = raw.descent.max(base_font_size * 0.25);
            let height = ascent + descent;
            let baseline = y + ascent;
            let mut segments = Vec::with_capacity(raw.segments.len());
            for segment in &raw.segments {
                segments.push(segment.as_segment(baseline, extra_space));
            }
            let final_width = if extra_space > 0.0 {
                line_width + extra_space * raw.spaces_total as f32
            } else {
                line_width
            };
            let marker = if line_index == 0 {
                marker_text.as_ref().map(|text| ListMarker {
                    text: text.clone(),
                    x: paragraph_left,
                    width: marker_width,
                })
            } else {
                None
            };
            max_width = max_width.max(
                final_width
                    + (align_x - line_left)
                    + if marker.is_some() {
                        LIST_INDENT_PT
                    } else {
                        0.0
                    },
            );
            lines.push(RichTextLine {
                paragraph: paragraph_index,
                top: y,
                height,
                ascent,
                descent,
                baseline,
                text_x: align_x,
                paragraph_left,
                width: final_width,
                available_width: available,
                flat_start: raw.flat_start,
                flat_end: raw.flat_end,
                marker,
                segments,
            });
            y += height;
        }
    }

    RichTextLayout {
        lines,
        width: max_width.min(wrap_width),
        height: y,
        base_font_size,
    }
}

impl RichTextLayout {
    /// Number of visual lines.
    pub fn line_count(&self) -> usize {
        self.lines.len()
    }

    fn paragraph_flat_len(document: &RichTextDocument, paragraph: usize) -> usize {
        document
            .paragraphs
            .get(paragraph)
            .map_or(0, paragraph_flat_len)
    }

    fn line_x_at(&self, line: &RichTextLine, document: &RichTextDocument, offset: usize) -> f32 {
        let offset = snap_paragraph_offset(
            document
                .paragraphs
                .get(line.paragraph)
                .unwrap_or(&EMPTY_PARAGRAPH),
            offset,
        );
        for segment in &line.segments {
            if offset >= segment.flat_start
                && offset <= segment.flat_end
                && let Some(x) = segment.x_at(offset)
            {
                return x;
            }
        }
        if let Some(first) = line.segments.first()
            && offset < first.flat_start
        {
            return first.x;
        }
        if let Some(last) = line.segments.last()
            && offset > last.flat_end
        {
            return last.x + last.visual_width();
        }
        line.text_x
    }

    fn caret_line_index(&self, document: &RichTextDocument, position: RichTextPosition) -> usize {
        let candidates: Vec<usize> = self
            .lines
            .iter()
            .enumerate()
            .filter(|(_, line)| line.paragraph == position.paragraph)
            .map(|(index, _)| index)
            .collect();
        if candidates.is_empty() {
            return self
                .lines
                .iter()
                .enumerate()
                .min_by_key(|(_, line)| line.paragraph.abs_diff(position.paragraph))
                .map_or(0, |(index, _)| index);
        }
        let para_len = Self::paragraph_flat_len(document, position.paragraph);
        if position.offset >= para_len {
            return *candidates.last().unwrap_or(&0);
        }
        for &index in &candidates {
            let line = &self.lines[index];
            if position.offset >= line.flat_start && position.offset <= line.flat_end {
                return index;
            }
        }
        candidates[0]
    }

    /// Caret geometry for a document position.
    pub fn caret_rect(
        &self,
        document: &RichTextDocument,
        position: RichTextPosition,
        base_font_size: f32,
    ) -> RichTextCaret {
        if self.lines.is_empty() {
            return RichTextCaret {
                x: 0.0,
                top: 0.0,
                height: base_font_size.max(1.0) * 1.2,
                baseline: base_font_size.max(1.0) * 0.8,
            };
        }
        let paragraph = position
            .paragraph
            .min(document.paragraphs.len().saturating_sub(1));
        let flat_len = Self::paragraph_flat_len(document, paragraph);
        let offset = snap_paragraph_offset(
            document
                .paragraphs
                .get(paragraph)
                .unwrap_or(&EMPTY_PARAGRAPH),
            position.offset.min(flat_len),
        );
        let pos = RichTextPosition { paragraph, offset };
        let line_index = self.caret_line_index(document, pos);
        let line = &self.lines[line_index];
        let x = self.line_x_at(line, document, offset);
        RichTextCaret {
            x,
            top: line.top,
            height: line.height.max(1.0),
            baseline: line.baseline,
        }
    }

    /// Selection highlight rectangles for a normalized document range.
    pub fn selection_rects(
        &self,
        document: &RichTextDocument,
        start: RichTextPosition,
        end: RichTextPosition,
    ) -> Vec<Rect> {
        let start = start.min(end);
        let end = start.max(end);
        let mut rects = Vec::new();
        if start == end {
            return rects;
        }
        for (paragraph_index, paragraph) in document.paragraphs.iter().enumerate() {
            if paragraph_index < start.paragraph || paragraph_index > end.paragraph {
                continue;
            }
            let flat_len = paragraph_flat_len(paragraph);
            let from = if paragraph_index == start.paragraph {
                start.offset.min(flat_len)
            } else {
                0
            };
            let to = if paragraph_index == end.paragraph {
                end.offset.min(flat_len)
            } else {
                flat_len
            };
            if from >= to {
                continue;
            }
            for line in self
                .lines
                .iter()
                .filter(|line| line.paragraph == paragraph_index)
            {
                let line_from = from.max(line.flat_start);
                let line_to = to.min(line.flat_end);
                if line_from >= line_to
                    && !(line.segments.is_empty() && from <= line.flat_start && to >= line.flat_end)
                {
                    continue;
                }
                let x1 = self.line_x_at(line, document, line_from);
                let mut x2 = self.line_x_at(line, document, line_to);
                if line_from == line.flat_start && line_to == line.flat_end {
                    let line_end_x = line
                        .segments
                        .last()
                        .map_or(line.text_x, |segment| segment.x + segment.visual_width());
                    x2 = x2.max(line_end_x);
                }
                let width = (x2 - x1).max(1.0);
                rects.push(Rect::new(x1, line.top, width, line.height));
            }
        }
        rects
    }

    /// Map a content-local point to a grapheme-safe document position.
    pub fn hit_test(&self, document: &RichTextDocument, point: Point) -> RichTextPosition {
        if self.lines.is_empty() {
            return RichTextPosition::default();
        }
        let line_index = if !point.y.is_finite() || point.y <= self.lines[0].top {
            0
        } else {
            self.lines
                .iter()
                .position(|line| point.y <= line.top + line.height)
                .unwrap_or(self.lines.len() - 1)
        };
        let line = &self.lines[line_index];
        let paragraph_index = line
            .paragraph
            .min(document.paragraphs.len().saturating_sub(1));
        let paragraph = &document.paragraphs[paragraph_index];
        let flat = paragraph_flat_text(paragraph);
        let snap = |offset: usize| snap_grapheme_boundary(&flat, offset.min(flat.len()));
        if line.segments.is_empty() {
            return RichTextPosition::new(paragraph_index, snap(0));
        }
        let x = if point.x.is_finite() { point.x } else { 0.0 };
        let first = &line.segments[0];
        if x <= first.x {
            return RichTextPosition::new(paragraph_index, snap(first.flat_start));
        }
        let last = &line.segments[line.segments.len() - 1];
        if x >= last.x + last.width {
            return RichTextPosition::new(paragraph_index, snap(last.flat_end));
        }
        for segment in &line.segments {
            let seg_end = segment.x + segment.width;
            if x >= segment.x && x <= seg_end {
                match &segment.kind {
                    RichTextSegmentKind::Text { .. } => {
                        let mut best_offset = segment.flat_start;
                        let mut best_dist = f32::INFINITY;
                        for boundary in &segment.boundaries {
                            let bx = segment.x
                                + boundary.rel_x
                                + boundary.spaces_before as f32 * segment.extra_space;
                            let dist = (x - bx).abs();
                            if dist < best_dist {
                                best_dist = dist;
                                best_offset = boundary.flat_offset;
                            }
                        }
                        return RichTextPosition::new(paragraph_index, snap(best_offset));
                    }
                    RichTextSegmentKind::EmbeddedMath { .. } => {
                        let center = segment.x + segment.width / 2.0;
                        let offset = if x < center {
                            segment.flat_start
                        } else {
                            segment.flat_end
                        };
                        return RichTextPosition::new(paragraph_index, snap(offset));
                    }
                }
            }
        }
        RichTextPosition::new(paragraph_index, snap(last.flat_end))
    }

    /// Address of the link at a content-local point.
    pub fn link_at(&self, point: Point) -> Option<&str> {
        let line = self
            .lines
            .iter()
            .find(|line| (line.top..=line.top + line.height).contains(&point.y))?;
        line.segments
            .iter()
            .find(|segment| (segment.x..=segment.x + segment.visual_width()).contains(&point.x))?
            .url()
    }

    /// Content rectangle of a segment's line for hit-testing embedded boxes.
    pub fn embedded_math_rect_at(&self, point: Point) -> Option<(u64, Rect)> {
        for line in &self.lines {
            if point.y < line.top || point.y > line.top + line.height {
                continue;
            }
            for segment in &line.segments {
                if let RichTextSegmentKind::EmbeddedMath { id, .. } = &segment.kind
                    && point.x >= segment.x
                    && point.x <= segment.x + segment.width
                {
                    return Some((
                        *id,
                        Rect::new(
                            segment.x,
                            line.baseline - line.ascent,
                            segment.width,
                            line.height,
                        ),
                    ));
                }
            }
        }
        None
    }
}

static EMPTY_PARAGRAPH: Paragraph = Paragraph {
    style: ParagraphStyle {
        alignment: TextAlignment::Left,
        list_kind: ListKind::None,
        indent_level: 0,
        style_name: NamedTextStyle::Normal,
        left_indent_pt: 0.0,
        text_indent_pt: 0.0,
    },
    inlines: Vec::new(),
};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::system_fonts::CatalogTextMeasurer;

    fn parse(source: &str) -> Statement {
        mathcrab_parser::parse_statement(source).expect("valid source")
    }

    /// Variable-width mock measurer proving exact proportional metrics.
    struct MockMeasurer;

    impl MockMeasurer {
        fn char_em(ch: char) -> f32 {
            match ch {
                'i' | 'l' | '1' | ' ' | ':' | '.' | ',' | 'I' => 0.25,
                'm' | 'w' | 'W' | 'M' | 'O' => 0.95,
                '\u{0300}'..='\u{036F}' => 0.0,
                _ => 0.55,
            }
        }
    }

    impl RichTextMeasurer for MockMeasurer {
        fn measure_text(&self, text: &str, font: &RunFont<'_>) -> f32 {
            let weight = if font.bold { 1.08 } else { 1.0 };
            text.chars().map(Self::char_em).sum::<f32>() * font.size_pt * weight
        }

        fn measure_embedded_math(
            &self,
            _statement: &Statement,
            result_text: Option<&str>,
            base_font_size: f32,
        ) -> EmbeddedMathMetrics {
            let result_width = result_text.map_or(0.0, |text| {
                EMBEDDED_MATH_RESULT_GAP
                    + self.measure_text(
                        text,
                        &RunFont {
                            family: None,
                            size_pt: base_font_size,
                            bold: false,
                            italic: false,
                        },
                    )
            });
            EmbeddedMathMetrics {
                width: 60.0 + result_width,
                height: base_font_size * 1.6,
                baseline: base_font_size * 1.1,
            }
        }
    }

    #[test]
    fn a_new_editor_reports_and_types_the_font_at_its_caret() {
        let mut document = RichTextDocument::from_plain_text("text");
        if let InlineNode::Run { style, .. } = &mut document.paragraphs[0].inlines[0] {
            style.font_family = Some("Calibri".to_string());
        }
        let editor = RichTextEditor::new(document);
        assert_eq!(
            editor.current_format().font_family.as_deref(),
            Some("Calibri")
        );
    }

    #[test]
    fn style_selection_splits_merges_runs_and_undo_redo_restores() {
        let mut editor = RichTextEditor::new(RichTextDocument::from_plain_text("hello world"));
        editor.select_all();
        editor.toggle_bold();
        let paragraph = &editor.document().paragraphs[0];
        assert_eq!(paragraph.inlines.len(), 1);
        assert!(paragraph.inlines[0].clone().embedded_math_parts().is_none());
        let InlineNode::Run { style, .. } = &paragraph.inlines[0] else {
            panic!("run expected");
        };
        assert!(style.bold);
        editor.undo();
        let InlineNode::Run { style, .. } = &editor.document().paragraphs[0].inlines[0] else {
            panic!("run expected");
        };
        assert!(!style.bold);
        editor.redo();
        let InlineNode::Run { style, .. } = &editor.document().paragraphs[0].inlines[0] else {
            panic!("run expected");
        };
        assert!(style.bold);

        // Select part of the bold run and toggle italic: splits into three runs.
        editor.set_selection(RichTextPosition::new(0, 6), RichTextPosition::new(0, 11));
        editor.toggle_italic();
        let paragraph = &editor.document().paragraphs[0];
        assert_eq!(paragraph.plain_text(), "hello world");
        let styles: Vec<(String, bool, bool)> = paragraph
            .inlines
            .iter()
            .map(|inline| match inline {
                InlineNode::Run { text, style } => (text.clone(), style.bold, style.italic),
                _ => panic!("run expected"),
            })
            .collect();
        assert_eq!(
            styles,
            vec![
                ("hello ".to_string(), true, false),
                ("world".to_string(), true, true)
            ]
        );

        // Clearing formatting resets all runs and merges identical styles.
        editor.select_all();
        editor.clear_formatting();
        let paragraph = &editor.document().paragraphs[0];
        assert_eq!(paragraph.inlines.len(), 1);
        let InlineNode::Run { style, .. } = &paragraph.inlines[0] else {
            panic!("run expected");
        };
        assert!(style.is_default());
    }

    #[test]
    fn typing_editing_newlines_and_direct_style_commands_work() {
        let mut editor = RichTextEditor::default();
        assert!(editor.insert_text("Hello"));
        editor.set_selection(RichTextPosition::new(0, 0), RichTextPosition::new(0, 5));
        editor.toggle_bold();
        editor.set_caret(RichTextPosition::new(0, 5));
        assert!(editor.insert_text(" bold"));
        let paragraph = &editor.document().paragraphs[0];
        assert_eq!(paragraph.plain_text(), "Hello bold");
        let InlineNode::Run { style, text } = &paragraph.inlines[paragraph.inlines.len() - 1]
        else {
            panic!("run expected");
        };
        assert_eq!(text, "Hello bold");
        assert!(style.bold);

        // Newline creates a new paragraph preserving style.
        editor.set_caret(RichTextPosition::new(0, 10));
        editor.insert_text("\nSecond");
        assert_eq!(editor.document().paragraphs.len(), 2);
        assert_eq!(editor.document().plain_text(), "Hello bold\nSecond");

        // Backspace at paragraph start merges paragraphs.
        editor.set_caret(RichTextPosition::new(1, 0));
        editor.backspace();
        assert_eq!(editor.document().plain_text(), "Hello boldSecond");

        // Undo/redo round trip.
        editor.undo();
        assert_eq!(editor.document().plain_text(), "Hello bold\nSecond");
        editor.redo();
        assert_eq!(editor.document().plain_text(), "Hello boldSecond");

        // Paragraph formatting commands.
        editor.select_all();
        editor.toggle_list(ListKind::Bullet);
        editor.increase_indent();
        editor.set_alignment(TextAlignment::Center);
        editor.set_named_style(NamedTextStyle::Heading1, &TextStyles::default());
        let style = editor.document().paragraphs[0].style;
        assert_eq!(style.list_kind, ListKind::Bullet);
        assert_eq!(style.indent_level, 1);
        assert_eq!(style.alignment, TextAlignment::Left);
        assert_eq!(style.style_name, NamedTextStyle::Heading1);
        let InlineNode::Run { style, .. } = &editor.document().paragraphs[0].inlines[0] else {
            panic!("run expected");
        };
        assert!(style.bold);
        assert_eq!(style.font_size, Some(20.0));
        editor.toggle_list(ListKind::Bullet);
        assert_eq!(
            editor.document().paragraphs[0].style.list_kind,
            ListKind::None
        );
        editor.decrease_indent();
        assert_eq!(editor.document().paragraphs[0].style.indent_level, 0);
    }

    #[test]
    fn incomplete_embedded_math_survives_commit_and_reopen() {
        let mut editor = RichTextEditor::default();
        editor.insert_text("Value ");
        let id = editor.next_embedded_math_id();
        assert!(editor.insert_empty_embedded_math(id, parse("0")));
        assert!(editor.apply_embedded_math_text("1+"));
        let source_before = editor.embedded_edit().unwrap().source();
        assert!(source_before.contains('▯'), "{source_before}");
        assert!(editor.commit_embedded_edit());
        assert!(editor.embedded_edit().is_none());

        let statement = editor
            .document()
            .embedded_math()
            .next()
            .unwrap()
            .statement
            .clone();
        assert!(
            crate::struct_editor::statement_has_placeholders(&statement),
            "incomplete inline statement lost placeholders: {statement:?}"
        );
        assert_eq!(
            editor.incomplete_embedded_source(id),
            Some(source_before.as_str())
        );

        // Re-entering restores the exact structural tree and source.
        assert!(editor.enter_embedded_math_edit_from_statement(id, false));
        let reopen = editor.embedded_edit().unwrap();
        assert!(reopen.editor.has_placeholders());
        assert_eq!(reopen.source(), source_before);
        assert!(editor.commit_embedded_edit());
        assert_eq!(
            editor.incomplete_embedded_source(id),
            Some(source_before.as_str())
        );

        // Completing the expression clears the incomplete source.
        assert!(editor.enter_embedded_math_edit_from_statement(id, true));
        assert!(editor.apply_embedded_math_text("2"));
        assert!(editor.commit_embedded_edit());
        assert_eq!(editor.incomplete_embedded_source(id), None);
        assert_eq!(
            editor.document().embedded_math().next().unwrap().statement,
            &parse("2")
        );

        // Deleting the embedded node drops any retained incomplete source.
        assert!(editor.enter_embedded_math_edit_from_statement(id, true));
        assert!(editor.apply_embedded_math_text("3+"));
        assert!(editor.commit_embedded_edit());
        assert_eq!(editor.incomplete_embedded_source(id), Some("3 + ▯"));
        editor.set_caret(RichTextPosition::new(
            0,
            "Value ".len() + EMBEDDED_MATH_MARKER_LEN,
        ));
        assert!(editor.backspace());
        assert!(editor.document().has_no_embedded_math());
        assert_eq!(editor.incomplete_embedded_source(id), None);
    }

    #[test]
    fn embedded_math_inserts_edits_live_and_deletes() {
        let mut editor = RichTextEditor::default();
        editor.insert_text("The value is ");
        let id = editor.next_embedded_math_id();
        assert_eq!(id, 1);
        assert!(editor.insert_empty_embedded_math(id, parse("0")));
        // Starting from the empty structural placeholder, typing `x^2=`
        // builds live 2-D power and evaluation structures.
        assert!(editor.apply_embedded_math_text("x^2="));
        assert!(editor.embedded_edit().is_some());
        assert_eq!(editor.embedded_edit().unwrap().source(), "x^2 =");
        assert_eq!(
            editor.embedded_edit().unwrap().last_valid_statement(),
            &parse("x^2")
        );
        assert_eq!(
            editor.document().embedded_math().next().unwrap().statement,
            &parse("x^2")
        );

        // Ctrl+G Greek conversion works inside inline embedded math.
        editor.select_all_embedded_edit();
        assert!(editor.apply_embedded_math_text("w"));
        assert_eq!(editor.embedded_edit().unwrap().source(), "w");
        assert!(editor.apply_embedded_math_action(MathEditAction::ToggleGreek));
        assert_eq!(editor.embedded_edit().unwrap().source(), "ω");
        assert_eq!(
            editor.document().embedded_math().next().unwrap().statement,
            &parse("ω")
        );

        // Incomplete structures retain the last completed statement.
        editor.select_all_embedded_edit();
        assert!(editor.apply_embedded_math_text("1+"));
        assert_eq!(
            editor.document().embedded_math().next().unwrap().statement,
            &parse("1")
        );

        // Cancel restores the initial statement.
        assert!(editor.cancel_embedded_edit());
        assert_eq!(
            editor.document().embedded_math().next().unwrap().statement,
            &parse("0")
        );
        assert_eq!(editor.document().plain_text(), "The value is ");

        // Re-enter, type valid, commit.
        assert!(editor.enter_embedded_math_edit_from_statement(id, true));
        assert!(editor.apply_embedded_math_text("x*3"));
        assert!(editor.commit_embedded_edit());
        assert!(editor.embedded_edit().is_none());
        assert_eq!(
            editor.document().embedded_math().next().unwrap().statement,
            &parse("x * 3")
        );
        // Caret moved after the embedded marker; delete removes the box.
        assert_eq!(
            editor.selection().focus.offset,
            "The value is ".len() + EMBEDDED_MATH_MARKER_LEN
        );
        assert!(editor.backspace());
        assert!(editor.document().has_no_embedded_math());
        assert_eq!(editor.document().plain_text(), "The value is ");

        // Insert at caret and enter via adjacent marker.
        editor.set_caret(RichTextPosition::new(0, 4));
        assert!(editor.insert_embedded_math(id, parse("2 + 2")));
        editor.set_caret(RichTextPosition::new(0, 4));
        assert_eq!(
            editor.embedded_math_id_at(RichTextPosition::new(0, 4)),
            Some(id)
        );
        assert!(editor.enter_embedded_math_at_caret());
        assert_eq!(editor.active_embedded_math_id(), Some(id));
    }

    #[test]
    fn hyperlinks_validate_insert_wrap_edit_and_remove() {
        assert!(validate_hyperlink_url("https://example.com/a%20b").is_ok());
        assert!(validate_hyperlink_url("#section").is_ok());
        assert!(validate_hyperlink_url("mailto:a@example.com").is_ok());
        assert!(validate_hyperlink_url("javascript:alert(1)").is_err());
        assert!(validate_hyperlink_url("https:missing").is_err());
        assert!(validate_hyperlink_url("has space").is_err());
        assert!(validate_hyperlink_url("bad%zz").is_err());

        let mut dialog = HyperlinkDialog::new_insert("docs");
        dialog.url = "https://example.com".into();
        assert!(dialog.validate());
        assert_eq!(dialog.operation(), HyperlinkOperation::Insert);
        dialog.url.clear();
        assert_eq!(dialog.operation(), HyperlinkOperation::None);

        let mut editor = RichTextEditor::new(RichTextDocument::from_plain_text("see docs now"));
        editor.set_selection(RichTextPosition::new(0, 4), RichTextPosition::new(0, 8));
        editor.apply_hyperlink("https://example.com", None).unwrap();
        let paragraph = &editor.document().paragraphs[0];
        assert_eq!(paragraph.plain_text(), "see docs now");
        assert!(matches!(
            &paragraph.inlines[1],
            InlineNode::Hyperlink { url, .. } if url == "https://example.com"
        ));
        // Caret is at end after wrapping; move inside link and detect it.
        editor.set_caret(RichTextPosition::new(0, 6));
        assert_eq!(
            editor.hyperlink_at_caret(),
            Some(("https://example.com".to_string(), "docs".to_string()))
        );
        // Rewrap with new display text.
        editor.set_selection(RichTextPosition::new(0, 4), RichTextPosition::new(0, 8));
        editor
            .apply_hyperlink("https://example.org", Some("link"))
            .unwrap();
        assert_eq!(editor.document().plain_text(), "see link now");
        assert!(matches!(
            &editor.document().paragraphs[0].inlines[1],
            InlineNode::Hyperlink { url, runs } if url == "https://example.org" && runs[0].text == "link"
        ));
        // Editing at a collapsed caret inside a link expands to the whole link.
        editor.set_caret(RichTextPosition::new(0, 5));
        let target = editor.hyperlink_edit_target().expect("link target");
        assert_eq!(target.0, "https://example.org");
        assert_eq!(target.1, RichTextPosition::new(0, 4));
        assert_eq!(target.2, RichTextPosition::new(0, 8));
        assert!(editor.set_selection(target.1, target.2));
        editor
            .apply_hyperlink("https://example.net", Some("link"))
            .unwrap();
        assert_eq!(editor.document().plain_text(), "see link now");
        assert!(matches!(
            &editor.document().paragraphs[0].inlines[1],
            InlineNode::Hyperlink { url, runs } if url == "https://example.net" && runs[0].text == "link"
        ));
        // Remove hyperlink at caret transforms back into a run.
        editor.set_caret(RichTextPosition::new(0, 5));
        assert!(editor.remove_hyperlink());
        assert_eq!(editor.document().plain_text(), "see link now");
        assert!(editor.hyperlink_at_caret().is_none());
        assert!(matches!(
            editor.document().paragraphs[0].inlines[0],
            InlineNode::Run { .. }
        ));
        assert_eq!(editor.document().paragraphs[0].inlines.len(), 1);
        // Insert new link at collapsed caret.
        editor.set_caret(RichTextPosition::new(0, 0));
        editor
            .apply_hyperlink("https://mathcrab.example", Some("site"))
            .unwrap();
        assert_eq!(editor.document().plain_text(), "sitesee link now");
        assert!(editor.hyperlink_at_caret().is_some());
        assert!(editor.apply_hyperlink("javascript:alert(1)", None).is_err());
    }

    #[test]
    fn named_style_updates_empty_paragraph_typing_style() {
        let mut editor = RichTextEditor::default();
        assert!(editor.set_named_style(NamedTextStyle::Title, &TextStyles::default()));
        let current = editor.current_format();
        assert_eq!(current.style_name, NamedTextStyle::Title);
        assert_eq!(current.font_size, Some(26.0));
        assert!(current.bold);
        assert_eq!(current.alignment, TextAlignment::Center);
        assert!(editor.insert_text("Title"));
        let InlineNode::Run { style, .. } = &editor.document().paragraphs[0].inlines[0] else {
            panic!("run expected");
        };
        assert_eq!(style.font_size, Some(26.0));
        assert!(style.bold);
    }

    #[test]
    fn layout_has_zero_caret_drift_across_mixed_styles_and_scripts() {
        let mut paragraph = Paragraph::default();
        let base = TextRunStyle::default();
        let bold = TextRunStyle {
            bold: true,
            font_size: Some(18.0),
            ..TextRunStyle::default()
        };
        let italic = TextRunStyle {
            italic: true,
            color: Some("#ff0000".into()),
            ..TextRunStyle::default()
        };
        let sup = TextRunStyle {
            script: TextScript::Superscript,
            ..TextRunStyle::default()
        };
        let sub = TextRunStyle {
            script: TextScript::Subscript,
            ..TextRunStyle::default()
        };
        paragraph.inlines = vec![
            InlineNode::run("Wi", base.clone()),
            InlineNode::run("Mm", bold.clone()),
            InlineNode::run("il", italic.clone()),
            InlineNode::run("2", sup.clone()),
            InlineNode::run("i", sub.clone()),
        ];
        let document = RichTextDocument::new(vec![paragraph]);
        let measurer = MockMeasurer;
        let base_size = 12.0;
        let layout = layout_rich_text(
            &document,
            1000.0,
            base_size,
            &measurer,
            &RichTextLayoutOptions::default(),
        );
        assert_eq!(layout.line_count(), 1);
        let line = &layout.lines[0];
        assert_eq!(line.flat_start, 0);
        assert_eq!(line.flat_end, document.paragraphs[0].plain_text().len());
        let flat = "WiMmil2i";
        assert_eq!(line.flat_end, flat.len());

        // Expected x is the sum of exact measured widths of preceding runs plus
        // the exact prefix of the current run — never a fixed-width estimate.
        let runs: Vec<(&str, &TextRunStyle, &str)> = vec![
            ("Wi", &base, "Wi"),
            ("Mm", &bold, "Mm"),
            ("il", &italic, "il"),
            ("2", &sup, "2"),
            ("i", &sub, "i"),
        ];
        let mut expected_x = line.text_x;
        let mut offset = 0usize;
        for (text, style, _) in &runs {
            let font = resolve_run_font(style, base_size);
            // Check each interior/progressive boundary of this run.
            for boundary in grapheme_boundaries(text) {
                if boundary == 0 {
                    let caret =
                        layout.caret_rect(&document, RichTextPosition::new(0, offset), base_size);
                    assert!((caret.x - expected_x).abs() < 1e-3, "offset {offset}");
                } else {
                    let prefix = &text[..boundary];
                    let width = measurer.measure_text(prefix, &font);
                    let caret = layout.caret_rect(
                        &document,
                        RichTextPosition::new(0, offset + boundary),
                        base_size,
                    );
                    assert!(
                        (caret.x - (expected_x + width)).abs() < 1e-3,
                        "offset {} expected {} got {}",
                        offset + boundary,
                        expected_x + width,
                        caret.x
                    );
                }
            }
            expected_x += measurer.measure_text(text, &font);
            offset += text.len();
        }
        assert!(
            (expected_x - line.segments.last().unwrap().x - line.segments.last().unwrap().width)
                .abs()
                < 1e-3
        );

        // Subscript sits below baseline, superscript above baseline.
        let sup_seg = &line.segments[3];
        let sub_seg = &line.segments[4];
        assert!(sup_seg.baseline < line.baseline);
        assert!(sub_seg.baseline > line.baseline);
        assert!(sup_seg.font_size < base_size);
        assert!(sub_seg.font_size < base_size);

        // Hit testing round-trips every grapheme boundary.
        for boundary in grapheme_boundaries(flat) {
            let caret = layout.caret_rect(&document, RichTextPosition::new(0, boundary), base_size);
            let hit = layout.hit_test(
                &document,
                Point {
                    x: caret.x,
                    y: caret.top + caret.height / 2.0,
                },
            );
            assert_eq!(hit, RichTextPosition::new(0, boundary));
        }

        // Selection rects across runs span from first x to last x.
        let rects = layout.selection_rects(
            &document,
            RichTextPosition::new(0, 1),
            RichTextPosition::new(0, 6),
        );
        assert_eq!(rects.len(), 1);
        let start_x = layout
            .caret_rect(&document, RichTextPosition::new(0, 1), base_size)
            .x;
        let end_x = layout
            .caret_rect(&document, RichTextPosition::new(0, 6), base_size)
            .x;
        assert!((rects[0].x - start_x).abs() < 1e-3);
        assert!((rects[0].width - (end_x - start_x)).abs() < 1e-3);
    }

    /// Wrap like [`layout_rich_text`], measuring after every character.
    fn wrapped_by_character(text: &str, width: f32, font: &RunFont<'_>) -> Vec<String> {
        let measurer = CatalogTextMeasurer;
        let mut lines = Vec::new();
        let mut start = 0;
        let mut space_end = None;
        for (index, ch) in text.char_indices() {
            let end = index + ch.len_utf8();
            if index > start && measurer.measure_text(&text[start..end], font) > width {
                let split = space_end.take().filter(|end| *end > start).unwrap_or(index);
                lines.push(text[start..split].to_string());
                start = split;
            }
            if ch.is_whitespace() && end > start {
                space_end = Some(end);
            }
        }
        lines.push(text[start..].to_string());
        lines
    }

    #[test]
    fn wrapping_with_few_measurements_breaks_lines_at_the_same_places() {
        let text = "Euler–Bernoulli beam  with uniform load w; \
                    Donaudampfschifffahrtsgesellschaft carries ∑ wide MMMM and iiii text.";
        let style = TextRunStyle {
            font_family: Some("Liberation Serif".to_string()),
            ..TextRunStyle::default()
        };
        let font = resolve_run_font(&style, 12.0);
        let document = RichTextDocument {
            paragraphs: vec![Paragraph {
                inlines: vec![InlineNode::Run {
                    text: text.to_string(),
                    style: style.clone(),
                }],
                ..Paragraph::default()
            }],
            background: None,
        };
        for width in (5..420).step_by(17) {
            let width = width as f32;
            let layouts = [false, true].map(|skip_caret_stops| {
                let options = RichTextLayoutOptions {
                    skip_caret_stops,
                    ..RichTextLayoutOptions::default()
                };
                layout_rich_text(&document, width, 12.0, &CatalogTextMeasurer, &options)
            });
            let lines = layouts.each_ref().map(|layout| {
                let texts = layout.lines.iter().map(|line| {
                    let text: String = line
                        .segments
                        .iter()
                        .flat_map(RichTextSegment::justified_chunks)
                        .map(|(_, text)| text)
                        .collect();
                    (text, line.width, line.baseline)
                });
                texts.collect::<Vec<_>>()
            });
            assert_eq!(lines[0], lines[1]);
            let wrapped: Vec<String> = lines[0].iter().map(|line| line.0.clone()).collect();
            assert_eq!(wrapped, wrapped_by_character(text, width, &font), "{width}");
        }
    }

    #[test]
    fn layout_wraps_at_word_boundaries() {
        let document = RichTextDocument::new(vec![Paragraph::plain("alpha beta gamma")]);
        let options = RichTextLayoutOptions::default();
        let layout = layout_rich_text(
            &document,
            65.0,
            10.0,
            &DeterministicRichTextMeasurer,
            &options,
        );
        assert_eq!(layout.line_count(), 2, "{:#?}", layout.lines);
        assert_eq!(layout.lines[0].flat_end, "alpha beta ".len());
        assert_eq!(layout.lines[1].flat_start, "alpha beta ".len());
    }

    #[test]
    fn layout_wraps_mixed_runs_alignment_lists_and_embedded_baseline() {
        let mut document = RichTextDocument::new(vec![
            Paragraph::new(
                ParagraphStyle {
                    alignment: TextAlignment::Center,
                    list_kind: ListKind::Bullet,
                    indent_level: 0,
                    style_name: NamedTextStyle::Heading1,
                    left_indent_pt: 0.0,
                    text_indent_pt: 0.0,
                },
                vec![InlineNode::run(
                    "Title text that wraps across lines",
                    TextRunStyle {
                        bold: true,
                        font_size: Some(18.0),
                        ..TextRunStyle::default()
                    },
                )],
            ),
            Paragraph::new(
                ParagraphStyle {
                    alignment: TextAlignment::Justify,
                    list_kind: ListKind::Numbered,
                    indent_level: 0,
                    style_name: NamedTextStyle::Normal,
                    left_indent_pt: 0.0,
                    text_indent_pt: 0.0,
                },
                vec![InlineNode::plain_run(
                    "one two three four five six seven eight nine ten",
                )],
            ),
        ]);
        let mut options = RichTextLayoutOptions::default();
        options.embedded_results.insert(5, "= 42".into());
        let doc_with_math = {
            document.paragraphs.push(Paragraph::new(
                ParagraphStyle {
                    alignment: TextAlignment::Left,
                    list_kind: ListKind::None,
                    indent_level: 0,
                    style_name: NamedTextStyle::Normal,
                    left_indent_pt: 0.0,
                    text_indent_pt: 0.0,
                },
                vec![
                    InlineNode::plain_run("value "),
                    InlineNode::embedded_math(5, parse("6 * 7")),
                    InlineNode::plain_run(" done"),
                ],
            ));
            document
        };
        let measurer = MockMeasurer;
        let layout = layout_rich_text(&doc_with_math, 140.0, 12.0, &measurer, &options);
        assert!(layout.line_count() > 2);
        assert!(layout.lines.iter().any(|line| line.marker.is_some()));
        // Numbered list marker appears on paragraph 1.
        let numbered = layout
            .lines
            .iter()
            .find(|line| line.paragraph == 1 && line.marker.is_some())
            .expect("numbered marker");
        assert_eq!(numbered.marker.as_ref().unwrap().text, "1.");
        // Justified non-last lines expand spaces to fill available width.
        let justified_segment = layout
            .lines
            .iter()
            .filter(|line| line.paragraph == 1)
            .flat_map(|line| line.segments.iter())
            .find(|segment| segment.extra_space > 0.0)
            .expect("justified segment");
        let chunks = justified_segment.justified_chunks();
        assert!(chunks.len() > 1);
        let first_width = measurer.measure_text(
            chunks[0].1,
            &RunFont {
                family: None,
                size_pt: justified_segment.font_size,
                bold: false,
                italic: false,
            },
        );
        let gap = chunks[1].0 - (chunks[0].0 + first_width);
        assert!(
            (gap - justified_segment.extra_space).abs() < 1e-3,
            "justified whitespace gap {gap} should equal extra_space {}",
            justified_segment.extra_space
        );
        // Embedded math segment baseline equals the paragraph line baseline.
        let embedded_segment = layout
            .lines
            .iter()
            .flat_map(|line| line.segments.iter().map(move |segment| (line, segment)))
            .find_map(|(line, segment)| match &segment.kind {
                RichTextSegmentKind::EmbeddedMath { id: 5, .. } => Some((line, segment)),
                _ => None,
            })
            .expect("embedded math segment");
        assert!((embedded_segment.1.baseline - embedded_segment.0.baseline).abs() < 1e-4);
        // Embedded segment occupies the marker flat range.
        assert_eq!(
            embedded_segment.1.flat_end - embedded_segment.1.flat_start,
            EMBEDDED_MATH_MARKER_LEN
        );
        // Hit test around the embedded box returns before/after marker.
        let (id, _) = layout
            .embedded_math_rect_at(Point {
                x: embedded_segment.1.x + embedded_segment.1.width / 2.0,
                y: embedded_segment.0.baseline,
            })
            .expect("embedded rect hit");
        assert_eq!(id, 5);
    }

    #[test]
    fn active_embedded_metrics_override_layout_box() {
        let document = RichTextDocument::new(vec![Paragraph::new(
            ParagraphStyle::default(),
            vec![
                InlineNode::plain_run("x "),
                InlineNode::embedded_math(1, parse("x^2")),
                InlineNode::plain_run(" y"),
            ],
        )]);
        let options = RichTextLayoutOptions {
            embedded_results: BTreeMap::new(),
            active_embedded: Some(ActiveEmbeddedMath {
                id: 1,
                metrics: EmbeddedMathMetrics {
                    width: 123.0,
                    height: 30.0,
                    baseline: 22.0,
                },
            }),
            ..RichTextLayoutOptions::default()
        };
        let layout = layout_rich_text(&document, 1000.0, 12.0, &MockMeasurer, &options);
        let segment = layout
            .lines
            .iter()
            .flat_map(|line| line.segments.iter())
            .find_map(|segment| match &segment.kind {
                RichTextSegmentKind::EmbeddedMath { id: 1, metrics, .. } => {
                    Some((segment, *metrics))
                }
                _ => None,
            })
            .expect("active embedded segment");
        assert_eq!(segment.0.width, 123.0);
        assert_eq!(segment.1.width, 123.0);
        assert_eq!(segment.1.height, 30.0);
        assert_eq!(segment.1.baseline, 22.0);
    }

    #[test]
    fn select_word_at_selects_clicked_word() {
        let mut editor = RichTextEditor::new(RichTextDocument::from_plain_text("alpha beta"));
        assert!(editor.select_word_at(RichTextPosition::new(0, 8)));
        assert_eq!(editor.selected_text(), "beta");
        assert_eq!(editor.selection().start(), RichTextPosition::new(0, 6));
        assert_eq!(editor.selection().end(), RichTextPosition::new(0, 10));
    }

    #[test]
    fn find_replace_style_replacement_and_action_dispatch() {
        let mut editor = RichTextEditor::new(RichTextDocument::from_plain_text("red red"));
        editor.set_selection(RichTextPosition::new(0, 0), RichTextPosition::new(0, 3));
        editor.set_color(Some("#c00000".into()));
        editor.set_caret(RichTextPosition::new(0, 0));
        assert!(editor.replace_range(
            RichTextPosition::new(0, 0),
            RichTextPosition::new(0, 3),
            "blue"
        ));
        let paragraph = &editor.document().paragraphs[0];
        assert_eq!(paragraph.plain_text(), "blue red");
        let InlineNode::Run { style, .. } = &paragraph.inlines[0] else {
            panic!("run expected");
        };
        assert_eq!(style.color.as_deref(), Some("#c00000"));
        assert!(editor.apply_action(&TextFormatAction::SetHighlight(Some("#ffff00".into()))));
        assert!(editor.apply_action(&TextFormatAction::ToggleUnderline));
        assert!(editor.apply_action(&TextFormatAction::SetFontSize(Some(14.0))));
        let fmt = editor.current_format();
        assert_eq!(fmt.highlight.as_deref(), Some("#ffff00"));
        assert_eq!(fmt.font_size, Some(14.0));
        assert!(fmt.underline);
        editor.undo();
        assert_eq!(editor.document().plain_text(), "red red");
        assert_eq!(editor.current_format().font_size, None);
    }

    #[test]
    fn justified_chunks_are_segment_relative_and_visual_width_includes_spaces() {
        let bold = TextRunStyle {
            bold: true,
            ..TextRunStyle::default()
        };
        let document = RichTextDocument::new(vec![
            Paragraph::new(
                ParagraphStyle {
                    alignment: TextAlignment::Justify,
                    ..ParagraphStyle::default()
                },
                vec![
                    InlineNode::run("aa bb", bold),
                    InlineNode::plain_run(" cc dd"),
                ],
            ),
            Paragraph::new(
                ParagraphStyle::default(),
                vec![InlineNode::plain_run("tail")],
            ),
        ]);
        let measurer = MockMeasurer;
        let layout = layout_rich_text(
            &document,
            58.0,
            12.0,
            &measurer,
            &RichTextLayoutOptions::default(),
        );
        let justified = layout
            .lines
            .iter()
            .flat_map(|line| line.segments.iter())
            .find(|segment| segment.extra_space > 0.0)
            .expect("a justified segment");
        assert!(justified.visual_width() > justified.width);
        let bold = matches!(
            &justified.kind,
            RichTextSegmentKind::Text { style, .. } if style.bold
        );
        let chunks = justified.justified_chunks();
        assert_eq!(chunks.len(), 2);
        assert!(
            chunks[0].0.abs() < 1e-4,
            "first chunk must start at segment x"
        );
        let first_width = measurer.measure_text(
            chunks[0].1,
            &RunFont {
                family: None,
                size_pt: justified.font_size,
                bold,
                italic: false,
            },
        );
        let gap = chunks[1].0 - (chunks[0].0 + first_width);
        assert!(
            (gap - justified.extra_space).abs() < 1e-3,
            "justification gap {gap} should equal extra_space {}",
            justified.extra_space
        );
    }

    #[test]
    fn replacement_inside_hyperlink_preserves_url_and_run_style() {
        let mut document = RichTextDocument::new(vec![Paragraph::new(
            ParagraphStyle::default(),
            vec![
                InlineNode::plain_run("see "),
                InlineNode::hyperlink(
                    "https://example.com",
                    vec![TextRun::new(
                        "docs here",
                        TextRunStyle {
                            bold: true,
                            ..TextRunStyle::default()
                        },
                    )],
                ),
                InlineNode::plain_run(" now"),
            ],
        )]);
        let mut editor = RichTextEditor::new(std::mem::take(&mut document));
        assert!(editor.replace_range(
            RichTextPosition::new(0, 4),
            RichTextPosition::new(0, 8),
            "site"
        ));
        let paragraph = editor.document().paragraphs[0].clone();
        assert_eq!(paragraph.plain_text(), "see site here now");
        let InlineNode::Hyperlink { url, runs } = &paragraph.inlines[1] else {
            panic!("hyperlink must be preserved: {:?}", paragraph.inlines);
        };
        assert_eq!(url, "https://example.com");
        assert_eq!(runs.len(), 1);
        assert_eq!(runs[0].text, "site here");
        assert!(runs[0].style.bold);

        // Removing the entire link text drops the empty hyperlink container.
        assert!(editor.replace_range(
            RichTextPosition::new(0, 4),
            RichTextPosition::new(0, 13),
            ""
        ));
        let paragraph = editor.document().paragraphs[0].clone();
        assert_eq!(paragraph.plain_text(), "see  now");
        assert!(
            paragraph
                .inlines
                .iter()
                .all(|inline| !matches!(inline, InlineNode::Hyperlink { .. }))
        );
    }

    #[test]
    fn typing_inside_hyperlink_inserts_at_link_local_caret() {
        let mut editor = RichTextEditor::new(RichTextDocument::new(vec![Paragraph::new(
            ParagraphStyle::default(),
            vec![
                InlineNode::plain_run("see "),
                InlineNode::hyperlink(
                    "https://example.com",
                    vec![TextRun::new(
                        "abc",
                        TextRunStyle {
                            bold: true,
                            ..TextRunStyle::default()
                        },
                    )],
                ),
                InlineNode::plain_run(" now"),
            ],
        )]));
        // Insert after "ab" inside the hyperlink (flat offset 4 + 2 = 6).
        editor.set_caret(RichTextPosition::new(0, 6));
        assert!(editor.insert_text("X"));
        let paragraph = editor.document().paragraphs[0].clone();
        assert_eq!(paragraph.plain_text(), "see abXc now");
        let InlineNode::Hyperlink { url, runs } = &paragraph.inlines[1] else {
            panic!("hyperlink expected: {:?}", paragraph.inlines);
        };
        assert_eq!(url, "https://example.com");
        assert_eq!(runs.len(), 1);
        assert_eq!(runs[0].text, "abXc");
        assert!(runs[0].style.bold);
        // A different typing style splits the hyperlink run in place.
        editor.set_caret(RichTextPosition::new(0, 6));
        editor.toggle_italic();
        assert!(editor.insert_text("Y"));
        let paragraph = editor.document().paragraphs[0].clone();
        assert_eq!(paragraph.plain_text(), "see abYXc now");
        let InlineNode::Hyperlink { runs, .. } = &paragraph.inlines[1] else {
            panic!("hyperlink expected: {:?}", paragraph.inlines);
        };
        assert_eq!(
            runs.iter()
                .map(|run| (run.text.as_str(), run.style.italic))
                .collect::<Vec<_>>(),
            vec![("ab", false), ("Y", true), ("Xc", false)]
        );
    }

    #[test]
    fn embedded_math_source_copy_and_cut_preserve_document_state() {
        let mut editor = RichTextEditor::new(RichTextDocument::from_plain_text("value "));
        assert!(editor.insert_embedded_math(5, parse("2 + 2")));
        assert!(editor.enter_embedded_math_edit_from_statement(5, true));
        assert_eq!(
            editor.embedded_selected_source().as_deref(),
            Some("2 + 2 =")
        );
        assert_eq!(editor.cut_embedded_selection().as_deref(), Some("2 + 2 ="));
        assert_eq!(
            editor.document().embedded_math().next().unwrap().statement,
            &parse("2 + 2")
        );
        assert!(editor.apply_embedded_math_text("3*3"));
        assert_eq!(
            editor.document().embedded_math().next().unwrap().statement,
            &parse("3 * 3")
        );

        // Structural option editing renders/edits fractions and powers in 2-D.
        editor.select_all_embedded_edit();
        assert!(editor.apply_embedded_math_text("a/b="));
        assert_eq!(editor.embedded_edit().unwrap().source(), "a / b =");
    }

    #[test]
    fn rich_text_layout_breaks_on_newlines_and_honours_left_indent() {
        let document = RichTextDocument::new(vec![Paragraph::new(
            ParagraphStyle {
                left_indent_pt: 36.0,
                ..ParagraphStyle::default()
            },
            vec![InlineNode::plain_run("(1) first line\n(2) second line")],
        )]);
        let layout = layout_rich_text(
            &document,
            400.0,
            12.0,
            &MockMeasurer,
            &RichTextLayoutOptions::default(),
        );
        assert_eq!(layout.lines.len(), 2);
        assert!((layout.lines[0].segments[0].x - 36.0).abs() < 1e-4);
        assert!((layout.lines[1].segments[0].x - 36.0).abs() < 1e-4);
        assert!(layout.lines[0].height > 0.0 && layout.lines[1].height > 0.0);
    }
}
