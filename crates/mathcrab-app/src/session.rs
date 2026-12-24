//! Toolkit-free per-document editing session for math and text regions.
//!
//! The session owns the linear source and caret/selection for every math and
//! plain text region, parses math source with `mathcrab-parser`, records
//! source-dirty events and routes edits through the per-document
//! [`EditHistory`]. It does not mutate the persisted `Worksheet` AST;
//! evaluation consumes the session's parsed statements and M4 saves
//! materialise valid sources back into ASTs via
//! [`materialize_worksheet_for_save`].

use std::collections::BTreeMap;
use std::fmt;
use std::ops::Range;

use mathcrab_core::Statement;
use mathcrab_document::{RegionKind, RichTextDocument, Worksheet};
use mathcrab_parser::parse_statement;
use mathcrab_render::to_text;

use crate::formatting::source_has_explicit_eval;

use crate::editor::{EditBuffer, Selection, Template};
use crate::history::{EditHistory, EditKind, EditTransaction};
use crate::rich_text_editor::RichTextEditor;

/// A parser diagnostic converted to character and byte source positions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseDiagnostic {
    /// Zero-based character offset reported by `mathcrab-parser`.
    pub char_pos: usize,
    /// UTF-8 byte span of the offending character, or `len..len` at EOF.
    pub span: Range<usize>,
    /// Human-readable parser message.
    pub message: String,
}

impl fmt::Display for ParseDiagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "parse error at {}: {}", self.char_pos, self.message)
    }
}

/// Result of parsing one linear math source string.
#[derive(Debug, Clone, PartialEq)]
pub enum ParseState {
    /// Source is empty or only whitespace; valid focused placeholder, no error.
    Empty,
    /// Source parsed successfully into a statement.
    Valid(Statement),
    /// Source failed to parse with an inline diagnostic.
    Invalid(ParseDiagnostic),
}

impl ParseState {
    /// True when the source parsed successfully.
    pub fn is_valid(&self) -> bool {
        matches!(self, Self::Valid(_))
    }

    /// True when the source is empty or whitespace-only.
    pub fn is_empty(&self) -> bool {
        matches!(self, Self::Empty)
    }

    /// Inline diagnostic when invalid.
    pub fn diagnostic(&self) -> Option<&ParseDiagnostic> {
        match self {
            Self::Invalid(diagnostic) => Some(diagnostic),
            Self::Empty | Self::Valid(_) => None,
        }
    }
}

/// Source-dirty event emitted by editing operations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SourceEvent {
    /// A region's source changed through an edit or history transition.
    SourceEdited {
        /// Region whose source changed.
        region_id: u64,
        /// Monotonic session revision after the change.
        revision: u64,
    },
    /// A math region entered edit mode.
    RegionOpened {
        /// Region being edited.
        region_id: u64,
    },
    /// The active region left edit mode.
    RegionClosed {
        /// Region that was being edited.
        region_id: u64,
    },
    /// Undo or redo restored a region's source.
    HistoryApplied {
        /// Region restored by undo/redo.
        region_id: u64,
        /// Monotonic session revision after the change.
        revision: u64,
        /// `true` for undo, `false` for redo.
        undo: bool,
    },
    /// The session was reset for a newly opened or closed document.
    DocumentLoaded,
}

/// Defensive upper bound on un-drained event records retained by a session.
const QUEUED_EVENT_LIMIT: usize = 1024;

/// Convert a statement AST into parseable canonical linear source.
///
/// `mathcrab_render::to_text` emits `·` for multiplication; the parser accepts
/// `*` instead, so the canonical source replaces that glyph to guarantee
/// round-tripping through `mathcrab-parser`.
pub fn linear_source_for_statement(statement: &Statement) -> String {
    to_text(statement).replace('·', "*")
}

/// Parse source, treating empty/whitespace source as a valid placeholder.
pub fn parse_source(source: &str) -> ParseState {
    if source.trim().is_empty() {
        return ParseState::Empty;
    }
    match parse_statement(source) {
        Ok(statement) => ParseState::Valid(statement),
        Err(error) => {
            let span = diagnostic_span(source, error.pos);
            ParseState::Invalid(ParseDiagnostic {
                char_pos: error.pos,
                span,
                message: error.message,
            })
        }
    }
}

fn diagnostic_span(source: &str, char_pos: usize) -> Range<usize> {
    match source.char_indices().nth(char_pos) {
        Some((byte, ch)) => byte..byte + ch.len_utf8(),
        None => source.len()..source.len(),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RegionEditKind {
    Math,
    Text,
    RichText,
}

#[derive(Debug, Clone, PartialEq)]
struct RegionEdit {
    buffer: EditBuffer,
    parsed: ParseState,
    last_valid_statement: Option<Statement>,
    last_valid_source: String,
    /// True when a parsed `Statement::Evaluate` came from an explicit `=`
    /// suffix (or a persisted `.mcrab` evaluation), false for a bare
    /// expression typed without `=`.
    explicit_eval: bool,
    /// Initial source loaded from a persisted worksheet statement.
    initial_source: String,
    /// True when the initial persisted statement was an explicit
    /// `Statement::Evaluate` (which has no `=` marker in linear source).
    initial_eval: bool,
    /// True while the buffer still holds the synthetic linear source
    /// generated from the worksheet AST (`to_text`), rather than live user
    /// source (which may carry explicit grouping parentheses).
    synthetic_source: bool,
    /// Initial synthetic-source state for history round-trips.
    initial_synthetic: bool,
    kind: RegionEditKind,
    rich: Option<RichTextEditor>,
}

impl RegionEdit {
    fn from_statement(statement: &Statement) -> Self {
        let source = linear_source_for_statement(statement);
        let parsed = parse_source(&source);
        let (last_valid_statement, last_valid_source) = match &parsed {
            ParseState::Valid(parsed_statement) => (Some(parsed_statement.clone()), source.clone()),
            ParseState::Empty | ParseState::Invalid(_) => (Some(statement.clone()), source.clone()),
        };
        let explicit_eval = matches!(statement, Statement::Evaluate(_));
        Self {
            buffer: EditBuffer::from_source(source.clone()),
            parsed,
            last_valid_statement,
            last_valid_source,
            explicit_eval,
            initial_source: source,
            initial_eval: explicit_eval,
            synthetic_source: true,
            initial_synthetic: true,
            kind: RegionEditKind::Math,
            rich: None,
        }
    }

    fn from_text(text: &str) -> Self {
        Self {
            buffer: EditBuffer::from_source(text),
            parsed: ParseState::Empty,
            last_valid_statement: None,
            last_valid_source: String::new(),
            explicit_eval: false,
            initial_source: String::new(),
            initial_eval: false,
            synthetic_source: false,
            initial_synthetic: false,
            kind: RegionEditKind::Text,
            rich: None,
        }
    }

    fn from_rich(document: &RichTextDocument) -> Self {
        Self {
            buffer: EditBuffer::from_source(""),
            parsed: ParseState::Empty,
            last_valid_statement: None,
            last_valid_source: String::new(),
            explicit_eval: false,
            initial_source: String::new(),
            initial_eval: false,
            synthetic_source: false,
            initial_synthetic: false,
            kind: RegionEditKind::RichText,
            rich: Some(RichTextEditor::new(document.clone())),
        }
    }

    fn empty_math() -> Self {
        Self {
            buffer: EditBuffer::from_source(""),
            parsed: ParseState::Empty,
            last_valid_statement: None,
            last_valid_source: String::new(),
            explicit_eval: false,
            initial_source: String::new(),
            initial_eval: false,
            synthetic_source: false,
            initial_synthetic: false,
            kind: RegionEditKind::Math,
            rich: None,
        }
    }

    fn update_explicit_eval(&mut self, source: &str, parsed: &ParseState) {
        self.synthetic_source = self.initial_synthetic && source == self.initial_source;
        if !matches!(parsed, ParseState::Valid(_)) {
            return;
        }
        self.explicit_eval = if matches!(parsed, ParseState::Valid(Statement::Evaluate(_))) {
            source_has_explicit_eval(source) || (self.initial_eval && source == self.initial_source)
        } else {
            false
        };
    }

    fn is_math(&self) -> bool {
        self.kind == RegionEditKind::Math
    }

    fn is_text(&self) -> bool {
        self.kind == RegionEditKind::Text
    }

    fn is_rich_text(&self) -> bool {
        self.kind == RegionEditKind::RichText
    }
}

/// Opaque snapshot of all tracked region sources, parse states, selections
/// and the active region used by app-level structural undo transactions.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct EditorContentSnapshot {
    regions: BTreeMap<u64, RegionEdit>,
    active: Option<u64>,
}

impl EditorContentSnapshot {
    /// Approximate retained byte weight used by history bounds.
    pub fn estimated_bytes(&self) -> usize {
        let sources: usize = self
            .regions
            .values()
            .map(|region| {
                region.buffer.text().len()
                    + region
                        .rich
                        .as_ref()
                        .map_or(0, |editor| editor.document().plain_text().len())
            })
            .sum();
        sources.saturating_add(self.regions.len().saturating_mul(96))
    }
}

/// Per-document editor state: region sources, selection, history, IME preedit
/// and dirty/parse status.
#[derive(Debug, Clone, Default)]
pub struct EditorSession {
    regions: BTreeMap<u64, RegionEdit>,
    history: EditHistory,
    active: Option<u64>,
    revision: u64,
    dirty: bool,
    events: Vec<SourceEvent>,
    ime_preedit: String,
    now_ms: u64,
    journal: Vec<EditTransaction>,
}

impl EditorSession {
    /// Construct an empty session with no regions.
    pub fn new() -> Self {
        Self::default()
    }

    /// Build a session from all math and text regions in `worksheet`.
    ///
    /// Math linear source is derived from each statement; text regions keep
    /// their exact plain text. Each buffer starts with its caret at the end of
    /// the source.
    pub fn from_worksheet(worksheet: &Worksheet) -> Self {
        fn register(session: &mut EditorSession, regions: &[mathcrab_document::Region]) {
            for region in regions {
                match &region.kind {
                    RegionKind::Math(statement) => {
                        session
                            .regions
                            .insert(region.id, RegionEdit::from_statement(statement));
                    }
                    RegionKind::Text(text) => {
                        session
                            .regions
                            .insert(region.id, RegionEdit::from_text(text));
                    }
                    RegionKind::RichText(document) => {
                        session
                            .regions
                            .insert(region.id, RegionEdit::from_rich(document));
                    }
                    RegionKind::Area(area) => register(session, &area.children),
                    _ => {}
                }
            }
        }
        let mut session = Self::default();
        register(&mut session, worksheet.regions());
        session
    }

    /// Reset all region sources and clear history for a new document.
    pub fn reset_for_worksheet(&mut self, worksheet: &Worksheet) {
        *self = Self::from_worksheet(worksheet);
        self.push_event(SourceEvent::DocumentLoaded);
    }

    fn push_event(&mut self, event: SourceEvent) {
        if self.events.len() >= QUEUED_EVENT_LIMIT {
            self.events.remove(0);
        }
        self.events.push(event);
    }

    /// Set the deterministic timestamp used for coalescing decisions.
    pub fn set_now_ms(&mut self, now_ms: u64) {
        self.now_ms = now_ms;
    }

    /// Current timestamp in milliseconds.
    pub fn now_ms(&self) -> u64 {
        self.now_ms
    }

    /// Region currently in edit mode.
    pub fn active_region(&self) -> Option<u64> {
        self.active
    }

    /// Whether a math region is being edited.
    pub fn is_editing(&self) -> bool {
        self.active.is_some()
    }

    /// Currently edited region's derived linear source.
    pub fn active_source(&self) -> Option<&str> {
        let id = self.active?;
        self.region_source(id)
    }

    /// Currently edited region's parse state.
    pub fn active_parse_state(&self) -> Option<&ParseState> {
        let id = self.active?;
        self.region_parse_state(id)
    }

    /// Currently edited region's selection.
    pub fn active_selection(&self) -> Option<Selection> {
        let id = self.active?;
        self.regions
            .get(&id)
            .map(|region| region.buffer.selection())
    }

    /// Currently edited region's preedit (IME composition) text.
    pub fn ime_preedit(&self) -> &str {
        &self.ime_preedit
    }

    /// Linear source of a tracked math or text region.
    pub fn region_source(&self, region_id: u64) -> Option<&str> {
        self.regions
            .get(&region_id)
            .map(|region| region.buffer.text())
    }

    /// Exact plain text of a tracked text region, if it is a text region.
    pub fn region_text_source(&self, region_id: u64) -> Option<&str> {
        self.regions
            .get(&region_id)
            .filter(|region| region.is_text())
            .map(|region| region.buffer.text())
    }

    /// Whether a tracked region is a plain text region.
    pub fn region_is_text(&self, region_id: u64) -> bool {
        self.regions
            .get(&region_id)
            .is_some_and(RegionEdit::is_text)
    }

    /// Whether a tracked region is a rich text region.
    pub fn region_is_rich_text(&self, region_id: u64) -> bool {
        self.regions
            .get(&region_id)
            .is_some_and(RegionEdit::is_rich_text)
    }

    /// Whether a tracked region is a math region.
    pub fn region_is_math(&self, region_id: u64) -> bool {
        self.regions
            .get(&region_id)
            .is_some_and(RegionEdit::is_math)
    }

    /// Live rich text document for a tracked rich text region.
    pub fn region_rich_text_document(&self, region_id: u64) -> Option<&RichTextDocument> {
        self.regions
            .get(&region_id)
            .filter(|region| region.is_rich_text())
            .and_then(|region| region.rich.as_ref())
            .map(RichTextEditor::document)
    }

    /// Live rich text editor for a tracked rich text region.
    pub fn region_rich_text_editor(&self, region_id: u64) -> Option<&RichTextEditor> {
        self.regions
            .get(&region_id)
            .and_then(|region| region.rich.as_ref())
    }

    /// Mutable live rich text editor for a tracked rich text region.
    pub fn region_rich_text_editor_mut(&mut self, region_id: u64) -> Option<&mut RichTextEditor> {
        self.regions
            .get_mut(&region_id)
            .and_then(|region| region.rich.as_mut())
    }

    /// Mutable live rich text editor for the active region.
    pub fn active_rich_text_editor(&self) -> Option<&RichTextEditor> {
        let id = self.active?;
        self.region_rich_text_editor(id)
    }

    /// Mutable live rich text editor for the active region.
    pub fn active_rich_text_editor_mut(&mut self) -> Option<&mut RichTextEditor> {
        let id = self.active?;
        self.region_rich_text_editor_mut(id)
    }

    /// Parse state of a tracked math region (`None` for text/rich regions).
    pub fn region_parse_state(&self, region_id: u64) -> Option<&ParseState> {
        self.regions
            .get(&region_id)
            .filter(|region| region.is_math())
            .map(|region| &region.parsed)
    }

    /// Whether a math region's buffer still holds the synthetic linear source
    /// generated from the persisted AST (rather than live user edits).
    pub fn region_source_is_synthetic(&self, region_id: u64) -> Option<bool> {
        self.regions
            .get(&region_id)
            .filter(|region| region.is_math())
            .map(|region| region.synthetic_source)
    }

    /// Whether a math region's live source explicitly ends with `=`
    /// (or came from a persisted `.mcrab` evaluation statement).
    pub fn region_has_explicit_eval(&self, region_id: u64) -> Option<bool> {
        self.regions
            .get(&region_id)
            .filter(|region| region.is_math())
            .map(|region| region.explicit_eval)
    }

    /// Last valid AST retained for stale display while source is invalid.
    pub fn region_last_valid_statement(&self, region_id: u64) -> Option<&Statement> {
        self.regions
            .get(&region_id)
            .filter(|region| region.is_math())
            .and_then(|region| region.last_valid_statement.as_ref())
    }

    /// Last valid linear source retained while source is invalid.
    pub fn region_last_valid_source(&self, region_id: u64) -> Option<&str> {
        self.regions
            .get(&region_id)
            .filter(|region| region.is_math())
            .map(|region| region.last_valid_source.as_str())
    }

    /// Selection for a tracked region.
    pub fn region_selection(&self, region_id: u64) -> Option<Selection> {
        self.regions
            .get(&region_id)
            .map(|region| region.buffer.selection())
    }

    /// Enter edit mode for a math region in `worksheet`.
    ///
    /// Returns `false` when the region does not exist or is a text region.
    /// Opening breaks typing coalescing and clears any active preedit.
    pub fn open_region(&mut self, worksheet: &Worksheet, region_id: u64) -> bool {
        let Some(region) = crate::document_regions::find_region(worksheet, region_id) else {
            return false;
        };
        let RegionKind::Math(statement) = &region.kind else {
            return false;
        };
        self.regions
            .entry(region_id)
            .or_insert_with(|| RegionEdit::from_statement(statement));
        if self.active != Some(region_id) {
            if let Some(previous) = self.active {
                self.collapse_region_selection(previous);
            }
            self.active = Some(region_id);
            self.ime_preedit.clear();
            self.history.break_coalescing();
            self.push_event(SourceEvent::RegionOpened { region_id });
        }
        true
    }

    /// Enter edit mode for a plain text region in `worksheet`.
    ///
    /// Returns `false` when the region does not exist or is a math region.
    /// Opening breaks typing coalescing and clears any active preedit.
    pub fn open_text_region(&mut self, worksheet: &Worksheet, region_id: u64) -> bool {
        let Some(region) = crate::document_regions::find_region(worksheet, region_id) else {
            return false;
        };
        let RegionKind::Text(text) = &region.kind else {
            return false;
        };
        self.regions
            .entry(region_id)
            .or_insert_with(|| RegionEdit::from_text(text));
        if self.active != Some(region_id) {
            if let Some(previous) = self.active {
                self.collapse_region_selection(previous);
            }
            self.active = Some(region_id);
            self.ime_preedit.clear();
            self.history.break_coalescing();
            self.push_event(SourceEvent::RegionOpened { region_id });
        }
        true
    }

    /// Enter edit mode for a rich text region in `worksheet`.
    ///
    /// Returns `false` when the region does not exist or is not rich text.
    pub fn open_rich_text_region(&mut self, worksheet: &Worksheet, region_id: u64) -> bool {
        let Some(region) = crate::document_regions::find_region(worksheet, region_id) else {
            return false;
        };
        let RegionKind::RichText(document) = &region.kind else {
            return false;
        };
        self.regions
            .entry(region_id)
            .or_insert_with(|| RegionEdit::from_rich(document));
        if self.active != Some(region_id) {
            if let Some(previous) = self.active {
                self.collapse_region_selection(previous);
            }
            self.active = Some(region_id);
            self.ime_preedit.clear();
            self.history.break_coalescing();
            self.push_event(SourceEvent::RegionOpened { region_id });
        }
        true
    }

    /// Leave edit mode, returning the region that was active.
    ///
    /// Any active text or rich text selection is collapsed to its caret so a
    /// selection started in edit mode cannot survive outside edit mode and
    /// silently replace the whole region on the next keystroke.
    pub fn close_region(&mut self) -> Option<u64> {
        let region_id = self.active.take()?;
        self.collapse_region_selection(region_id);
        self.ime_preedit.clear();
        self.history.break_coalescing();
        self.push_event(SourceEvent::RegionClosed { region_id });
        Some(region_id)
    }

    fn collapse_region_selection(&mut self, region_id: u64) {
        let Some(region) = self.regions.get_mut(&region_id) else {
            return;
        };
        let selection = region.buffer.selection();
        if !selection.is_empty() {
            region.buffer.set_caret(selection.focus);
        }
        if let Some(rich) = region.rich.as_mut() {
            rich.collapse_selection_to_caret();
        }
    }

    /// Whether the document has unsaved source edits.
    pub fn dirty(&self) -> bool {
        self.dirty
    }

    /// Mark the current source state clean (e.g. after a future save).
    pub fn mark_clean(&mut self) {
        self.dirty = false;
    }

    /// Monotonic source revision incremented for each applied edit/undo/redo.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Whether undo history contains a transaction.
    pub fn can_undo(&self) -> bool {
        self.history.can_undo()
    }

    /// Whether redo history contains a transaction.
    pub fn can_redo(&self) -> bool {
        self.history.can_redo()
    }

    /// Number of undo transactions.
    pub fn undo_len(&self) -> usize {
        self.history.undo_len()
    }

    /// Number of redo transactions.
    pub fn redo_len(&self) -> usize {
        self.history.redo_len()
    }

    /// Inspect queued source events without draining them.
    pub fn events(&self) -> &[SourceEvent] {
        &self.events
    }

    /// Drain and return queued source-dirty/edit-mode events.
    pub fn drain_events(&mut self) -> Vec<SourceEvent> {
        std::mem::take(&mut self.events)
    }

    /// Drain raw edit transactions recorded since the last drain.
    ///
    /// The app-level unified history records these so structural and text
    /// operations share one undo stack; the session keeps its own bounded
    /// editor history for standalone API use.
    pub fn drain_journal(&mut self) -> Vec<EditTransaction> {
        std::mem::take(&mut self.journal)
    }

    /// Capture all tracked region sources, parse states and selections.
    pub fn snapshot_content(&self) -> EditorContentSnapshot {
        EditorContentSnapshot {
            regions: self.regions.clone(),
            active: self.active,
        }
    }

    /// Restore a content snapshot captured by [`Self::snapshot_content`].
    ///
    /// Used by app-level structural undo/redo. Clears pending IME preedit and
    /// journal entries and increments the revision so views refresh.
    pub fn restore_content(&mut self, snapshot: EditorContentSnapshot) {
        self.regions = snapshot.regions;
        self.active = snapshot.active;
        self.ime_preedit.clear();
        self.journal.clear();
        self.revision = self.revision.saturating_add(1);
        self.dirty = true;
        self.history.break_coalescing();
    }

    /// Insert an empty math editor entry for a freshly created region.
    pub fn register_empty_math_region(&mut self, region_id: u64) {
        self.regions.insert(region_id, RegionEdit::empty_math());
    }

    /// Insert an empty text editor entry for a freshly created text region.
    pub fn register_text_region(&mut self, region_id: u64, text: &str) {
        self.regions.insert(region_id, RegionEdit::from_text(text));
    }

    /// Insert a rich text editor entry for a freshly created rich text region.
    pub fn register_rich_text_region(&mut self, region_id: u64, document: &RichTextDocument) {
        self.regions
            .insert(region_id, RegionEdit::from_rich(document));
    }

    /// Ensure a region exists in the session, deriving its source from the
    /// worksheet when it is not already tracked (for example after redo of a
    /// structural creation).
    pub fn ensure_region_from_worksheet(&mut self, worksheet: &Worksheet, region_id: u64) -> bool {
        let Some(region) = crate::document_regions::find_region(worksheet, region_id) else {
            return false;
        };
        if self.regions.contains_key(&region_id) {
            return true;
        }
        let edit = match &region.kind {
            RegionKind::Math(statement) => RegionEdit::from_statement(statement),
            RegionKind::Text(text) => RegionEdit::from_text(text),
            RegionKind::RichText(document) => RegionEdit::from_rich(document),
            _ => return false,
        };
        self.regions.insert(region_id, edit);
        self.revision = self.revision.saturating_add(1);
        true
    }

    /// Mark a rich text region as edited after live editor mutations.
    ///
    /// Increments the revision, marks the session dirty and queues a
    /// [`SourceEvent::SourceEdited`] event so views and the evaluator refresh.
    pub fn touch_rich_text_region(&mut self, region_id: u64) -> bool {
        if !self.region_is_rich_text(region_id) {
            return false;
        }
        self.revision = self.revision.saturating_add(1);
        self.dirty = true;
        self.history.break_coalescing();
        let revision = self.revision;
        self.push_event(SourceEvent::SourceEdited {
            region_id,
            revision,
        });
        true
    }

    /// Replace the entire live source of a math or plain text region without
    /// recording a session history journal entry.
    ///
    /// Used by worksheet Find & Replace, whose undo transaction is recorded in
    /// the app-level unified history. Rich text regions are edited through
    /// their [`RichTextEditor`] instead.
    pub fn replace_region_source_for_find(&mut self, region_id: u64, source: &str) -> bool {
        let parsed = parse_source(source);
        let Some(region) = self.regions.get_mut(&region_id) else {
            return false;
        };
        if region.is_rich_text() || region.buffer.text() == source {
            return false;
        }
        region
            .buffer
            .restore(source, Selection::caret(source.len()));
        if region.is_math() {
            region.update_explicit_eval(source, &parsed);
            if let ParseState::Valid(statement) = &parsed {
                region.last_valid_statement = Some(statement.clone());
                region.last_valid_source = source.to_string();
            }
            region.parsed = parsed;
        }
        self.revision = self.revision.saturating_add(1);
        self.dirty = true;
        let revision = self.revision;
        self.history.break_coalescing();
        self.push_event(SourceEvent::SourceEdited {
            region_id,
            revision,
        });
        true
    }

    /// Clone the live source state of `source_id` onto `new_id`.
    ///
    /// Returns `false` when the source region is not tracked; callers fall
    /// back to [`Self::ensure_region_from_worksheet`].
    pub fn duplicate_region_source(&mut self, source_id: u64, new_id: u64) -> bool {
        let Some(edit) = self.regions.get(&source_id).cloned() else {
            return false;
        };
        let mut copy = edit;
        let len = copy.buffer.text().len();
        copy.buffer.set_caret(len);
        self.regions.insert(new_id, copy);
        self.revision = self.revision.saturating_add(1);
        true
    }

    /// Drop the tracked source for a region removed from the worksheet.
    pub fn remove_region_source(&mut self, region_id: u64) -> bool {
        let removed = self.regions.remove(&region_id).is_some();
        if self.active == Some(region_id) {
            self.active = None;
            self.ime_preedit.clear();
        }
        if removed {
            self.revision = self.revision.saturating_add(1);
            self.history.break_coalescing();
        }
        removed
    }

    /// Restore a region's source and selection from app-level undo/redo.
    ///
    /// Unlike [`Self::undo`] this does not touch the session's internal
    /// history; the app owns the unified transaction stack.
    pub fn restore_region_source_for_history(
        &mut self,
        region_id: u64,
        source: &str,
        selection: Selection,
        undo: bool,
    ) -> bool {
        self.apply_source_snapshot(region_id, source, selection, undo)
            .is_some()
    }

    /// Prevent the next edit from coalescing with the previous transaction.
    pub fn break_coalescing(&mut self) {
        self.history.break_coalescing();
    }

    /// Move the caret to `byte` in the active region.
    pub fn set_caret(&mut self, byte: usize) -> bool {
        self.mutate_selection(|buffer| buffer.set_caret(byte))
    }

    /// Set selection anchor/focus in the active region.
    pub fn set_selection(&mut self, anchor: usize, focus: usize) -> bool {
        self.mutate_selection(|buffer| buffer.set_selection(anchor, focus))
    }

    /// Select the entire active source.
    pub fn select_all(&mut self) -> bool {
        self.mutate_selection(EditBuffer::select_all)
    }

    /// Select a word around `byte` in the active region.
    pub fn select_word_at(&mut self, byte: usize) -> bool {
        self.mutate_selection(|buffer| buffer.select_word_at(byte))
    }

    /// Move caret left by one grapheme.
    pub fn move_left(&mut self, extend: bool) -> bool {
        self.mutate_selection(|buffer| buffer.move_left(extend))
    }

    /// Move caret right by one grapheme.
    pub fn move_right(&mut self, extend: bool) -> bool {
        self.mutate_selection(|buffer| buffer.move_right(extend))
    }

    /// Move caret up one line.
    pub fn move_up(&mut self, extend: bool) -> bool {
        self.mutate_selection(|buffer| buffer.move_up(extend))
    }

    /// Move caret down one line.
    pub fn move_down(&mut self, extend: bool) -> bool {
        self.mutate_selection(|buffer| buffer.move_down(extend))
    }

    /// Move caret to the current line start.
    pub fn move_home(&mut self, extend: bool) -> bool {
        self.mutate_selection(|buffer| buffer.move_home(extend))
    }

    /// Move caret to the current line end.
    pub fn move_end(&mut self, extend: bool) -> bool {
        self.mutate_selection(|buffer| buffer.move_end(extend))
    }

    /// Move caret to source start.
    pub fn move_document_start(&mut self, extend: bool) -> bool {
        self.mutate_selection(|buffer| buffer.move_document_start(extend))
    }

    /// Move caret to source end.
    pub fn move_document_end(&mut self, extend: bool) -> bool {
        self.mutate_selection(|buffer| buffer.move_document_end(extend))
    }

    /// Insert text at the caret or replace the active selection.
    pub fn insert_text(&mut self, text: &str) -> bool {
        if text.is_empty() {
            return false;
        }
        let char_count = text.chars().count();
        let kind = if char_count == 1 && text != "\n" && text != "\r" {
            EditKind::InsertChar
        } else {
            EditKind::InsertText
        };
        self.edit_active(kind, "type", |buffer| buffer.insert_text(text))
    }

    /// Insert one character at the caret or replace the active selection.
    pub fn insert_char(&mut self, c: char) -> bool {
        let mut encoded = [0u8; 4];
        self.insert_text(c.encode_utf8(&mut encoded))
    }

    /// Insert a line break in the active math source.
    pub fn insert_newline(&mut self) -> bool {
        self.edit_active(EditKind::InsertText, "newline", EditBuffer::insert_newline)
    }

    /// Delete the selection or one grapheme before the caret.
    pub fn backspace(&mut self) -> bool {
        self.edit_active(EditKind::Delete, "backspace", EditBuffer::delete_backward)
    }

    /// Delete the selection or one grapheme after the caret.
    pub fn delete(&mut self) -> bool {
        self.edit_active(EditKind::Delete, "delete", EditBuffer::delete_forward)
    }

    /// Insert a built-in math template as one history transaction.
    pub fn insert_template(&mut self, template: Template) -> bool {
        self.edit_active(EditKind::Template, template.label(), |buffer| {
            buffer.insert_template(template)
        })
    }

    /// Copy the active selection as plain UTF-8 text without editing history.
    pub fn copy_selection(&self) -> Option<String> {
        let id = self.active?;
        self.regions.get(&id)?.buffer.copy_selection()
    }

    /// Copy and delete the active selection as one history transaction.
    pub fn cut_selection(&mut self) -> Option<String> {
        let id = self.active?;
        let copied = self.regions.get(&id)?.buffer.copy_selection()?;
        let changed = self.edit_active(EditKind::Cut, "cut", EditBuffer::delete_selection);
        changed.then_some(copied)
    }

    /// Paste plain text at the caret or over the active selection.
    pub fn paste(&mut self, text: &str) -> bool {
        if text.is_empty() {
            return false;
        }
        self.edit_active(EditKind::Paste, "paste", |buffer| buffer.paste(text))
    }

    /// Replace the active region's entire source text (used by the 2D
    /// structural math editor to keep the session and evaluator in sync).
    pub fn set_active_source(&mut self, source: &str) -> bool {
        if self.active_source() == Some(source) {
            return false;
        }
        self.edit_active(EditKind::InsertText, "edit math", |buffer| {
            buffer.select_all();
            if source.is_empty() {
                buffer.delete_selection()
            } else {
                buffer.insert_text(source)
            }
        })
    }

    /// Replace the active region's entire source text and re-parse it WITHOUT
    /// recording a history transaction or pushing a forward journal entry.
    ///
    /// Used when syncing `StructEditor` undo/redo states back into the session
    /// so `DocumentHistory` is not polluted with synthetic forward edits.
    pub fn set_active_source_without_history(&mut self, source: &str) -> bool {
        if self.active_source() == Some(source) {
            return false;
        }
        let Some(region_id) = self.active_region() else {
            return false;
        };
        let (parsed, is_text) = {
            let Some(region) = self.regions.get(&region_id) else {
                return false;
            };
            (parse_source(source), !region.is_math())
        };
        let Some(region) = self.regions.get_mut(&region_id) else {
            return false;
        };
        region
            .buffer
            .restore(source, Selection::caret(source.len()));
        if !is_text {
            region.update_explicit_eval(source, &parsed);
            if let ParseState::Valid(statement) = &parsed {
                region.last_valid_statement = Some(statement.clone());
                region.last_valid_source = source.to_string();
            }
            region.parsed = parsed;
        }
        self.ime_preedit.clear();
        self.revision = self.revision.saturating_add(1);
        self.dirty = true;
        let revision = self.revision;
        self.history.break_coalescing();
        self.push_event(SourceEvent::SourceEdited {
            region_id,
            revision,
        });
        true
    }

    /// Record IME composition preedit text without mutating the source.
    ///
    /// Calling this with a changed preedit breaks coalescing so the eventual
    /// commit is a separate transaction.
    pub fn set_ime_preedit(&mut self, text: &str) -> bool {
        if self.ime_preedit == text {
            return false;
        }
        self.ime_preedit.clear();
        self.ime_preedit.push_str(text);
        self.history.break_coalescing();
        true
    }

    /// Clear any active IME preedit.
    pub fn clear_ime_preedit(&mut self) -> bool {
        self.set_ime_preedit("")
    }

    /// Commit IME composition text into the active source as one transaction.
    pub fn commit_ime(&mut self, text: &str) -> bool {
        self.ime_preedit.clear();
        if text.is_empty() {
            return false;
        }
        self.edit_active(EditKind::ImeCommit, "ime commit", |buffer| {
            buffer.insert_text(text)
        })
    }

    /// Delete surrounding text requested by an IME event.
    pub fn delete_ime_surrounding(&mut self, before_chars: usize, after_chars: usize) -> bool {
        self.ime_preedit.clear();
        self.edit_active(EditKind::Delete, "ime delete", |buffer| {
            buffer.delete_ime_surrounding(before_chars, after_chars)
        })
    }

    /// Undo one transaction, restoring source and selection.
    ///
    /// Returns the affected region id when a transaction was applied.
    pub fn undo(&mut self) -> Option<u64> {
        let transaction = self.history.undo()?;
        self.apply_history_transaction(transaction, true)
    }

    /// Redo one transaction, restoring source and selection.
    ///
    /// Returns the affected region id when a transaction was applied.
    pub fn redo(&mut self) -> Option<u64> {
        let transaction = self.history.redo()?;
        self.apply_history_transaction(transaction, false)
    }

    fn mutate_selection(&mut self, action: impl FnOnce(&mut EditBuffer) -> bool) -> bool {
        let Some(region_id) = self.active else {
            return false;
        };
        let changed = {
            let Some(region) = self.regions.get_mut(&region_id) else {
                return false;
            };
            action(&mut region.buffer)
        };
        if changed {
            self.history.break_coalescing();
            self.ime_preedit.clear();
        }
        changed
    }

    fn edit_active(
        &mut self,
        kind: EditKind,
        label: &str,
        edit: impl FnOnce(&mut EditBuffer) -> bool,
    ) -> bool {
        let Some(region_id) = self.active else {
            return false;
        };
        let (before_source, before_selection, after_source, after_selection, parsed) = {
            let Some(region) = self.regions.get_mut(&region_id) else {
                return false;
            };
            let before_source = region.buffer.text().to_string();
            let before_selection = region.buffer.selection();
            let changed = edit(&mut region.buffer);
            if !changed {
                return false;
            }
            let after_source = region.buffer.text().to_string();
            let after_selection = region.buffer.selection();
            let parsed = if !region.is_math() || after_source == before_source {
                None
            } else {
                Some(parse_source(&after_source))
            };
            (
                before_source,
                before_selection,
                after_source,
                after_selection,
                parsed,
            )
        };

        self.ime_preedit.clear();
        if after_source == before_source {
            self.history.break_coalescing();
            return true;
        }
        if let Some(parsed) = parsed
            && let Some(region) = self.regions.get_mut(&region_id)
        {
            region.update_explicit_eval(&after_source, &parsed);
            if let ParseState::Valid(statement) = &parsed {
                region.last_valid_statement = Some(statement.clone());
                region.last_valid_source = after_source.clone();
            }
            region.parsed = parsed;
        }
        self.revision = self.revision.saturating_add(1);
        self.dirty = true;
        let revision = self.revision;
        let transaction = EditTransaction {
            region_id,
            kind,
            label: label.to_string(),
            timestamp_ms: self.now_ms,
            before_source,
            after_source,
            selection_before: before_selection,
            selection_after: after_selection,
        };
        self.history.record(transaction.clone());
        self.journal.push(transaction);
        self.push_event(SourceEvent::SourceEdited {
            region_id,
            revision,
        });
        true
    }

    fn apply_history_transaction(
        &mut self,
        transaction: EditTransaction,
        undo: bool,
    ) -> Option<u64> {
        let region_id = transaction.region_id;
        let (source, selection) = if undo {
            (&transaction.before_source, transaction.selection_before)
        } else {
            (&transaction.after_source, transaction.selection_after)
        };
        self.apply_source_snapshot(region_id, source, selection, undo)
    }

    fn apply_source_snapshot(
        &mut self,
        region_id: u64,
        source: &str,
        selection: Selection,
        undo: bool,
    ) -> Option<u64> {
        let (parsed, is_text) = {
            let region = self.regions.get(&region_id)?;
            (parse_source(source), !region.is_math())
        };
        let region = self.regions.get_mut(&region_id)?;
        region.buffer.restore(source, selection);
        if !is_text {
            region.update_explicit_eval(source, &parsed);
            if let ParseState::Valid(statement) = &parsed {
                region.last_valid_statement = Some(statement.clone());
                region.last_valid_source = source.to_string();
            }
            region.parsed = parsed;
        }
        self.ime_preedit.clear();
        self.revision = self.revision.saturating_add(1);
        self.dirty = true;
        let revision = self.revision;
        self.history.break_coalescing();
        self.push_event(SourceEvent::HistoryApplied {
            region_id,
            revision,
            undo,
        });
        Some(region_id)
    }
}

/// Materialise an editor session's live sources into a clone of `worksheet`
/// for canonical `.mcrab` saving.
///
/// Lossiness notes (the `.mcrab` schema stores ASTs and plain text, not math
/// source strings):
/// - Valid math sources are parsed to `Statement` ASTs before writing; source
///   formatting, whitespace and redundant parentheses are not preserved and
///   reopening canonicalises them through `mathcrab_render::to_text`.
/// - Parse-invalid math sources are not persisted as invalid text: the last
///   valid AST retained by the editor (or the region's existing AST when none
///   exists) is written instead.
/// - Empty math blocks have no AST representation; their previous AST is kept
///   here. [`without_empty_math`] leaves them out of anything written to disk.
/// - Text regions are written verbatim as UTF-8 plain text; text styles and
///   inline math are not part of the v0 schema.
pub fn materialize_worksheet_for_save(worksheet: &Worksheet, editor: &EditorSession) -> Worksheet {
    fn replace_region(region: &mut mathcrab_document::Region, editor: &EditorSession) {
        let region_id = region.id;
        match &mut region.kind {
            RegionKind::Math(statement) => {
                let replacement = match editor.region_parse_state(region_id) {
                    Some(ParseState::Valid(parsed)) => Some(parsed.clone()),
                    Some(ParseState::Invalid(_)) => {
                        editor.region_last_valid_statement(region_id).cloned()
                    }
                    Some(ParseState::Empty) | None => None,
                };
                if let Some(parsed) = replacement {
                    *statement = parsed;
                }
            }
            RegionKind::Text(text) => {
                if editor.region_is_text(region_id)
                    && let Some(source) = editor.region_text_source(region_id)
                {
                    *text = source.to_string();
                }
            }
            RegionKind::Area(area) => {
                for child in &mut area.children {
                    replace_region(child, editor);
                }
            }
            RegionKind::RichText(document) => {
                if editor.region_is_rich_text(region_id)
                    && let Some(live) = editor.region_rich_text_document(region_id)
                {
                    *document = live.clone();
                }
            }
            _ => {}
        }
    }
    let mut materialized = worksheet.clone();
    let top_level_ids: Vec<u64> = worksheet.regions().iter().map(|region| region.id).collect();
    for id in top_level_ids {
        if let Some(region) = materialized.region_mut(id) {
            replace_region(region, editor);
        }
    }
    materialized
}

/// Drop the math blocks whose source is empty in `editor`.
///
/// An empty block only shows a hint on screen. Its previous statement is still
/// in the worksheet, so it must not reach a saved or exported file.
pub fn without_empty_math(mut worksheet: Worksheet, editor: &EditorSession) -> Worksheet {
    let is_empty = |region: &mathcrab_document::Region| {
        matches!(region.kind, RegionKind::Math(_))
            && editor
                .region_parse_state(region.id)
                .is_some_and(ParseState::is_empty)
    };
    let top_level: Vec<u64> = worksheet.regions().iter().map(|region| region.id).collect();
    for id in top_level {
        if worksheet.region(id).is_some_and(is_empty) {
            worksheet.remove_region(id);
        } else if let Some(region) = worksheet.region_mut(id)
            && let RegionKind::Area(area) = &mut region.kind
        {
            area.children.retain(|child| !is_empty(child));
        }
    }
    worksheet
}

#[cfg(test)]
mod tests {
    use super::*;
    use mathcrab_core::{BinOp, Expr};
    use mathcrab_document::Position;

    fn worksheet_with_math() -> Worksheet {
        let mut worksheet = Worksheet::new("Edit");
        worksheet.add(
            Position { x: 40.0, y: 40.0 },
            RegionKind::Math(Statement::Define {
                name: "F".into(),
                expr: Expr::Binary {
                    op: BinOp::Div,
                    lhs: Box::new(Expr::Ident("x".into())),
                    rhs: Box::new(Expr::Number(2.0)),
                },
            }),
        );
        worksheet.add(
            Position { x: 40.0, y: 80.0 },
            RegionKind::Math(Statement::Evaluate(Expr::Call {
                name: "sqrt".into(),
                args: vec![Expr::Number(16.0)],
            })),
        );
        worksheet.add(
            Position { x: 40.0, y: 120.0 },
            RegionKind::Text("notes".into()),
        );
        worksheet
    }

    #[test]
    fn canonical_source_round_trips_supported_ast() {
        let worksheet = worksheet_with_math();
        for region in worksheet.regions() {
            if let RegionKind::Math(statement) = &region.kind {
                let source = linear_source_for_statement(statement);
                let parsed = parse_source(&source);
                let ParseState::Valid(round_tripped) = parsed else {
                    panic!("source {source:?} did not parse: {parsed:?}");
                };
                assert_eq!(&round_tripped, statement);
            }
        }
    }

    #[test]
    fn empty_source_is_valid_placeholder_and_invalid_has_span() {
        assert_eq!(parse_source("   \n"), ParseState::Empty);
        let valid = parse_source("1 + 2");
        assert!(valid.is_valid());
        let invalid = parse_source("1 +");
        let Some(ParseDiagnostic { char_pos, span, .. }) = invalid.diagnostic() else {
            panic!("expected diagnostic");
        };
        assert_eq!(*char_pos, 3);
        assert_eq!(*span, 3..3);

        let unicode_invalid = parse_source("α + @");
        let Some(ParseDiagnostic { span, .. }) = unicode_invalid.diagnostic() else {
            panic!("expected diagnostic");
        };
        assert_eq!(source_slice("α + @", span.clone()), "@");
    }

    fn source_slice(source: &str, span: Range<usize>) -> &str {
        &source[span]
    }

    #[test]
    fn open_edit_parse_and_events() {
        let worksheet = worksheet_with_math();
        let mut session = EditorSession::from_worksheet(&worksheet);
        assert!(!session.open_region(&worksheet, 2), "text is not editable");
        assert!(session.open_region(&worksheet, 0));
        assert_eq!(session.active_region(), Some(0));
        assert_eq!(session.active_source(), Some("F := (x/2)"));
        assert!(session.is_editing());
        session.drain_events();
        session.set_now_ms(10);
        assert!(session.insert_text(" + 1"));
        assert_eq!(session.active_source(), Some("F := (x/2) + 1"));
        assert!(
            session
                .active_parse_state()
                .is_some_and(ParseState::is_valid)
        );
        assert!(session.dirty());
        assert_eq!(session.revision(), 1);
        let events = session.drain_events();
        assert_eq!(
            events,
            vec![SourceEvent::SourceEdited {
                region_id: 0,
                revision: 1
            }]
        );

        // Invalid input retains the last valid AST for stale rendering.
        assert!(session.select_all());
        assert!(session.insert_text("F := ("));
        let diagnostic = session
            .active_parse_state()
            .and_then(ParseState::diagnostic)
            .expect("parse error expected");
        assert!(!diagnostic.message.is_empty());
        // The last edited valid source becomes the retained stale AST.
        assert_eq!(
            session.region_last_valid_statement(0),
            Some(&Statement::Define {
                name: "F".into(),
                expr: Expr::Binary {
                    op: BinOp::Add,
                    lhs: Box::new(Expr::Binary {
                        op: BinOp::Div,
                        lhs: Box::new(Expr::Ident("x".into())),
                        rhs: Box::new(Expr::Number(2.0)),
                    }),
                    rhs: Box::new(Expr::Number(1.0)),
                },
            })
        );

        // Clearing produces the empty placeholder state, not a parse error.
        assert!(session.select_all());
        assert!(session.backspace());
        assert_eq!(session.active_parse_state(), Some(&ParseState::Empty));

        assert_eq!(session.close_region(), Some(0));
        assert!(!session.is_editing());
    }

    #[test]
    fn undo_redo_restores_source_selection_and_parse_state() {
        let worksheet = worksheet_with_math();
        let mut session = EditorSession::from_worksheet(&worksheet);
        session.open_region(&worksheet, 1);
        assert_eq!(session.active_source(), Some("sqrt(16)"));
        assert_eq!(session.active_selection(), Some(Selection::caret(8)));

        // Select all and type a replacement, then continue typing within the window.
        session.set_now_ms(100);
        assert!(session.select_all());
        assert_eq!(session.active_selection(), Some(Selection::range(0, 8)));
        assert!(session.insert_text("1"));
        assert_eq!(session.active_source(), Some("1"));
        session.set_now_ms(200);
        assert!(session.insert_text("+"));
        session.set_now_ms(300);
        assert!(session.insert_text("1"));
        assert_eq!(session.active_source(), Some("1+1"));
        assert_eq!(session.undo_len(), 1, "typing burst coalesces");

        assert_eq!(session.undo(), Some(1));
        assert_eq!(session.active_source(), Some("sqrt(16)"));
        assert_eq!(
            session.active_selection(),
            Some(Selection::range(0, 8)),
            "undo restores selection before the burst"
        );
        assert!(
            session
                .active_parse_state()
                .is_some_and(ParseState::is_valid)
        );

        assert_eq!(session.redo(), Some(1));
        assert_eq!(session.active_source(), Some("1+1"));
        assert_eq!(session.active_selection(), Some(Selection::caret(3)));

        // A new edit clears redo.
        assert_eq!(
            session.drain_events().last(),
            Some(&SourceEvent::HistoryApplied {
                region_id: 1,
                revision: session.revision(),
                undo: false
            })
        );
        session.set_now_ms(400);
        assert!(session.insert_text("*2"));
        assert!(!session.can_redo());
    }

    #[test]
    fn template_paste_cut_and_ime_are_single_transactions() {
        let worksheet = worksheet_with_math();
        let mut session = EditorSession::from_worksheet(&worksheet);
        session.open_region(&worksheet, 1);
        assert!(session.select_all());
        assert!(session.insert_template(Template::Sqrt));
        assert_eq!(session.active_source(), Some("sqrt(sqrt(16))"));
        assert_eq!(session.undo_len(), 1);
        assert!(session.undo().is_some());
        assert_eq!(session.active_source(), Some("sqrt(16)"));
        assert_eq!(session.active_selection(), Some(Selection::range(0, 8)));

        // IME preedit never mutates source; commit is one transaction.
        let revision_before = session.revision();
        session.select_all();
        assert!(session.set_ime_preedit("にほ"));
        assert_eq!(session.ime_preedit(), "にほ");
        assert_eq!(session.active_source(), Some("sqrt(16)"));
        assert_eq!(session.revision(), revision_before);
        assert!(session.commit_ime("日本"));
        assert_eq!(session.active_source(), Some("日本"));
        assert_eq!(session.ime_preedit(), "");
        assert_eq!(session.undo_len(), 1);
        assert!(
            session
                .active_parse_state()
                .is_some_and(ParseState::is_valid),
            "unicode identifiers parse"
        );
        assert_eq!(session.undo(), Some(1));
        assert_eq!(session.active_source(), Some("sqrt(16)"));

        // Cut copies and deletes; paste replaces selection.
        session.select_all();
        let copied = session.cut_selection().unwrap();
        assert_eq!(copied, "sqrt(16)");
        assert_eq!(session.active_source(), Some(""));
        assert_eq!(session.active_parse_state(), Some(&ParseState::Empty));
        assert!(session.paste("2 +"));
        assert_eq!(session.active_source(), Some("2 +"));
        assert!(
            session
                .active_parse_state()
                .is_some_and(|state| !state.is_valid() && !state.is_empty())
        );
        assert!(session.paste(" 2"));
        assert_eq!(session.active_source(), Some("2 + 2"));
        assert!(
            session
                .active_parse_state()
                .is_some_and(ParseState::is_valid)
        );
    }

    #[test]
    fn selection_movement_breaks_coalescing() {
        let worksheet = worksheet_with_math();
        let mut session = EditorSession::from_worksheet(&worksheet);
        session.open_region(&worksheet, 1);
        session.set_now_ms(0);
        session.select_all();
        session.insert_text("x");
        session.set_now_ms(10);
        session.set_caret(0);
        session.set_now_ms(20);
        session.insert_text("y");
        assert_eq!(session.active_source(), Some("yx"));
        assert_eq!(session.undo_len(), 2);
    }

    #[test]
    fn closing_edit_mode_collapses_text_rich_and_math_selections() {
        let mut worksheet = worksheet_with_math();
        let rich_id = worksheet.add(
            Position { x: 40.0, y: 160.0 },
            RegionKind::RichText(RichTextDocument::from_plain_text("rich notes")),
        );
        let mut session = EditorSession::from_worksheet(&worksheet);

        // Plain text: select-all from edit mode must not survive Escape/reopen.
        assert!(session.open_text_region(&worksheet, 2));
        assert!(session.select_all());
        assert_eq!(
            session.active_selection(),
            Some(Selection::range(0, "notes".len()))
        );
        assert_eq!(session.close_region(), Some(2));
        let selection = session.region_selection(2).expect("text selection");
        assert!(selection.is_empty(), "{selection:?}");
        assert_eq!(selection.caret_offset(), "notes".len());
        assert!(session.open_text_region(&worksheet, 2));
        assert!(session.insert_text("'"));
        assert_eq!(session.region_source(2), Some("notes'"));
        assert_eq!(session.close_region(), Some(2));

        // Rich text: the same lifecycle collapses its own selection.
        assert!(session.open_rich_text_region(&worksheet, rich_id));
        assert!(
            session
                .region_rich_text_editor_mut(rich_id)
                .expect("rich editor")
                .select_all()
        );
        assert!(
            !session
                .region_rich_text_editor(rich_id)
                .expect("rich editor")
                .selection()
                .is_empty()
        );
        assert_eq!(session.close_region(), Some(rich_id));
        let rich_selection = session
            .region_rich_text_editor(rich_id)
            .expect("rich editor")
            .selection();
        assert!(rich_selection.is_empty(), "{rich_selection:?}");
        assert_eq!(rich_selection.focus.offset, "rich notes".len());
        assert!(session.open_rich_text_region(&worksheet, rich_id));
        assert!(
            session
                .region_rich_text_editor_mut(rich_id)
                .expect("rich editor")
                .insert_text("'")
        );
        assert_eq!(
            session
                .region_rich_text_editor(rich_id)
                .expect("rich editor")
                .plain_text(),
            "rich notes'"
        );
        assert_eq!(session.close_region(), Some(rich_id));

        // Math: an invalid apostrophe keeps its invalid source and last valid
        // source, and close collapses any session selection to a caret.
        assert!(session.open_region(&worksheet, 0));
        assert!(session.select_all());
        assert!(session.insert_text("F := (x/2)'"));
        assert_eq!(session.close_region(), Some(0));
        assert_eq!(session.region_source(0), Some("F := (x/2)'"));
        assert_eq!(session.region_last_valid_source(0), Some("F := (x/2)"));
        let selection = session.region_selection(0).expect("math selection");
        assert!(selection.is_empty(), "{selection:?}");
        assert!(session.open_region(&worksheet, 0));
        assert!(session.insert_text("'"));
        assert_eq!(session.region_source(0), Some("F := (x/2)''"));
        assert_eq!(session.region_last_valid_source(0), Some("F := (x/2)"));
    }

    #[test]
    fn reset_clears_history_and_sets_document_loaded_event() {
        let worksheet = worksheet_with_math();
        let mut session = EditorSession::from_worksheet(&worksheet);
        session.open_region(&worksheet, 0);
        session.select_all();
        session.insert_text("F := 1");
        assert!(session.can_undo());
        session.reset_for_worksheet(&worksheet);
        assert!(!session.can_undo());
        assert!(!session.is_editing());
        assert_eq!(session.active_source(), None);
        assert_eq!(session.drain_events(), vec![SourceEvent::DocumentLoaded]);
        assert_eq!(session.region_source(0), Some("F := (x/2)"));
    }
}
