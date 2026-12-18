//! Per-document undo/redo history for math source edits.
//!
//! Transactions carry full source snapshots plus before/after selections so
//! undo and redo restore both text and caret/selection. Typing bursts coalesce
//! within [`COALESCE_WINDOW_MS`] and history is bounded by transaction count
//! and estimated byte weight.

use std::collections::VecDeque;

use crate::editor::Selection;

/// Maximum number of transactions retained by default (RFC 0003 initial limit).
pub const MAX_HISTORY_ENTRIES: usize = 500;

/// Maximum estimated history payload retained by default (64 MiB).
pub const MAX_HISTORY_BYTES: usize = 64 * 1024 * 1024;

/// Maximum idle gap between single-character inserts that still coalesce.
pub const COALESCE_WINDOW_MS: u64 = 500;

/// Classification of an edit transaction for coalescing decisions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditKind {
    /// A single-character insertion (eligible for burst coalescing).
    InsertChar,
    /// A multi-character insertion or newline (one transaction).
    InsertText,
    /// Backspace or Delete.
    Delete,
    /// Template insertion (one transaction).
    Template,
    /// IME commit boundary (one transaction, never coalesced).
    ImeCommit,
    /// Clipboard paste (one transaction).
    Paste,
    /// Clipboard cut (one transaction).
    Cut,
}

/// One reversible source edit for a single region.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditTransaction {
    /// Region whose source changed.
    pub region_id: u64,
    /// Transaction classification.
    pub kind: EditKind,
    /// Short human-readable action label (for diagnostics/tests).
    pub label: String,
    /// Session timestamp in milliseconds when recorded.
    pub timestamp_ms: u64,
    /// Source before the edit.
    pub before_source: String,
    /// Source after the edit.
    pub after_source: String,
    /// Selection before the edit.
    pub selection_before: Selection,
    /// Selection after the edit.
    pub selection_after: Selection,
}

impl EditTransaction {
    /// Approximate retained byte weight used for history bounding.
    pub fn weight_bytes(&self) -> usize {
        self.label
            .len()
            .saturating_add(self.before_source.len())
            .saturating_add(self.after_source.len())
            .saturating_add(std::mem::size_of::<Self>())
    }
}

/// Bounded undo/redo history shared by a document's math regions.
#[derive(Debug, Clone)]
pub struct EditHistory {
    undo: VecDeque<EditTransaction>,
    redo: Vec<EditTransaction>,
    undo_bytes: usize,
    redo_bytes: usize,
    max_entries: usize,
    max_bytes: usize,
    coalesce_blocked: bool,
}

impl Default for EditHistory {
    fn default() -> Self {
        Self::new(MAX_HISTORY_ENTRIES, MAX_HISTORY_BYTES)
    }
}

impl EditHistory {
    /// Construct history with explicit entry and byte limits.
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

    /// Record a transaction, coalescing eligible single-character typing.
    ///
    /// Coalescing requires the previous transaction to be an
    /// [`EditKind::InsertChar`] in the same region, less than
    /// [`COALESCE_WINDOW_MS`] old, with matching continuity between the
    /// previous after-state and the new before-state, and no explicit
    /// [`Self::break_coalescing`] call in between.
    pub fn record(&mut self, tx: EditTransaction) {
        self.redo.clear();
        self.redo_bytes = 0;

        let blocked = self.coalesce_blocked;
        self.coalesce_blocked = false;

        if !blocked
            && tx.kind == EditKind::InsertChar
            && let Some(last) = self.undo.back_mut()
            && last.kind == EditKind::InsertChar
            && last.region_id == tx.region_id
            && last.after_source == tx.before_source
            && last.selection_after == tx.selection_before
            && tx.timestamp_ms >= last.timestamp_ms
            && tx.timestamp_ms - last.timestamp_ms <= COALESCE_WINDOW_MS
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

        self.undo_bytes = self.undo_bytes.saturating_add(tx.weight_bytes());
        self.undo.push_back(tx);
        self.enforce_limits();
    }

    /// Prevent the next recorded transaction from coalescing with previous ones.
    pub fn break_coalescing(&mut self) {
        self.coalesce_blocked = true;
    }

    /// Pop and return the latest undo transaction, moving it to redo.
    pub fn undo(&mut self) -> Option<EditTransaction> {
        let tx = self.undo.pop_back()?;
        self.undo_bytes = self.undo_bytes.saturating_sub(tx.weight_bytes());
        self.redo_bytes = self.redo_bytes.saturating_add(tx.weight_bytes());
        self.redo.push(tx.clone());
        self.coalesce_blocked = true;
        Some(tx)
    }

    /// Pop and return the latest redo transaction, moving it back to undo.
    pub fn redo(&mut self) -> Option<EditTransaction> {
        let tx = self.redo.pop()?;
        self.redo_bytes = self.redo_bytes.saturating_sub(tx.weight_bytes());
        self.undo_bytes = self.undo_bytes.saturating_add(tx.weight_bytes());
        self.undo.push_back(tx.clone());
        self.coalesce_blocked = true;
        Some(tx)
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

    /// Latest undo transaction, if any.
    pub fn last_undo(&self) -> Option<&EditTransaction> {
        self.undo.back()
    }

    /// Remove all transactions and unblock coalescing.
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

    fn tx(
        region_id: u64,
        kind: EditKind,
        before: &str,
        after: &str,
        sel_before: Selection,
        sel_after: Selection,
        timestamp_ms: u64,
    ) -> EditTransaction {
        EditTransaction {
            region_id,
            kind,
            label: "test".into(),
            timestamp_ms,
            before_source: before.into(),
            after_source: after.into(),
            selection_before: sel_before,
            selection_after: sel_after,
        }
    }

    #[test]
    fn coalesces_typing_burst_and_clears_redo() {
        let mut history = EditHistory::default();
        history.record(tx(
            1,
            EditKind::InsertChar,
            "",
            "a",
            Selection::caret(0),
            Selection::caret(1),
            100,
        ));
        history.record(tx(
            1,
            EditKind::InsertChar,
            "a",
            "ab",
            Selection::caret(1),
            Selection::caret(2),
            250,
        ));
        history.record(tx(
            1,
            EditKind::InsertChar,
            "ab",
            "abc",
            Selection::caret(2),
            Selection::caret(3),
            700,
        ));
        assert_eq!(history.undo_len(), 1);
        let merged = history.undo().unwrap();
        assert_eq!(merged.before_source, "");
        assert_eq!(merged.after_source, "abc");
        assert_eq!(merged.selection_before, Selection::caret(0));
        assert_eq!(merged.selection_after, Selection::caret(3));
        assert_eq!(history.redo_len(), 1);
        let redone = history.redo().unwrap();
        assert_eq!(redone.after_source, "abc");
        assert!(!history.can_redo());
    }

    #[test]
    fn boundaries_break_coalescing() {
        let mut history = EditHistory::default();
        let insert = |before: &str, after: &str, caret_before, caret_after, ms| {
            tx(
                1,
                EditKind::InsertChar,
                before,
                after,
                Selection::caret(caret_before),
                Selection::caret(caret_after),
                ms,
            )
        };
        history.record(insert("", "a", 0, 1, 0));
        history.record(insert("a", "ab", 1, 2, 100));
        assert_eq!(history.undo_len(), 1);

        // Too old.
        history.record(insert("ab", "abc", 2, 3, 700));
        assert_eq!(history.undo_len(), 2);

        // Different region does not merge with the previous region.
        history.record(tx(
            2,
            EditKind::InsertChar,
            "",
            "x",
            Selection::caret(0),
            Selection::caret(1),
            710,
        ));
        assert_eq!(history.undo_len(), 3);

        // Continues coalescing within the same new region.
        history.record(tx(
            2,
            EditKind::InsertChar,
            "x",
            "xy",
            Selection::caret(1),
            Selection::caret(2),
            720,
        ));
        assert_eq!(history.undo_len(), 3);

        // Explicit boundary (selection moved).
        history.break_coalescing();
        history.record(tx(
            2,
            EditKind::InsertChar,
            "xy",
            "xyz",
            Selection::caret(2),
            Selection::caret(3),
            730,
        ));
        assert_eq!(history.undo_len(), 4);

        // Non-character edit never merges.
        history.record(tx(
            2,
            EditKind::Paste,
            "xyz",
            "xyz!",
            Selection::caret(3),
            Selection::caret(4),
            740,
        ));
        assert_eq!(history.undo_len(), 5);
    }

    #[test]
    fn history_is_bounded_by_entries_and_bytes() {
        let mut history = EditHistory::new(2, usize::MAX);
        for index in 0..5 {
            history.record(tx(
                1,
                EditKind::InsertText,
                &format!("{index}"),
                &format!("{}", index + 1),
                Selection::caret(0),
                Selection::caret(1),
                index,
            ));
        }
        assert_eq!(history.undo_len(), 2);
        assert_eq!(history.undo().unwrap().after_source, "5");
        assert_eq!(history.undo().unwrap().after_source, "4");

        let probe = tx(
            1,
            EditKind::InsertText,
            &"x".repeat(40),
            &format!("{}{}", "x".repeat(40), 0),
            Selection::caret(0),
            Selection::caret(1),
            0,
        );
        let byte_limit = probe.weight_bytes() + probe.weight_bytes() / 2;
        let mut bounded = EditHistory::new(100, byte_limit);
        for index in 0..10 {
            let before = "x".repeat(40);
            let after = format!("{before}{index}");
            bounded.record(tx(
                1,
                EditKind::InsertText,
                &before,
                &after,
                Selection::caret(0),
                Selection::caret(1),
                index,
            ));
        }
        assert!(bounded.estimated_bytes() <= byte_limit);
        assert_eq!(bounded.undo_len(), 1);
    }

    #[test]
    fn clear_removes_stacks() {
        let mut history = EditHistory::default();
        history.record(tx(
            1,
            EditKind::InsertText,
            "",
            "12",
            Selection::caret(0),
            Selection::caret(2),
            0,
        ));
        history.undo();
        history.clear();
        assert!(!history.can_undo());
        assert!(!history.can_redo());
        assert_eq!(history.estimated_bytes(), 0);
    }
}
