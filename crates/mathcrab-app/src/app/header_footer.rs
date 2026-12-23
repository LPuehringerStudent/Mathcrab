//! Editing headers and footers in place on the page: entering and leaving the
//! mode, pointer and keyboard input, painting and the contextual toolbar.
//!
//! Every change goes straight into the worksheet as one undo step, so all pages
//! sharing the header or footer follow while it is edited.

use mathcrab_document::{
    HeaderFooterField, HeaderFooterItem, HeaderFooterRichText, HeaderFooterRun,
    HeaderFooterRunContent, MAX_HEADER_FOOTER_ITEMS, MAX_HEADER_FOOTER_TEXT_BYTES, MAX_PAGE_NUMBER,
    MAX_TOTAL_PAGES_OFFSET, Position,
};

use super::*;
use crate::header_footer_editor::{
    HEADER_FOOTER_GRID_ORIGIN, HEADER_FOOTER_GRID_PT, HeaderFooterFieldMeasurer,
    HeaderFooterItemEdit, HeaderFooterItemEditor, MIN_HEADER_FOOTER_IMAGE_PT, box_of_entry,
    default_insertion_point, expand_fields, freeze_entries, keep_in_band, slot_items,
    slot_items_mut, snap_to_band_grid,
};
use crate::page_presentation::{
    HEADER_FOOTER_FONT_SIZE_PT, HeaderFooterCellContent, HeaderFooterContext, HeaderFooterEntry,
    HeaderFooterEntryKind, HeaderFooterMathMeasurer, HeaderFooterMathStyles,
    PlacedHeaderFooterParagraph, ResolvedHeaderFooterParagraph, header_footer_entries,
    layout_header_footer_band, layout_placed_text, resolve_header_footer_items,
    resolved_math_styles, text_cell_rect,
};
use crate::rich_text_editor::effective_font_size;
use crate::view_model::{RegionChromeCandidate, RegionChromeState, region_chrome_target};

/// Largest initial width of an inserted image in points.
const INSERTED_IMAGE_WIDTH_PT: f32 = 144.0;

/// Narrowest wrapping width a text box can be resized to, in points.
const MIN_TEXT_BOX_PT: f32 = 20.0;

/// Nudge distance with `Alt` held, in points.
const FINE_NUDGE_PT: f32 = 1.0;

/// What a held pointer does in the band being edited.
#[derive(Debug, Clone, Copy, PartialEq)]
enum GestureKind {
    Move,
    Resize,
    Select(RichTextPosition),
}

/// Pointer gesture in the band being edited.
#[derive(Debug, Clone)]
pub(super) struct HeaderFooterGesture {
    kind: GestureKind,
    before: DocumentSnapshot,
    /// Slot item being moved or resized.
    item: usize,
    press: Point,
    /// Band-local box of the item when the gesture started.
    start: DocRect,
    moved: bool,
}

/// Laid-out header or footer of one page.
struct BandLayout {
    /// Band rectangle in stacked worksheet points.
    band: DocRect,
    paragraphs: Vec<ResolvedHeaderFooterParagraph>,
    placed: Vec<PlacedHeaderFooterParagraph>,
    entries: Vec<HeaderFooterEntry>,
}

/// Laid-out item that is open for typing.
struct EditLayout {
    /// Top-left corner the text is drawn at.
    origin: Point,
    layout: RichTextLayout,
    rect: DocRect,
}

impl MathcrabApp {
    // ----- State -------------------------------------------------------

    /// Whether a header or footer is being edited on the page.
    pub fn header_footer_editor_open(&self) -> bool {
        self.header_footer_editor.is_some()
    }

    /// State of the header or footer being edited.
    pub fn header_footer_editor(&self) -> Option<&HeaderFooterEditor> {
        self.header_footer_editor.as_ref()
    }

    /// Drawn rectangles of the active band's items in worksheet points,
    /// together with the slot item each one belongs to.
    pub fn header_footer_item_rects(&self) -> Vec<(usize, DocRect)> {
        self.active_band_layout()
            .map(|layout| {
                layout
                    .entries
                    .iter()
                    .filter_map(|entry| Some((*entry.items.first()?, entry.rect)))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Rectangle of the band being edited in stacked worksheet points.
    pub fn header_footer_band_rect(&self) -> Option<DocRect> {
        Some(self.active_band_layout()?.band)
    }

    pub(super) fn header_footer_item_open(&self) -> bool {
        self.header_footer_editor
            .as_ref()
            .is_some_and(|mode| mode.edit.is_some())
    }

    pub(super) fn editing_header_footer_math(&self) -> bool {
        self.header_footer_editor
            .as_ref()
            .and_then(|mode| mode.edit.as_ref())
            .is_some_and(|edit| edit.editor.editing_math())
    }

    /// Field values for a page. The file date is read from disk, so callers
    /// painting several pages reuse one context and change its page.
    pub(super) fn header_footer_context(&self, page: usize) -> HeaderFooterContext {
        HeaderFooterContext::new(
            &self.document.worksheet.header_footer,
            page,
            self.sheet.pages.len().max(1),
            page_presentation::file_name_display(
                self.document.path.as_deref(),
                &self.document.worksheet.title,
            ),
            page_presentation::file_path_display(self.document.path.as_deref()),
            page_presentation::saved_date_for_path(self.document.path.as_deref()),
        )
    }

    /// Whether a page's band shows the first-page variant.
    fn shows_first_page_slot(&self, page: usize, band: HeaderFooterBand) -> bool {
        match &self.header_footer_editor {
            Some(mode) if mode.page == page && mode.band == band => mode.first_page,
            _ => page == 0 && self.document.worksheet.header_footer.different_first_page,
        }
    }

    fn band_layout(
        &self,
        page: usize,
        band: HeaderFooterBand,
        context: &HeaderFooterContext,
    ) -> Option<BandLayout> {
        let margins = self.effective_margins();
        let geometry = page_presentation::page_visual_geometry(
            self.sheet.pages.get(page)?,
            margins,
            self.document.worksheet.page_presentation.view_mode,
        );
        let rect = if band.is_header() {
            geometry.header_band
        } else {
            geometry.footer_band
        };
        let context = HeaderFooterContext {
            page_index: page,
            ..context.clone()
        };
        let paragraphs = resolve_header_footer_items(
            slot_items(
                &self.document.worksheet.header_footer,
                band,
                self.shows_first_page_slot(page, band),
            ),
            &context,
        );
        let placed = layout_header_footer_band(
            &paragraphs,
            &rect,
            band.is_header(),
            margins.left,
            margins.right,
            &crate::system_fonts::CatalogTextMeasurer,
        );
        let entries = header_footer_entries(&paragraphs, &placed);
        Some(BandLayout {
            band: rect,
            paragraphs,
            placed,
            entries,
        })
    }

    fn active_band_layout(&self) -> Option<BandLayout> {
        let mode = self.header_footer_editor.as_ref()?;
        self.band_layout(mode.page, mode.band, &self.header_footer_context(mode.page))
    }

    fn entry_of_item(layout: &BandLayout, item: Option<usize>) -> Option<&HeaderFooterEntry> {
        let item = item?;
        layout
            .entries
            .iter()
            .find(|entry| entry.items.contains(&item))
    }

    fn selected_entry(&self) -> Option<(HeaderFooterEntry, DocRect)> {
        let selected = self.header_footer_editor.as_ref()?.selected;
        let layout = self.active_band_layout()?;
        let entry = Self::entry_of_item(&layout, selected)?.clone();
        Some((entry, layout.band))
    }

    // ----- Entering and leaving ----------------------------------------

    /// Start editing the regular header or footer on the page.
    pub fn begin_header_footer_edit(&mut self, band: HeaderFooterBand) -> bool {
        self.begin_header_footer_edit_for_slot(band, false)
    }

    /// Start editing a header or footer, scrolling to a page that shows it.
    ///
    /// Opening a first-page variant does not turn on "different first page";
    /// adding content to it does.
    pub fn begin_header_footer_edit_for_slot(
        &mut self,
        band: HeaderFooterBand,
        first_page: bool,
    ) -> bool {
        let page = self.page_showing_slot(first_page);
        if !self.enter_header_footer(band, first_page, page, None) {
            return false;
        }
        self.scroll_band_into_view();
        true
    }

    fn page_showing_slot(&self, first_page: bool) -> usize {
        let last = self.document.worksheet.pages.len().saturating_sub(1);
        if first_page {
            0
        } else if self.document.worksheet.header_footer.different_first_page {
            self.current_page.max(1).min(last)
        } else {
            self.current_page.min(last)
        }
    }

    /// Start editing the band of `page`, with the insertion point at `at`.
    pub(super) fn enter_header_footer(
        &mut self,
        band: HeaderFooterBand,
        first_page: bool,
        page: usize,
        at: Option<Point>,
    ) -> bool {
        if !self.leave_header_footer_item() {
            return false;
        }
        self.finish_editing();
        self.flush_editor_journal();
        self.commit_header_footer_settings();
        self.model.clear_selection();
        self.insertion = None;
        self.placement = None;
        self.current_page = page;
        self.header_footer_gesture = None;
        self.header_footer_editor = Some(HeaderFooterEditor::new(band, first_page, page));
        self.art.header_footer_images.forget_files();
        self.sync_sheet_if_needed();
        if let Some(point) = at {
            self.click_header_footer(point, 1, None);
        } else if let Some(layout) = self.active_band_layout() {
            let start = default_insertion_point();
            let start_doc = Point {
                x: layout.band.x + start.x,
                y: layout.band.y + start.y,
            };
            if let Some(blocking) = layout
                .entries
                .iter()
                .filter(|entry| {
                    start_doc.x >= entry.rect.x - 2.0
                        && start_doc.x <= entry.rect.right() + 2.0
                        && start_doc.y >= entry.rect.y - 2.0
                        && start_doc.y <= entry.rect.bottom() + 2.0
                })
                .max_by(|a, b| a.rect.right().total_cmp(&b.rect.right()))
            {
                let next = Self::position_after(blocking, &layout.band);
                if let Some(mode) = &mut self.header_footer_editor {
                    mode.crosshair = Some(next);
                }
            }
        }
        true
    }

    /// Return to the worksheet body, finishing the item being edited.
    ///
    /// Incomplete math goes back to its last complete state with a notice.
    pub fn close_header_footer_edit(&mut self) -> bool {
        if self.header_footer_editor.is_none() {
            return false;
        }
        self.finish_header_footer_item(true);
        self.commit_header_footer_settings();
        self.header_footer_gesture = None;
        self.header_footer_editor = None;
        self.history.break_coalescing();
        true
    }

    fn scroll_band_into_view(&mut self) {
        let Some(band) = self.header_footer_band_rect() else {
            return;
        };
        let zoom = self.model.view.zoom();
        let pan = self.model.view.pan();
        let height = self.last_canvas_size.y;
        if pan.y + band.y * zoom >= 0.0 && pan.y + band.bottom() * zoom <= height {
            return;
        }
        let to_top = DEFAULT_PAN.y - band.y * zoom;
        let to_bottom = height - DEFAULT_PAN.y - band.bottom() * zoom;
        let header = self
            .header_footer_editor
            .as_ref()
            .is_some_and(|mode| mode.band.is_header());
        // A footer rests at the bottom so the text above it stays in view,
        // unless the canvas is too low to show the whole band.
        let y = if header {
            to_top
        } else {
            to_bottom.min(to_top)
        };
        self.model.view.set_pan(Point { x: pan.x, y });
    }

    // ----- Changes -----------------------------------------------------

    /// Run `change` on the slot being edited as one undo step.
    fn change_header_footer_slot(
        &mut self,
        label: &str,
        change: impl FnOnce(&mut Vec<HeaderFooterItem>) -> Option<usize>,
    ) -> bool {
        self.flush_editor_journal();
        let before = self.capture_snapshot();
        let Some(mode) = &mut self.header_footer_editor else {
            return false;
        };
        let set = &mut self.document.worksheet.header_footer;
        mode.selected = change(slot_items_mut(set, mode.band, mode.first_page));
        mode.notice = None;
        if mode.first_page
            && !set.different_first_page
            && !slot_items(set, mode.band, true).is_empty()
        {
            set.different_first_page = true;
        }
        self.finish_structural(label, before)
    }

    /// Change the item being typed in, as one undo step.
    fn edit_header_footer_item(
        &mut self,
        label: &str,
        edit: impl FnOnce(&mut HeaderFooterItemEditor) -> bool,
    ) -> bool {
        self.flush_editor_journal();
        let before = self.capture_snapshot();
        let Some(item) = self
            .header_footer_editor
            .as_mut()
            .and_then(|mode| mode.edit.as_mut())
        else {
            return false;
        };
        if !edit(&mut item.editor) {
            return false;
        }
        self.sync_header_footer_edit();
        self.finish_structural(label, before);
        true
    }

    fn sync_header_footer_edit(&mut self) {
        // An item leaving a row with an image takes its place with it, and the
        // others must not close the gap.
        let leaves_row = self.header_footer_editor.as_ref().is_some_and(|mode| {
            mode.edit.as_ref().is_some_and(|edit| {
                edit.position.is_some()
                    && edit
                        .items
                        .first()
                        .and_then(|index| {
                            mode.items(&self.document.worksheet.header_footer)
                                .get(*index)
                        })
                        .is_some_and(|item| item.position.is_none())
            })
        });
        if leaves_row
            && let Some(layout) = self.active_band_layout()
            && let Some(mode) = &mut self.header_footer_editor
            && let Some(edit) = &mut mode.edit
        {
            let indices = freeze_entries(
                slot_items_mut(
                    &mut self.document.worksheet.header_footer,
                    mode.band,
                    mode.first_page,
                ),
                &layout.entries,
                &layout.band,
            );
            let entry = layout
                .entries
                .iter()
                .position(|entry| entry.items == edit.items);
            if let Some(entry) = entry {
                edit.items = vec![indices[entry]];
            }
        }
        if let Some(mode) = &mut self.header_footer_editor {
            mode.sync_edit(&mut self.document.worksheet.header_footer);
            if mode
                .edit
                .as_ref()
                .is_none_or(|edit| edit.editor.math_error().is_none())
            {
                mode.notice = None;
            }
        }
    }

    /// Finish the item being typed in. Without `force`, incomplete math keeps
    /// the item open and explains why; returns whether the item was left.
    pub(super) fn finish_header_footer_item(&mut self, force: bool) -> bool {
        if self.remove_blank_header_footer_item() {
            return true;
        }
        let Some(edit) = self
            .header_footer_editor
            .as_mut()
            .and_then(|mode| mode.edit.as_mut())
        else {
            return true;
        };
        let discards = edit
            .editor
            .math_error()
            .filter(|_| !edit.editor.is_empty_new_math());
        if let Err(error) = edit.editor.finish_math(force) {
            if let Some(mode) = &mut self.header_footer_editor {
                mode.notice = Some(format!(
                    "{error}. Finish it, or press Esc again to discard the change."
                ));
            }
            return false;
        }
        if let Some(error) = discards {
            self.status_notice = Some(format!(
                "{error}, so the last change to the header or footer math was discarded."
            ));
        }
        let before = self.capture_snapshot();
        self.sync_header_footer_edit();
        self.finish_structural("edit header/footer", before);
        if let Some(mode) = &mut self.header_footer_editor {
            let edit = mode.edit.take();
            mode.notice = None;
            mode.crosshair = match (mode.selected, edit) {
                (Some(_), _) => None,
                (None, Some(edit)) => edit.position.or(mode.crosshair),
                (None, None) => mode.crosshair,
            };
        }
        self.history.break_coalescing();
        true
    }

    /// Remove the item being typed in if it is empty and put the crosshair in
    /// its place.
    fn remove_blank_header_footer_item(&mut self) -> bool {
        let Some(mode) = &mut self.header_footer_editor else {
            return false;
        };
        let Some(edit) = mode.edit.take_if(|edit| edit.editor.is_blank()) else {
            return false;
        };
        mode.crosshair = edit.position.or(mode.crosshair);
        self.change_header_footer_slot("remove empty header/footer item", |items| {
            crate::header_footer_editor::remove_items(items, &edit.items);
            None
        });
        self.history.break_coalescing();
        true
    }

    /// Finish the current item so another action can start; `false` while its
    /// math is incomplete.
    fn leave_header_footer_item(&mut self) -> bool {
        self.finish_header_footer_item(false)
    }

    /// Rebuild the item being typed in after undo or redo changed the slot.
    pub(super) fn reload_header_footer_edit(&mut self) {
        let Some(mode) = &mut self.header_footer_editor else {
            return;
        };
        let set = &self.document.worksheet.header_footer;
        mode.page = mode
            .page
            .min(self.document.worksheet.pages.len().saturating_sub(1));
        mode.notice = None;
        let items = slot_items(set, mode.band, mode.first_page);
        if mode.selected.is_some_and(|index| index >= items.len()) {
            mode.selected = None;
        }
        let Some(edit) = mode.edit.take() else {
            if mode.selected.is_none() && mode.crosshair.is_none() {
                mode.crosshair = Some(default_insertion_point());
            }
            return;
        };
        let sources: Vec<&HeaderFooterItem> = edit
            .items
            .iter()
            .filter_map(|index| items.get(*index))
            .collect();
        let same_kind = matches!(
            sources.first().map(|item| &item.content),
            Some(HeaderFooterContent::Math(_))
        ) == edit.editor.is_math_item();
        if !sources.is_empty()
            && same_kind
            && let Some(editor) = HeaderFooterItemEditor::from_items(&sources)
        {
            mode.selected = edit.items.first().copied();
            mode.edit = Some(HeaderFooterItemEdit {
                position: sources[0].position,
                size: sources[0].size,
                items: edit.items,
                editor,
            });
        } else {
            mode.selected = None;
            mode.crosshair = edit
                .position
                .or(mode.crosshair)
                .or(Some(default_insertion_point()));
        }
    }

    /// Where new content goes: the crosshair, or right of the selected item.
    fn header_footer_insert_position(&self) -> Position {
        if let Some(at) = self
            .header_footer_editor
            .as_ref()
            .and_then(|mode| mode.crosshair)
        {
            return at;
        }
        let Some((entry, band)) = self.selected_entry() else {
            return default_insertion_point();
        };
        Self::position_after(&entry, &band)
    }

    /// First grid column to the right of an entry, on the same line.
    fn position_after(entry: &HeaderFooterEntry, band: &DocRect) -> Position {
        let right = entry.rect.right() - band.x;
        let columns = ((right - HEADER_FOOTER_GRID_ORIGIN.x) / HEADER_FOOTER_GRID_PT + 0.3).ceil();
        let x = HEADER_FOOTER_GRID_ORIGIN.x + columns * HEADER_FOOTER_GRID_PT;
        Position {
            x: x.min(band.width - HEADER_FOOTER_GRID_PT),
            y: entry.rect.y - band.y,
        }
    }

    fn header_footer_has_room(&mut self) -> bool {
        let Some(mode) = &mut self.header_footer_editor else {
            return false;
        };
        if mode.items(&self.document.worksheet.header_footer).len() < MAX_HEADER_FOOTER_ITEMS {
            return true;
        }
        mode.notice = Some("This header or footer cannot hold more items".to_string());
        false
    }

    /// Add a finished item at the insertion point and select it.
    fn insert_header_footer_item(&mut self, content: HeaderFooterContent) -> bool {
        if !self.leave_header_footer_item() || !self.header_footer_has_room() {
            return false;
        }
        let at = self.header_footer_insert_position();
        let item = HeaderFooterItem::from(content).at(at.x, at.y);
        self.change_header_footer_slot("insert header/footer item", |items| {
            items.push(item);
            Some(items.len() - 1)
        });
        // The next insertion goes behind this one rather than on top of it.
        let next = self
            .selected_entry()
            .map(|(entry, band)| Self::position_after(&entry, &band));
        if let Some(mode) = &mut self.header_footer_editor {
            mode.crosshair = next;
        }
        true
    }

    /// Insert a dynamic field: at the caret while typing in a text item, else
    /// as its own item at the insertion point.
    pub fn insert_header_footer_field(&mut self, field: HeaderFooterField) -> bool {
        if self.typing_header_footer_text() {
            return self
                .edit_header_footer_item("insert field", |editor| editor.insert_field(field));
        }
        self.insert_header_footer_item(HeaderFooterContent::Field(field))
    }

    /// Insert `Page X of Y` at the caret or the insertion point.
    pub fn insert_header_footer_page_x_of_y(&mut self) -> bool {
        if self.typing_header_footer_text() {
            return self.edit_header_footer_item("insert page number", |editor| {
                editor.insert_text("Page ")
                    && editor.insert_field(HeaderFooterField::PageNumber)
                    && editor.insert_text(" of ")
                    && editor.insert_field(HeaderFooterField::TotalPages)
            });
        }
        let run = |content| HeaderFooterRun {
            content,
            style: TextRunStyle::default(),
        };
        self.insert_header_footer_item(HeaderFooterContent::RichText(HeaderFooterRichText {
            alignment: TextAlignment::Left,
            runs: vec![
                run(HeaderFooterRunContent::Text("Page ".to_string())),
                run(HeaderFooterRunContent::Field(HeaderFooterField::PageNumber)),
                run(HeaderFooterRunContent::Text(" of ".to_string())),
                run(HeaderFooterRunContent::Field(HeaderFooterField::TotalPages)),
            ],
        }))
    }

    /// Insert plain text at the caret or as an item at the insertion point.
    pub fn insert_header_footer_text(&mut self, text: impl Into<String>) -> bool {
        let text = text.into();
        if self.typing_header_footer_text() {
            return self.edit_header_footer_item("type", |editor| editor.insert_text(&text));
        }
        self.insert_header_footer_item(HeaderFooterContent::Text(text))
    }

    /// Insert math parsed from linear source as an item at the insertion point.
    /// Source that does not parse is refused.
    pub fn insert_header_footer_math(&mut self, source: &str) -> bool {
        let Ok(statement) = mathcrab_parser::parse_statement(source) else {
            return false;
        };
        self.insert_header_footer_item(HeaderFooterContent::Math(statement))
    }

    /// Insert an image as an item at the insertion point.
    pub fn insert_header_footer_image(&mut self, image: ImageContent) -> bool {
        self.insert_header_footer_item(HeaderFooterContent::Image(image))
    }

    fn insert_header_footer_image_with_dialog(&mut self) {
        let Some(path) = rfd::FileDialog::new()
            .add_filter("Image", &["png", "jpg", "jpeg"])
            .pick_file()
        else {
            return;
        };
        match document_regions::image_content_from_path(&path, INSERTED_IMAGE_WIDTH_PT) {
            Ok(image) => {
                self.insert_header_footer_image(image);
            }
            Err(error) => self.status_error = Some(error),
        }
    }

    fn typing_header_footer_text(&self) -> bool {
        self.header_footer_editor
            .as_ref()
            .and_then(|mode| mode.edit.as_ref())
            .is_some_and(|edit| !edit.editor.editing_math())
    }

    /// Open an empty item at the insertion point for typing.
    fn begin_header_footer_item(&mut self, editor: HeaderFooterItemEditor) -> bool {
        if !self.leave_header_footer_item() || !self.header_footer_has_room() {
            return false;
        }
        let position = self.header_footer_insert_position();
        let Some(mode) = &mut self.header_footer_editor else {
            return false;
        };
        mode.selected = None;
        mode.crosshair = Some(position);
        mode.edit = Some(HeaderFooterItemEdit {
            items: Vec::new(),
            position: Some(position),
            size: None,
            editor,
        });
        self.history.break_coalescing();
        true
    }

    /// Open the entry holding slot item `item` for typing.
    fn open_header_footer_item(&mut self, item: usize) -> bool {
        if !self.leave_header_footer_item() {
            return false;
        }
        let Some(layout) = self.active_band_layout() else {
            return false;
        };
        let Some(entry) = Self::entry_of_item(&layout, Some(item)) else {
            return false;
        };
        let Some(mode) = &mut self.header_footer_editor else {
            return false;
        };
        let items = mode.items(&self.document.worksheet.header_footer);
        let sources: Vec<&HeaderFooterItem> = entry
            .items
            .iter()
            .filter_map(|index| items.get(*index))
            .collect();
        let Some(editor) = HeaderFooterItemEditor::from_items(&sources) else {
            return false;
        };
        let (position, size) = if entry.in_image_row {
            let (position, size) = box_of_entry(entry, &layout.band);
            (Some(position), size)
        } else {
            (
                sources.first().and_then(|item| item.position),
                sources.first().and_then(|item| item.size),
            )
        };
        mode.selected = entry.items.first().copied();
        // An item without a position leaves the crosshair here when it is emptied.
        mode.crosshair = Some(Position {
            x: entry.rect.x - layout.band.x,
            y: entry.rect.y - layout.band.y,
        });
        mode.edit = Some(HeaderFooterItemEdit {
            items: entry.items.clone(),
            position,
            size,
            editor,
        });
        self.history.break_coalescing();
        true
    }

    /// Start or continue a math expression for a math command.
    pub(super) fn ensure_header_footer_math(&mut self) -> bool {
        if self.editing_header_footer_math() {
            return true;
        }
        if self.typing_header_footer_text() {
            return self
                .edit_header_footer_item("insert math", HeaderFooterItemEditor::insert_math);
        }
        self.begin_header_footer_item(HeaderFooterItemEditor::new_math())
    }

    pub(super) fn apply_header_footer_math_action(
        &mut self,
        action: MathEditAction,
    ) -> MathEditOutcome {
        if !self.editing_header_footer_math() {
            return MathEditOutcome::NoOp;
        }
        let changed = self.edit_header_footer_item("edit header/footer math", |editor| {
            editor.rich_mut().apply_embedded_math_action(action)
        });
        if changed {
            MathEditOutcome::Changed
        } else {
            MathEditOutcome::NoOp
        }
    }

    pub(super) fn apply_header_footer_math_text(&mut self, text: &str) {
        if self.editing_header_footer_math() {
            self.edit_header_footer_item("edit header/footer math", |editor| {
                editor.rich_mut().apply_embedded_math_text(text)
            });
        }
    }

    /// Insert a ribbon symbol as text while typing in a text item.
    pub(super) fn type_header_footer_symbol(&mut self, symbol: &str) -> bool {
        self.typing_header_footer_text()
            && self.edit_header_footer_item("type", |editor| editor.insert_text(symbol))
    }

    /// Type into the open item, the selected item or a new one at the
    /// insertion point.
    fn type_header_footer_text(&mut self, text: &str) {
        if self.editing_header_footer_math() {
            self.apply_header_footer_math_text(text);
            return;
        }
        if text.len() > MAX_HEADER_FOOTER_TEXT_BYTES {
            self.status_error = Some("The text is too long for a header or footer".to_string());
            return;
        }
        if !self.header_footer_item_open() {
            if text.trim().is_empty() {
                return;
            }
            let Some(mode) = &self.header_footer_editor else {
                return;
            };
            let opened = match (mode.crosshair, mode.selected) {
                (None, Some(item)) => self.open_header_footer_item(item),
                _ => self.begin_header_footer_item(HeaderFooterItemEditor::new_text()),
            };
            if !opened {
                return;
            }
            if self.editing_header_footer_math() {
                self.apply_header_footer_math_text(text);
                return;
            }
        }
        self.edit_header_footer_item("type", |editor| editor.insert_text(text));
    }

    /// Delete the selected item.
    pub fn delete_header_footer_item(&mut self) -> bool {
        let Some((entry, band)) = self.selected_entry() else {
            return false;
        };
        let deleted = self.change_header_footer_slot("delete header/footer item", |items| {
            crate::header_footer_editor::remove_items(items, &entry.items);
            None
        });
        if let Some(mode) = &mut self.header_footer_editor {
            mode.crosshair = Some(Position {
                x: entry.rect.x - band.x,
                y: entry.rect.y - band.y,
            });
        }
        deleted
    }

    /// Give the selected entry a position, keeping every item of the slot
    /// where it is drawn. Returns its slot index and band-local box.
    fn place_selected_entry(&mut self) -> Option<(usize, DocRect)> {
        let layout = self.active_band_layout()?;
        let mode = self.header_footer_editor.as_mut()?;
        let selected = mode.selected?;
        let which = layout
            .entries
            .iter()
            .position(|entry| entry.items.contains(&selected))?;
        let entry = &layout.entries[which];
        let items = slot_items_mut(
            &mut self.document.worksheet.header_footer,
            mode.band,
            mode.first_page,
        );
        let index = if entry.flowing {
            freeze_entries(items, &layout.entries, &layout.band)[which]
        } else {
            selected
        };
        let (position, size) = box_of_entry(entry, &layout.band);
        if entry.kind != HeaderFooterEntryKind::Image
            && let Some(item) = items.get_mut(index)
        {
            item.position = Some(position);
            item.size = size;
        }
        mode.selected = Some(index);
        let width = size.map_or(entry.rect.width, |size| size.width);
        Some((
            index,
            DocRect::new(position.x, position.y, width, entry.rect.height),
        ))
    }

    fn set_item_position(&mut self, index: usize, position: Position) {
        let Some(mode) = &self.header_footer_editor else {
            return;
        };
        let items = slot_items_mut(
            &mut self.document.worksheet.header_footer,
            mode.band,
            mode.first_page,
        );
        if let Some(item) = items.get_mut(index) {
            item.position = Some(position);
        }
    }

    /// Move the selected item, or the crosshair when nothing is selected.
    fn nudge_header_footer(&mut self, dx: f32, dy: f32, fine: bool) {
        let Some(band) = self.header_footer_band_rect() else {
            return;
        };
        let Some(mode) = &mut self.header_footer_editor else {
            return;
        };
        let step = if fine {
            FINE_NUDGE_PT
        } else {
            HEADER_FOOTER_GRID_PT
        };
        if mode.selected.is_none() {
            let at = mode.crosshair.unwrap_or_else(default_insertion_point);
            mode.crosshair = Some(keep_in_band(
                Position {
                    x: at.x + dx * step,
                    y: at.y + dy * step,
                },
                (HEADER_FOOTER_GRID_PT, HEADER_FOOTER_GRID_PT),
                (band.width, band.height),
            ));
            return;
        }
        mode.crosshair = None;
        self.flush_editor_journal();
        let before = self.capture_snapshot();
        if let Some((index, start)) = self.place_selected_entry() {
            let position = keep_in_band(
                Position {
                    x: start.x + dx * step,
                    y: start.y + dy * step,
                },
                (start.width, start.height),
                (band.width, band.height),
            );
            self.set_item_position(index, position);
        }
        self.finish_structural("move header/footer item", before);
    }

    // ----- Formatting --------------------------------------------------

    /// Format at the caret, or of the selected item.
    pub(super) fn header_footer_text_format(&self) -> Option<CurrentTextFormat> {
        let mode = self.header_footer_editor.as_ref()?;
        if let Some(edit) = &mode.edit {
            return Some(edit.editor.rich().current_format());
        }
        let (entry, _) = self.selected_entry()?;
        let editor = self.entry_editor(&entry)?;
        let mut rich = editor.rich().clone();
        rich.select_all();
        Some(rich.current_format())
    }

    fn entry_editor(&self, entry: &HeaderFooterEntry) -> Option<HeaderFooterItemEditor> {
        let items = self
            .header_footer_editor
            .as_ref()?
            .items(&self.document.worksheet.header_footer);
        let sources: Vec<&HeaderFooterItem> = entry
            .items
            .iter()
            .filter_map(|index| items.get(*index))
            .collect();
        HeaderFooterItemEditor::from_items(&sources)
    }

    /// Apply a character or alignment format to the text selection while
    /// typing, or to the whole selected item.
    pub(super) fn format_header_footer(&mut self, action: &TextFormatAction) -> bool {
        if let TextFormatAction::SetAlignment(alignment) = action {
            return self.align_header_footer_item(*alignment);
        }
        if self.header_footer_item_open() {
            if self.editing_header_footer_math() {
                return false;
            }
            return self.edit_header_footer_item(action.label(), |editor| {
                let whole = {
                    let mut all = editor.rich().clone();
                    all.select_all();
                    all.selection() == editor.rich().selection()
                };
                if whole {
                    format_math_runs(editor, action);
                }
                editor.rich_mut().apply_action(action)
            });
        }
        let Some((entry, _)) = self.selected_entry() else {
            return false;
        };
        if entry.kind == HeaderFooterEntryKind::Image {
            return false;
        }
        let Some(mut editor) = self.entry_editor(&entry) else {
            return false;
        };
        if editor.is_math_item() {
            return false;
        }
        editor.rich_mut().select_all();
        format_math_runs(&mut editor, action);
        if !editor.rich_mut().apply_action(action) {
            return false;
        }
        let Some(content) = editor.content() else {
            return false;
        };
        self.replace_entry_content(action.label(), &entry, content)
    }

    fn replace_entry_content(
        &mut self,
        label: &str,
        entry: &HeaderFooterEntry,
        content: HeaderFooterContent,
    ) -> bool {
        self.change_header_footer_slot(label, |items| {
            let first = *entry.items.first()?;
            items.get_mut(first)?.content = content;
            crate::header_footer_editor::remove_items(items, &entry.items[1..]);
            Some(first)
        })
    }

    /// Align the item between the page margins. A placed text becomes a box as
    /// wide as the page body, so it stays aligned when its fields grow.
    fn align_header_footer_item(&mut self, alignment: TextAlignment) -> bool {
        let margins = self.effective_margins();
        let Some(band) = self.header_footer_band_rect() else {
            return false;
        };
        let body = (band.width - margins.left - margins.right).max(MIN_TEXT_BOX_PT);
        let left = |width: f32| match alignment {
            TextAlignment::Center => margins.left + (body - width) * 0.5,
            TextAlignment::Right => margins.left + body - width,
            _ => margins.left,
        };
        let full_box = |position: Option<Position>, size: Option<DocSize>| {
            let y = position.map(|position| position.y);
            (
                y.map(|y| Position { x: margins.left, y }),
                y.map(|_| DocSize {
                    width: body,
                    height: size.map_or(HEADER_FOOTER_FONT_SIZE_PT, |size| size.height),
                }),
            )
        };
        if self.typing_header_footer_text() {
            self.flush_editor_journal();
            let before = self.capture_snapshot();
            if let Some(edit) = self
                .header_footer_editor
                .as_mut()
                .and_then(|mode| mode.edit.as_mut())
                && !edit.editor.is_math_item()
            {
                edit.editor.set_alignment(alignment);
                (edit.position, edit.size) = full_box(edit.position, edit.size);
            }
            self.sync_header_footer_edit();
            self.finish_structural("align header/footer item", before);
            return true;
        }
        if !self.leave_header_footer_item() {
            return false;
        }
        let Some((entry, _)) = self.selected_entry() else {
            return false;
        };
        if entry.kind != HeaderFooterEntryKind::Text {
            // Math and images have no box to align in, so they move instead.
            self.flush_editor_journal();
            let before = self.capture_snapshot();
            if let Some((index, start)) = self.place_selected_entry() {
                self.set_item_position(
                    index,
                    Position {
                        x: left(start.width).max(0.0),
                        y: start.y,
                    },
                );
            }
            return self.finish_structural("align header/footer item", before);
        }
        let Some(mut editor) = self.entry_editor(&entry) else {
            return false;
        };
        editor.set_alignment(alignment);
        let Some(content) = editor.content() else {
            return false;
        };
        self.change_header_footer_slot("align header/footer item", |items| {
            let first = *entry.items.first()?;
            let item = items.get_mut(first)?;
            item.content = content;
            (item.position, item.size) = full_box(item.position, item.size);
            crate::header_footer_editor::remove_items(items, &entry.items[1..]);
            Some(first)
        })
    }

    // ----- Ribbon ------------------------------------------------------

    /// Handle a Ribbon command while a header or footer is edited. Commands
    /// for the worksheet body leave the mode first.
    pub(super) fn route_header_footer_ribbon(&mut self, action: &RibbonAction) -> bool {
        use RibbonAction as A;
        match action {
            A::InsertMath => {
                self.ensure_header_footer_math();
                true
            }
            A::InsertTextBox | A::InsertTextBlock => {
                self.begin_header_footer_item(HeaderFooterItemEditor::new_text());
                true
            }
            A::InsertImage => {
                self.insert_header_footer_image_with_dialog();
                true
            }
            A::DeleteRegion => {
                if !self.header_footer_item_open() {
                    self.delete_header_footer_item();
                }
                true
            }
            A::New
            | A::Open
            | A::Save
            | A::SaveAs
            | A::ExportPdfAll
            | A::ExportPdfCurrent
            | A::ExportHtml
            | A::ExportRtf
            | A::PrintPdf
            | A::Undo
            | A::Redo
            | A::InsertOperator(_)
            | A::InsertGreek(_)
            | A::InsertUnit(_)
            | A::InsertConstant(_)
            | A::InsertMatrixOperator(_)
            | A::MatrixSetSize { .. }
            | A::InsertIntegral
            | A::InsertDerivative { .. }
            | A::InsertSummation
            | A::InsertProduct
            | A::InsertLimit
            | A::InsertGradient
            | A::InsertPostfix(_)
            | A::InsertInfix(_)
            | A::InsertGlobalDefine
            | A::InsertBoldEqual
            | A::InsertPrime
            | A::InsertSymbolicEval
            | A::InsertProgram
            | A::InsertProgramStatement(_)
            | A::ToggleEquationBreak
            | A::ToggleShowGrid
            | A::TogglePageFrame
            | A::SetGridSize(_)
            | A::SetPageViewMode(_)
            | A::OpenPageSetup
            | A::OpenDisplaySettings
            | A::OpenShortcutsHelp
            | A::OpenAbout
            | A::ZoomIn
            | A::ZoomOut
            | A::ZoomReset
            | A::SetZoom(_)
            | A::CycleTheme
            | A::EditHeader
            | A::EditFooter
            | A::EditFirstPageHeader
            | A::EditFirstPageFooter
            | A::ToggleFunctionsBrowser => false,
            _ => {
                self.close_header_footer_edit();
                false
            }
        }
    }

    // ----- Keyboard ----------------------------------------------------

    /// Send keystrokes to the header or footer being edited.
    pub(super) fn process_header_footer_events(&mut self, ctx: &egui::Context) {
        if self.header_footer_gesture.is_some() {
            if ctx.input(|input| input.key_pressed(egui::Key::Escape)) {
                self.cancel_header_footer_gesture();
            }
            return;
        }
        // An open list of the toolbar owns the keyboard.
        if egui::Popup::is_any_open(ctx) {
            return;
        }
        for event in ctx.input(|input| input.events.clone()) {
            if self.header_footer_editor.is_none() {
                break;
            }
            match event {
                egui::Event::Text(text) | egui::Event::Ime(egui::ImeEvent::Commit(text)) => {
                    self.type_header_footer_text(&text);
                }
                egui::Event::Paste(text) => self.type_header_footer_text(&text),
                egui::Event::Copy => {
                    if let Some(text) = self.selected_header_footer_text() {
                        ctx.copy_text(text);
                    }
                }
                egui::Event::Cut => {
                    if let Some(text) = self.selected_header_footer_text() {
                        ctx.copy_text(text);
                        self.edit_header_footer_item("cut", |editor| {
                            if editor.editing_math() {
                                editor.rich_mut().cut_embedded_selection().is_some()
                            } else {
                                editor.rich_mut().cut_selection().is_some()
                            }
                        });
                    }
                }
                // A held key stops at the empty item, as in worksheet blocks.
                egui::Event::Key {
                    key: egui::Key::Backspace | egui::Key::Delete,
                    pressed: true,
                    repeat: false,
                    modifiers,
                    ..
                } if !(modifiers.command || modifiers.ctrl || modifiers.alt)
                    && self.remove_blank_header_footer_item() => {}
                egui::Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } => self.handle_header_footer_key(ctx, key, modifiers),
                _ => {}
            }
        }
    }

    fn selected_header_footer_text(&self) -> Option<String> {
        let mode = self.header_footer_editor.as_ref()?;
        mode.edit
            .as_ref()?
            .editor
            .selected_text(&self.header_footer_context(mode.page))
    }

    fn handle_header_footer_key(
        &mut self,
        ctx: &egui::Context,
        key: egui::Key,
        modifiers: egui::Modifiers,
    ) {
        use egui::Key;
        if key == Key::Tab
            || matches!(
                key,
                Key::ArrowLeft | Key::ArrowRight | Key::ArrowUp | Key::ArrowDown
            )
        {
            ctx.input_mut(|input| {
                input.consume_key(modifiers, key);
            });
        }
        let command = modifiers.command || modifiers.ctrl;
        if key == Key::Escape {
            self.escape_header_footer();
            return;
        }
        if command && !modifiers.alt {
            // Math has its own undo steps for structure that is not complete.
            let math_step = match key {
                Key::Z if !modifiers.shift => Some(MathEditAction::Undo),
                Key::Y => Some(MathEditAction::Redo),
                _ => None,
            };
            if let Some(step) = math_step {
                let redo = step == MathEditAction::Redo;
                let possible = self
                    .header_footer_editor
                    .as_ref()
                    .and_then(|mode| mode.edit.as_ref())
                    .and_then(|edit| edit.editor.rich().embedded_struct_editor())
                    .is_some_and(|se| if redo { se.can_redo() } else { se.can_undo() });
                if !possible || !self.step_header_footer_math(step) {
                    if redo {
                        self.perform_redo();
                    } else {
                        self.perform_undo();
                    }
                }
                return;
            }
        }
        if self.editing_header_footer_math() {
            self.handle_header_footer_math_key(key, modifiers);
        } else if self.header_footer_item_open() {
            self.handle_header_footer_text_key(key, modifiers);
        } else {
            self.handle_header_footer_item_key(key, modifiers);
        }
    }

    /// Undo or redo inside math. The worksheet follows without a new step in
    /// the worksheet history, which already holds the edit.
    fn step_header_footer_math(&mut self, step: MathEditAction) -> bool {
        let Some(edit) = self
            .header_footer_editor
            .as_mut()
            .and_then(|mode| mode.edit.as_mut())
        else {
            return false;
        };
        if !edit.editor.rich_mut().apply_embedded_math_action(step) {
            return false;
        }
        self.sync_header_footer_edit();
        self.document.mark_dirty();
        self.structure_revision = self.structure_revision.wrapping_add(1);
        true
    }

    /// `Esc`: finish the item being typed in, else leave the header or footer.
    fn escape_header_footer(&mut self) {
        let Some(mode) = &self.header_footer_editor else {
            return;
        };
        if mode.edit.is_some() {
            let force = mode.notice.is_some();
            self.finish_header_footer_item(force);
        } else {
            self.close_header_footer_edit();
        }
    }

    fn handle_header_footer_math_key(&mut self, key: egui::Key, modifiers: egui::Modifiers) {
        use egui::Key;
        let command = modifiers.command || modifiers.ctrl;
        if key == Key::Enter && !modifiers.shift && !command {
            // Inline math returns to its text; a math item is finished.
            let standalone = self
                .header_footer_editor
                .as_ref()
                .and_then(|mode| mode.edit.as_ref())
                .is_some_and(|edit| edit.editor.is_math_item());
            if standalone {
                self.leave_header_footer_item();
            } else {
                self.leave_inline_header_footer_math();
            }
            return;
        }
        if command && !modifiers.shift && key == Key::A {
            if let Some(edit) = self
                .header_footer_editor
                .as_mut()
                .and_then(|mode| mode.edit.as_mut())
            {
                edit.editor.rich_mut().select_all_embedded_edit();
            }
            return;
        }
        let Some((in_program, in_matrix)) = self
            .header_footer_editor
            .as_ref()
            .and_then(|mode| mode.edit.as_ref())
            .and_then(|edit| edit.editor.rich().embedded_struct_editor())
            .map(|se| {
                (
                    se.cursor_in_program(),
                    se.cursor()
                        .path
                        .0
                        .iter()
                        .any(|step| matches!(step, PathStep::MatrixCell { .. })),
                )
            })
        else {
            return;
        };
        if let Some(action) = math_key_action(key, modifiers, in_program, in_matrix) {
            self.apply_header_footer_math_action(action);
        }
    }

    fn leave_inline_header_footer_math(&mut self) -> bool {
        let Some(mode) = &mut self.header_footer_editor else {
            return false;
        };
        let Some(edit) = &mut mode.edit else {
            return false;
        };
        match edit.editor.finish_math(false) {
            Ok(()) => {
                mode.notice = None;
                true
            }
            Err(error) => {
                mode.notice = Some(format!(
                    "{error}. Finish it, or press Esc again to discard the change."
                ));
                false
            }
        }
    }

    fn handle_header_footer_text_key(&mut self, key: egui::Key, modifiers: egui::Modifiers) {
        use egui::Key;
        let extend = modifiers.shift;
        if modifiers.command || modifiers.ctrl {
            let action = match key {
                Key::B => TextFormatAction::ToggleBold,
                Key::I => TextFormatAction::ToggleItalic,
                Key::U => TextFormatAction::ToggleUnderline,
                Key::Minus => TextFormatAction::ToggleSubscript,
                Key::M => {
                    self.ensure_header_footer_math();
                    return;
                }
                Key::Z if modifiers.shift => {
                    self.perform_redo();
                    return;
                }
                Key::A | Key::Home | Key::End => {
                    self.move_header_footer_caret(|rich| match key {
                        Key::A => rich.select_all(),
                        Key::Home => rich.move_document_start(extend),
                        _ => rich.move_document_end(extend),
                    });
                    return;
                }
                _ => return,
            };
            self.format_header_footer(&action);
            return;
        }
        if modifiers.alt {
            return;
        }
        match key {
            Key::ArrowLeft => self.move_header_footer_caret(|rich| rich.move_left(extend)),
            Key::ArrowRight => self.move_header_footer_caret(|rich| rich.move_right(extend)),
            Key::ArrowUp => self.move_header_footer_caret(|rich| rich.move_up(extend)),
            Key::ArrowDown => self.move_header_footer_caret(|rich| rich.move_down(extend)),
            Key::Home => self.move_header_footer_caret(|rich| rich.move_home(extend)),
            Key::End => self.move_header_footer_caret(|rich| rich.move_end(extend)),
            Key::Backspace => {
                self.edit_header_footer_item("backspace", |editor| editor.rich_mut().backspace());
            }
            Key::Delete => {
                self.edit_header_footer_item("delete", |editor| editor.rich_mut().delete());
            }
            Key::Enter => {
                self.edit_header_footer_item("newline", |editor| {
                    let rich = editor.rich_mut();
                    let at_math = rich.selection().is_empty()
                        && rich.embedded_math_id_at(rich.selection().focus).is_some();
                    if at_math && rich.enter_embedded_math_at_caret() {
                        return true;
                    }
                    rich.insert_newline()
                });
            }
            _ => {}
        }
    }

    fn move_header_footer_caret(&mut self, step: impl FnOnce(&mut RichTextEditor) -> bool) {
        if let Some(edit) = self
            .header_footer_editor
            .as_mut()
            .and_then(|mode| mode.edit.as_mut())
        {
            step(edit.editor.rich_mut());
        }
        self.history.break_coalescing();
    }

    fn handle_header_footer_item_key(&mut self, key: egui::Key, modifiers: egui::Modifiers) {
        use egui::Key;
        if modifiers.command || modifiers.ctrl {
            let format = match key {
                Key::M => {
                    self.ensure_header_footer_math();
                    return;
                }
                Key::T => {
                    self.begin_header_footer_item(HeaderFooterItemEditor::new_text());
                    return;
                }
                Key::Z if modifiers.shift => {
                    self.perform_redo();
                    return;
                }
                Key::B => TextFormatAction::ToggleBold,
                Key::I => TextFormatAction::ToggleItalic,
                Key::U => TextFormatAction::ToggleUnderline,
                _ => return,
            };
            self.format_header_footer(&format);
            return;
        }
        let fine = modifiers.alt;
        match key {
            Key::ArrowLeft => self.nudge_header_footer(-1.0, 0.0, fine),
            Key::ArrowRight => self.nudge_header_footer(1.0, 0.0, fine),
            Key::ArrowUp => self.nudge_header_footer(0.0, -1.0, fine),
            Key::ArrowDown => self.nudge_header_footer(0.0, 1.0, fine),
            Key::Delete | Key::Backspace => {
                self.delete_header_footer_item();
            }
            Key::Enter => {
                if let Some(item) = self
                    .header_footer_editor
                    .as_ref()
                    .and_then(|mode| mode.selected)
                {
                    self.open_header_footer_item(item);
                }
            }
            _ => {}
        }
    }

    // ----- Pointer -----------------------------------------------------

    /// Part of an item of the active band under a worksheet point.
    fn header_footer_target(
        &self,
        layout: &BandLayout,
        point: Point,
    ) -> Option<(usize, RegionChromeHit)> {
        let mode = self.header_footer_editor.as_ref()?;
        let candidates: Vec<RegionChromeCandidate> = layout
            .entries
            .iter()
            .rev()
            .filter_map(|entry| {
                let item = *entry.items.first()?;
                let editing = mode
                    .edit
                    .as_ref()
                    .is_some_and(|edit| edit.items.contains(&item));
                Some(RegionChromeCandidate {
                    id: item as u64,
                    rect: entry.rect,
                    state: if editing {
                        RegionChromeState::Editing
                    } else if mode.selected == Some(item) {
                        RegionChromeState::Selected
                    } else {
                        RegionChromeState::Idle
                    },
                    movable: true,
                    container: false,
                })
            })
            .collect();
        let (item, hit) = region_chrome_target(&candidates, point, self.model.view.zoom())?;
        let item = item as usize;
        let is_math = Self::entry_of_item(layout, Some(item))
            .is_some_and(|entry| entry.kind == HeaderFooterEntryKind::Math);
        // Math has its own size, so its corner moves it.
        let hit = if hit == RegionChromeHit::Resize && is_math {
            RegionChromeHit::Move
        } else {
            hit
        };
        Some((item, hit))
    }

    /// Handle pointer input while a header or footer is edited. Returns
    /// whether a gesture owns the pointer.
    pub(super) fn header_footer_pointer(
        &mut self,
        ui: &egui::Ui,
        response: &egui::Response,
        canvas_min: Pos2,
    ) -> bool {
        let to_doc = |app: &Self, screen: Pos2| {
            app.model.view.screen_to_doc(Point {
                x: screen.x - canvas_min.x,
                y: screen.y - canvas_min.y,
            })
        };
        let panning = ui.input(|input| input.key_down(egui::Key::Space));
        if response.drag_started_by(egui::PointerButton::Primary)
            && !panning
            && let Some(press) = ui
                .input(|input| input.pointer.press_origin())
                .or_else(|| response.interact_pointer_pos())
        {
            let point = to_doc(self, press);
            self.begin_header_footer_gesture(point, ui, response);
        }
        if self.header_footer_gesture.is_some() {
            let free = ui.input(|input| input.modifiers.alt);
            if let Some(position) = response
                .interact_pointer_pos()
                .or_else(|| ui.input(|input| input.pointer.interact_pos()))
            {
                let point = to_doc(self, position);
                self.update_header_footer_gesture(point, free, ui);
            }
            if !ui.input(|input| input.pointer.primary_down()) {
                self.finish_header_footer_gesture();
            }
            return true;
        }
        if response.clicked()
            && let Some(position) = response.interact_pointer_pos()
        {
            let clicks = if response.triple_clicked() {
                3
            } else if response.double_clicked() {
                2
            } else {
                1
            };
            let point = to_doc(self, position);
            self.click_header_footer(point, clicks, Some(ui));
        }
        false
    }

    /// Make the band under a point the active one. Returns `false` when the
    /// point is in no band or the current item cannot be left.
    fn activate_band_at(&mut self, point: Point) -> bool {
        let Some((page, band)) = page_presentation::header_footer_hit_test(
            &self.sheet.pages,
            self.effective_margins(),
            self.document.worksheet.page_presentation.view_mode,
            point,
        ) else {
            return false;
        };
        let Some(mode) = &self.header_footer_editor else {
            return false;
        };
        if mode.page == page && mode.band == band {
            return true;
        }
        let first_page = if mode.page == page {
            mode.first_page
        } else {
            page == 0 && self.document.worksheet.header_footer.different_first_page
        };
        self.enter_header_footer(band, first_page, page, None)
    }

    fn click_header_footer(&mut self, point: Point, clicks: u8, ui: Option<&egui::Ui>) {
        if !self.activate_band_at(point) {
            // The page body only reacts to a double click, which returns to it.
            if self.leave_header_footer_item() && clicks == 2 {
                self.close_header_footer_edit();
                if let Some(page) = page_at_doc_point(&self.document.worksheet, point)
                    && page_presentation::header_footer_hit_test(
                        &self.sheet.pages,
                        self.effective_margins(),
                        self.document.worksheet.page_presentation.view_mode,
                        point,
                    )
                    .is_none()
                {
                    let origin = self.sheet.page_origin(page);
                    self.current_page = page;
                    self.insertion = Some(InsertionPoint {
                        page,
                        pos: snap_to_grid(
                            &self.document.worksheet,
                            page,
                            Position {
                                x: point.x - origin.x,
                                y: point.y - origin.y,
                            },
                        ),
                        parent_area: None,
                        parent_band: None,
                    });
                }
            }
            return;
        }
        // The item being typed in may not be in the slot yet.
        if let Some(ui) = ui
            && self.header_footer_item_open()
            && let Some(edit) = self.edit_layout(ui)
            && edit.rect.contains(point)
        {
            self.place_header_footer_caret(point, clicks, ui);
            return;
        }
        if !self.leave_header_footer_item() {
            return;
        }
        let Some(layout) = self.active_band_layout() else {
            return;
        };
        match self.header_footer_target(&layout, point) {
            Some((item, hit)) => {
                let takes_text = Self::entry_of_item(&layout, Some(item))
                    .is_some_and(|entry| entry.kind != HeaderFooterEntryKind::Image);
                if hit == RegionChromeHit::Content
                    && takes_text
                    && self.open_header_footer_item(item)
                {
                    if let Some(ui) = ui {
                        self.place_header_footer_caret(point, clicks, ui);
                    }
                } else if let Some(mode) = &mut self.header_footer_editor {
                    mode.selected = Some(item);
                    mode.crosshair = None;
                }
            }
            None => {
                let at = snap_to_band_grid(Position {
                    x: point.x - layout.band.x,
                    y: point.y - layout.band.y,
                });
                let at = keep_in_band(
                    at,
                    (HEADER_FOOTER_GRID_PT, HEADER_FOOTER_GRID_PT),
                    (layout.band.width, layout.band.height),
                );
                if let Some(mode) = &mut self.header_footer_editor {
                    mode.selected = None;
                    mode.crosshair = Some(at);
                }
            }
        }
    }

    fn place_header_footer_caret(&mut self, point: Point, clicks: u8, ui: &egui::Ui) {
        let Some(edit_layout) = self.edit_layout(ui) else {
            return;
        };
        let local = Point {
            x: point.x - edit_layout.origin.x,
            y: point.y - edit_layout.origin.y,
        };
        let zoom = self.model.view.zoom();
        let clicked_math = edit_layout.layout.embedded_math_rect_at(local);
        let active_math = self
            .header_footer_editor
            .as_ref()
            .and_then(|mode| mode.edit.as_ref())
            .and_then(|edit| edit.editor.rich().active_embedded_math_id());
        if active_math.is_some() && clicked_math.map(|(id, _)| id) != active_math {
            let standalone = self
                .header_footer_editor
                .as_ref()
                .and_then(|mode| mode.edit.as_ref())
                .is_some_and(|edit| edit.editor.is_math_item());
            if standalone || !self.leave_inline_header_footer_math() {
                return;
            }
        }
        let Some(edit) = self
            .header_footer_editor
            .as_mut()
            .and_then(|mode| mode.edit.as_mut())
        else {
            return;
        };
        if let Some((id, rect)) = clicked_math {
            let style = edit
                .editor
                .math_styles()
                .get(&id)
                .map(|(_, style)| style.clone())
                .unwrap_or_default();
            let rich = edit.editor.rich_mut();
            if rich.active_embedded_math_id() != Some(id) {
                rich.enter_embedded_math_edit_from_statement(id, false);
            }
            let shaper = EguiShaper::new(ui.painter(), zoom);
            let size = effective_font_size(&style, HEADER_FOOTER_FONT_SIZE_PT);
            if let Some(se) = rich.embedded_struct_editor() {
                let (_, slots) =
                    embedded_math_layout(se, None, &LayoutStyle::new(size), &shaper, None);
                rich.place_embedded_cursor_at_point(
                    Point {
                        x: local.x - rect.x - EMBEDDED_MATH_PAD_X,
                        y: local.y - rect.y - EMBEDDED_MATH_PAD_Y,
                    },
                    &slots,
                    &shaper,
                );
            }
        } else {
            let rich = edit.editor.rich_mut();
            let position = edit_layout.layout.hit_test(rich.document(), local);
            match clicks {
                2 => rich.select_word_at(position),
                3 => rich.select_all(),
                _ => rich.set_caret(position),
            };
        }
        self.history.break_coalescing();
    }

    fn begin_header_footer_gesture(
        &mut self,
        point: Point,
        ui: &egui::Ui,
        response: &egui::Response,
    ) {
        response.request_focus();
        if !self.activate_band_at(point) {
            return;
        }
        let Some(layout) = self.active_band_layout() else {
            return;
        };
        let Some((item, hit)) = self.header_footer_target(&layout, point) else {
            return;
        };
        self.flush_editor_journal();
        let editing = self
            .header_footer_editor
            .as_ref()
            .and_then(|mode| mode.edit.as_ref())
            .is_some_and(|edit| edit.items.contains(&item));
        if editing && hit == RegionChromeHit::Content {
            // Dragging inside the text being edited selects.
            self.place_header_footer_caret(point, 1, ui);
            if self.typing_header_footer_text()
                && let Some(anchor) = self
                    .header_footer_editor
                    .as_ref()
                    .and_then(|mode| mode.edit.as_ref())
                    .map(|edit| edit.editor.rich().selection().focus)
            {
                self.header_footer_gesture = Some(HeaderFooterGesture {
                    kind: GestureKind::Select(anchor),
                    before: self.capture_snapshot(),
                    item,
                    press: point,
                    start: DocRect::new(0.0, 0.0, 0.0, 0.0),
                    moved: false,
                });
            }
            return;
        }
        if !self.leave_header_footer_item() {
            return;
        }
        if let Some(mode) = &mut self.header_footer_editor {
            mode.selected = Some(item);
            mode.crosshair = None;
        }
        let before = self.capture_snapshot();
        let Some((item, start)) = self.place_selected_entry() else {
            return;
        };
        self.header_footer_gesture = Some(HeaderFooterGesture {
            kind: if hit == RegionChromeHit::Resize {
                GestureKind::Resize
            } else {
                GestureKind::Move
            },
            before,
            item,
            press: point,
            start,
            moved: false,
        });
    }

    fn update_header_footer_gesture(&mut self, point: Point, free: bool, ui: &egui::Ui) {
        let Some(gesture) = &self.header_footer_gesture else {
            return;
        };
        let (kind, item, start) = (gesture.kind, gesture.item, gesture.start);
        let (dx, dy) = (point.x - gesture.press.x, point.y - gesture.press.y);
        if dx == 0.0 && dy == 0.0 && !gesture.moved {
            return;
        }
        let Some(band) = self.header_footer_band_rect() else {
            return;
        };
        match kind {
            GestureKind::Select(anchor) => {
                if let Some(layout) = self.edit_layout(ui)
                    && let Some(edit) = self
                        .header_footer_editor
                        .as_mut()
                        .and_then(|mode| mode.edit.as_mut())
                {
                    let local = Point {
                        x: point.x - layout.origin.x,
                        y: point.y - layout.origin.y,
                    };
                    let rich = edit.editor.rich_mut();
                    let focus = layout.layout.hit_test(rich.document(), local);
                    rich.set_selection(anchor, focus);
                }
            }
            GestureKind::Move => {
                let target = Position {
                    x: start.x + dx,
                    y: start.y + dy,
                };
                let target = if free {
                    target
                } else {
                    snap_to_band_grid(target)
                };
                let target = keep_in_band(
                    target,
                    (start.width, start.height),
                    (band.width, band.height),
                );
                self.set_item_position(item, target);
            }
            GestureKind::Resize => {
                let Some(mode) = &self.header_footer_editor else {
                    return;
                };
                let items = slot_items_mut(
                    &mut self.document.worksheet.header_footer,
                    mode.band,
                    mode.first_page,
                );
                if let Some(item) = items.get_mut(item) {
                    resize_item(item, &start, dx, dy, &band);
                }
            }
        }
        if let Some(gesture) = &mut self.header_footer_gesture {
            gesture.moved = true;
        }
    }

    fn finish_header_footer_gesture(&mut self) {
        let Some(gesture) = self.header_footer_gesture.take() else {
            return;
        };
        let label = match gesture.kind {
            GestureKind::Select(_) => return,
            GestureKind::Move => "move header/footer item",
            GestureKind::Resize => "resize header/footer item",
        };
        if gesture.moved {
            self.finish_structural(label, gesture.before);
        } else {
            self.document.worksheet.header_footer = gesture.before.worksheet.header_footer;
        }
    }

    /// `Esc` during a drag puts the item back.
    fn cancel_header_footer_gesture(&mut self) {
        if let Some(gesture) = self.header_footer_gesture.take()
            && !matches!(gesture.kind, GestureKind::Select(_))
        {
            self.document.worksheet.header_footer = gesture.before.worksheet.header_footer;
            if let Some(mode) = &mut self.header_footer_editor {
                mode.selected = None;
                mode.crosshair = Some(Position {
                    x: gesture.start.x,
                    y: gesture.start.y,
                });
            }
        }
    }

    /// Pointer shape over the canvas while a header or footer is edited.
    pub(super) fn header_footer_cursor(&self, point: Point) -> Option<egui::CursorIcon> {
        if let Some(gesture) = &self.header_footer_gesture {
            return Some(match gesture.kind {
                GestureKind::Move => egui::CursorIcon::Grabbing,
                GestureKind::Resize => egui::CursorIcon::ResizeNwSe,
                GestureKind::Select(_) => egui::CursorIcon::Text,
            });
        }
        let layout = self.active_band_layout()?;
        if !layout.band.contains(point) {
            return Some(egui::CursorIcon::Default);
        }
        Some(match self.header_footer_target(&layout, point) {
            None => egui::CursorIcon::Crosshair,
            Some((_, RegionChromeHit::Resize)) => egui::CursorIcon::ResizeNwSe,
            Some((_, RegionChromeHit::Move)) => egui::CursorIcon::Grab,
            Some((item, _)) => {
                let image = Self::entry_of_item(&layout, Some(item))
                    .is_some_and(|entry| entry.kind == HeaderFooterEntryKind::Image);
                if image {
                    egui::CursorIcon::Grab
                } else {
                    egui::CursorIcon::Text
                }
            }
        })
    }

    // ----- Painting ----------------------------------------------------

    /// Layout of the item being typed in, with caret stops.
    fn edit_layout(&self, ui: &egui::Ui) -> Option<EditLayout> {
        let mode = self.header_footer_editor.as_ref()?;
        let edit = mode.edit.as_ref()?;
        let context = self.header_footer_context(mode.page);
        let view = self.band_layout(mode.page, mode.band, &context)?;
        let rich = edit.editor.rich();
        let math = edit.editor.math_styles();
        let active_embedded = rich.embedded_edit().map(|active| {
            let size = math
                .get(&active.id)
                .map_or(HEADER_FOOTER_FONT_SIZE_PT, |m| {
                    effective_font_size(&m.1, HEADER_FOOTER_FONT_SIZE_PT)
                });
            let shaper = EguiShaper::new(ui.painter(), self.model.view.zoom());
            let (layout, _) =
                embedded_math_layout(&active.editor, None, &LayoutStyle::new(size), &shaper, None);
            ActiveEmbeddedMath {
                id: active.id,
                metrics: EmbeddedMathMetrics::around(&layout, None, size),
            }
        });
        let options = RichTextLayoutOptions {
            active_embedded,
            ..RichTextLayoutOptions::default()
        };
        let fields = HeaderFooterFieldMeasurer {
            inner: &crate::system_fonts::CatalogTextMeasurer,
            context: &context,
        };
        let measurer = HeaderFooterMathMeasurer {
            inner: &fields,
            math: &math,
        };
        let flowing = Self::entry_of_item(&view, edit.items.first().copied())
            .filter(|_| edit.position.is_none());
        let (origin, layout) = if let Some(entry) = flowing {
            let layout = layout_rich_text(
                rich.document(),
                entry.wrap_width,
                HEADER_FOOTER_FONT_SIZE_PT,
                &measurer,
                &options,
            );
            (entry.origin, layout)
        } else {
            let position = edit
                .position
                .or(mode.crosshair)
                .unwrap_or_else(default_insertion_point);
            let (origin, _, layout) = layout_placed_text(
                rich.document(),
                position,
                edit.size,
                &view.band,
                &measurer,
                &options,
            );
            (origin, layout)
        };
        let rect = text_cell_rect(&layout, origin);
        Some(EditLayout {
            origin,
            layout,
            rect,
        })
    }

    /// Paint one header or footer. The item being typed in is left out; it is
    /// painted with its caret by [`Self::paint_header_footer_mode`].
    pub(super) fn paint_header_footer_band(
        &self,
        painter: &egui::Painter,
        canvas_min: Pos2,
        palette: Palette,
        context: &HeaderFooterContext,
        page: usize,
        band: HeaderFooterBand,
    ) {
        let Some(layout) = self.band_layout(page, band, context) else {
            return;
        };
        let active = self
            .header_footer_editor
            .as_ref()
            .filter(|mode| mode.page == page && mode.band == band);
        let screen = doc_rect_to_screen(&self.model.view, layout.band, canvas_min);
        let clipped = painter.with_clip_rect(screen.intersect(painter.clip_rect()));
        if active.is_some() {
            paint_band_grid(&clipped, &self.model.view, layout.band, canvas_min, palette);
        }
        let hidden: &[usize] = active
            .and_then(|mode| mode.edit.as_ref())
            .map_or(&[], |edit| &edit.items);
        for cell in &layout.placed {
            let paragraph = &layout.paragraphs[cell.paragraph];
            match &cell.content {
                HeaderFooterCellContent::Text(text) => {
                    if paragraph.items.iter().any(|item| hidden.contains(item)) {
                        continue;
                    }
                    let math = resolved_math_styles(paragraph);
                    BandTextPainter {
                        painter: &clipped,
                        canvas_min,
                        view: &self.model.view,
                        palette,
                        origin: Point {
                            x: cell.x,
                            y: cell.y,
                        },
                        math: &math,
                    }
                    .paint(text, std::borrow::Cow::Borrowed, None);
                }
                HeaderFooterCellContent::Inline(rects) => {
                    for ((item, run), rect) in
                        paragraph.items.iter().zip(&paragraph.runs).zip(rects)
                    {
                        if !hidden.contains(item) {
                            self.paint_header_footer_run(&clipped, canvas_min, palette, run, *rect);
                        }
                    }
                }
            }
        }
    }

    /// Paint an image, or a short text sharing its row.
    fn paint_header_footer_run(
        &self,
        painter: &egui::Painter,
        canvas_min: Pos2,
        palette: Palette,
        run: &page_presentation::ResolvedHeaderFooterRun,
        rect: DocRect,
    ) {
        let screen = doc_rect_to_screen(&self.model.view, rect, canvas_min);
        if let Some(image) = run.image() {
            if let Some(texture) = self.art.header_footer_images.get(&image.source) {
                painter.image(
                    texture.id(),
                    screen,
                    egui::Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                    Color32::WHITE,
                );
            } else {
                painter.rect_stroke(
                    screen,
                    1.0,
                    Stroke::new(0.8, palette.page_border),
                    StrokeKind::Inside,
                );
            }
        } else if let Some(text) = run.display_text() {
            let font = FontId::new(
                (HEADER_FOOTER_FONT_SIZE_PT * self.model.view.zoom()).max(1.0),
                rich_text_font_family(None, false, false),
            );
            painter.text(screen.min, egui::Align2::LEFT_TOP, text, font, palette.ink);
        }
    }

    /// Dim the worksheet and paint the active band's frame, tab, selection,
    /// caret and insertion point over it.
    pub(super) fn paint_header_footer_mode(
        &self,
        ui: &egui::Ui,
        painter: &egui::Painter,
        response: &egui::Response,
        canvas_min: Pos2,
        palette: Palette,
    ) {
        let Some(mode) = &self.header_footer_editor else {
            return;
        };
        let Some(layout) = self.active_band_layout() else {
            return;
        };
        if ui.memory(|memory| memory.focused()).is_none() {
            response.request_focus();
        }
        let view = &self.model.view;
        let zoom = view.zoom();
        let canvas = painter.clip_rect();
        let band = doc_rect_to_screen(view, layout.band, canvas_min);
        let veil = Color32::from_rgba_unmultiplied(
            palette.page.r(),
            palette.page.g(),
            palette.page.b(),
            165,
        );
        for page in &self.sheet.pages {
            let screen = doc_rect_to_screen(view, page.rect(), canvas_min);
            if !screen.intersects(canvas) {
                continue;
            }
            if page.index != mode.page {
                painter.rect_filled(screen, 0.0, veil);
                continue;
            }
            let body = if mode.band.is_header() {
                egui::Rect::from_min_max(Pos2::new(screen.left(), band.bottom()), screen.max)
            } else {
                egui::Rect::from_min_max(screen.min, Pos2::new(screen.right(), band.top()))
            };
            painter.rect_filled(body, 0.0, veil);
        }
        painter.rect_stroke(
            band,
            0.0,
            Stroke::new(1.5, palette.selection_border),
            StrokeKind::Inside,
        );
        let galley = painter.layout_no_wrap(
            mode.label().to_string(),
            chrome::ui_font(11.0),
            palette.accent_solid_ink,
        );
        let tab_size = galley.size() + Vec2::new(14.0, 5.0);
        let left = band.left().max(canvas.left() + 4.0);
        let tab = egui::Rect::from_min_size(
            Pos2::new(
                left,
                if mode.band.is_header() {
                    band.bottom()
                } else {
                    band.top() - tab_size.y
                },
            ),
            tab_size,
        );
        let corners = if mode.band.is_header() {
            egui::CornerRadius {
                nw: 0,
                ne: 0,
                sw: 3,
                se: 3,
            }
        } else {
            egui::CornerRadius {
                nw: 3,
                ne: 3,
                sw: 0,
                se: 0,
            }
        };
        painter.rect_filled(tab, corners, palette.accent_solid);
        painter.galley(
            tab.min + Vec2::new(7.0, 2.5),
            galley,
            palette.accent_solid_ink,
        );

        // Outlines of the hovered and selected items.
        let pointer = ui.input(|input| input.pointer.hover_pos()).filter(|pos| {
            response.hovered() && canvas.contains(*pos) && self.header_footer_gesture.is_none()
        });
        let hovered = pointer.and_then(|pointer| {
            let point = view.screen_to_doc(Point {
                x: pointer.x - canvas_min.x,
                y: pointer.y - canvas_min.y,
            });
            layout
                .band
                .contains(point)
                .then(|| self.header_footer_target(&layout, point))
                .flatten()
                .map(|(item, _)| item)
        });
        for (item, color, handle) in [
            (hovered, palette.region_border, false),
            (
                mode.selected.filter(|_| mode.edit.is_none()),
                palette.selection_border,
                true,
            ),
        ] {
            if let Some(entry) = Self::entry_of_item(&layout, item)
                && !(handle && hovered.is_none() && item.is_none())
            {
                paint_region_chrome(
                    painter,
                    doc_rect_to_screen(view, entry.rect, canvas_min),
                    &RegionChromePaint {
                        color,
                        background: palette.page,
                        grip: true,
                        handle: handle && entry.kind != HeaderFooterEntryKind::Math,
                    },
                );
            }
        }

        if let Some(edit) = &mode.edit {
            if let Some(edit_layout) = self.edit_layout(ui) {
                let screen = doc_rect_to_screen(view, edit_layout.rect, canvas_min);
                paint_region_chrome(
                    painter,
                    screen,
                    &RegionChromePaint {
                        color: if mode.notice.is_some() {
                            palette.error
                        } else {
                            palette.selection_border
                        },
                        background: palette.page,
                        grip: true,
                        handle: !edit.editor.is_math_item() && !edit.items.is_empty(),
                    },
                );
                let math = edit.editor.math_styles();
                let context = self.header_footer_context(mode.page);
                BandTextPainter {
                    painter: &painter.with_clip_rect(band.intersect(canvas)),
                    canvas_min,
                    view,
                    palette,
                    origin: edit_layout.origin,
                    math: &math,
                }
                .paint(
                    &edit_layout.layout,
                    |text| expand_fields(text, &context),
                    Some(edit.editor.rich()),
                );
                if let Some(notice) = &mode.notice {
                    let below = if mode.band.is_header() {
                        egui::Align2::LEFT_TOP
                    } else {
                        egui::Align2::LEFT_BOTTOM
                    };
                    let at = if mode.band.is_header() {
                        Pos2::new(screen.left(), band.bottom() + tab_size.y + 6.0)
                    } else {
                        Pos2::new(screen.left(), band.top() - tab_size.y - 6.0)
                    };
                    let galley = painter.layout_no_wrap(
                        notice.clone(),
                        chrome::ui_font(12.0),
                        palette.error,
                    );
                    let rect = below
                        .anchor_size(at, galley.size())
                        .expand2(Vec2::new(6.0, 3.0));
                    painter.rect_filled(rect, 3.0, palette.page);
                    painter.rect_stroke(
                        rect,
                        3.0,
                        Stroke::new(1.0, palette.error),
                        StrokeKind::Inside,
                    );
                    painter.galley(rect.min + Vec2::new(6.0, 3.0), galley, palette.error);
                }
            }
        } else if let Some(at) = mode.crosshair {
            let center = doc_point_to_screen(
                view,
                Point {
                    x: layout.band.x + at.x,
                    y: layout.band.y + at.y,
                },
                canvas_min,
            );
            let stroke = Stroke::new(1.5, palette.selection_border);
            let arm = (6.0 * zoom).clamp(4.0, 12.0);
            painter.line_segment(
                [center - Vec2::new(arm, 0.0), center + Vec2::new(arm, 0.0)],
                stroke,
            );
            painter.line_segment(
                [center - Vec2::new(0.0, arm), center + Vec2::new(0.0, arm)],
                stroke,
            );
        }

        let text = page_presentation::resolved_items_text(&layout.paragraphs);
        let label = mode.label();
        ui.interact(
            band,
            egui::Id::unique("mathcrab-header-footer-band"),
            egui::Sense::hover(),
        )
        .widget_info(|| {
            egui::WidgetInfo::labeled(egui::Role::Label, true, format!("{label} content: {text}"))
        });
    }
}

/// Change the size of an image or the width of a text box by its corner.
fn resize_item(item: &mut HeaderFooterItem, start: &DocRect, dx: f32, dy: f32, band: &DocRect) {
    match &mut item.content {
        HeaderFooterContent::Image(image) => {
            let room_x = (band.width - start.x).max(MIN_HEADER_FOOTER_IMAGE_PT);
            let room_y = (band.height - start.y).max(MIN_HEADER_FOOTER_IMAGE_PT);
            let (mut width, mut height) = (start.width + dx, start.height + dy);
            if image.preserve_aspect_ratio {
                let grow = (width / start.width).max(height / start.height);
                let smallest = MIN_HEADER_FOOTER_IMAGE_PT / start.width.min(start.height);
                let largest = (room_x / start.width).min(room_y / start.height);
                let scale = grow.max(smallest).min(largest);
                (width, height) = (start.width * scale, start.height * scale);
            }
            image.display_width = width.min(room_x).max(1.0);
            image.display_height = height.min(room_y).max(1.0);
            item.size = None;
        }
        HeaderFooterContent::Math(_) => {}
        _ => {
            item.size = Some(DocSize {
                width: (start.width + dx)
                    .clamp(MIN_TEXT_BOX_PT, (band.width - start.x).max(MIN_TEXT_BOX_PT)),
                height: start.height,
            });
        }
    }
}

/// Math runs have no character formatting of their own in the text editor.
fn format_math_runs(editor: &mut HeaderFooterItemEditor, action: &TextFormatAction) {
    editor.update_math_styles(|style| match action {
        TextFormatAction::SetFontSize(size) => style.font_size = *size,
        TextFormatAction::SetColor(color) => style.color.clone_from(color),
        _ => {}
    });
}

/// Editing action of a key pressed inside header/footer math, the same as in a
/// math region.
fn math_key_action(
    key: egui::Key,
    modifiers: egui::Modifiers,
    in_program: bool,
    in_matrix: bool,
) -> Option<MathEditAction> {
    use egui::Key;
    let shift = modifiers.shift;
    if modifiers.command || modifiers.ctrl {
        return match (key, shift) {
            (Key::Z, true) => Some(MathEditAction::InsertChar('∞')),
            (Key::P, true) => Some(MathEditAction::InsertChar('π')),
            (Key::ArrowLeft, false) => Some(MathEditAction::MoveTermLeft),
            (Key::ArrowRight, false) => Some(MathEditAction::MoveTermRight),
            (Key::ArrowDown | Key::Space, false) => Some(MathEditAction::ShrinkSelection),
            (Key::G, false) => Some(MathEditAction::ToggleGreek),
            (Key::M, false) => Some(MathEditAction::InsertMatrix { rows: 1, cols: 1 }),
            _ => prime_math_shortcut(key, shift, in_program),
        };
    }
    if modifiers.alt {
        return None;
    }
    let pick = |plain, shifted| Some(if shift { shifted } else { plain });
    match key {
        Key::Enter if in_program => Some(MathEditAction::ProgramExitBody),
        Key::Enter => Some(MathEditAction::MatrixAddRow),
        Key::Tab => pick(MathEditAction::NextSlot, MathEditAction::PrevSlot),
        Key::Space if shift && in_matrix => Some(MathEditAction::MatrixAddCol),
        Key::Space if shift => Some(MathEditAction::ShrinkSelection),
        Key::ArrowLeft => pick(MathEditAction::MoveLeft, MathEditAction::SelectLeft),
        Key::ArrowRight => pick(MathEditAction::MoveRight, MathEditAction::SelectRight),
        Key::ArrowUp => pick(MathEditAction::MoveUp, MathEditAction::ExpandSelection),
        Key::ArrowDown => pick(MathEditAction::MoveDown, MathEditAction::ShrinkSelection),
        Key::Home => pick(MathEditAction::MoveToStart, MathEditAction::SelectToStart),
        Key::End => pick(MathEditAction::MoveToEnd, MathEditAction::SelectToEnd),
        Key::Backspace => Some(MathEditAction::Backspace),
        Key::Delete => Some(MathEditAction::Delete),
        _ => None,
    }
}

/// Dots of the alignment grid, with a stronger dot every five cells.
fn paint_band_grid(
    painter: &egui::Painter,
    view: &ViewState,
    band: DocRect,
    canvas_min: Pos2,
    palette: Palette,
) {
    let step = HEADER_FOOTER_GRID_PT;
    // Dots closer than this merge into a gray wash.
    let every = if step * view.zoom() < 5.0 { 5 } else { 1 };
    let columns = ((band.width - HEADER_FOOTER_GRID_ORIGIN.x) / step) as usize;
    let rows = ((band.height - HEADER_FOOTER_GRID_ORIGIN.y) / step) as usize;
    let color = palette.selection_border.gamma_multiply(0.45);
    for row in (0..=rows).step_by(every) {
        for column in (0..=columns).step_by(every) {
            let at = doc_point_to_screen(
                view,
                Point {
                    x: band.x + HEADER_FOOTER_GRID_ORIGIN.x + column as f32 * step,
                    y: band.y + HEADER_FOOTER_GRID_ORIGIN.y + row as f32 * step,
                },
                canvas_min,
            );
            let major = row.is_multiple_of(5) && column.is_multiple_of(5);
            painter.circle_filled(at, if major { 1.2 } else { 0.7 }, color);
        }
    }
}

/// Painter of one laid-out header/footer text.
struct BandTextPainter<'a> {
    painter: &'a egui::Painter,
    canvas_min: Pos2,
    view: &'a ViewState,
    palette: Palette,
    /// Top-left corner of the text in stacked worksheet points.
    origin: Point,
    math: &'a HeaderFooterMathStyles,
}

impl BandTextPainter<'_> {
    fn to_screen(&self, x: f32, y: f32) -> Pos2 {
        doc_point_to_screen(
            self.view,
            Point {
                x: self.origin.x + x,
                y: self.origin.y + y,
            },
            self.canvas_min,
        )
    }

    fn rect_to_screen(&self, rect: DocRect) -> egui::Rect {
        egui::Rect::from_min_size(
            self.to_screen(rect.x, rect.y),
            Vec2::new(rect.width, rect.height) * self.view.zoom(),
        )
    }

    /// Paint the text, replacing chunks through `expand`, together with the
    /// selection and caret of `editor` when the text is being edited.
    fn paint<'t>(
        &self,
        layout: &'t RichTextLayout,
        expand: impl Fn(&'t str) -> std::borrow::Cow<'t, str>,
        editor: Option<&RichTextEditor>,
    ) {
        let zoom = self.view.zoom();
        let caret_stroke = Stroke::new((1.5 * zoom).max(1.0), self.palette.caret);
        if let Some(editor) = editor {
            let selection = editor.selection();
            if !selection.is_empty() && editor.embedded_edit().is_none() {
                for rect in
                    layout.selection_rects(editor.document(), selection.start(), selection.end())
                {
                    self.painter.rect_filled(
                        self.rect_to_screen(rect),
                        0.0,
                        self.palette.editor_selection,
                    );
                }
            }
        }
        for segment in layout.lines.iter().flat_map(|line| &line.segments) {
            match &segment.kind {
                RichTextSegmentKind::Text { text, style, .. } => {
                    if text.is_empty() {
                        continue;
                    }
                    let at = self.to_screen(segment.x, segment.baseline);
                    let width = segment.visual_width();
                    let size = segment.font_size;
                    if let Some(highlight) = style.highlight.as_deref().and_then(color32_from_html)
                        && highlight.a() > 0
                    {
                        self.painter.rect_filled(
                            self.rect_to_screen(DocRect::new(
                                segment.x,
                                segment.baseline - size * 0.95,
                                width,
                                size * 1.25,
                            )),
                            0.0,
                            highlight,
                        );
                    }
                    let color = style
                        .color
                        .as_deref()
                        .and_then(color32_from_html)
                        .unwrap_or(self.palette.ink);
                    let font = RunFont {
                        family: style.font_family.as_deref(),
                        size_pt: size,
                        bold: style.bold,
                        italic: style.italic,
                    };
                    for (dx, chunk) in segment.justified_chunks() {
                        paint_rich_text(
                            self.painter,
                            at + Vec2::new(dx * zoom, 0.0),
                            &expand(chunk),
                            (size * zoom).max(1.0),
                            &font,
                            color,
                        );
                    }
                    let line = |dy: f32| {
                        let y = at.y + size * dy * zoom;
                        self.painter.line_segment(
                            [Pos2::new(at.x, y), Pos2::new(at.x + width * zoom, y)],
                            Stroke::new((size * 0.06 * zoom).max(1.0), color),
                        );
                    };
                    if style.underline {
                        line(0.13);
                    }
                    if style.strikethrough {
                        line(-0.28);
                    }
                }
                RichTextSegmentKind::EmbeddedMath {
                    id,
                    statement,
                    metrics,
                    ..
                } => {
                    let style = self.math.get(id).map(|(_, style)| style);
                    let size = style.map_or(HEADER_FOOTER_FONT_SIZE_PT, |style| {
                        effective_font_size(style, HEADER_FOOTER_FONT_SIZE_PT)
                    });
                    let color = style
                        .and_then(|style| style.color.as_deref())
                        .and_then(color32_from_html);
                    let shaper = EguiShaper::new(self.painter, zoom);
                    let is_unit = |name: &str| mathcrab_core::lookup_unit_info(name).is_some();
                    let active = editor
                        .and_then(RichTextEditor::embedded_edit)
                        .filter(|edit| edit.id == *id);
                    let math_style = LayoutStyle::new(size);
                    let left = self.origin.x + segment.x + EMBEDDED_MATH_PAD_X;
                    let baseline = self.origin.y + segment.baseline;
                    let (math, slots) = match active {
                        Some(edit) => {
                            let (math, slots) = embedded_math_layout(
                                &edit.editor,
                                None,
                                &math_style,
                                &shaper,
                                Some(&is_unit),
                            );
                            (math, Some((edit, slots)))
                        }
                        None => (
                            layout_statement_with_options(
                                statement,
                                &math_style,
                                &shaper,
                                LayoutOptions::with_unit_predicate(&is_unit),
                            ),
                            None,
                        ),
                    };
                    let origin = Point {
                        x: left,
                        y: baseline - math.baseline().0,
                    };
                    if let Some((edit, slots)) = &slots {
                        self.painter.rect_filled(
                            self.rect_to_screen(DocRect::new(
                                segment.x,
                                segment.baseline - metrics.baseline,
                                segment.width,
                                metrics.height,
                            )),
                            2.0,
                            self.palette.struct_selection_fill.gamma_multiply(0.35),
                        );
                        let selection = (edit.select_all() || edit.editor.cursor().has_selection())
                            .then(|| slots.rect_for(&edit.editor.selected_path()))
                            .flatten();
                        if let Some(rect) = selection {
                            self.painter.rect_filled(
                                local_rect_to_screen(self.view, rect, origin, self.canvas_min),
                                2.0,
                                self.palette.struct_selection_fill,
                            );
                        }
                    }
                    paint_draw_ops(
                        self.painter,
                        self.canvas_min,
                        self.view,
                        &layout_to_draw_ops(&math, origin),
                        self.palette,
                        DrawOpPaintStyle {
                            override_color: color,
                            is_unit: &is_unit,
                            embedded_eval: None,
                        },
                    );
                    if let Some((edit, slots)) = &slots
                        && let Some(caret) = edit.editor.caret_rect(slots, &shaper, 1.5)
                    {
                        let rect = local_rect_to_screen(self.view, caret, origin, self.canvas_min);
                        self.painter
                            .line_segment([rect.left_top(), rect.left_bottom()], caret_stroke);
                    }
                }
            }
        }
        if let Some(editor) = editor
            && editor.embedded_edit().is_none()
        {
            let caret = layout.caret_rect(
                editor.document(),
                editor.selection().focus,
                HEADER_FOOTER_FONT_SIZE_PT,
            );
            self.painter.line_segment(
                [
                    self.to_screen(caret.x, caret.top),
                    self.to_screen(caret.x, caret.top + caret.height),
                ],
                caret_stroke,
            );
        }
    }
}

// ----- Toolbar -------------------------------------------------------------

/// Command of the header/footer toolbar, run after the widgets are laid out.
enum ToolbarAction {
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

impl MathcrabApp {
    /// Record a finished change of the page numbering settings.
    pub(super) fn commit_header_footer_settings(&mut self) {
        if let Some(before) = self.header_footer_settings_before.take() {
            self.finish_structural("header/footer page numbering", before);
        }
    }

    /// Turn the separate first-page header and footer on or off.
    pub fn set_different_first_page(&mut self, different: bool) -> bool {
        if self.document.worksheet.header_footer.different_first_page == different
            || !self.leave_header_footer_item()
        {
            return false;
        }
        self.flush_editor_journal();
        let before = self.capture_snapshot();
        self.document.worksheet.header_footer.different_first_page = different;
        self.finish_structural("different first page", before);
        // Page 1 now shows the other variant; keep editing what is visible.
        if let Some(mode) = &self.header_footer_editor
            && mode.page == 0
            && mode.first_page != different
        {
            let band = mode.band;
            self.enter_header_footer(band, different, 0, None);
        }
        true
    }

    /// Contextual toolbar shown under the Ribbon while a header or footer is
    /// edited.
    pub(super) fn show_header_footer_toolbar(&mut self, ui: &mut egui::Ui) {
        let Some(mode) = &self.header_footer_editor else {
            return;
        };
        let (band, first_page) = (mode.band, mode.first_page);
        let set = &self.document.worksheet.header_footer;
        let mut different = set.different_first_page;
        let mut starting_page = set.starting_page_number;
        let mut offset = set.total_pages_offset;
        let text_target = match &mode.edit {
            Some(edit) => !edit.editor.editing_math(),
            None => self
                .selected_entry()
                .is_some_and(|(entry, _)| entry.kind == HeaderFooterEntryKind::Text),
        };
        let format = self
            .header_footer_text_format()
            .filter(|_| text_target)
            .unwrap_or_else(|| RichTextEditor::new(RichTextDocument::default()).current_format());
        let can_align = text_target || mode.selected.is_some();
        let mut actions = Vec::new();
        let mut settings_active = false;
        let button = |ui: &mut egui::Ui, tool: Tool<'_>, hint: &str| {
            ui.add(tool).on_hover_text(hint).clicked()
        };
        ui.spacing_mut().item_spacing = Vec2::new(3.0, 3.0);
        ui.horizontal_wrapped(|ui| {
            chrome::segmented(ui, |ui| {
                for (label, target, first) in [
                    ("Header", HeaderFooterBand::Header, false),
                    ("Footer", HeaderFooterBand::Footer, false),
                    ("1st Header", HeaderFooterBand::Header, true),
                    ("1st Footer", HeaderFooterBand::Footer, true),
                ] {
                    let current = band == target && first_page == first;
                    if button(
                        ui,
                        Tool::text(label).selected(current),
                        "Edit this header or footer on the page",
                    ) && !current
                    {
                        actions.push(ToolbarAction::Slot(target, first));
                    }
                }
            });
            if chrome::tool_check(ui, true, &mut different, "Different First Page")
                .on_hover_text("Give page 1 its own header and footer")
                .changed()
            {
                actions.push(ToolbarAction::DifferentFirstPage(different));
            }
            chrome::bar_divider(ui);
            let start_label = chrome::tool_label(ui, "Start Page #").id;
            let start = ui
                .add(egui::DragValue::new(&mut starting_page).range(0..=MAX_PAGE_NUMBER))
                .labelled_by(start_label)
                .on_hover_text("Number of the first page");
            if start.changed() {
                actions.push(ToolbarAction::StartingPage(starting_page));
            }
            let total_label = chrome::tool_label(ui, "Total Pages Offset").id;
            let total = ui
                .add(
                    egui::DragValue::new(&mut offset)
                        .range(-MAX_TOTAL_PAGES_OFFSET..=MAX_TOTAL_PAGES_OFFSET),
                )
                .labelled_by(total_label)
                .on_hover_text("Added to the page count shown by Total Pages");
            if total.changed() {
                actions.push(ToolbarAction::TotalPagesOffset(offset));
            }
            settings_active =
                start.dragged() || start.has_focus() || total.dragged() || total.has_focus();
            chrome::bar_divider(ui);
            if button(
                ui,
                Tool::text("Close (Esc)").primary(),
                "Return to the worksheet",
            ) {
                actions.push(ToolbarAction::Close);
            }
        });
        ui.horizontal_wrapped(|ui| {
            for (label, hint, field) in [
                (
                    "Page #",
                    "Insert the page number",
                    Some(HeaderFooterField::PageNumber),
                ),
                (
                    "Total Pages",
                    "Insert the number of pages",
                    Some(HeaderFooterField::TotalPages),
                ),
                ("Page X of Y", "Insert page number and page count", None),
                (
                    "File Name",
                    "Insert the file name",
                    Some(HeaderFooterField::FileName),
                ),
                (
                    "File Path",
                    "Insert the file path",
                    Some(HeaderFooterField::FilePath),
                ),
                (
                    "Saved Date",
                    "Insert the date the file was saved",
                    Some(HeaderFooterField::SavedDate),
                ),
            ] {
                if button(ui, Tool::text(label), hint) {
                    actions.push(field.map_or(ToolbarAction::PageXOfY, ToolbarAction::Field));
                }
            }
            chrome::bar_divider(ui);
            if button(
                ui,
                Tool::text("+ Text"),
                "Type text at the crosshair (Ctrl+T)",
            ) {
                actions.push(ToolbarAction::Text);
            }
            if button(
                ui,
                Tool::text("+ Math"),
                "Type math at the crosshair (Ctrl+M)",
            ) {
                actions.push(ToolbarAction::Math);
            }
            if button(
                ui,
                Tool::text("+ Image"),
                "Insert an image at the crosshair",
            ) {
                actions.push(ToolbarAction::Image);
            }
            chrome::bar_divider(ui);
            ui.add_enabled_ui(text_target, |ui| {
                ribbon::font_fields(ui, Some(&format), &mut |action| {
                    actions.push(ToolbarAction::Format(action));
                });
                for (label, selected, hint, action) in [
                    (
                        "B",
                        format.bold,
                        "Bold (Ctrl+B)",
                        TextFormatAction::ToggleBold,
                    ),
                    (
                        "I",
                        format.italic,
                        "Italic (Ctrl+I)",
                        TextFormatAction::ToggleItalic,
                    ),
                    (
                        "U",
                        format.underline,
                        "Underline (Ctrl+U)",
                        TextFormatAction::ToggleUnderline,
                    ),
                ] {
                    if button(ui, Tool::text(label).selected(selected), hint) {
                        actions.push(ToolbarAction::Format(action));
                    }
                }
                ui.menu_button("Color", |ui| {
                    if let Some(choice) = color_swatch_picker(
                        ui,
                        "header_footer_color_grid",
                        TEXT_COLOR_PALETTE,
                        "Automatic",
                        format.color.as_deref(),
                        "Automatic",
                        "Automatic (default text color)",
                    ) {
                        actions.push(ToolbarAction::Format(TextFormatAction::SetColor(choice)));
                        ui.close();
                    }
                })
                .response
                .on_hover_text("Text color");
            });
            ui.add_enabled_ui(can_align, |ui| {
                chrome::segmented(ui, |ui| {
                    for (icon, label, alignment) in [
                        (Icon::TextLeft, "Align left", TextAlignment::Left),
                        (Icon::TextCenter, "Align center", TextAlignment::Center),
                        (Icon::TextRight, "Align right", TextAlignment::Right),
                    ] {
                        let selected = text_target && format.alignment == alignment;
                        if button(
                            ui,
                            Tool::new(icon, label).icon_only().selected(selected),
                            "Align between the page margins",
                        ) {
                            actions.push(ToolbarAction::Format(TextFormatAction::SetAlignment(
                                alignment,
                            )));
                        }
                    }
                });
            });
        });
        for action in actions {
            self.run_header_footer_toolbar(action);
        }
        if !settings_active {
            self.commit_header_footer_settings();
        }
    }

    fn run_header_footer_toolbar(&mut self, action: ToolbarAction) {
        match action {
            ToolbarAction::Field(field) => {
                self.insert_header_footer_field(field);
            }
            ToolbarAction::PageXOfY => {
                self.insert_header_footer_page_x_of_y();
            }
            ToolbarAction::Text => {
                self.begin_header_footer_item(HeaderFooterItemEditor::new_text());
            }
            ToolbarAction::Math => {
                self.ensure_header_footer_math();
            }
            ToolbarAction::Image => self.insert_header_footer_image_with_dialog(),
            ToolbarAction::Format(action) => {
                self.format_header_footer(&action);
            }
            ToolbarAction::Slot(band, first_page) => {
                self.begin_header_footer_edit_for_slot(band, first_page);
            }
            ToolbarAction::DifferentFirstPage(different) => {
                self.set_different_first_page(different);
            }
            ToolbarAction::StartingPage(number) => {
                self.start_header_footer_settings();
                self.document.worksheet.header_footer.starting_page_number = number;
            }
            ToolbarAction::TotalPagesOffset(offset) => {
                self.start_header_footer_settings();
                self.document.worksheet.header_footer.total_pages_offset = offset;
            }
            ToolbarAction::Close => {
                if self.leave_header_footer_item() {
                    self.close_header_footer_edit();
                }
            }
        }
    }

    fn start_header_footer_settings(&mut self) {
        if self.header_footer_settings_before.is_none() {
            self.flush_editor_journal();
            self.header_footer_settings_before = Some(self.capture_snapshot());
        }
    }

    // ----- Whole slots -------------------------------------------------

    /// Replace one regular header/footer band's items as a structural undo step.
    pub fn set_header_footer_items(
        &mut self,
        band: HeaderFooterBand,
        items: Vec<HeaderFooterItem>,
    ) -> bool {
        self.set_header_footer_slot_items(band, false, items)
    }

    /// Replace one header/footer slot's items as a structural undo step.
    pub fn set_header_footer_slot_items(
        &mut self,
        band: HeaderFooterBand,
        first_page: bool,
        items: Vec<HeaderFooterItem>,
    ) -> bool {
        self.finish_editing();
        self.flush_editor_journal();
        let before = self.capture_snapshot();
        *slot_items_mut(&mut self.document.worksheet.header_footer, band, first_page) = items;
        let changed = self.finish_structural("edit header/footer", before);
        self.reload_header_footer_edit();
        changed
    }
}
