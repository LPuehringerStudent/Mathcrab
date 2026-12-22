//! Pure multi-document workspace tab manager.
//!
//! Each open worksheet tab owns its complete independent state: document
//! content and dirty flag, editor session/undo history, incremental evaluator
//! cache, viewport zoom/pan/selection, unified document history, cached display
//! model, per-region display-unit overrides and current page.
//!
//! Shortcuts and tab-strip actions map to this toolkit-free model so switching,
//! dirty `*` markers, close confirmation, and per-tab undo/eval/view isolation
//! are unit-testable headlessly.

use std::collections::HashMap;

use crate::document_history::DocumentHistory;
use crate::domain::Document;
use crate::recalc::IncrementalEngine;
use crate::session::EditorSession;
use crate::view_model::WorksheetView;
use crate::view_model::{DEFAULT_PAN, DEFAULT_ZOOM, ViewState, ViewportModel};

/// Complete state of one open worksheet document tab.
#[derive(Debug, Clone)]
pub struct WorkspaceTab {
    /// Stable tab identifier assigned by the workspace.
    pub id: u64,
    /// Open worksheet document and its dirty flag/path.
    pub document: Document,
    /// Live source buffers, parse states, selection and edit history.
    pub editor: EditorSession,
    /// Persistent incremental evaluation engine/cache.
    pub evaluator: IncrementalEngine,
    /// Independent zoom/pan and selection for this tab.
    pub view: ViewportModel,
    /// Unified per-document undo/redo history.
    pub history: DocumentHistory,
    /// Cached display model for the worksheet.
    pub sheet: WorksheetView,
    /// Per-region display-unit overrides.
    pub display_units: HashMap<u64, String>,
    /// Zero-based active page index.
    pub current_page: usize,
}

impl WorkspaceTab {
    /// Create a tab from a document using default display/evaluation state.
    pub fn from_document(id: u64, document: Document, zoom: f32) -> Self {
        let editor = EditorSession::from_worksheet(&document.worksheet);
        let mut evaluator = IncrementalEngine::new();
        let sheet =
            WorksheetView::from_worksheet_with_engine(&document.worksheet, &editor, &mut evaluator);
        let mut view = ViewportModel::new();
        view.view = ViewState::new(
            if zoom.is_finite() { zoom } else { DEFAULT_ZOOM },
            DEFAULT_PAN,
        );
        Self {
            id,
            document,
            editor,
            evaluator,
            view,
            history: DocumentHistory::default(),
            sheet,
            display_units: HashMap::new(),
            current_page: 0,
        }
    }

    /// Tab title (file name or worksheet title, without dirty marker).
    pub fn title(&self) -> String {
        self.document.display_name()
    }

    /// Display label including the Mathcad dirty marker (` *`).
    pub fn display_label(&self) -> String {
        if self.is_dirty() {
            format!("{} *", self.title())
        } else {
            self.title()
        }
    }

    /// True when the document or live editor has unsaved changes.
    pub fn is_dirty(&self) -> bool {
        self.document.dirty || self.editor.dirty()
    }

    /// Mark the tab's document dirty.
    pub fn mark_dirty(&mut self) {
        self.document.mark_dirty();
    }
}

/// Lightweight summary used by the top document tab strip.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TabSummary {
    /// Stable tab identifier.
    pub id: u64,
    /// Tab title without dirty marker.
    pub title: String,
    /// Display label including ` *` when dirty.
    pub label: String,
    /// Whether this is the active tab.
    pub active: bool,
    /// Whether the tab has unsaved changes.
    pub dirty: bool,
}

/// Result of a close-tab request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CloseOutcome {
    /// The tab closed immediately (clean document or confirmed close).
    Closed {
        /// Removed zero-based index.
        index: usize,
        /// Removed tab identifier.
        id: u64,
        /// New active index, or `None` when the workspace became empty.
        new_active: Option<usize>,
    },
    /// The tab is dirty and awaits save/discard/cancel confirmation.
    NeedsConfirmation {
        /// Zero-based index of the tab that wants to close.
        index: usize,
        /// Tab identifier.
        id: u64,
        /// Tab title for the confirmation dialog.
        title: String,
    },
    /// Requested index does not exist.
    OutOfRange,
}

/// Pending close awaiting user confirmation for a dirty tab.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingClose {
    /// Zero-based index of the pending tab.
    pub index: usize,
    /// Stable tab identifier.
    pub id: u64,
    /// Title shown in the confirmation dialog.
    pub title: String,
}

/// Pure multi-document tab workspace.
#[derive(Debug, Clone)]
pub struct WorkspaceTabs {
    tabs: Vec<WorkspaceTab>,
    active: usize,
    next_id: u64,
    pending_close: Option<PendingClose>,
}

impl Default for WorkspaceTabs {
    fn default() -> Self {
        Self {
            tabs: Vec::new(),
            active: 0,
            next_id: 1,
            pending_close: None,
        }
    }
}

impl WorkspaceTabs {
    /// Create a workspace containing one initial tab.
    pub fn new(tab: WorkspaceTab) -> Self {
        let next_id = tab.id.saturating_add(1).max(1);
        Self {
            tabs: vec![tab],
            active: 0,
            next_id,
            pending_close: None,
        }
    }

    /// Allocate the next unique tab identifier.
    pub fn allocate_id(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id = self.next_id.saturating_add(1).max(1);
        id
    }

    /// All tabs in display order.
    pub fn tabs(&self) -> &[WorkspaceTab] {
        &self.tabs
    }

    /// Mutable tab slice (used by the GUI adapter to sync active state).
    pub fn tabs_mut(&mut self) -> &mut [WorkspaceTab] {
        &mut self.tabs
    }

    /// Number of open tabs.
    pub fn len(&self) -> usize {
        self.tabs.len()
    }

    /// True when no tabs are open.
    pub fn is_empty(&self) -> bool {
        self.tabs.is_empty()
    }

    /// Active zero-based tab index.
    pub fn active_index(&self) -> usize {
        self.active.min(self.tabs.len().saturating_sub(1))
    }

    /// Active tab.
    pub fn active(&self) -> Option<&WorkspaceTab> {
        self.tabs.get(self.active_index())
    }

    /// Mutable active tab.
    pub fn active_mut(&mut self) -> Option<&mut WorkspaceTab> {
        let index = self.active_index();
        self.tabs.get_mut(index)
    }

    /// Tab at zero-based index.
    pub fn tab(&self, index: usize) -> Option<&WorkspaceTab> {
        self.tabs.get(index)
    }

    /// Mutable tab at zero-based index.
    pub fn tab_mut(&mut self, index: usize) -> Option<&mut WorkspaceTab> {
        self.tabs.get_mut(index)
    }

    /// Append a tab, optionally activating it.
    pub fn push_tab(&mut self, tab: WorkspaceTab, activate: bool) -> usize {
        self.next_id = self.next_id.max(tab.id.saturating_add(1)).max(1);
        let index = self.tabs.len();
        self.tabs.push(tab);
        if activate || self.tabs.len() == 1 {
            self.active = index;
        }
        index
    }

    /// Replace the active tab's state while preserving its stable id.
    pub fn replace_active(&mut self, mut tab: WorkspaceTab) -> bool {
        let Some(slot) = self.active_mut() else {
            return false;
        };
        tab.id = slot.id;
        *slot = tab;
        true
    }

    /// Activate the tab at `index`, returning true when valid.
    pub fn set_active(&mut self, index: usize) -> bool {
        if index < self.tabs.len() {
            self.active = index;
            self.pending_close = None;
            true
        } else {
            false
        }
    }

    /// Activate a tab without clearing a pending dirty-close prompt (used by
    /// the close-confirmation Save path).
    pub fn set_active_keep_pending(&mut self, index: usize) -> bool {
        if index < self.tabs.len() {
            self.active = index;
            true
        } else {
            false
        }
    }

    /// Activate the next tab (wrapping).
    pub fn next_tab(&mut self) -> Option<usize> {
        if self.tabs.len() <= 1 {
            return None;
        }
        self.active = (self.active_index() + 1) % self.tabs.len();
        self.pending_close = None;
        Some(self.active)
    }

    /// Activate the previous tab (wrapping).
    pub fn previous_tab(&mut self) -> Option<usize> {
        if self.tabs.len() <= 1 {
            return None;
        }
        let active = self.active_index();
        self.active = if active == 0 {
            self.tabs.len() - 1
        } else {
            active - 1
        };
        self.pending_close = None;
        Some(self.active)
    }

    /// Request closing tab `index`, prompting when dirty.
    pub fn request_close(&mut self, index: usize) -> CloseOutcome {
        let Some(tab) = self.tabs.get(index) else {
            return CloseOutcome::OutOfRange;
        };
        if tab.is_dirty() {
            let pending = PendingClose {
                index,
                id: tab.id,
                title: tab.title(),
            };
            self.pending_close = Some(pending.clone());
            return CloseOutcome::NeedsConfirmation {
                index: pending.index,
                id: pending.id,
                title: pending.title,
            };
        }
        self.remove_tab(index)
    }

    /// Pending dirty-tab close request, if any.
    pub fn pending_close(&self) -> Option<&PendingClose> {
        self.pending_close.as_ref()
    }

    /// Cancel a pending dirty-tab close prompt.
    pub fn cancel_pending_close(&mut self) -> bool {
        self.pending_close.take().is_some()
    }

    /// Confirm the pending close (after Save or Don't Save) and remove the tab.
    pub fn confirm_pending_close(&mut self) -> Option<CloseOutcome> {
        let pending = self.pending_close.take()?;
        if pending.index >= self.tabs.len() || self.tabs[pending.index].id != pending.id {
            return Some(CloseOutcome::OutOfRange);
        }
        Some(self.remove_tab(pending.index))
    }

    /// Force-close a tab at `index` without prompting (used after saving).
    pub fn close_now(&mut self, index: usize) -> CloseOutcome {
        if index >= self.tabs.len() {
            return CloseOutcome::OutOfRange;
        }
        self.remove_tab(index)
    }

    fn remove_tab(&mut self, index: usize) -> CloseOutcome {
        let removed = self.tabs.remove(index);
        let id = removed.id;
        if self.tabs.is_empty() {
            self.active = 0;
            return CloseOutcome::Closed {
                index,
                id,
                new_active: None,
            };
        }
        if index < self.active {
            self.active -= 1;
        } else if self.active >= self.tabs.len() {
            self.active = self.tabs.len() - 1;
        }
        CloseOutcome::Closed {
            index,
            id,
            new_active: Some(self.active),
        }
    }

    /// Summaries for rendering the tab strip in stable display order.
    pub fn summaries(&self) -> Vec<TabSummary> {
        let active = self.active_index();
        self.tabs
            .iter()
            .enumerate()
            .map(|(index, tab)| TabSummary {
                id: tab.id,
                title: tab.title(),
                label: tab.display_label(),
                active: index == active,
                dirty: tab.is_dirty(),
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document_history::DocumentHistory;
    use crate::domain::Document;
    use crate::render_bridge::Point;
    use mathcrab_core::{Expr, Statement};
    use mathcrab_document::{Position, RegionKind, Worksheet};

    fn doc_with_region(name: &str, value: f64) -> Document {
        let mut ws = Worksheet::new(name);
        ws.add(
            Position { x: 20.0, y: 20.0 },
            RegionKind::Math(Statement::Evaluate(Expr::Number(value))),
        );
        Document::from_worksheet(ws)
    }

    fn tab(id: u64, name: &str, value: f64) -> WorkspaceTab {
        WorkspaceTab::from_document(id, doc_with_region(name, value), 1.3)
    }

    #[test]
    fn tabs_keep_independent_undo_eval_and_view_state() {
        let mut workspace = WorkspaceTabs::new(tab(1, "first", 1.0));
        let second_id = workspace.allocate_id();
        workspace.push_tab(tab(second_id, "second", 2.0), true);
        assert_eq!(workspace.len(), 2);
        assert_eq!(workspace.active().unwrap().title(), "second");

        // Mutate second tab: viewport, dirty flag, history and evaluation cache.
        {
            let second = workspace.active_mut().unwrap();
            second.view.view.set_zoom(2.5);
            second.view.view.set_pan(Point { x: 10.0, y: 20.0 });
            second.view.selected_region = Some(0);
            second.mark_dirty();
            second.history = DocumentHistory::default();
            second
                .history
                .record_structural(crate::document_history::StructuralTransaction {
                    label: "edit".into(),
                    before: crate::document_history::DocumentSnapshot {
                        worksheet: second.document.worksheet.clone(),
                        editor: second.editor.snapshot_content(),
                        selected_region: None,
                        current_page: 0,
                        view: ViewState::default(),
                    },
                    after: crate::document_history::DocumentSnapshot {
                        worksheet: second.document.worksheet.clone(),
                        editor: second.editor.snapshot_content(),
                        selected_region: None,
                        current_page: 0,
                        view: ViewState::default(),
                    },
                });
        }
        workspace.set_active(0);
        {
            let first = workspace.active_mut().unwrap();
            assert_eq!(first.title(), "first");
            assert_eq!(first.view.view.zoom(), 1.3);
            assert_eq!(first.view.selected_region, None);
            assert!(!first.is_dirty());
            assert!(!first.history.can_undo());
        }
        workspace.set_active(1);
        {
            let second = workspace.active().unwrap();
            assert_eq!(second.view.view.zoom(), 2.5);
            assert_eq!(second.view.selected_region, Some(0));
            assert!(second.is_dirty());
            assert!(second.history.can_undo());
            assert_eq!(second.display_label(), "second *");
        }
        let summaries = workspace.summaries();
        assert_eq!(summaries[0].title, "first");
        assert_eq!(summaries[1].label, "second *");
        assert!(summaries[1].active);
    }

    #[test]
    fn dirty_close_requires_confirmation_and_clean_close_is_immediate() {
        let mut workspace = WorkspaceTabs::new(tab(1, "clean", 1.0));
        let dirty_id = workspace.allocate_id();
        let mut dirty = tab(dirty_id, "dirty", 2.0);
        dirty.mark_dirty();
        workspace.push_tab(dirty, false);

        let clean_outcome = workspace.request_close(0);
        assert!(matches!(
            clean_outcome,
            CloseOutcome::Closed {
                index: 0,
                id: 1,
                new_active: Some(0)
            }
        ));
        assert_eq!(workspace.len(), 1);
        assert_eq!(workspace.active().unwrap().title(), "dirty");

        let outcome = workspace.request_close(0);
        assert!(matches!(
            outcome,
            CloseOutcome::NeedsConfirmation { index: 0, .. }
        ));
        assert!(workspace.pending_close().is_some());
        assert!(workspace.cancel_pending_close());
        assert_eq!(workspace.len(), 1);

        assert!(matches!(
            workspace.request_close(0),
            CloseOutcome::NeedsConfirmation { .. }
        ));
        let closed = workspace.confirm_pending_close().unwrap();
        assert!(matches!(
            closed,
            CloseOutcome::Closed {
                new_active: None,
                ..
            }
        ));
        assert!(workspace.is_empty());
        assert!(workspace.pending_close().is_none());
    }

    #[test]
    fn next_previous_cycle_and_computed_tab_ids() {
        let mut workspace = WorkspaceTabs::new(tab(5, "a", 1.0));
        let b = workspace.allocate_id();
        assert_eq!(b, 6);
        workspace.push_tab(tab(b, "b", 2.0), false);
        let c = workspace.allocate_id();
        assert_eq!(c, 7);
        workspace.push_tab(tab(c, "c", 3.0), false);
        assert_eq!(workspace.active_index(), 0);
        assert_eq!(workspace.next_tab(), Some(1));
        assert_eq!(workspace.next_tab(), Some(2));
        assert_eq!(workspace.next_tab(), Some(0));
        assert_eq!(workspace.previous_tab(), Some(2));
        assert!(!workspace.set_active(99));
        assert_eq!(workspace.request_close(99), CloseOutcome::OutOfRange);
    }

    #[test]
    fn closing_middle_tab_keeps_active_tab_tracking() {
        let mut workspace = WorkspaceTabs::new(tab(1, "a", 1.0));
        let b = workspace.allocate_id();
        workspace.push_tab(tab(b, "b", 2.0), true);
        let c = workspace.allocate_id();
        workspace.push_tab(tab(c, "c", 3.0), true);
        assert_eq!(workspace.active().unwrap().title(), "c");
        let outcome = workspace.close_now(1);
        assert!(matches!(outcome, CloseOutcome::Closed { index: 1, .. }));
        assert_eq!(workspace.active().unwrap().title(), "c");
        assert_eq!(workspace.active_index(), 1);
        workspace.close_now(0);
        assert_eq!(workspace.active_index(), 0);
        assert_eq!(workspace.active().unwrap().title(), "c");
    }
}
