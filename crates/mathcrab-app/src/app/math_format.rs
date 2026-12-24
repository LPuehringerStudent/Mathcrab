//! Formatting of math: what the Math tab acts on and how it is applied.
//!
//! As in Prime, the controls act on the math block being edited or on the
//! selected ones, and on all math of the worksheet when nothing is active.

use super::*;
use crate::domain::MATH_FONT_SIZE;
use mathcrab_document::MathFormat;

/// What math formatting applies to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum MathTarget {
    /// The edited or selected math blocks.
    Blocks(usize),
    /// All math without a format of its own, because nothing is active.
    Worksheet,
    /// Something without math is active.
    Nothing,
}

impl MathcrabApp {
    pub(super) fn math_target(&self) -> MathTarget {
        if self.header_footer_editor.is_some() {
            return MathTarget::Nothing;
        }
        if self.editor.active_region().is_none() && self.selected_ids().is_empty() {
            return MathTarget::Worksheet;
        }
        match self.formatted_math_blocks().len() {
            0 => MathTarget::Nothing,
            count => MathTarget::Blocks(count),
        }
    }

    /// The edited math block, or the selected ones.
    fn formatted_math_blocks(&self) -> Vec<u64> {
        let mut ids = match self.editor.active_region() {
            Some(id) => vec![id],
            None => self.selected_ids(),
        };
        ids.retain(|id| {
            document_regions::find_region(&self.document.worksheet, *id)
                .is_some_and(|region| matches!(region.kind, RegionKind::Math(_)))
        });
        ids
    }

    fn math_block_look(&self, id: u64) -> Option<MathLook> {
        let region = document_regions::find_region(&self.document.worksheet, id)?;
        let worksheet = &self.document.worksheet.math_format;
        Some(MathLook::new(worksheet, &region.math_format))
    }

    /// The format the Math tab shows for `target`.
    pub(super) fn math_format(&self, target: MathTarget) -> Option<CurrentTextFormat> {
        let look = match target {
            MathTarget::Blocks(_) => {
                self.math_block_look(*self.formatted_math_blocks().first()?)?
            }
            MathTarget::Worksheet => {
                MathLook::new(&self.document.worksheet.math_format, &MathFormat::default())
            }
            MathTarget::Nothing => return None,
        };
        let format = look.format();
        let on = |flag: Option<bool>| flag == Some(true);
        Some(CurrentTextFormat {
            font_family: format.font_family.clone(),
            font_size: Some(look.font_size()),
            bold: on(format.bold),
            italic: on(format.italic),
            underline: on(format.underline),
            color: format.color.clone(),
            highlight: format.highlight.clone(),
            ..RichTextEditor::default().current_format()
        })
    }

    pub(super) fn apply_math_format_action(&mut self, action: &TextFormatAction) -> bool {
        let target = self.math_target();
        let blocks = match target {
            MathTarget::Blocks(_) => self.formatted_math_blocks(),
            MathTarget::Worksheet => Vec::new(),
            MathTarget::Nothing => return false,
        };
        // A toggle first brings all blocks to the same state.
        let on = blocks
            .iter()
            .filter_map(|id| self.math_block_look(*id))
            .chain((target == MathTarget::Worksheet).then(|| {
                MathLook::new(&self.document.worksheet.math_format, &MathFormat::default())
            }))
            .all(|look| flag_of(look.format(), action) == Some(true));
        self.flush_editor_journal();
        let before = self.capture_snapshot();
        let worksheet = &mut self.document.worksheet;
        if target == MathTarget::Worksheet {
            change(
                &mut worksheet.math_format,
                action,
                !on,
                &MathFormat::default(),
            );
            let format = &mut worksheet.math_format;
            format.font_size = format.font_size.filter(|size| *size != MATH_FONT_SIZE);
        }
        for id in blocks {
            let base = worksheet.math_format.clone();
            if let Some(region) = document_regions::find_region_mut(worksheet, id) {
                change(&mut region.math_format, action, !on, &base);
            }
        }
        self.finish_structural("format math", before)
    }
}

/// State of the property that `action` toggles.
fn flag_of(format: &MathFormat, action: &TextFormatAction) -> Option<bool> {
    match action {
        TextFormatAction::ToggleBold => format.bold,
        TextFormatAction::ToggleItalic => format.italic,
        TextFormatAction::ToggleUnderline => format.underline,
        _ => None,
    }
}

/// Apply `action` to `format`, which lies over `base`. Toggles go to `on`.
fn change(format: &mut MathFormat, action: &TextFormatAction, on: bool, base: &MathFormat) {
    // Off is only worth noting where the worksheet says on.
    let toggled = Some(on).filter(|on| *on || flag_of(base, action) == Some(true));
    match action {
        TextFormatAction::ToggleBold => format.bold = toggled,
        TextFormatAction::ToggleItalic => format.italic = toggled,
        TextFormatAction::ToggleUnderline => format.underline = toggled,
        TextFormatAction::SetFontFamily(family) => format.font_family.clone_from(family),
        TextFormatAction::SetFontSize(size) => format.font_size = *size,
        TextFormatAction::SetColor(color) => format.color.clone_from(color),
        TextFormatAction::SetHighlight(color) => format.highlight.clone_from(color),
        TextFormatAction::ClearFormatting => *format = MathFormat::default(),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mathcrab_document::Position;

    fn app() -> MathcrabApp {
        MathcrabApp::with_paths(StartupOptions::default(), None, None)
    }

    fn add_math(app: &mut MathcrabApp, y: f32) -> u64 {
        let pos = Position { x: 72.0, y };
        app.create_region(RegionTool::Math, 0, pos).unwrap()
    }

    fn leave(app: &mut MathcrabApp) {
        app.finish_editing();
        app.model.clear_selection();
    }

    fn format(app: &MathcrabApp, id: u64) -> MathFormat {
        document_regions::find_region(&app.document.worksheet, id)
            .unwrap()
            .math_format
            .clone()
    }

    #[test]
    fn with_nothing_active_all_math_changes() {
        let mut app = app();
        let id = add_math(&mut app, 72.0);
        app.apply_math_text("x+1");
        leave(&mut app);
        assert_eq!(app.math_target(), MathTarget::Worksheet);
        assert!(app.apply_math_format_action(&TextFormatAction::SetFontSize(Some(18.0))));
        assert!(app.apply_math_format_action(&TextFormatAction::ToggleBold));
        assert_eq!(app.math_block_look(id).unwrap().font_size(), 18.0);
        assert!(format(&app, id).is_default());

        assert!(app.apply_math_format_action(&TextFormatAction::ClearFormatting));
        assert!(app.document.worksheet.math_format.is_default());
        assert!(app.perform_undo());
        assert_eq!(app.document.worksheet.math_format.bold, Some(true));
    }

    #[test]
    fn a_block_keeps_its_own_format_over_the_worksheet() {
        let mut app = app();
        let id = add_math(&mut app, 72.0);
        app.apply_math_text("x+1");
        assert_eq!(app.math_target(), MathTarget::Blocks(1));
        let red = Some("#c00000".to_string());
        assert!(app.apply_math_format_action(&TextFormatAction::SetColor(red.clone())));
        assert!(app.active_math_editing(), "formatting keeps the cursor");
        assert_eq!(format(&app, id).color, red);
        assert!(app.document.worksheet.math_format.is_default());

        leave(&mut app);
        app.apply_math_format_action(&TextFormatAction::ToggleBold);
        app.model.set_selection(Some(id));
        assert!(app.math_format(app.math_target()).unwrap().bold);
        app.apply_math_format_action(&TextFormatAction::ToggleBold);
        assert_eq!(format(&app, id).bold, Some(false));
        assert_eq!(app.math_format(app.math_target()).unwrap().color, red);
    }

    #[test]
    fn selected_blocks_toggle_together() {
        let mut app = app();
        let first = add_math(&mut app, 72.0);
        app.apply_math_text("a");
        let second = add_math(&mut app, 120.0);
        app.apply_math_text("b");
        leave(&mut app);
        app.model.set_selection(Some(first));
        app.apply_math_format_action(&TextFormatAction::ToggleItalic);
        app.model.set_selection_many([first, second]);
        assert_eq!(app.math_target(), MathTarget::Blocks(2));
        app.apply_math_format_action(&TextFormatAction::ToggleItalic);
        assert_eq!(format(&app, second).italic, Some(true));
        app.apply_math_format_action(&TextFormatAction::ToggleItalic);
        assert!(format(&app, first).is_default() && format(&app, second).is_default());
    }

    #[test]
    fn text_blocks_have_no_math_format() {
        let mut app = app();
        let pos = Position { x: 72.0, y: 72.0 };
        app.create_region(RegionTool::RichText, 0, pos).unwrap();
        assert_eq!(app.math_target(), MathTarget::Nothing);
        assert!(app.math_format(MathTarget::Nothing).is_none());
        assert!(!app.apply_math_format_action(&TextFormatAction::ToggleBold));
    }

    #[test]
    fn bigger_math_makes_a_bigger_block() {
        let mut app = app();
        let id = add_math(&mut app, 72.0);
        app.apply_math_text("a/b");
        leave(&mut app);
        let size = |app: &MathcrabApp| {
            let region = app.sheet().regions.iter().find(|r| r.id == id).unwrap();
            region.bounds
        };
        app.refresh_sheet();
        let small = size(&app);
        app.apply_math_format_action(&TextFormatAction::SetFontSize(Some(24.0)));
        app.refresh_sheet();
        let big = size(&app);
        let inner = |side: f32| side - 2.0 * REGION_PADDING;
        assert!((inner(big.height) / inner(small.height) - 2.0).abs() < 0.01);
    }
}
