//! Formatting of text: what the Text tab acts on and how it is applied.
//!
//! As in Prime, the controls always act on what is active: the text being
//! edited, the selected text blocks, or, with nothing active, the look of the
//! text blocks added from now on.

use super::*;
use mathcrab_document::TextDefaults;

/// What text formatting applies to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum TextTarget {
    /// The text at the cursor or the marked text of the block being edited.
    Editing,
    /// Whole selected text blocks.
    Blocks(usize),
    /// The header or footer text being edited.
    HeaderFooter,
    /// Text blocks added from now on, because nothing is active.
    NewBlocks,
    /// Something without text is active.
    Nothing,
}

impl MathcrabApp {
    pub(super) fn text_target(&self) -> TextTarget {
        if self.header_footer_editor.is_some() {
            return TextTarget::HeaderFooter;
        }
        if let Some(id) = self.editor.active_region() {
            return if self.is_text_block(id) {
                TextTarget::Editing
            } else {
                TextTarget::Nothing
            };
        }
        let selected = self.selected_ids();
        if selected.is_empty() {
            return TextTarget::NewBlocks;
        }
        match self.selected_text_blocks().len() {
            0 => TextTarget::Nothing,
            count => TextTarget::Blocks(count),
        }
    }

    fn is_text_block(&self, id: u64) -> bool {
        document_regions::find_region(&self.document.worksheet, id).is_some_and(|region| {
            matches!(region.kind, RegionKind::Text(_) | RegionKind::RichText(_))
        })
    }

    fn selected_text_blocks(&self) -> Vec<u64> {
        let mut ids = self.selected_ids();
        ids.retain(|id| self.is_text_block(*id));
        ids
    }

    /// The format the Text tab shows for `target`.
    pub(super) fn text_format(&self, target: TextTarget) -> Option<CurrentTextFormat> {
        match target {
            TextTarget::Editing => Some(match self.editor.active_rich_text_editor() {
                Some(editor) => editor.current_format(),
                // Plain text has no formatting until some is applied.
                None => RichTextEditor::default().current_format(),
            }),
            TextTarget::Blocks(_) => {
                let id = *self.selected_text_blocks().first()?;
                let mut editor = RichTextEditor::new(self.text_block_document(id)?);
                editor.select_all();
                Some(editor.current_format())
            }
            TextTarget::HeaderFooter => self.header_footer_text_format(),
            TextTarget::NewBlocks => {
                let defaults = &self.document.worksheet.text_defaults;
                Some(RichTextEditor::for_new_block(defaults).current_format())
            }
            TextTarget::Nothing => None,
        }
    }

    /// The text of a block as it is right now, with plain text as unformatted
    /// rich text.
    fn text_block_document(&self, id: u64) -> Option<RichTextDocument> {
        if let Some(document) = self.editor.region_rich_text_document(id) {
            return Some(document.clone());
        }
        let region = document_regions::find_region(&self.document.worksheet, id)?;
        match &region.kind {
            RegionKind::RichText(document) => Some(document.clone()),
            RegionKind::Text(text) => {
                let live = self.editor.region_text_source(id).unwrap_or(text);
                Some(RichTextDocument::from_plain_text(live))
            }
            _ => None,
        }
    }

    pub(super) fn apply_text_format_action(&mut self, action: TextFormatAction) -> bool {
        match self.text_target() {
            TextTarget::HeaderFooter => self.format_header_footer(&action),
            TextTarget::Editing => self.format_edited_text(&action),
            TextTarget::Blocks(_) => self.format_text_blocks(&action),
            TextTarget::NewBlocks => self.format_new_text_blocks(&action),
            TextTarget::Nothing => false,
        }
    }

    fn format_edited_text(&mut self, action: &TextFormatAction) -> bool {
        if self.active_rich_text_editing() {
            return self.apply_rich_edit(action.label(), |editor| editor.apply_action(action));
        }
        // Formatting turns plain text, which old and imported worksheets hold,
        // into rich text with the same cursor.
        let Some(id) = self.editor.active_region() else {
            return false;
        };
        let (Some(document), Some(selection)) =
            (self.text_block_document(id), self.editor.active_selection())
        else {
            return false;
        };
        let text = document.plain_text();
        self.flush_editor_journal();
        let before = self.capture_snapshot();
        self.set_text_block_document(id, document);
        self.editor.close_region();
        self.editor
            .open_rich_text_region(&self.document.worksheet, id);
        if let Some(editor) = self.editor.active_rich_text_editor_mut() {
            editor.set_selection(
                RichTextPosition::at_plain_offset(&text, selection.anchor),
                RichTextPosition::at_plain_offset(&text, selection.focus),
            );
            editor.apply_action(action);
        }
        self.editor.touch_rich_text_region(id);
        self.finish_structural(action.label(), before)
    }

    /// Format all text of the selected blocks as one undo step.
    fn format_text_blocks(&mut self, action: &TextFormatAction) -> bool {
        let mut blocks: Vec<(u64, RichTextEditor)> = self
            .selected_text_blocks()
            .into_iter()
            .filter_map(|id| {
                let mut editor = RichTextEditor::new(self.text_block_document(id)?);
                editor.select_all();
                Some((id, editor))
            })
            .collect();
        // A toggle first brings all blocks to the same state.
        if blocks.iter().any(|(_, editor)| !editor.is_on(action)) {
            blocks.retain(|(_, editor)| !editor.is_on(action));
        }
        self.flush_editor_journal();
        let before = self.capture_snapshot();
        for (id, mut editor) in blocks {
            if editor.apply_action(action) {
                self.set_text_block_document(id, editor.into_document());
            }
        }
        self.finish_structural(action.label(), before)
    }

    /// Change the look of the text blocks added from now on.
    fn format_new_text_blocks(&mut self, action: &TextFormatAction) -> bool {
        let mut editor = RichTextEditor::for_new_block(&self.document.worksheet.text_defaults);
        if !editor.apply_action(action) {
            return false;
        }
        self.flush_editor_journal();
        let before = self.capture_snapshot();
        let format = editor.current_format();
        self.document.worksheet.text_defaults = TextDefaults {
            background: format.background.clone(),
            style: format.run_style(),
        };
        self.finish_structural("change new text", before)
    }

    pub(super) fn set_text_block_document(&mut self, id: u64, document: RichTextDocument) {
        if let Some(region) = document_regions::find_region_mut(&mut self.document.worksheet, id) {
            region.kind = RegionKind::RichText(document.clone());
            self.editor.register_rich_text_region(id, &document);
        }
    }

    /// Start editing a rich text block. An empty one is typed in with the look
    /// of new text blocks.
    pub(super) fn open_text_block(&mut self, id: u64) -> bool {
        if !self
            .editor
            .open_rich_text_region(&self.document.worksheet, id)
        {
            return false;
        }
        if let Some(editor) = self.editor.active_rich_text_editor_mut() {
            editor.start_empty_with(&self.document.worksheet.text_defaults.style);
        }
        true
    }

    /// Register and open the rich text block `id` that was just added empty.
    pub(super) fn open_new_text_block(&mut self, id: u64) {
        let document = self.document.worksheet.text_defaults.empty_document();
        self.set_text_block_document(id, document);
        self.open_text_block(id);
        self.struct_editor = None;
        self.active_slot_map = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mathcrab_document::{Position, TextRunStyle};

    fn app() -> MathcrabApp {
        MathcrabApp::with_paths(StartupOptions::default(), None, None)
    }

    fn add_block(app: &mut MathcrabApp, y: f32, text: &str) -> u64 {
        let pos = Position { x: 72.0, y };
        let id = app.create_region(RegionTool::RichText, 0, pos).unwrap();
        assert!(app.apply_rich_edit("type", |editor| editor.insert_text(text)));
        id
    }

    fn leave(app: &mut MathcrabApp) {
        app.finish_editing();
        app.model.clear_selection();
    }

    fn style(app: &MathcrabApp, id: u64) -> TextRunStyle {
        match &app.text_block_document(id).unwrap().paragraphs[0].inlines[0] {
            InlineNode::Run { style, .. } => style.clone(),
            other => panic!("{other:?}"),
        }
    }

    fn background(app: &MathcrabApp, id: u64) -> Option<String> {
        app.text_block_document(id).unwrap().background
    }

    #[test]
    fn with_nothing_active_formatting_is_for_new_blocks_only() {
        let mut app = app();
        let old = add_block(&mut app, 72.0, "old");
        leave(&mut app);
        assert_eq!(app.text_target(), TextTarget::NewBlocks);
        assert!(app.apply_text_format_action(TextFormatAction::ToggleBold));
        let blue = Some("#d9e8f6".to_string());
        assert!(app.apply_text_format_action(TextFormatAction::SetBackground(blue.clone())));
        let shown = app.text_format(TextTarget::NewBlocks).unwrap();
        assert!(shown.bold);
        assert_eq!(shown.background, blue);

        let new = add_block(&mut app, 120.0, "new");
        assert!(style(&app, new).bold);
        assert_eq!(background(&app, new), blue);
        assert!(style(&app, old).is_default());
        assert_eq!(background(&app, old), None);

        leave(&mut app);
        assert!(app.apply_text_format_action(TextFormatAction::ClearFormatting));
        assert!(app.document.worksheet.text_defaults.is_default());
        assert!(app.perform_undo());
        assert!(app.document.worksheet.text_defaults.style.bold);
    }

    #[test]
    fn an_empty_block_opened_again_still_types_with_the_defaults() {
        let mut app = app();
        app.apply_text_format_action(TextFormatAction::ToggleItalic);
        let pos = Position { x: 72.0, y: 72.0 };
        let id = app.create_region(RegionTool::RichText, 0, pos).unwrap();
        app.editor.close_region();
        assert!(app.start_editing_region(id));
        assert!(app.apply_rich_edit("type", |editor| editor.insert_text("a")));
        assert!(style(&app, id).italic);
    }

    #[test]
    fn selected_blocks_are_formatted_whole_and_toggle_together() {
        let mut app = app();
        let first = add_block(&mut app, 72.0, "first");
        let second = add_block(&mut app, 120.0, "second");
        leave(&mut app);
        app.model.set_selection(Some(first));
        app.apply_text_format_action(TextFormatAction::ToggleBold);
        app.model.set_selection_many([first, second]);
        assert_eq!(app.text_target(), TextTarget::Blocks(2));
        assert!(app.apply_text_format_action(TextFormatAction::ToggleBold));
        assert!(style(&app, first).bold && style(&app, second).bold);
        assert!(app.apply_text_format_action(TextFormatAction::ToggleBold));
        assert!(!style(&app, first).bold && !style(&app, second).bold);
        assert!(app.document.worksheet.text_defaults.is_default());
    }

    #[test]
    fn plain_text_becomes_rich_text_where_it_is_formatted() {
        let mut app = app();
        let pos = Position { x: 72.0, y: 72.0 };
        let id = app.create_region(RegionTool::Text, 0, pos).unwrap();
        assert!(app.editor.insert_text("one\ntwo"));
        app.editor.set_selection(4, 7);
        assert!(app.apply_text_format_action(TextFormatAction::ToggleBold));
        let document = app.text_block_document(id).unwrap();
        assert_eq!(document.plain_text(), "one\ntwo");
        assert!(style(&app, id).is_default());
        let InlineNode::Run { style, .. } = &document.paragraphs[1].inlines[0] else {
            panic!("a run");
        };
        assert!(style.bold);
        assert!(app.active_rich_text_editing());
    }

    #[test]
    fn formatting_does_nothing_while_math_is_active() {
        let mut app = app();
        let pos = Position { x: 72.0, y: 72.0 };
        app.create_region(RegionTool::Math, 0, pos).unwrap();
        assert_eq!(app.text_target(), TextTarget::Nothing);
        assert!(app.text_format(TextTarget::Nothing).is_none());
        assert!(!app.apply_text_format_action(TextFormatAction::ToggleBold));
    }

    #[test]
    fn automatic_text_stays_readable_on_any_background() {
        let ink = Color32::from_rgb(230, 230, 230);
        assert_eq!(ink_on_color(None, ink), ink);
        assert_eq!(ink_on_color(Some("#00000000"), ink), ink);
        assert_eq!(ink_on_color(Some("#fff4cc"), ink), Color32::BLACK);
        assert_eq!(ink_on_color(Some("#1f4e79"), ink), Color32::WHITE);
    }
}
