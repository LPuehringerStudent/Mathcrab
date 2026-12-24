//! Unified per-document undo/redo history for structural worksheet edits and
//! text/math source edits.
//!
//! Structural operations (create, delete, duplicate, move, resize, page
//! changes) store before/after document snapshots. Source edits reuse the
//! bounded coalescing rules from [`crate::history`]: only consecutive
//! single-character insertions in the same region within
//! [`crate::history::COALESCE_WINDOW_MS`] merge; structural entries, selection moves, saves,
//! templates, pastes and IME commits break coalescing.

use std::collections::VecDeque;

use mathcrab_document::Worksheet;

use crate::history::{EditKind, EditTransaction, MAX_HISTORY_BYTES, MAX_HISTORY_ENTRIES};
use crate::session::EditorContentSnapshot;
use crate::view_model::ViewState;

/// Snapshot of presentation state restored with structural undo/redo.
#[derive(Debug, Clone)]
pub struct DocumentSnapshot {
    /// Canonical worksheet model at the snapshot point.
    pub worksheet: Worksheet,
    /// Editor source buffers, parse states and active region.
    pub editor: EditorContentSnapshot,
    /// Selected region id.
    pub selected_region: Option<u64>,
    /// Current page navigation index.
    pub current_page: usize,
    /// Viewport zoom/pan at the snapshot point.
    pub view: ViewState,
}

impl DocumentSnapshot {
    /// Approximate retained byte weight of both document halves.
    pub fn estimated_bytes(&self) -> usize {
        let worksheet = self
            .worksheet
            .regions()
            .iter()
            .map(|region| match &region.kind {
                mathcrab_document::RegionKind::Text(text) => text.len(),
                mathcrab_document::RegionKind::Math(_) => 128,
                _ => 128,
            })
            .sum::<usize>()
            .saturating_add(self.worksheet.pages.len().saturating_mul(16))
            .saturating_add(self.worksheet.regions().len().saturating_mul(64));
        worksheet.saturating_add(self.editor.estimated_bytes())
    }
}

/// One structural undo transaction.
#[derive(Debug, Clone)]
pub struct StructuralTransaction {
    /// Human-readable action label.
    pub label: String,
    /// State before the operation.
    pub before: DocumentSnapshot,
    /// State after the operation.
    pub after: DocumentSnapshot,
}

impl StructuralTransaction {
    /// Approximate retained bytes across both snapshots.
    pub fn weight_bytes(&self) -> usize {
        self.label
            .len()
            .saturating_add(self.before.estimated_bytes())
            .saturating_add(self.after.estimated_bytes())
            .saturating_add(std::mem::size_of::<Self>())
    }
}

/// Unified history entry: source edit or structural document change.
#[derive(Debug, Clone)]
pub enum HistoryEntry {
    /// Math or text source edit transaction.
    Text(EditTransaction),
    /// Structural worksheet/pages/selection change.
    Structural(Box<StructuralTransaction>),
}

impl HistoryEntry {
    /// Approximate retained byte weight.
    pub fn weight_bytes(&self) -> usize {
        match self {
            Self::Text(tx) => tx.weight_bytes(),
            Self::Structural(tx) => tx.weight_bytes(),
        }
    }
}

/// Bounded unified undo/redo history for one document.
#[derive(Debug, Clone)]
pub struct DocumentHistory {
    undo: VecDeque<HistoryEntry>,
    redo: Vec<HistoryEntry>,
    undo_bytes: usize,
    redo_bytes: usize,
    max_entries: usize,
    max_bytes: usize,
    coalesce_blocked: bool,
}

impl Default for DocumentHistory {
    fn default() -> Self {
        Self::new(MAX_HISTORY_ENTRIES, MAX_HISTORY_BYTES)
    }
}

impl DocumentHistory {
    /// Construct a history with explicit entry and byte limits.
    pub fn new(max_entries: usize, max_bytes: usize) -> Self {
        Self {
            undo: VecDeque::new(),
            redo: Vec::new(),
            undo_bytes: 0,
            redo_bytes: 0,
            max_entries: max_entries.max(1),
            max_bytes,
            coalesce_blocked: false,
        }
    }

    /// Record a raw source edit, coalescing eligible single-char typing.
    pub fn record_text(&mut self, tx: EditTransaction) {
        self.redo.clear();
        self.redo_bytes = 0;
        let blocked = self.coalesce_blocked;
        self.coalesce_blocked = false;

        if !blocked
            && tx.kind == EditKind::InsertChar
            && let Some(HistoryEntry::Text(last)) = self.undo.back_mut()
            && last.kind == EditKind::InsertChar
            && last.region_id == tx.region_id
            && last.after_source == tx.before_source
            && last.selection_after == tx.selection_before
            && tx.timestamp_ms >= last.timestamp_ms
            && tx.timestamp_ms - last.timestamp_ms <= crate::history::COALESCE_WINDOW_MS
        {
            let old_weight = last.weight_bytes();
            last.after_source = tx.after_source;
            last.selection_after = tx.selection_after;
            last.timestamp_ms = tx.timestamp_ms;
            let new_weight = last.weight_bytes();
            self.undo_bytes = self
                .undo_bytes
                .saturating_sub(old_weight)
                .saturating_add(new_weight);
            self.enforce_limits();
            return;
        }

        let weight = tx.weight_bytes();
        self.undo.push_back(HistoryEntry::Text(tx));
        self.undo_bytes = self.undo_bytes.saturating_add(weight);
        self.enforce_limits();
    }

    /// Record one structural transaction.
    pub fn record_structural(&mut self, tx: StructuralTransaction) {
        self.redo.clear();
        self.redo_bytes = 0;
        self.coalesce_blocked = false;
        let weight = tx.weight_bytes();
        self.undo.push_back(HistoryEntry::Structural(Box::new(tx)));
        self.undo_bytes = self.undo_bytes.saturating_add(weight);
        self.enforce_limits();
    }

    /// Record one step of a continuous action, such as turning the mouse wheel.
    ///
    /// A step that directly follows one with the same label on the same region
    /// extends it, so the whole action is undone at once.
    pub fn record_structural_step(&mut self, tx: StructuralTransaction) {
        if let Some(HistoryEntry::Structural(last)) = self.undo.back_mut()
            && self.redo.is_empty()
            && last.label == tx.label
            && last.after.selected_region == tx.before.selected_region
            && last.after.worksheet == tx.before.worksheet
        {
            let old_weight = last.weight_bytes();
            last.after = tx.after;
            self.undo_bytes = self
                .undo_bytes
                .saturating_sub(old_weight)
                .saturating_add(last.weight_bytes());
            return;
        }
        self.record_structural(tx);
    }

    /// Prevent the next recorded text edit from coalescing with previous ones.
    pub fn break_coalescing(&mut self) {
        self.coalesce_blocked = true;
    }

    /// Pop the latest undo entry and move it onto the redo stack.
    pub fn undo(&mut self) -> Option<HistoryEntry> {
        let entry = self.undo.pop_back()?;
        let weight = entry.weight_bytes();
        self.undo_bytes = self.undo_bytes.saturating_sub(weight);
        self.redo_bytes = self.redo_bytes.saturating_add(weight);
        self.redo.push(entry.clone());
        self.coalesce_blocked = true;
        Some(entry)
    }

    /// Pop the latest redo entry and move it back onto the undo stack.
    pub fn redo(&mut self) -> Option<HistoryEntry> {
        let entry = self.redo.pop()?;
        let weight = entry.weight_bytes();
        self.redo_bytes = self.redo_bytes.saturating_sub(weight);
        self.undo_bytes = self.undo_bytes.saturating_add(weight);
        self.undo.push_back(entry.clone());
        self.coalesce_blocked = true;
        Some(entry)
    }

    /// Whether an undo transaction is available.
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    /// Whether a redo transaction is available.
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// Number of undo transactions.
    pub fn undo_len(&self) -> usize {
        self.undo.len()
    }

    /// Number of redo transactions.
    pub fn redo_len(&self) -> usize {
        self.redo.len()
    }

    /// Estimated retained bytes across both stacks.
    pub fn estimated_bytes(&self) -> usize {
        self.undo_bytes.saturating_add(self.redo_bytes)
    }

    /// Clear both stacks and unblock coalescing.
    pub fn clear(&mut self) {
        self.undo.clear();
        self.redo.clear();
        self.undo_bytes = 0;
        self.redo_bytes = 0;
        self.coalesce_blocked = false;
    }

    fn enforce_limits(&mut self) {
        while self.undo.len() > self.max_entries || self.undo_bytes > self.max_bytes {
            let Some(oldest) = self.undo.pop_front() else {
                break;
            };
            self.undo_bytes = self.undo_bytes.saturating_sub(oldest.weight_bytes());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::Selection;

    fn text_tx(
        region: u64,
        kind: EditKind,
        before: &str,
        after: &str,
        caret: usize,
        ms: u64,
    ) -> EditTransaction {
        EditTransaction {
            region_id: region,
            kind,
            label: "type".into(),
            timestamp_ms: ms,
            before_source: before.into(),
            after_source: after.into(),
            selection_before: Selection::caret(caret.saturating_sub(1)),
            selection_after: Selection::caret(caret),
        }
    }

    #[test]
    fn coalesces_only_typing_bursts_and_breaks_on_structural() {
        let mut history = DocumentHistory::default();
        history.record_text(text_tx(1, EditKind::InsertChar, "", "a", 1, 100));
        history.record_text(text_tx(1, EditKind::InsertChar, "a", "ab", 2, 200));
        assert_eq!(history.undo_len(), 1);
        history.record_text(text_tx(1, EditKind::Paste, "ab", "ab!", 3, 250));
        assert_eq!(history.undo_len(), 2);
        history.break_coalescing();
        history.record_text(text_tx(1, EditKind::InsertChar, "ab!", "ab!c", 4, 300));
        assert_eq!(history.undo_len(), 3);
        assert!(history.can_undo());
        assert!(!history.can_redo());
        let entry = history.undo().unwrap();
        assert!(matches!(entry, HistoryEntry::Text(tx) if tx.after_source == "ab!c"));
        assert_eq!(history.redo_len(), 1);
        history.redo().unwrap();
        assert!(!history.can_redo());
    }

    #[test]
    fn structural_entries_interleave_with_text_and_clear_redo() {
        let ws = Worksheet::new("History");
        let snapshot = DocumentSnapshot {
            worksheet: ws.clone(),
            editor: EditorContentSnapshot::default(),
            selected_region: None,
            current_page: 0,
            view: ViewState::default(),
        };
        let mut history = DocumentHistory::default();
        history.record_text(text_tx(1, EditKind::InsertChar, "", "a", 1, 1));
        history.record_structural(StructuralTransaction {
            label: "create".into(),
            before: snapshot.clone(),
            after: snapshot.clone(),
        });
        history.record_text(text_tx(2, EditKind::InsertChar, "", "x", 1, 2));
        assert_eq!(history.undo_len(), 3);
        assert!(matches!(history.undo(), Some(HistoryEntry::Text(_))));
        assert!(matches!(history.undo(), Some(HistoryEntry::Structural(_))));
        assert!(matches!(history.undo(), Some(HistoryEntry::Text(_))));
        assert!(history.undo().is_none());
        history.redo().unwrap();
        history.record_structural(StructuralTransaction {
            label: "move".into(),
            before: snapshot.clone(),
            after: snapshot,
        });
        assert_eq!(history.redo_len(), 0);
        assert_eq!(history.undo_len(), 2);
    }

    #[test]
    fn bounds_limit_and_clear() {
        let mut history = DocumentHistory::new(2, usize::MAX);
        for index in 0..6 {
            history.record_text(EditTransaction {
                region_id: 0,
                kind: EditKind::InsertText,
                label: "paste".into(),
                timestamp_ms: index,
                before_source: "x".into(),
                after_source: format!("x{index}"),
                selection_before: Selection::caret(1),
                selection_after: Selection::caret(2),
            });
        }
        assert_eq!(history.undo_len(), 2);
        assert!(history.estimated_bytes() > 0);
        history.clear();
        assert!(!history.can_undo());
        assert!(!history.can_redo());
        assert_eq!(history.estimated_bytes(), 0);
    }
}
