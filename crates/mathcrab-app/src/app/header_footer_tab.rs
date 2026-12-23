//! The Ribbon tab shown while a header or footer is edited.

use mathcrab_document::{HeaderFooterField, MAX_PAGE_NUMBER, MAX_TOTAL_PAGES_OFFSET};

use super::chrome::{TOOL_HEIGHT, Tool, segmented, tool_check};
use super::menus::NumberField;
use super::ribbon::{
    RibbonOutput, TextColor, alignment_tools, character_tools, column, font_fields, group,
    text_color_menu, two_rows,
};
use super::*;
use crate::header_footer_editor::HeaderFooterItemEditor;
use crate::number_entry::NumberRule;
use crate::page_presentation::HeaderFooterEntryKind;

/// What the tab shows.
pub(super) struct HeaderFooterView {
    band: HeaderFooterBand,
    first_page: bool,
    different_first_page: bool,
    starting_page: u32,
    total_pages_offset: i32,
    /// Format of the text that would be changed, if any.
    text: Option<CurrentTextFormat>,
    can_align: bool,
}

/// Command of the tab, run after the Ribbon is laid out.
pub(super) enum HeaderFooterAction {
    Field(HeaderFooterField),
    PageXOfY,
    Text,
    Math,
    Image,
    Format(TextFormatAction),
    Slot(HeaderFooterBand, bool),
    DifferentFirstPage(bool),
    StartingPage(u32),
    TotalPagesOffset(i32),
    Close,
}

/// Fill the Ribbon with everything a header or footer can hold.
pub(super) fn header_footer_tab(
    ui: &mut egui::Ui,
    view: &HeaderFooterView,
    actions: &mut Vec<HeaderFooterAction>,
) {
    let button = |ui: &mut egui::Ui, tool: Tool<'_>, hint: &str| {
        ui.add(tool)
            .on_hover_text(hint)
            .on_disabled_hover_text(hint)
            .clicked()
    };
    // First, so that it is in sight in the narrowest window.
    group(ui, "Finish", |ui| {
        let tool = Tool::new(Icon::Close, "Close header and footer")
            .caption("Close")
            .large();
        if button(ui, tool, "Return to the worksheet (Esc)") {
            actions.push(HeaderFooterAction::Close);
        }
    });
    group(ui, "Edit", |ui| {
        for (icon, name, band, hint) in [
            (
                Icon::Header,
                "Header",
                HeaderFooterBand::Header,
                "Edit the space above the page content",
            ),
            (
                Icon::Footer,
                "Footer",
                HeaderFooterBand::Footer,
                "Edit the space below the page content",
            ),
        ] {
            let selected = view.band == band;
            let tool = Tool::new(icon, name).large().selected(selected);
            if button(ui, tool, hint) && !selected {
                actions.push(HeaderFooterAction::Slot(band, view.first_page));
            }
        }
        two_rows(ui, |ui, index| {
            let mut different = view.different_first_page;
            if index == 0 {
                if tool_check(ui, true, &mut different, "Different first page")
                    .on_hover_text("Give page 1 its own header and footer")
                    .changed()
                {
                    actions.push(HeaderFooterAction::DifferentFirstPage(different));
                }
                return;
            }
            ui.add_space(6.0);
            segmented(ui, |ui| {
                for (name, first, hint) in [
                    ("First page", true, "Edit what page 1 shows"),
                    ("Other pages", false, "Edit what all other pages show"),
                ] {
                    let tool = Tool::text(name)
                        .selected(different && view.first_page == first)
                        .enabled(different);
                    if button(ui, tool, hint) && view.first_page != first {
                        actions.push(HeaderFooterAction::Slot(view.band, first));
                    }
                }
            });
        });
    });
    group(ui, "Insert", |ui| {
        for (icon, name, hint, action) in [
            (
                Icon::TextBox,
                "Text",
                "Type text at the insertion mark (Ctrl+T)",
                HeaderFooterAction::Text,
            ),
            (
                Icon::MathRegion,
                "Math",
                "Type math at the insertion mark (Ctrl+M)",
                HeaderFooterAction::Math,
            ),
            (
                Icon::Image,
                "Image",
                "Insert an image at the insertion mark",
                HeaderFooterAction::Image,
            ),
        ] {
            let tool = Tool::new(icon, format!("Insert {}", name.to_lowercase()))
                .caption(name)
                .large();
            if button(ui, tool, hint) {
                actions.push(action);
            }
        }
        let field = HeaderFooterAction::Field;
        for tools in [
            [
                (
                    "Page number",
                    "Insert the number of the page",
                    field(HeaderFooterField::PageNumber),
                ),
                (
                    "Page count",
                    "Insert how many pages there are",
                    field(HeaderFooterField::TotalPages),
                ),
                (
                    "Page X of Y",
                    "Insert the page number and the page count",
                    HeaderFooterAction::PageXOfY,
                ),
            ],
            [
                (
                    "File name",
                    "Insert the name of the worksheet file",
                    field(HeaderFooterField::FileName),
                ),
                (
                    "File path",
                    "Insert the folder and name of the worksheet file",
                    field(HeaderFooterField::FilePath),
                ),
                (
                    "Date saved",
                    "Insert the date the file was last saved",
                    field(HeaderFooterField::SavedDate),
                ),
            ],
        ] {
            column(ui, |ui| {
                for (name, hint, action) in tools {
                    if button(ui, Tool::text(name), hint) {
                        actions.push(action);
                    }
                }
            });
        }
    });
    // The text tools are those of the Text tab, sent to the header instead.
    let mut text = RibbonOutput::default();
    let fmt = view.text.as_ref();
    group(ui, "Format", |ui| {
        two_rows(ui, |ui, index| {
            if index == 0 {
                ui.add_space(4.0);
                ui.add_enabled_ui(fmt.is_some(), |ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    font_fields(ui, fmt, DEFAULT_TEXT_FAMILY, &mut |action| {
                        text.text_actions.push(action)
                    });
                });
            } else {
                character_tools(ui, fmt, true, &mut text);
                alignment_tools(ui, fmt, view.can_align, false, &mut text);
            }
        });
        text_color_menu(ui, fmt, TextColor::Letters, &mut text);
    });
    let formats = text.text_actions.into_iter();
    actions.extend(formats.map(HeaderFooterAction::Format));
    group(ui, "Page numbers", |ui| {
        column(ui, |ui| {
            ui.add_space(TOOL_HEIGHT / 2.0);
            let first = NumberField {
                name: "Start at",
                hint: "Number of the first page",
                value: f64::from(view.starting_page),
                default: Some(1.0),
                rule: NumberRule::whole(0.0, f64::from(MAX_PAGE_NUMBER)),
                label_width: 92.0,
            };
            if let Some(number) = first.show(ui) {
                actions.push(HeaderFooterAction::StartingPage(number as u32));
            }
            let limit = f64::from(MAX_TOTAL_PAGES_OFFSET);
            let extra = NumberField {
                name: "Add to count",
                hint: "Added to the page count, for pages kept in another file",
                value: f64::from(view.total_pages_offset),
                default: Some(0.0),
                rule: NumberRule::whole(-limit, limit),
                label_width: 92.0,
            };
            if let Some(number) = extra.show(ui) {
                actions.push(HeaderFooterAction::TotalPagesOffset(number as i32));
            }
        });
    });
}

impl MathcrabApp {
    /// What the tab shows, while a header or footer is edited.
    pub(super) fn header_footer_view(&self) -> Option<HeaderFooterView> {
        let mode = self.header_footer_editor.as_ref()?;
        let set = &self.document.worksheet.header_footer;
        let text_target = match &mode.edit {
            Some(edit) => !edit.editor.editing_math(),
            None => self
                .selected_entry()
                .is_some_and(|(entry, _)| entry.kind == HeaderFooterEntryKind::Text),
        };
        let format = || RichTextEditor::new(RichTextDocument::default()).current_format();
        Some(HeaderFooterView {
            band: mode.band,
            first_page: mode.first_page,
            different_first_page: set.different_first_page,
            starting_page: set.starting_page_number,
            total_pages_offset: set.total_pages_offset,
            text: text_target.then(|| self.header_footer_text_format().unwrap_or_else(format)),
            can_align: text_target || mode.selected.is_some(),
        })
    }

    pub(super) fn run_header_footer_action(&mut self, action: HeaderFooterAction) {
        match action {
            HeaderFooterAction::Field(field) => {
                self.insert_header_footer_field(field);
            }
            HeaderFooterAction::PageXOfY => {
                self.insert_header_footer_page_x_of_y();
            }
            HeaderFooterAction::Text => {
                self.begin_header_footer_item(HeaderFooterItemEditor::new_text());
            }
            HeaderFooterAction::Math => {
                self.ensure_header_footer_math();
            }
            HeaderFooterAction::Image => self.insert_header_footer_image_with_dialog(),
            HeaderFooterAction::Format(action) => {
                self.format_header_footer(&action);
            }
            HeaderFooterAction::Slot(band, first_page) => {
                self.begin_header_footer_edit_for_slot(band, first_page);
            }
            HeaderFooterAction::DifferentFirstPage(different) => {
                self.set_different_first_page(different);
            }
            HeaderFooterAction::StartingPage(number) => {
                self.set_page_numbering(|set| set.starting_page_number = number);
            }
            HeaderFooterAction::TotalPagesOffset(offset) => {
                self.set_page_numbering(|set| set.total_pages_offset = offset);
            }
            HeaderFooterAction::Close => {
                if self.leave_header_footer_item() {
                    self.close_header_footer_edit();
                }
            }
        }
    }

    fn set_page_numbering(&mut self, change: impl FnOnce(&mut mathcrab_document::HeaderFooterSet)) {
        self.flush_editor_journal();
        let before = self.capture_snapshot();
        change(&mut self.document.worksheet.header_footer);
        self.finish_structural("page numbering", before);
    }
}
