//! Rich text document model with inline embedded math.
//!
//! This module mirrors the Mathcad Prime text region model: a text region's
//! `FlowDocument` contains ordered paragraphs with alignment, list and named
//! style metadata, and each paragraph contains a sequence of styled text runs,
//! hyperlinks, and embedded math regions. Embedded math is a first-class
//! [`InlineNode::EmbeddedMath`] carrying a stable numeric id and a
//! [`Statement`] AST, so it participates in worksheet reading order exactly
//! where it appears inside the paragraph.
//!
//! Plain `.mcrab` v0 text regions remain represented by
//! [`crate::RegionKind::Text`] and serialize byte-identically to earlier
//! releases. [`RichTextDocument::from_plain_text`] converts a plain string into
//! an equivalent rich text document without losing any character (including
//! embedded `\r`, trailing newlines, and Unicode), while
//! [`RichTextDocument::plain_text`] joins paragraph text back together.

use mathcrab_core::Statement;
use std::borrow::Cow;

/// Maximum number of paragraphs accepted in one rich text document.
pub const MAX_RICH_TEXT_PARAGRAPHS: usize = 10_000;

/// Maximum number of inline nodes accepted in one paragraph.
pub const MAX_RICH_TEXT_INLINES_PER_PARAGRAPH: usize = 10_000;

/// Maximum number of styled runs accepted inside one hyperlink.
pub const MAX_RICH_TEXT_HYPERLINK_RUNS: usize = 1_000;

/// Maximum number of embedded math expressions accepted in one rich text
/// document.
pub const MAX_RICH_TEXT_EMBEDDED_MATH: usize = 10_000;

/// Maximum UTF-8 byte length of one styled text run.
pub const MAX_RICH_TEXT_TEXT_BYTES: usize = 1_048_576;

/// Maximum UTF-8 byte length of a font family name.
pub const MAX_FONT_FAMILY_BYTES: usize = 256;

/// Maximum UTF-8 byte length of a hyperlink URL.
pub const MAX_HYPERLINK_URL_BYTES: usize = 8_192;

/// Maximum font size in points.
pub const MAX_FONT_SIZE_PT: f32 = 1_000.0;

/// Maximum paragraph/list indentation level.
pub const MAX_INDENT_LEVEL: u8 = 32;

/// Horizontal paragraph alignment (`FlowDocument` `TextAlignment`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TextAlignment {
    /// Left-aligned text (default).
    #[default]
    Left,
    /// Centered text.
    Center,
    /// Right-aligned text.
    Right,
    /// Fully justified text.
    Justify,
}

impl TextAlignment {
    /// Canonical `.mcrab` token for this alignment.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Left => "left",
            Self::Center => "center",
            Self::Right => "right",
            Self::Justify => "justify",
        }
    }

    /// Parse a canonical `.mcrab` alignment token.
    pub fn parse(token: &str) -> Option<Self> {
        match token {
            "left" => Some(Self::Left),
            "center" => Some(Self::Center),
            "right" => Some(Self::Right),
            "justify" => Some(Self::Justify),
            _ => None,
        }
    }
}

/// List marker kind for a paragraph.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ListKind {
    /// Paragraph is not a list item (default).
    #[default]
    None,
    /// Bulleted list item.
    Bullet,
    /// Numbered list item.
    Numbered,
}

impl ListKind {
    /// Canonical `.mcrab` token for this list kind.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Bullet => "bullet",
            Self::Numbered => "numbered",
        }
    }

    /// Parse a canonical `.mcrab` list-kind token.
    pub fn parse(token: &str) -> Option<Self> {
        match token {
            "none" => Some(Self::None),
            "bullet" => Some(Self::Bullet),
            "numbered" => Some(Self::Numbered),
            _ => None,
        }
    }
}

/// Named paragraph text style exposed by Mathcad's text styles collection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub enum NamedTextStyle {
    /// Body text style (default).
    #[default]
    Normal,
    /// Document or section title style.
    Title,
    /// First-level heading style.
    Heading1,
    /// Second-level heading style.
    Heading2,
    /// Third-level heading style.
    Heading3,
    /// Smaller line below a title.
    Subtitle,
    /// Style that a worksheet adds, see [`crate::TextStyles`].
    Custom(u32),
}

impl NamedTextStyle {
    /// The styles every worksheet has, in the order they are shown.
    pub const BUILT_IN: [Self; 6] = [
        Self::Normal,
        Self::Title,
        Self::Subtitle,
        Self::Heading1,
        Self::Heading2,
        Self::Heading3,
    ];

    /// Canonical `.mcrab` token for this named style.
    pub fn token(self) -> Cow<'static, str> {
        Cow::Borrowed(match self {
            Self::Normal => "normal",
            Self::Title => "title",
            Self::Subtitle => "subtitle",
            Self::Heading1 => "heading1",
            Self::Heading2 => "heading2",
            Self::Heading3 => "heading3",
            Self::Custom(id) => return Cow::Owned(format!("custom-{id:08x}")),
        })
    }

    /// Parse a canonical `.mcrab` named-style token.
    pub fn parse(token: &str) -> Option<Self> {
        if let Some(id) = token.strip_prefix("custom-") {
            let digits = id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
            let id = u32::from_str_radix(id, 16).ok().filter(|_| id.len() == 8);
            return id.filter(|_| digits).map(Self::Custom);
        }
        (Self::BUILT_IN.into_iter()).find(|style| style.token() == token)
    }

    /// Number of a style that a worksheet adds.
    pub const fn custom_id(self) -> Option<u32> {
        match self {
            Self::Custom(id) => Some(id),
            _ => None,
        }
    }

    /// Id for an added style called `name`.
    pub fn from_name(name: &str) -> Self {
        // FNV-1a, which must stay the same because files hold the result.
        let name = name.trim().to_lowercase();
        let hash = name.bytes().fold(0x811c_9dc5_u32, |hash, byte| {
            (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193)
        });
        Self::Custom(hash)
    }
}

/// Baseline script positioning for a styled run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TextScript {
    /// Normal baseline text (default).
    #[default]
    Normal,
    /// Subscript text (`SubscriptRun`).
    Subscript,
    /// Superscript text (`SuperscriptRun`).
    Superscript,
}

impl TextScript {
    /// Canonical `.mcrab` token for this script position.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Normal => "normal",
            Self::Subscript => "subscript",
            Self::Superscript => "superscript",
        }
    }

    /// Parse a canonical `.mcrab` script-position token.
    pub fn parse(token: &str) -> Option<Self> {
        match token {
            "normal" => Some(Self::Normal),
            "subscript" => Some(Self::Subscript),
            "superscript" => Some(Self::Superscript),
            _ => None,
        }
    }
}

/// Paragraph-level formatting and list metadata.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ParagraphStyle {
    /// Horizontal alignment, default [`TextAlignment::Left`].
    pub alignment: TextAlignment,
    /// List marker kind, default [`ListKind::None`].
    pub list_kind: ListKind,
    /// Zero-based list/paragraph indentation level, default `0`.
    pub indent_level: u8,
    /// Named Mathcad text style, default [`NamedTextStyle::Normal`].
    pub style_name: NamedTextStyle,
    /// Left paragraph indentation in points (`FlowDocument` `Margin` left).
    pub left_indent_pt: f32,
    /// First-line indentation in points (`FlowDocument` `TextIndent`).
    pub text_indent_pt: f32,
}

impl ParagraphStyle {
    /// True when every field is at its default value.
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// Character formatting for a styled text run.
///
/// Booleans are `false` when omitted; `font_family`, `font_size`, `color`, and
/// `highlight` are absent (`None`) when inherited from the paragraph or
/// document defaults. Colors use Mathcad's HTML color syntax (`#rgb`,
/// `#rrggbb`, or `#aarrggbb`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TextRunStyle {
    /// Font family name, e.g. `"Tahoma"`.
    pub font_family: Option<String>,
    /// Font size in points; finite, positive, and at most
    /// [`MAX_FONT_SIZE_PT`].
    pub font_size: Option<f32>,
    /// Bold font weight.
    pub bold: bool,
    /// Italic font style.
    pub italic: bool,
    /// Underline decoration.
    pub underline: bool,
    /// Strikethrough decoration.
    pub strikethrough: bool,
    /// Baseline script positioning, default [`TextScript::Normal`].
    pub script: TextScript,
    /// Foreground text color in `#rgb`, `#rrggbb`, or `#aarrggbb` form.
    pub color: Option<String>,
    /// Background highlight color in `#rgb`, `#rrggbb`, or `#aarrggbb` form.
    pub highlight: Option<String>,
}

impl TextRunStyle {
    /// True when every field is at its default/absent value.
    pub fn is_default(&self) -> bool {
        self.font_family.is_none()
            && self.font_size.is_none()
            && !self.bold
            && !self.italic
            && !self.underline
            && !self.strikethrough
            && self.script == TextScript::Normal
            && self.color.is_none()
            && self.highlight.is_none()
    }
}

/// Styled text segment used inside a hyperlink.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TextRun {
    /// Text content preserved verbatim.
    pub text: String,
    /// Character formatting for this segment.
    pub style: TextRunStyle,
}

impl TextRun {
    /// Construct a styled run with explicit text and formatting.
    pub fn new(text: impl Into<String>, style: TextRunStyle) -> Self {
        Self {
            text: text.into(),
            style,
        }
    }

    /// Construct an unformatted run from plain text.
    pub fn plain(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            style: TextRunStyle::default(),
        }
    }
}

/// One inline element in a paragraph.
#[derive(Debug, Clone, PartialEq)]
pub enum InlineNode {
    /// Styled text run.
    Run {
        /// Text content preserved verbatim.
        text: String,
        /// Character formatting for this run.
        style: TextRunStyle,
    },
    /// Hyperlink wrapping one or more styled runs.
    Hyperlink {
        /// Validated destination URL or `#anchor` internal link.
        url: String,
        /// Linked styled runs; at least one run is required.
        runs: Vec<TextRun>,
    },
    /// Live inline math region embedded in the paragraph flow.
    EmbeddedMath {
        /// Stable embedded math identifier, unique within the document.
        id: u64,
        /// Statement AST evaluated at this point in reading order.
        statement: Statement,
        /// True for a display-only formula imported from a bare Mathcad
        /// inline math object, which is rendered but not calculated.
        display_only: bool,
    },
}

impl InlineNode {
    /// Construct a styled text run.
    pub fn run(text: impl Into<String>, style: TextRunStyle) -> Self {
        Self::Run {
            text: text.into(),
            style,
        }
    }

    /// Construct an unformatted plain text run.
    pub fn plain_run(text: impl Into<String>) -> Self {
        Self::Run {
            text: text.into(),
            style: TextRunStyle::default(),
        }
    }

    /// Construct a hyperlink from a URL and styled runs.
    pub fn hyperlink(url: impl Into<String>, runs: Vec<TextRun>) -> Self {
        Self::Hyperlink {
            url: url.into(),
            runs,
        }
    }

    /// Construct an inline embedded math node.
    pub fn embedded_math(id: u64, statement: Statement) -> Self {
        Self::EmbeddedMath {
            id,
            statement,
            display_only: false,
        }
    }

    /// Construct a display-only inline math node (rendered without calculation).
    pub fn embedded_display_math(id: u64, statement: Statement) -> Self {
        Self::EmbeddedMath {
            id,
            statement,
            display_only: true,
        }
    }

    /// Text content of a run or hyperlink; embedded math contributes an empty
    /// string because it has no textual representation in this model.
    pub fn plain_text(&self) -> String {
        match self {
            Self::Run { text, .. } => text.clone(),
            Self::Hyperlink { runs, .. } => runs.iter().map(|run| run.text.as_str()).collect(),
            Self::EmbeddedMath { .. } => String::new(),
        }
    }

    /// Embedded math payload when this inline node is [`Self::EmbeddedMath`].
    pub fn embedded_math_parts(&self) -> Option<(u64, &Statement)> {
        match self {
            Self::EmbeddedMath { id, statement, .. } => Some((*id, statement)),
            Self::Run { .. } | Self::Hyperlink { .. } => None,
        }
    }

    /// Whether this node is a display-only embedded math formula.
    pub fn is_display_only_math(&self) -> bool {
        matches!(
            self,
            Self::EmbeddedMath {
                display_only: true,
                ..
            }
        )
    }

    /// True when this node is [`Self::EmbeddedMath`].
    pub fn is_embedded_math(&self) -> bool {
        matches!(self, Self::EmbeddedMath { .. })
    }
}

/// One rich text paragraph: style metadata plus ordered inline nodes.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Paragraph {
    /// Paragraph formatting, alignment, list, and named style metadata.
    pub style: ParagraphStyle,
    /// Ordered inline content: runs, hyperlinks, and embedded math.
    pub inlines: Vec<InlineNode>,
}

impl Paragraph {
    /// Construct a paragraph with explicit style and inline content.
    pub fn new(style: ParagraphStyle, inlines: Vec<InlineNode>) -> Self {
        Self { style, inlines }
    }

    /// Construct a default-styled paragraph from plain text.
    ///
    /// Empty text produces a paragraph with no inline nodes; non-empty text
    /// produces a single unformatted run preserving every character.
    pub fn plain(text: &str) -> Self {
        let inlines = if text.is_empty() {
            Vec::new()
        } else {
            vec![InlineNode::plain_run(text)]
        };
        Self {
            style: ParagraphStyle::default(),
            inlines,
        }
    }

    /// Plain text of all runs and hyperlinks in this paragraph.
    ///
    /// Embedded math nodes are omitted.
    pub fn plain_text(&self) -> String {
        self.inlines
            .iter()
            .map(InlineNode::plain_text)
            .collect::<String>()
    }
}

/// Borrowed location and payload of one inline embedded math expression.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EmbeddedMathRef<'a> {
    /// Zero-based paragraph index containing the embedded math.
    pub paragraph: usize,
    /// Zero-based inline index within the paragraph.
    pub inline: usize,
    /// Stable embedded math identifier.
    pub id: u64,
    /// Statement AST evaluated at this document position.
    pub statement: &'a Statement,
    /// True for a display-only formula that is rendered but not calculated.
    pub display_only: bool,
}

/// Ordered rich text document: a sequence of paragraphs.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct RichTextDocument {
    /// Paragraphs in document reading order.
    pub paragraphs: Vec<Paragraph>,
    /// Color behind the whole text block in `#rgb`, `#rrggbb`, or `#aarrggbb`
    /// form (`FlowDocument` `Background`); `None` is transparent.
    pub background: Option<String>,
}

/// Look of the text blocks added to a worksheet from now on.
///
/// Prime keeps this as the text format of the worksheet content
/// (`areaLayoutStyle`). Changing it leaves existing blocks alone.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TextDefaults {
    /// Character formatting new text starts with.
    pub style: TextRunStyle,
    /// Color behind new text blocks, as in [`RichTextDocument::background`].
    pub background: Option<String>,
}

impl TextDefaults {
    /// True when new text blocks are plain and transparent.
    pub fn is_default(&self) -> bool {
        self.style.is_default() && self.background.is_none()
    }

    /// An empty text block with these defaults. The character formatting
    /// belongs to the text, so an empty block only carries the background.
    pub fn empty_document(&self) -> RichTextDocument {
        self.document("")
    }

    /// A text block holding `text` with these defaults.
    pub fn document(&self, text: &str) -> RichTextDocument {
        let mut document = RichTextDocument::from_plain_text(text);
        document.background.clone_from(&self.background);
        for inline in document.paragraphs.iter_mut().flat_map(|p| &mut p.inlines) {
            if let InlineNode::Run { style, .. } = inline {
                style.clone_from(&self.style);
            }
        }
        document
    }
}

impl RichTextDocument {
    /// Construct a rich text document from explicit paragraphs.
    pub fn new(paragraphs: Vec<Paragraph>) -> Self {
        Self {
            paragraphs,
            background: None,
        }
    }

    /// Convert plain text losslessly into a rich text document.
    ///
    /// The text is split on `\n`; every line becomes a default-styled
    /// paragraph. No other normalization is performed, so embedded `\r`,
    /// trailing newlines, NULs, and Unicode survive a round-trip through
    /// [`Self::plain_text`].
    pub fn from_plain_text(text: &str) -> Self {
        Self {
            paragraphs: text.split('\n').map(Paragraph::plain).collect(),
            background: None,
        }
    }

    /// Concatenate all paragraph text with `\n` separators.
    ///
    /// Embedded math nodes are omitted. For a document produced by
    /// [`Self::from_plain_text`] this is the exact original plain string.
    pub fn plain_text(&self) -> String {
        let mut out = String::new();
        for (index, paragraph) in self.paragraphs.iter().enumerate() {
            if index > 0 {
                out.push('\n');
            }
            out.push_str(&paragraph.plain_text());
        }
        out
    }

    /// Iterate embedded math expressions in exact paragraph and inline order.
    pub fn embedded_math(&self) -> impl Iterator<Item = EmbeddedMathRef<'_>> {
        self.paragraphs
            .iter()
            .enumerate()
            .flat_map(|(paragraph_index, paragraph)| {
                paragraph
                    .inlines
                    .iter()
                    .enumerate()
                    .filter_map(move |(inline_index, inline)| match inline {
                        InlineNode::EmbeddedMath {
                            id,
                            statement,
                            display_only,
                        } => Some(EmbeddedMathRef {
                            paragraph: paragraph_index,
                            inline: inline_index,
                            id: *id,
                            statement,
                            display_only: *display_only,
                        }),
                        InlineNode::Run { .. } | InlineNode::Hyperlink { .. } => None,
                    })
            })
    }

    /// True when the document contains no embedded math expressions.
    pub fn has_no_embedded_math(&self) -> bool {
        self.embedded_math().next().is_none()
    }
}

impl From<&str> for RichTextDocument {
    fn from(text: &str) -> Self {
        Self::from_plain_text(text)
    }
}

impl From<String> for RichTextDocument {
    fn from(text: String) -> Self {
        Self::from_plain_text(&text)
    }
}

impl From<RichTextDocument> for String {
    fn from(document: RichTextDocument) -> Self {
        document.plain_text()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enum_tokens_round_trip() {
        for alignment in [
            TextAlignment::Left,
            TextAlignment::Center,
            TextAlignment::Right,
            TextAlignment::Justify,
        ] {
            assert_eq!(TextAlignment::parse(alignment.as_str()), Some(alignment));
        }
        for kind in [ListKind::None, ListKind::Bullet, ListKind::Numbered] {
            assert_eq!(ListKind::parse(kind.as_str()), Some(kind));
        }
        for style in [
            NamedTextStyle::Normal,
            NamedTextStyle::Title,
            NamedTextStyle::Heading1,
            NamedTextStyle::Heading2,
            NamedTextStyle::Heading3,
            NamedTextStyle::Subtitle,
            NamedTextStyle::from_name("Note"),
        ] {
            assert_eq!(NamedTextStyle::parse(&style.token()), Some(style));
        }
        for script in [
            TextScript::Normal,
            TextScript::Subscript,
            TextScript::Superscript,
        ] {
            assert_eq!(TextScript::parse(script.as_str()), Some(script));
        }
        assert_eq!(TextAlignment::parse("LEFT"), None);
        assert_eq!(ListKind::parse("numbered_list"), None);
        assert_eq!(NamedTextStyle::parse("heading4"), None);
        assert_eq!(TextScript::parse("super"), None);
    }

    #[test]
    fn plain_text_conversion_is_lossless() {
        for text in [
            "",
            "a",
            "a\nb",
            "a\n",
            "\n",
            "\n\n",
            "  leading and trailing \r\nsecond line \u{0000} 😀",
        ] {
            let document = RichTextDocument::from_plain_text(text);
            assert_eq!(document.plain_text(), text);
            let via_from: RichTextDocument = text.into();
            assert_eq!(via_from, document);
        }
    }

    #[test]
    fn embedded_math_iterator_reports_positions() {
        let statement = Statement::Evaluate(mathcrab_core::Expr::Number(1.0));
        let document = RichTextDocument::new(vec![
            Paragraph::new(
                ParagraphStyle::default(),
                vec![
                    InlineNode::plain_run("a "),
                    InlineNode::embedded_math(7, statement.clone()),
                ],
            ),
            Paragraph::new(
                ParagraphStyle::default(),
                vec![
                    InlineNode::plain_run("b"),
                    InlineNode::embedded_math(9, statement.clone()),
                ],
            ),
        ]);
        let found: Vec<_> = document.embedded_math().collect();
        assert_eq!(found.len(), 2);
        assert_eq!(
            (found[0].paragraph, found[0].inline, found[0].id),
            (0, 1, 7)
        );
        assert_eq!(found[0].statement, &statement);
        assert_eq!(
            (found[1].paragraph, found[1].inline, found[1].id),
            (1, 1, 9)
        );
        assert!(!document.has_no_embedded_math());
        assert_eq!(document.plain_text(), "a \nb");
    }
}
