//! Pure worksheet Find & Replace engine.
//!
//! Searches plain text regions, styled rich-text runs/hyperlinks, rich-text
//! inline embedded math and top-level math sources (identifiers and string
//! literals). Options mirror Mathcad Prime's `FindOptions`: restrict to math
//! or text, match case, whole word only and highlight-all. Replacement mutates
//! live editor sources and returns a snapshot that supports replace-all undo.

use mathcrab_document::{InlineNode, RegionKind, RichTextDocument, Worksheet};

use crate::editor::grapheme_boundaries;
use crate::rich_text_editor::{EMBEDDED_MATH_MARKER, paragraph_flat_len, paragraph_flat_text};
use crate::session::{EditorContentSnapshot, EditorSession, linear_source_for_statement};

/// Search restrictions and matching options, mirroring Mathcad Prime's
/// `FindOptions` flags.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FindOptions {
    /// Search math region sources and inline embedded math expressions.
    pub find_in_math: bool,
    /// Search plain and rich text runs.
    pub find_in_text: bool,
    /// Match upper/lower case exactly.
    pub match_case: bool,
    /// Require matches to fall on whole-word boundaries.
    pub whole_word_only: bool,
    /// Highlight all matches (not just the current one).
    pub highlight_all: bool,
}

impl Default for FindOptions {
    fn default() -> Self {
        Self {
            find_in_math: true,
            find_in_text: true,
            match_case: false,
            whole_word_only: false,
            highlight_all: true,
        }
    }
}

/// One Find & Replace request with optional replacement text.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FindReplaceQuery {
    /// Text to search for.
    pub find_text: String,
    /// Replacement text; `None` for Find-only queries.
    pub replace_text: Option<String>,
    /// Matching options.
    pub options: FindOptions,
}

impl FindReplaceQuery {
    /// Build a Find-only query.
    pub fn find(find_text: impl Into<String>, options: FindOptions) -> Self {
        Self {
            find_text: find_text.into(),
            replace_text: None,
            options,
        }
    }

    /// Build a Find & Replace query.
    pub fn replace(
        find_text: impl Into<String>,
        replace_text: impl Into<String>,
        options: FindOptions,
    ) -> Self {
        Self {
            find_text: find_text.into(),
            replace_text: Some(replace_text.into()),
            options,
        }
    }

    /// True when the query has no searchable text.
    pub fn is_empty(&self) -> bool {
        self.find_text.is_empty()
    }
}

/// Status of a Find/Replace operation, mirroring Mathcad Prime's
/// `FindReplaceStatus` enum.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FindReplaceStatus {
    /// Query text is empty or there are no matches.
    #[default]
    Empty,
    /// Search wrapped past the last match.
    EndOfDocument,
    /// Search wrapped before the first match.
    BeginningOfDocument,
    /// No match found.
    NotFound,
    /// A replacement could not be applied (e.g. invalid math result).
    ExecuteReplaceFailed,
    /// Replacement was blocked as an invalid operation.
    InvalidOperation,
}

/// Concrete location of one search match.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MatchLocation {
    /// Byte range in a top-level math region's linear source.
    Math {
        /// Region id.
        region_id: u64,
        /// UTF-8 byte start in the source.
        start: usize,
        /// UTF-8 byte end in the source.
        end: usize,
    },
    /// Byte range in a plain text region.
    Text {
        /// Region id.
        region_id: u64,
        /// UTF-8 byte start in the text.
        start: usize,
        /// UTF-8 byte end in the text.
        end: usize,
    },
    /// Byte range in a rich text paragraph's flattened text (runs plus
    /// hyperlinks, with embedded math markers excluded from matching).
    RichText {
        /// Region id.
        region_id: u64,
        /// Zero-based paragraph index.
        paragraph: usize,
        /// Flat byte start in the paragraph.
        start: usize,
        /// Flat byte end in the paragraph.
        end: usize,
    },
    /// Byte range in an inline embedded math expression's linear source.
    EmbeddedMath {
        /// Enclosing rich text region id.
        region_id: u64,
        /// Zero-based paragraph index.
        paragraph: usize,
        /// Zero-based inline index of the embedded math node.
        inline: usize,
        /// Stable embedded math id.
        id: u64,
        /// Byte start in the linear source.
        start: usize,
        /// Byte end in the linear source.
        end: usize,
    },
}

impl MatchLocation {
    /// Enclosing worksheet region id.
    pub fn region_id(self) -> u64 {
        match self {
            Self::Math { region_id, .. }
            | Self::Text { region_id, .. }
            | Self::RichText { region_id, .. }
            | Self::EmbeddedMath { region_id, .. } => region_id,
        }
    }

    /// Byte start offset within the searched text/source.
    pub fn start(self) -> usize {
        match self {
            Self::Math { start, .. }
            | Self::Text { start, .. }
            | Self::RichText { start, .. }
            | Self::EmbeddedMath { start, .. } => start,
        }
    }

    /// Byte end offset within the searched text/source.
    pub fn end(self) -> usize {
        match self {
            Self::Math { end, .. }
            | Self::Text { end, .. }
            | Self::RichText { end, .. }
            | Self::EmbeddedMath { end, .. } => end,
        }
    }
}

/// One Find & Replace match.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FindMatch {
    /// Concrete location.
    pub location: MatchLocation,
    /// Matched text as it appears in the document.
    pub text: String,
}

impl FindMatch {
    /// Enclosing worksheet region id.
    pub fn region_id(&self) -> u64 {
        self.location.region_id()
    }
}

/// Result of a replace-all operation including the pre-edit snapshot used for
/// undo.
#[derive(Debug, Clone, PartialEq)]
pub struct ReplaceAllOutcome {
    /// Number of replacements applied.
    pub replaced: usize,
    /// Number of matches skipped because replacement produced invalid math.
    pub skipped: usize,
    /// Editor content snapshot captured before any replacement.
    pub before: EditorContentSnapshot,
    /// Overall status.
    pub status: FindReplaceStatus,
}

/// Case-sensitive or case-insensitive substring match spans in `haystack`.
fn find_spans(haystack: &str, needle: &str, match_case: bool) -> Vec<(usize, usize)> {
    let mut spans = Vec::new();
    if needle.is_empty() {
        return spans;
    }
    if match_case {
        let mut search_from = 0usize;
        while let Some(relative) = haystack[search_from..].find(needle) {
            let start = search_from + relative;
            let end = start + needle.len();
            spans.push((start, end));
            search_from = end;
            if search_from >= haystack.len() {
                break;
            }
        }
        return spans;
    }
    let needle_chars: Vec<String> = needle
        .chars()
        .map(|ch| ch.to_lowercase().collect())
        .collect();
    let haystack_chars: Vec<(usize, char)> = haystack.char_indices().collect();
    let mut index = 0usize;
    while index < haystack_chars.len() {
        let start_byte = haystack_chars[index].0;
        let mut needle_index = 0usize;
        let mut hay_pos = index;
        let mut matched_end: Option<usize> = None;
        while needle_index < needle_chars.len() && hay_pos < haystack_chars.len() {
            let lowered: String = haystack_chars[hay_pos].1.to_lowercase().collect();
            if lowered == needle_chars[needle_index] {
                hay_pos += 1;
                needle_index += 1;
                if needle_index == needle_chars.len() {
                    matched_end = Some(if hay_pos < haystack_chars.len() {
                        haystack_chars[hay_pos].0
                    } else {
                        haystack.len()
                    });
                }
            } else {
                break;
            }
        }
        if let Some(end) = matched_end {
            spans.push((start_byte, end));
            index = hay_pos.max(index + 1);
        } else {
            index += 1;
        }
    }
    spans
}

fn is_word_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

fn is_whole_word(haystack: &str, start: usize, end: usize) -> bool {
    let before_ok = haystack[..start]
        .chars()
        .next_back()
        .is_none_or(|ch| !is_word_char(ch));
    let after_ok = haystack[end..]
        .chars()
        .next()
        .is_none_or(|ch| !is_word_char(ch));
    before_ok && after_ok
}

fn collect_matches_in_text(
    haystack: &str,
    needle: &str,
    options: FindOptions,
    make_location: impl Fn(usize, usize) -> MatchLocation,
    out: &mut Vec<FindMatch>,
) {
    for (start, end) in find_spans(haystack, needle, options.match_case) {
        if options.whole_word_only && !is_whole_word(haystack, start, end) {
            continue;
        }
        if &haystack[start..end] == needle || !haystack[start..end].is_empty() {
            out.push(FindMatch {
                location: make_location(start, end),
                text: haystack[start..end].to_string(),
            });
        }
    }
}

/// Collect all matches across the worksheet in reading order.
pub fn find_matches(
    worksheet: &Worksheet,
    editor: Option<&EditorSession>,
    query: &FindReplaceQuery,
) -> Vec<FindMatch> {
    let mut matches = Vec::new();
    if query.is_empty() {
        return matches;
    }
    let options = query.options;
    if !options.find_in_math && !options.find_in_text {
        return matches;
    }
    let needle = query.find_text.as_str();
    for region in worksheet.evaluation_order() {
        match &region.kind {
            RegionKind::Math(statement) => {
                if !options.find_in_math {
                    continue;
                }
                let source = editor
                    .and_then(|editor| editor.region_source(region.id))
                    .map(str::to_string)
                    .unwrap_or_else(|| linear_source_for_statement(statement));
                collect_matches_in_text(
                    &source,
                    needle,
                    options,
                    |start, end| MatchLocation::Math {
                        region_id: region.id,
                        start,
                        end,
                    },
                    &mut matches,
                );
            }
            RegionKind::Text(text) => {
                if !options.find_in_text {
                    continue;
                }
                let source = editor
                    .and_then(|editor| editor.region_text_source(region.id))
                    .unwrap_or(text.as_str());
                collect_matches_in_text(
                    source,
                    needle,
                    options,
                    |start, end| MatchLocation::Text {
                        region_id: region.id,
                        start,
                        end,
                    },
                    &mut matches,
                );
            }
            RegionKind::RichText(document) => {
                let live: &RichTextDocument = editor
                    .and_then(|editor| editor.region_rich_text_document(region.id))
                    .unwrap_or(document);
                for (paragraph_index, paragraph) in live.paragraphs.iter().enumerate() {
                    if options.find_in_text {
                        let flat = paragraph_flat_text(paragraph);
                        for (start, end) in find_spans(&flat, needle, options.match_case) {
                            if flat[start..end].contains(EMBEDDED_MATH_MARKER) {
                                continue;
                            }
                            if options.whole_word_only && !is_whole_word(&flat, start, end) {
                                continue;
                            }
                            matches.push(FindMatch {
                                location: MatchLocation::RichText {
                                    region_id: region.id,
                                    paragraph: paragraph_index,
                                    start,
                                    end,
                                },
                                text: flat[start..end].to_string(),
                            });
                        }
                    }
                    if options.find_in_math {
                        for (inline_index, inline) in paragraph.inlines.iter().enumerate() {
                            let InlineNode::EmbeddedMath { id, statement, .. } = inline else {
                                continue;
                            };
                            let source = linear_source_for_statement(statement);
                            collect_matches_in_text(
                                &source,
                                needle,
                                options,
                                |start, end| MatchLocation::EmbeddedMath {
                                    region_id: region.id,
                                    paragraph: paragraph_index,
                                    inline: inline_index,
                                    id: *id,
                                    start,
                                    end,
                                },
                                &mut matches,
                            );
                        }
                    }
                }
            }
            _ => {}
        }
    }
    matches
}

/// Replace a single match in the live editor/worksheet sources.
///
/// Returns `false` when the replacement text cannot be applied (for example a
/// replacement that leaves embedded math unparseable).
pub fn apply_replacement(
    worksheet: &Worksheet,
    editor: &mut EditorSession,
    location: MatchLocation,
    replacement: &str,
) -> bool {
    match location {
        MatchLocation::Math {
            region_id,
            start,
            end,
        }
        | MatchLocation::Text {
            region_id,
            start,
            end,
        } => {
            let Some(region) = worksheet.region(region_id) else {
                return false;
            };
            let current = editor
                .region_source(region_id)
                .map(str::to_string)
                .or_else(|| match &region.kind {
                    RegionKind::Text(text) => Some(text.clone()),
                    RegionKind::Math(statement) => Some(linear_source_for_statement(statement)),
                    _ => None,
                });
            let Some(current) = current else {
                return false;
            };
            if start > end
                || end > current.len()
                || !current.is_char_boundary(start)
                || !current.is_char_boundary(end)
            {
                return false;
            }
            let mut next = String::with_capacity(current.len() - (end - start) + replacement.len());
            next.push_str(&current[..start]);
            next.push_str(replacement);
            next.push_str(&current[end..]);
            if matches!(region.kind, RegionKind::Math(_))
                && !next.trim().is_empty()
                && mathcrab_parser::parse_statement(&next).is_err()
            {
                return false;
            }
            editor.replace_region_source_for_find(region_id, &next)
        }
        MatchLocation::RichText {
            region_id,
            paragraph,
            start,
            end,
        } => {
            let Some(rich) = editor.region_rich_text_editor_mut(region_id) else {
                return false;
            };
            let changed = rich.replace_paragraph_range(paragraph, start, end, replacement);
            if changed {
                editor.touch_rich_text_region(region_id);
            }
            changed
        }
        MatchLocation::EmbeddedMath {
            region_id,
            paragraph: _,
            inline: _,
            id,
            start,
            end,
        } => {
            let Some(rich) = editor.region_rich_text_editor(region_id) else {
                return false;
            };
            let Some(statement) = rich
                .document()
                .embedded_math()
                .find(|item| item.id == id)
                .map(|item| item.statement.clone())
            else {
                return false;
            };
            let source = linear_source_for_statement(&statement);
            if start > end
                || end > source.len()
                || !source.is_char_boundary(start)
                || !source.is_char_boundary(end)
            {
                return false;
            }
            let mut next = String::with_capacity(source.len() - (end - start) + replacement.len());
            next.push_str(&source[..start]);
            next.push_str(replacement);
            next.push_str(&source[end..]);
            let parsed = if next.trim().is_empty() {
                None
            } else {
                match mathcrab_parser::parse_statement(&next) {
                    Ok(statement) => Some(statement),
                    Err(_) => return false,
                }
            };
            let Some(rich) = editor.region_rich_text_editor_mut(region_id) else {
                return false;
            };
            let changed = if let Some(statement) = parsed {
                rich.set_embedded_math_statement(id, statement)
            } else {
                false
            };
            if changed {
                editor.touch_rich_text_region(region_id);
            }
            changed
        }
    }
}

/// Apply a replacement to all current matches.
///
/// Matches are applied in reverse document order so byte offsets stay valid.
/// The returned [`ReplaceAllOutcome`] carries the pre-edit editor snapshot so
/// callers can undo replace-all atomically.
pub fn replace_all(
    worksheet: &Worksheet,
    editor: &mut EditorSession,
    query: &FindReplaceQuery,
) -> ReplaceAllOutcome {
    let before = editor.snapshot_content();
    if query.is_empty() {
        return ReplaceAllOutcome {
            replaced: 0,
            skipped: 0,
            before,
            status: FindReplaceStatus::Empty,
        };
    }
    let Some(replacement) = query.replace_text.as_deref() else {
        return ReplaceAllOutcome {
            replaced: 0,
            skipped: 0,
            before,
            status: FindReplaceStatus::InvalidOperation,
        };
    };
    let matches = find_matches(worksheet, Some(editor), query);
    if matches.is_empty() {
        return ReplaceAllOutcome {
            replaced: 0,
            skipped: 0,
            before,
            status: FindReplaceStatus::NotFound,
        };
    }
    let mut replaced = 0usize;
    let mut skipped = 0usize;
    for matched in matches.into_iter().rev() {
        if apply_replacement(worksheet, editor, matched.location, replacement) {
            replaced += 1;
        } else {
            skipped += 1;
        }
    }
    ReplaceAllOutcome {
        replaced,
        skipped,
        before,
        status: if replaced > 0 {
            FindReplaceStatus::Empty
        } else {
            FindReplaceStatus::ExecuteReplaceFailed
        },
    }
}

/// Replace the current search match and refresh matches.
pub fn replace_current(
    worksheet: &Worksheet,
    editor: &mut EditorSession,
    query: &FindReplaceQuery,
    current_index: Option<usize>,
) -> (usize, Option<usize>) {
    if query.is_empty() {
        return (0, None);
    }
    let Some(replacement) = query.replace_text.as_deref() else {
        return (0, current_index);
    };
    let matches = find_matches(worksheet, Some(editor), query);
    let Some(index) = current_index.filter(|&index| index < matches.len()) else {
        return (0, None);
    };
    let location = matches[index].location;
    let applied = usize::from(apply_replacement(worksheet, editor, location, replacement));
    let next_matches = find_matches(worksheet, Some(editor), query);
    let next_index = if next_matches.is_empty() {
        None
    } else {
        Some(index.min(next_matches.len() - 1))
    };
    (applied, next_index)
}

/// Stateful Find & Replace navigation helper.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FindReplaceState {
    /// Current query.
    pub query: FindReplaceQuery,
    /// Cached matches.
    pub matches: Vec<FindMatch>,
    /// Index of the active match in [`Self::matches`].
    pub current: Option<usize>,
    /// Last operation status.
    pub status: FindReplaceStatus,
}

impl FindReplaceState {
    /// Construct an empty Find & Replace state.
    pub fn new() -> Self {
        Self::default()
    }

    /// Set the query text and replacement text, refreshing matches.
    pub fn set_query(
        &mut self,
        find_text: impl Into<String>,
        replace_text: impl Into<String>,
        options: FindOptions,
        worksheet: &Worksheet,
        editor: Option<&EditorSession>,
    ) {
        self.query = FindReplaceQuery::replace(find_text, replace_text, options);
        self.refresh(worksheet, editor);
    }

    /// Refresh cached matches from the current worksheet/editor state.
    pub fn refresh(&mut self, worksheet: &Worksheet, editor: Option<&EditorSession>) {
        if self.query.is_empty() {
            self.matches.clear();
            self.current = None;
            self.status = FindReplaceStatus::Empty;
            return;
        }
        self.matches = find_matches(worksheet, editor, &self.query);
        if self.matches.is_empty() {
            self.current = None;
            self.status = FindReplaceStatus::NotFound;
        } else if let Some(current) = self.current {
            let clamped = current.min(self.matches.len() - 1);
            self.current = Some(clamped);
            self.status = FindReplaceStatus::Empty;
        } else {
            self.current = None;
            self.status = FindReplaceStatus::Empty;
        }
    }

    /// Advance to the next match, wrapping to the first.
    pub fn find_next(
        &mut self,
        worksheet: &Worksheet,
        editor: Option<&EditorSession>,
    ) -> Option<usize> {
        self.refresh(worksheet, editor);
        if self.matches.is_empty() {
            return None;
        }
        let next = match self.current {
            Some(current) if current + 1 < self.matches.len() => current + 1,
            Some(_) => {
                self.status = FindReplaceStatus::EndOfDocument;
                0
            }
            None => 0,
        };
        self.current = Some(next);
        Some(next)
    }

    /// Move to the previous match, wrapping to the last.
    pub fn find_previous(
        &mut self,
        worksheet: &Worksheet,
        editor: Option<&EditorSession>,
    ) -> Option<usize> {
        self.refresh(worksheet, editor);
        if self.matches.is_empty() {
            return None;
        }
        let previous = match self.current {
            Some(current) if current > 0 => current - 1,
            Some(_) => {
                self.status = FindReplaceStatus::BeginningOfDocument;
                self.matches.len() - 1
            }
            None => 0,
        };
        self.current = Some(previous);
        Some(previous)
    }

    /// Active match, if any.
    pub fn current_match(&self) -> Option<&FindMatch> {
        self.current.and_then(|index| self.matches.get(index))
    }

    /// Number of cached matches.
    pub fn match_count(&self) -> usize {
        self.matches.len()
    }

    /// Replace the currently selected match.
    pub fn replace_current(&mut self, worksheet: &Worksheet, editor: &mut EditorSession) -> bool {
        let (replaced, next_index) = replace_current(worksheet, editor, &self.query, self.current);
        self.refresh(worksheet, Some(editor));
        if replaced > 0 {
            self.current = next_index;
            true
        } else {
            false
        }
    }

    /// Replace all matches and return the undo-aware outcome.
    pub fn replace_all(
        &mut self,
        worksheet: &Worksheet,
        editor: &mut EditorSession,
    ) -> ReplaceAllOutcome {
        let outcome = replace_all(worksheet, editor, &self.query);
        self.refresh(worksheet, Some(editor));
        self.status = outcome.status;
        outcome
    }
}

/// Return the byte span of the paragraph's flattened text for `location`.
pub fn rich_text_paragraph_text(document: &RichTextDocument, paragraph: usize) -> Option<String> {
    let paragraph = document.paragraphs.get(paragraph)?;
    Some(paragraph_flat_text(paragraph))
}

/// Total flat byte length of a rich text paragraph.
pub fn rich_text_flat_len(document: &RichTextDocument, paragraph: usize) -> Option<usize> {
    let paragraph = document.paragraphs.get(paragraph)?;
    Some(paragraph_flat_len(paragraph))
}

/// Snap a byte offset to a grapheme boundary in a string; returns the offset
/// unchanged when it is already on a boundary.
pub fn is_grapheme_boundary(text: &str, offset: usize) -> bool {
    grapheme_boundaries(text).contains(&offset)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rich_text_editor::{RichTextEditor, RichTextPosition};
    use mathcrab_core::{Expr, Statement};
    use mathcrab_document::{
        ListKind, NamedTextStyle, Paragraph, ParagraphStyle, TextAlignment, TextRunStyle,
    };
    use mathcrab_parser::parse_statement;

    fn parse(source: &str) -> Statement {
        parse_statement(source).expect("valid source")
    }

    fn sample_worksheet() -> (Worksheet, u64, u64, u64) {
        let mut ws = Worksheet::new("Find");
        let math_id = ws.add(
            mathcrab_document::Position { x: 0.0, y: 0.0 },
            RegionKind::Math(parse("alpha * 2")),
        );
        let text_id = ws.add(
            mathcrab_document::Position { x: 0.0, y: 40.0 },
            RegionKind::Text("alpha beta alpha".into()),
        );
        let rich = RichTextDocument::new(vec![Paragraph::new(
            ParagraphStyle {
                alignment: TextAlignment::Left,
                list_kind: ListKind::None,
                indent_level: 0,
                style_name: NamedTextStyle::Normal,
                left_indent_pt: 0.0,
                text_indent_pt: 0.0,
            },
            vec![
                InlineNode::run(
                    "al",
                    TextRunStyle {
                        bold: true,
                        ..TextRunStyle::default()
                    },
                ),
                InlineNode::run("pha", TextRunStyle::default()),
                InlineNode::plain_run(" group "),
                InlineNode::embedded_math(900, parse("alpha + 1")),
            ],
        )]);
        let rich_id = ws.add(
            mathcrab_document::Position { x: 0.0, y: 80.0 },
            RegionKind::RichText(rich),
        );
        (ws, math_id, text_id, rich_id)
    }

    #[test]
    fn finds_across_text_rich_runs_math_and_embedded_math() {
        let (ws, _math_id, _text_id, rich_id) = sample_worksheet();
        let editor = EditorSession::from_worksheet(&ws);
        let query = FindReplaceQuery::find("alpha", FindOptions::default());
        let matches = find_matches(&ws, Some(&editor), &query);
        // math source, plain text x2, rich "...alpha" once (split across runs),
        // embedded math source once.
        assert_eq!(matches.len(), 5);
        let regions: Vec<u64> = matches.iter().map(FindMatch::region_id).collect();
        assert_eq!(regions[3], rich_id);
        assert_eq!(regions[4], rich_id);
        assert!(matches.iter().any(|matched| matches!(
            matched.location,
            MatchLocation::RichText { paragraph: 0, .. }
        )));
        assert!(matches.iter().any(|matched| matches!(
            matched.location,
            MatchLocation::EmbeddedMath { id: 900, .. }
        )));

        // Case-sensitive and whole-word restrictions.
        let case_query = FindReplaceQuery::find(
            "Alpha",
            FindOptions {
                match_case: true,
                ..FindOptions::default()
            },
        );
        assert!(find_matches(&ws, Some(&editor), &case_query).is_empty());
        let whole_query = FindReplaceQuery::find(
            "alp",
            FindOptions {
                whole_word_only: true,
                ..FindOptions::default()
            },
        );
        assert!(find_matches(&ws, Some(&editor), &whole_query).is_empty());
        let whole_ok = FindReplaceQuery::find(
            "alpha",
            FindOptions {
                whole_word_only: true,
                ..FindOptions::default()
            },
        );
        assert_eq!(find_matches(&ws, Some(&editor), &whole_ok).len(), 5);

        // Restrict to math or text.
        let math_only = FindReplaceQuery::find(
            "alpha",
            FindOptions {
                find_in_text: false,
                ..FindOptions::default()
            },
        );
        let math_matches = find_matches(&ws, Some(&editor), &math_only);
        assert_eq!(math_matches.len(), 2);
        assert!(math_matches.iter().all(|matched| !matches!(
            matched.location,
            MatchLocation::Text { .. } | MatchLocation::RichText { .. }
        )));
        let text_only = FindReplaceQuery::find(
            "alpha",
            FindOptions {
                find_in_math: false,
                ..FindOptions::default()
            },
        );
        let text_matches = find_matches(&ws, Some(&editor), &text_only);
        assert_eq!(text_matches.len(), 3);
        assert!(text_matches.iter().all(|matched| !matches!(
            matched.location,
            MatchLocation::Math { .. } | MatchLocation::EmbeddedMath { .. }
        )));
    }

    #[test]
    fn navigation_highlights_next_previous_and_wraps() {
        let (ws, _math, _text, _rich) = sample_worksheet();
        let editor = EditorSession::from_worksheet(&ws);
        let mut state = FindReplaceState::new();
        state.set_query("alpha", "", FindOptions::default(), &ws, Some(&editor));
        assert_eq!(state.match_count(), 5);
        assert_eq!(state.current, None);
        assert_eq!(state.find_next(&ws, Some(&editor)), Some(0));
        assert_eq!(state.find_next(&ws, Some(&editor)), Some(1));
        assert_eq!(state.find_previous(&ws, Some(&editor)), Some(0));
        assert_eq!(state.find_previous(&ws, Some(&editor)), Some(4));
        assert_eq!(state.status, FindReplaceStatus::BeginningOfDocument);
        assert_eq!(state.find_next(&ws, Some(&editor)), Some(0));
        assert_eq!(state.find_previous(&ws, Some(&editor)), Some(4));
        assert_eq!(state.status, FindReplaceStatus::BeginningOfDocument);
        state.set_query("missing", "", FindOptions::default(), &ws, Some(&editor));
        assert_eq!(state.match_count(), 0);
        assert_eq!(state.status, FindReplaceStatus::NotFound);
    }

    #[test]
    fn replace_all_applies_to_all_sources_and_can_undo_via_snapshot() {
        let (ws, math_id, text_id, rich_id) = sample_worksheet();
        let mut editor = EditorSession::from_worksheet(&ws);
        let query = FindReplaceQuery::replace("alpha", "omega", FindOptions::default());
        let outcome = replace_all(&ws, &mut editor, &query);
        assert_eq!(outcome.replaced, 5);
        assert_eq!(outcome.skipped, 0);
        assert_eq!(editor.region_source(math_id), Some("(omega*2)"));
        assert_eq!(editor.region_text_source(text_id), Some("omega beta omega"));
        let rich_doc = editor.region_rich_text_document(rich_id).unwrap();
        assert_eq!(rich_doc.paragraphs[0].plain_text(), "omega group ");
        // Style of the split bold "al" run is preserved on the replaced text.
        let InlineNode::Run { text, style } = &rich_doc.paragraphs[0].inlines[0] else {
            panic!("run expected");
        };
        assert_eq!(text, "omega");
        assert!(style.bold);
        // Embedded math identifier was replaced in source and parsed back.
        let embedded = rich_doc.embedded_math().next().unwrap();
        assert_eq!(embedded.statement, &parse("omega + 1"));

        // Restore snapshot = undo replace-all.
        editor.restore_content(outcome.before);
        assert_eq!(editor.region_source(math_id), Some("(alpha*2)"));
        assert_eq!(editor.region_text_source(text_id), Some("alpha beta alpha"));
        assert_eq!(
            editor
                .region_rich_text_document(rich_id)
                .unwrap()
                .paragraphs[0]
                .plain_text(),
            "alpha group "
        );
    }

    #[test]
    fn replace_all_undoes_rich_text_editor_snapshot_and_skips_invalid_math() {
        let mut ws = Worksheet::new("Rich find");
        let document = RichTextDocument::from_plain_text("one one");
        let rich_id = ws.add(
            mathcrab_document::Position::default(),
            RegionKind::RichText(document),
        );
        let mut editor = EditorSession::from_worksheet(&ws);
        let query = FindReplaceQuery::replace("one", "two", FindOptions::default());
        let outcome = replace_all(&ws, &mut editor, &query);
        assert_eq!(outcome.replaced, 2);
        assert_eq!(
            editor
                .region_rich_text_document(rich_id)
                .unwrap()
                .plain_text(),
            "two two"
        );
        editor.restore_content(outcome.before);
        assert_eq!(
            editor
                .region_rich_text_document(rich_id)
                .unwrap()
                .plain_text(),
            "one one"
        );

        // Invalid math replacement is skipped rather than corrupting the AST.
        let mut ws2 = Worksheet::new("Math find");
        let math_id = ws2.add(
            mathcrab_document::Position::default(),
            RegionKind::Math(parse("x + 1")),
        );
        let mut editor2 = EditorSession::from_worksheet(&ws2);
        let bad = FindReplaceQuery::replace("x", "@@", FindOptions::default());
        let outcome = replace_all(&ws2, &mut editor2, &bad);
        assert_eq!(outcome.replaced, 0);
        assert_eq!(outcome.skipped, 1);
        assert_eq!(outcome.status, FindReplaceStatus::ExecuteReplaceFailed);
        assert_eq!(editor2.region_source(math_id), Some("(x + 1)"));
    }

    #[test]
    fn replace_current_advances_and_rich_editor_state_is_reusable() {
        let mut ws = Worksheet::new("Replace current");
        let text_id = ws.add(
            mathcrab_document::Position::default(),
            RegionKind::Text("cat cat cat".into()),
        );
        let mut editor = EditorSession::from_worksheet(&ws);
        let mut state = FindReplaceState::new();
        state.set_query("cat", "dog", FindOptions::default(), &ws, Some(&editor));
        assert_eq!(state.match_count(), 3);
        assert_eq!(state.find_next(&ws, Some(&editor)), Some(0));
        assert!(state.replace_current(&ws, &mut editor));
        assert_eq!(editor.region_text_source(text_id), Some("dog cat cat"));
        assert_eq!(state.match_count(), 2);
        assert_eq!(state.current, Some(0));

        // Rich text editor selection/position helper agrees with match offsets.
        let mut rich_editor = RichTextEditor::new(RichTextDocument::from_plain_text("alpha"));
        rich_editor.set_selection(RichTextPosition::new(0, 1), RichTextPosition::new(0, 4));
        assert_eq!(rich_editor.selected_text(), "lph");
        let doc = rich_editor.document().clone();
        assert_eq!(rich_text_paragraph_text(&doc, 0).as_deref(), Some("alpha"));
        assert_eq!(rich_text_flat_len(&doc, 0), Some(5));
        assert!(is_grapheme_boundary("alpha", 3));
        assert!(!is_grapheme_boundary("alpha", 99));
        let _ = Expr::Number(1.0);
    }
}
