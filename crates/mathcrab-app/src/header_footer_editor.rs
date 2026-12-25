//! State of editing headers and footers in place on the page.
//!
//! # Reference source
//!
//! - `managed/Ptc.Controls.Worksheet`: headers and footers are whiteboards with
//!   half the worksheet's grid cell, whose content starts at a small margin
//!   from the page corner and whose default insertion point is one cell down.
//! - `HandleDoubleClick`: a double click in a margin activates that header or
//!   footer with the insertion point under the pointer; a double click on the
//!   page body returns to the worksheet.
//!
//! One item is edited at a time through a [`RichTextEditor`]. Dynamic fields
//! are single private characters there, so the caret, selection and Backspace
//! treat a field as one unit; [`HeaderFooterFieldMeasurer`] measures them as
//! the value they show. Everything here is toolkit-free.

use std::borrow::Cow;

use mathcrab_core::{Expr, Statement};
use mathcrab_document::{
    HeaderFooterContent, HeaderFooterField, HeaderFooterItem, HeaderFooterRichText,
    HeaderFooterRun, HeaderFooterRunContent, HeaderFooterSet, InlineNode, Page, Paragraph,
    ParagraphStyle, Position, RichTextDocument, Size, TextAlignment, TextRunStyle, is_us_paper,
};

use crate::page_grid::standard_cell_pt;
use crate::page_presentation::{
    HEADER_FOOTER_FIELDS, HeaderFooterBand, HeaderFooterContext, HeaderFooterEntry,
    HeaderFooterEntryKind, HeaderFooterMathStyles,
};
use crate::render_bridge::Rect;
use crate::rich_text_editor::{EmbeddedMathMetrics, RichTextEditor, RichTextMeasurer, RunFont};

/// The alignment grid shown in a band, in band-local points.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BandGrid {
    /// First grid point (Mathcad's header/footer margins).
    pub origin: Position,
    /// Distance between grid points: half a square of the page.
    pub step: f32,
    /// Steps between two stronger grid points.
    pub major: usize,
}

impl BandGrid {
    /// Grid of the bands of `page`.
    pub fn new(page: Page) -> Self {
        Self {
            origin: Position { x: 18.0, y: 9.0 },
            step: standard_cell_pt(page) / 2.0,
            major: if is_us_paper(page) { 5 } else { 4 },
        }
    }

    /// Mathcad's default insertion point of a header or footer.
    pub fn insertion_point(self) -> Position {
        Position {
            x: self.origin.x,
            y: self.origin.y + self.step,
        }
    }

    /// Nearest grid point.
    pub fn snap(self, position: Position) -> Position {
        Position {
            x: self.snap_x(position.x),
            y: self.origin.y + self.steps(position.y - self.origin.y).round() * self.step,
        }
    }

    /// Nearest grid column.
    pub fn snap_x(self, x: f32) -> f32 {
        self.origin.x + self.steps(x - self.origin.x).round() * self.step
    }

    /// First grid column well to the right of `x`.
    pub fn column_after(self, x: f32) -> f32 {
        self.origin.x + (self.steps(x - self.origin.x) + 0.3).ceil() * self.step
    }

    fn steps(self, length: f32) -> f32 {
        length / self.step
    }
}

/// Smallest width or height an image can be resized to, in points.
pub const MIN_HEADER_FOOTER_IMAGE_PT: f32 = 6.0;

/// First of the private characters standing for fields while editing. These
/// are Unicode noncharacters, which never occur in interchanged text.
const FIRST_FIELD_CHAR: u32 = 0xFDD0;

/// Character standing for `field` in an edited item.
pub fn field_char(field: HeaderFooterField) -> char {
    let index = HEADER_FOOTER_FIELDS
        .iter()
        .position(|candidate| *candidate == field)
        .unwrap_or(0) as u32;
    char::from_u32(FIRST_FIELD_CHAR + index).unwrap_or(' ')
}

/// Field a character of an edited item stands for.
pub fn char_field(ch: char) -> Option<HeaderFooterField> {
    let index = u32::from(ch).checked_sub(FIRST_FIELD_CHAR)?;
    HEADER_FOOTER_FIELDS.get(index as usize).copied()
}

/// Replace field characters by the values shown on one page.
pub fn expand_fields<'a>(text: &'a str, context: &HeaderFooterContext) -> Cow<'a, str> {
    if !text.contains(|ch| char_field(ch).is_some()) {
        return Cow::Borrowed(text);
    }
    let mut expanded = String::with_capacity(text.len());
    for ch in text.chars() {
        match char_field(ch) {
            Some(field) => expanded.push_str(&context.field_value(field)),
            None => expanded.push(ch),
        }
    }
    Cow::Owned(expanded)
}

fn without_field_chars(text: &str) -> String {
    text.chars()
        .filter(|ch| char_field(*ch).is_none() && *ch != '\r')
        .collect()
}

/// Measurer that gives field characters the width of their value.
pub struct HeaderFooterFieldMeasurer<'a> {
    /// Measurer of the drawing surface.
    pub inner: &'a dyn RichTextMeasurer,
    /// Field values of the page being edited.
    pub context: &'a HeaderFooterContext,
}

impl std::fmt::Debug for HeaderFooterFieldMeasurer<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HeaderFooterFieldMeasurer")
            .field("context", &self.context)
            .finish_non_exhaustive()
    }
}

impl RichTextMeasurer for HeaderFooterFieldMeasurer<'_> {
    fn measure_text(&self, text: &str, font: &RunFont<'_>) -> f32 {
        self.inner
            .measure_text(&expand_fields(text, self.context), font)
    }

    fn measure_embedded_math(
        &self,
        statement: &Statement,
        result_text: Option<&str>,
        base_font_size: f32,
    ) -> EmbeddedMathMetrics {
        self.inner
            .measure_embedded_math(statement, result_text, base_font_size)
    }
}

/// Id of the only math node of a standalone math item.
const MATH_ITEM_ID: u64 = 0;

fn placeholder_statement() -> Statement {
    Statement::Evaluate(Expr::Number(0.0))
}

/// Text or math of one header/footer item being edited in place.
#[derive(Debug, Clone, PartialEq)]
pub struct HeaderFooterItemEditor {
    editor: RichTextEditor,
    /// The item is one standalone math statement.
    math_item: bool,
    /// Styles of math runs, which embedded math nodes do not carry.
    math_styles: HeaderFooterMathStyles,
    /// Newly inserted math that never held a complete statement.
    unfilled: Option<u64>,
    /// Keep the paragraph form even when its content is plain.
    keep_rich: bool,
}

impl HeaderFooterItemEditor {
    /// Editor of a new, empty text item.
    pub fn new_text() -> Self {
        Self {
            editor: RichTextEditor::new(RichTextDocument::default()),
            math_item: false,
            math_styles: HeaderFooterMathStyles::new(),
            unfilled: None,
            keep_rich: false,
        }
    }

    /// Editor of a new math item with an empty placeholder.
    pub fn new_math() -> Self {
        let mut item = Self::new_text();
        item.math_item = true;
        item.editor
            .insert_empty_embedded_math(MATH_ITEM_ID, placeholder_statement());
        item.unfilled = Some(MATH_ITEM_ID);
        item
    }

    /// Editor of existing items, which are merged into one when there are
    /// several. Images cannot be edited as text; `None` for them.
    pub fn from_items(items: &[&HeaderFooterItem]) -> Option<Self> {
        if let [item] = items
            && let HeaderFooterContent::Math(statement) = &item.content
        {
            let mut editor = Self::new_text();
            editor.math_item = true;
            editor
                .editor
                .insert_embedded_math(MATH_ITEM_ID, statement.clone());
            editor
                .editor
                .enter_embedded_math_edit_from_statement(MATH_ITEM_ID, false);
            return Some(editor);
        }
        let mut alignment = TextAlignment::Left;
        let mut keep_rich = items.len() > 1;
        let mut runs: Vec<HeaderFooterRun> = Vec::new();
        for item in items {
            let content = match &item.content {
                HeaderFooterContent::Text(text) => HeaderFooterRunContent::Text(text.clone()),
                HeaderFooterContent::Field(field) => HeaderFooterRunContent::Field(*field),
                HeaderFooterContent::Math(statement) => {
                    HeaderFooterRunContent::Math(statement.clone())
                }
                HeaderFooterContent::RichText(rich) => {
                    alignment = rich.alignment;
                    keep_rich = true;
                    runs.extend(rich.runs.iter().cloned());
                    continue;
                }
                HeaderFooterContent::Image(_) => return None,
            };
            runs.push(HeaderFooterRun {
                content,
                style: TextRunStyle::default(),
            });
        }
        let mut math_styles = HeaderFooterMathStyles::new();
        let mut paragraphs = vec![Vec::new()];
        for (index, run) in runs.into_iter().enumerate() {
            let text = match run.content {
                HeaderFooterRunContent::Text(text) => without_field_chars(&text),
                HeaderFooterRunContent::Field(field) => field_char(field).to_string(),
                HeaderFooterRunContent::Math(statement) => {
                    let id = index as u64;
                    math_styles.insert(id, (statement.clone(), run.style));
                    if let Some(inlines) = paragraphs.last_mut() {
                        inlines.push(InlineNode::EmbeddedMath {
                            id,
                            statement,
                            display_only: false,
                        });
                    }
                    continue;
                }
            };
            for (line, text) in text.split('\n').enumerate() {
                if line > 0 {
                    paragraphs.push(Vec::new());
                }
                if !text.is_empty()
                    && let Some(inlines) = paragraphs.last_mut()
                {
                    inlines.push(InlineNode::Run {
                        text: text.to_string(),
                        style: run.style.clone(),
                    });
                }
            }
        }
        let style = ParagraphStyle {
            alignment,
            ..ParagraphStyle::default()
        };
        let mut editor = RichTextEditor::new(RichTextDocument::new(
            paragraphs
                .into_iter()
                .map(|inlines| Paragraph::new(style, inlines))
                .collect(),
        ));
        editor.move_document_end(false);
        Some(Self {
            editor,
            math_item: false,
            math_styles,
            unfilled: None,
            keep_rich,
        })
    }

    /// Text editor holding the item.
    pub fn rich(&self) -> &RichTextEditor {
        &self.editor
    }

    /// Mutable text editor holding the item, for caret and selection changes.
    pub fn rich_mut(&mut self) -> &mut RichTextEditor {
        &mut self.editor
    }

    /// Whether this is a standalone math item.
    pub fn is_math_item(&self) -> bool {
        self.math_item
    }

    /// Whether keystrokes currently go to a math expression.
    pub fn editing_math(&self) -> bool {
        self.editor.embedded_edit().is_some()
    }

    /// Styles of the item's math runs.
    pub fn math_styles(&self) -> HeaderFooterMathStyles {
        self.editor
            .document()
            .embedded_math()
            .map(|math| {
                let style = self
                    .math_styles
                    .get(&math.id)
                    .map(|(_, style)| style.clone())
                    .unwrap_or_default();
                (math.id, (math.statement.clone(), style))
            })
            .collect()
    }

    /// Common alignment of the item's paragraphs.
    pub fn alignment(&self) -> TextAlignment {
        self.editor
            .document()
            .paragraphs
            .first()
            .map_or(TextAlignment::Left, |paragraph| paragraph.style.alignment)
    }

    /// Align every paragraph of the item.
    pub fn set_alignment(&mut self, alignment: TextAlignment) -> bool {
        if self.math_item || self.alignment() == alignment {
            return false;
        }
        let selection = self.editor.selection();
        self.editor.select_all();
        let changed = self.editor.set_alignment(alignment);
        self.editor.set_selection(selection.anchor, selection.focus);
        changed
    }

    /// Insert literal text at the caret.
    pub fn insert_text(&mut self, text: &str) -> bool {
        self.editor.insert_text(&without_field_chars(text))
    }

    /// Insert a dynamic field at the caret.
    pub fn insert_field(&mut self, field: HeaderFooterField) -> bool {
        self.editor.insert_text(&field_char(field).to_string())
    }

    /// Insert an empty math expression at the caret and start editing it.
    pub fn insert_math(&mut self) -> bool {
        if self.editing_math() {
            return false;
        }
        let id = self.editor.next_embedded_math_id();
        self.unfilled = Some(id);
        self.editor
            .insert_empty_embedded_math(id, placeholder_statement())
    }

    /// Selected text with fields replaced by their values.
    pub fn selected_text(&self, context: &HeaderFooterContext) -> Option<String> {
        let text = if self.editing_math() {
            self.editor.embedded_selected_source()
        } else {
            self.editor.copy_selection()
        }?;
        Some(expand_fields(&text, context).into_owned())
    }

    /// Note that math holds a complete statement once it does.
    fn refresh_unfilled(&mut self) {
        if let Some(edit) = self.editor.embedded_edit()
            && self.unfilled == Some(edit.id)
            && edit.editor.to_statement().is_some()
        {
            self.unfilled = None;
        }
    }

    /// Why the math being edited is not usable yet; `None` when it is.
    pub fn math_error(&self) -> Option<&'static str> {
        let edit = self.editor.embedded_edit()?;
        if edit.editor.to_statement().is_some() {
            return None;
        }
        Some(
            if edit.source().trim().is_empty() || self.is_empty_new_math() {
                "The math is empty"
            } else {
                "The math is not complete"
            },
        )
    }

    /// Whether the math being edited is a new, untouched placeholder.
    pub fn is_empty_new_math(&self) -> bool {
        self.editing_empty_math() && self.unfilled == self.editor.active_embedded_math_id()
    }

    fn editing_empty_math(&self) -> bool {
        use crate::struct_editor::{MathEditNode, MathEditStmt};
        self.editor.embedded_edit().is_some_and(|edit| {
            matches!(
                edit.editor.stmt(),
                MathEditStmt::Bare(MathEditNode::Placeholder)
            )
        })
    }

    /// Whether the item holds nothing at all.
    pub fn is_blank(&self) -> bool {
        if self.math_item {
            self.editing_empty_math()
        } else {
            self.editor.is_blank()
        }
    }

    /// Leave the math being edited.
    ///
    /// Incomplete math is refused unless `force` is set; then it returns to its
    /// last complete statement, or disappears when it never had one.
    pub fn finish_math(&mut self, force: bool) -> Result<(), &'static str> {
        self.refresh_unfilled();
        let Some(id) = self.editor.active_embedded_math_id() else {
            return Ok(());
        };
        if let Some(error) = self.math_error() {
            if !force && !self.is_empty_new_math() {
                return Err(error);
            }
            let last_valid = self
                .editor
                .embedded_edit()
                .map(|edit| edit.last_valid_statement().clone());
            self.editor.commit_embedded_edit();
            if self.unfilled.take() == Some(id) {
                self.editor.backspace();
            } else if let Some(statement) = last_valid {
                self.editor.set_embedded_math_statement(id, statement);
            }
        } else {
            self.editor.commit_embedded_edit();
        }
        Ok(())
    }

    /// Content for the document, or `None` while the item shows nothing.
    pub fn content(&mut self) -> Option<HeaderFooterContent> {
        self.refresh_unfilled();
        let document = self.editor.document();
        if self.math_item {
            let math = document.embedded_math().next()?;
            return (self.unfilled != Some(math.id))
                .then(|| HeaderFooterContent::Math(math.statement.clone()));
        }
        let mut runs: Vec<HeaderFooterRun> = Vec::new();
        let push_text = |runs: &mut Vec<HeaderFooterRun>, text: &str, style: &TextRunStyle| {
            if text.is_empty() {
                return;
            }
            if let Some(HeaderFooterRun {
                content: HeaderFooterRunContent::Text(previous),
                style: previous_style,
            }) = runs.last_mut()
                && previous_style == style
            {
                previous.push_str(text);
                return;
            }
            runs.push(HeaderFooterRun {
                content: HeaderFooterRunContent::Text(text.to_string()),
                style: style.clone(),
            });
        };
        let mut last_style = TextRunStyle::default();
        for (line, paragraph) in document.paragraphs.iter().enumerate() {
            if line > 0 {
                push_text(&mut runs, "\n", &last_style);
            }
            for inline in &paragraph.inlines {
                match inline {
                    InlineNode::Run { text, style } => {
                        last_style = style.clone();
                        let mut rest = text.as_str();
                        while let Some((at, ch)) = rest
                            .char_indices()
                            .find(|(_, ch)| char_field(*ch).is_some())
                        {
                            push_text(&mut runs, &rest[..at], style);
                            if let Some(field) = char_field(ch) {
                                runs.push(HeaderFooterRun {
                                    content: HeaderFooterRunContent::Field(field),
                                    style: style.clone(),
                                });
                            }
                            rest = &rest[at + ch.len_utf8()..];
                        }
                        push_text(&mut runs, rest, style);
                    }
                    InlineNode::EmbeddedMath { id, statement, .. } => {
                        if self.unfilled != Some(*id) {
                            runs.push(HeaderFooterRun {
                                content: HeaderFooterRunContent::Math(statement.clone()),
                                style: self
                                    .math_styles
                                    .get(id)
                                    .map(|(_, style)| style.clone())
                                    .unwrap_or_default(),
                            });
                        }
                    }
                    InlineNode::Hyperlink { runs: links, .. } => {
                        for link in links {
                            push_text(&mut runs, &link.text, &link.style);
                        }
                    }
                }
            }
        }
        let shows_something = runs.iter().any(|run| match &run.content {
            HeaderFooterRunContent::Text(text) => !text.trim().is_empty(),
            HeaderFooterRunContent::Field(_) | HeaderFooterRunContent::Math(_) => true,
        });
        if !shows_something {
            return None;
        }
        let alignment = self.alignment();
        if !self.keep_rich
            && alignment == TextAlignment::Left
            && let [run] = runs.as_slice()
            && run.style == TextRunStyle::default()
        {
            match &run.content {
                HeaderFooterRunContent::Text(text) => {
                    return Some(HeaderFooterContent::Text(text.clone()));
                }
                HeaderFooterRunContent::Field(field) => {
                    return Some(HeaderFooterContent::Field(*field));
                }
                HeaderFooterRunContent::Math(_) => {}
            }
        }
        Some(HeaderFooterContent::RichText(HeaderFooterRichText {
            alignment,
            runs,
        }))
    }

    /// Change the style of the item's math runs together with its text.
    pub fn update_math_styles(&mut self, mut update: impl FnMut(&mut TextRunStyle)) {
        let mut styles = self.math_styles();
        for (_, style) in styles.values_mut() {
            update(style);
        }
        self.math_styles = styles;
    }
}

/// The item open for typing.
#[derive(Debug, Clone, PartialEq)]
pub struct HeaderFooterItemEdit {
    /// Slot items being edited. Empty until a new item has content; several
    /// when flowing items share a line, until the first change merges them.
    pub items: Vec<usize>,
    /// Position of the item; `None` while it flows.
    pub position: Option<Position>,
    /// Explicit box of the item.
    pub size: Option<Size>,
    /// Text and math being edited.
    pub editor: HeaderFooterItemEditor,
}

/// Editing state of the header or footer being edited on the page.
#[derive(Debug, Clone, PartialEq)]
pub struct HeaderFooterEditor {
    /// Band being edited.
    pub band: HeaderFooterBand,
    /// Whether the first-page variant is being edited.
    pub first_page: bool,
    /// Page whose band is highlighted.
    pub page: usize,
    /// Band-local corner where new content goes.
    pub crosshair: Option<Position>,
    /// Slot item that is selected.
    pub selected: Option<usize>,
    /// Item open for typing.
    pub edit: Option<HeaderFooterItemEdit>,
    /// Message about the item being edited, such as incomplete math.
    pub notice: Option<String>,
}

impl HeaderFooterEditor {
    /// Start editing a band with the insertion point at its default place.
    pub fn new(band: HeaderFooterBand, first_page: bool, page: usize, grid: BandGrid) -> Self {
        Self {
            band,
            first_page,
            page,
            crosshair: Some(grid.insertion_point()),
            selected: None,
            edit: None,
            notice: None,
        }
    }

    /// Tab label of the band, such as `First Page Header`.
    pub fn label(&self) -> &'static str {
        match (self.first_page, self.band) {
            (false, HeaderFooterBand::Header) => "Header",
            (false, HeaderFooterBand::Footer) => "Footer",
            (true, HeaderFooterBand::Header) => "First page header",
            (true, HeaderFooterBand::Footer) => "First page footer",
        }
    }

    /// Items of the slot being edited.
    pub fn items<'a>(&self, set: &'a HeaderFooterSet) -> &'a [HeaderFooterItem] {
        slot_items(set, self.band, self.first_page)
    }

    /// Write the item being edited into its slot, creating, merging or
    /// removing slot items as needed. Returns whether the slot changed.
    pub fn sync_edit(&mut self, set: &mut HeaderFooterSet) -> bool {
        let Some(edit) = &mut self.edit else {
            return false;
        };
        let items = slot_items_mut(set, self.band, self.first_page);
        let Some(content) = edit.editor.content() else {
            let removed = !edit.items.is_empty();
            remove_items(items, &edit.items);
            edit.items.clear();
            self.selected = None;
            return removed;
        };
        let next = HeaderFooterItem {
            content,
            position: edit.position,
            size: edit.size,
        };
        let adds_first_page_content = self.first_page && !set.different_first_page;
        let items = slot_items_mut(set, self.band, self.first_page);
        let changed = match edit.items.first().copied() {
            Some(first) if first < items.len() => {
                if edit.items.len() == 1 && items[first] == next {
                    false
                } else {
                    items[first] = next;
                    let rest = edit.items.split_off(1);
                    remove_items(items, &rest);
                    true
                }
            }
            _ => {
                items.push(next);
                edit.items = vec![items.len() - 1];
                true
            }
        };
        self.selected = edit.items.first().copied();
        if changed && adds_first_page_content {
            set.different_first_page = true;
        }
        changed
    }
}

/// Items of one header/footer slot.
pub fn slot_items(
    set: &HeaderFooterSet,
    band: HeaderFooterBand,
    first_page: bool,
) -> &[HeaderFooterItem] {
    match (band, first_page) {
        (HeaderFooterBand::Header, false) => &set.header,
        (HeaderFooterBand::Footer, false) => &set.footer,
        (HeaderFooterBand::Header, true) => &set.first_page_header,
        (HeaderFooterBand::Footer, true) => &set.first_page_footer,
    }
}

/// Mutable items of one header/footer slot.
pub fn slot_items_mut(
    set: &mut HeaderFooterSet,
    band: HeaderFooterBand,
    first_page: bool,
) -> &mut Vec<HeaderFooterItem> {
    match (band, first_page) {
        (HeaderFooterBand::Header, false) => &mut set.header,
        (HeaderFooterBand::Footer, false) => &mut set.footer,
        (HeaderFooterBand::Header, true) => &mut set.first_page_header,
        (HeaderFooterBand::Footer, true) => &mut set.first_page_footer,
    }
}

/// Remove the items at `indices`, in any order.
pub fn remove_items(items: &mut Vec<HeaderFooterItem>, indices: &[usize]) {
    let mut sorted = indices.to_vec();
    sorted.sort_unstable();
    sorted.dedup();
    for index in sorted.into_iter().rev() {
        if index < items.len() {
            items.remove(index);
        }
    }
}

/// Give every flowing entry of a slot the position it is drawn at, so moving
/// one item leaves the others where they are. Items sharing a line become one
/// paragraph. Returns the slot index of each entry afterwards.
pub fn freeze_entries(
    items: &mut Vec<HeaderFooterItem>,
    entries: &[HeaderFooterEntry],
    band: &Rect,
) -> Vec<usize> {
    let mut merged = Vec::new();
    for entry in entries.iter().filter(|entry| entry.flowing) {
        let sources: Vec<&HeaderFooterItem> = entry
            .items
            .iter()
            .filter_map(|index| items.get(*index))
            .collect();
        let content = match sources.as_slice() {
            [] => continue,
            [item] => match &item.content {
                HeaderFooterContent::Image(image) => {
                    let mut image = image.clone();
                    image.display_width = entry.rect.width;
                    image.display_height = entry.rect.height;
                    HeaderFooterContent::Image(image)
                }
                content => content.clone(),
            },
            sources => match HeaderFooterItemEditor::from_items(sources)
                .and_then(|mut editor| editor.content())
            {
                Some(content) => content,
                None => continue,
            },
        };
        let (position, size) = box_of_entry(entry, band);
        items[entry.items[0]] = HeaderFooterItem {
            content,
            position: Some(position),
            size,
        };
        merged.extend_from_slice(&entry.items[1..]);
    }
    remove_items(items, &merged);
    entries
        .iter()
        .map(|entry| {
            let first = entry.items.first().copied().unwrap_or(0);
            first - merged.iter().filter(|removed| **removed < first).count()
        })
        .collect()
}

/// Position and box that keep an entry looking the same once it is placed.
/// A box and wrapped text keep their width; a single line only needs its
/// corner.
pub fn box_of_entry(entry: &HeaderFooterEntry, band: &Rect) -> (Position, Option<Size>) {
    let wrapped = entry.kind == HeaderFooterEntryKind::Text && (entry.boxed || entry.lines > 1);
    let left = if wrapped {
        entry.origin.x
    } else {
        entry.rect.x
    };
    (
        Position {
            x: left - band.x,
            y: entry.rect.y - band.y,
        },
        wrapped.then_some(Size {
            width: entry.wrap_width,
            height: entry.rect.height,
        }),
    )
}

/// Keep a `size` box at `position` inside a band.
pub fn keep_in_band(position: Position, size: (f32, f32), band: (f32, f32)) -> Position {
    Position {
        x: position.x.min(band.0 - size.0).max(0.0),
        y: position.y.min(band.1 - size.1).max(0.0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::page_presentation::HEADER_FOOTER_FONT_SIZE_PT;
    use crate::rich_text_editor::{
        DeterministicRichTextMeasurer, RichTextLayoutOptions, layout_rich_text,
    };
    use crate::struct_editor::MathEditAction;

    fn context() -> HeaderFooterContext {
        HeaderFooterContext::new(
            &HeaderFooterSet::default(),
            0,
            12,
            "beam.mcrab",
            ".../beam.mcrab",
            "2026-12-23",
        )
    }

    fn grid() -> BandGrid {
        BandGrid::new(Page::default())
    }

    fn typing(set: &mut HeaderFooterSet, first_page: bool) -> HeaderFooterEditor {
        let mut mode = HeaderFooterEditor::new(HeaderFooterBand::Header, first_page, 0, grid());
        mode.edit = Some(HeaderFooterItemEdit {
            items: Vec::new(),
            position: Some(Position { x: 90.0, y: 30.0 }),
            size: None,
            editor: HeaderFooterItemEditor::new_text(),
        });
        assert!(!mode.sync_edit(set), "an empty item is not stored");
        mode
    }

    fn editor(mode: &mut HeaderFooterEditor) -> &mut HeaderFooterItemEditor {
        &mut mode.edit.as_mut().unwrap().editor
    }

    #[test]
    fn fields_are_one_character_with_the_width_of_their_value() {
        let context = context();
        let mut item = HeaderFooterItemEditor::new_text();
        item.insert_text("of ");
        item.insert_field(HeaderFooterField::TotalPages);
        let measurer = HeaderFooterFieldMeasurer {
            inner: &DeterministicRichTextMeasurer,
            context: &context,
        };
        let layout = layout_rich_text(
            item.rich().document(),
            500.0,
            HEADER_FOOTER_FONT_SIZE_PT,
            &measurer,
            &RichTextLayoutOptions::default(),
        );
        let font = RunFont {
            family: None,
            size_pt: HEADER_FOOTER_FONT_SIZE_PT,
            bold: false,
            italic: false,
        };
        let caret = layout.caret_rect(
            item.rich().document(),
            item.rich().selection().focus,
            HEADER_FOOTER_FONT_SIZE_PT,
        );
        let expected = DeterministicRichTextMeasurer.measure_text("of 12", &font);
        assert!((caret.x - expected).abs() < 0.01);
        item.rich_mut().select_all();
        assert_eq!(item.selected_text(&context).as_deref(), Some("of 12"));
        item.rich_mut().move_document_end(false);
        item.rich_mut().backspace();
        assert_eq!(
            item.content(),
            Some(HeaderFooterContent::Text("of ".into()))
        );
    }

    #[test]
    fn typing_creates_updates_and_clears_one_slot_item() {
        let mut set = HeaderFooterSet::default();
        let mut mode = typing(&mut set, false);
        editor(&mut mode).insert_text("Page ");
        assert!(mode.sync_edit(&mut set));
        assert_eq!(set.header, [HeaderFooterItem::text("Page ").at(90.0, 30.0)]);
        editor(&mut mode).insert_field(HeaderFooterField::PageNumber);
        mode.sync_edit(&mut set);
        let HeaderFooterContent::RichText(rich) = &set.header[0].content else {
            panic!("rich text expected");
        };
        assert_eq!(rich.runs.len(), 2);
        assert_eq!(mode.selected, Some(0));
        editor(&mut mode).rich_mut().select_all();
        editor(&mut mode).rich_mut().backspace();
        assert!(mode.sync_edit(&mut set));
        assert!(set.header.is_empty());
    }

    #[test]
    fn content_round_trips_styles_fields_math_and_lines() {
        let bold = TextRunStyle {
            bold: true,
            ..TextRunStyle::default()
        };
        let run = |content| HeaderFooterRun {
            content,
            style: bold.clone(),
        };
        let content = HeaderFooterContent::RichText(HeaderFooterRichText {
            alignment: TextAlignment::Center,
            runs: vec![
                run(HeaderFooterRunContent::Text("a\nb ".into())),
                run(HeaderFooterRunContent::Field(HeaderFooterField::FileName)),
                run(HeaderFooterRunContent::Math(Statement::Evaluate(
                    Expr::Number(2.0),
                ))),
            ],
        });
        let item = HeaderFooterItem::from(content.clone());
        let mut editor = HeaderFooterItemEditor::from_items(&[&item]).unwrap();
        assert_eq!(editor.content(), Some(content));
        assert_eq!(editor.alignment(), TextAlignment::Center);
    }

    #[test]
    fn a_line_of_legacy_items_merges_when_it_changes() {
        let mut set = HeaderFooterSet {
            header: vec![
                HeaderFooterItem::text("Page "),
                HeaderFooterItem::text("placed").at(1.0, 2.0),
                HeaderFooterItem::field(HeaderFooterField::PageNumber),
            ],
            ..HeaderFooterSet::default()
        };
        let mut mode = HeaderFooterEditor::new(HeaderFooterBand::Header, false, 0, grid());
        mode.edit = Some(HeaderFooterItemEdit {
            items: vec![0, 2],
            position: None,
            size: None,
            editor: HeaderFooterItemEditor::from_items(&[&set.header[0], &set.header[2]]).unwrap(),
        });
        editor(&mut mode).insert_text("!");
        assert!(mode.sync_edit(&mut set));
        assert_eq!(set.header.len(), 2);
        let HeaderFooterContent::RichText(rich) = &set.header[0].content else {
            panic!("merged paragraph expected");
        };
        assert_eq!(rich.runs.len(), 3);
        assert_eq!(set.header[0].position, None);
    }

    #[test]
    fn math_is_stored_only_when_complete_and_never_dropped_silently() {
        let mut set = HeaderFooterSet::default();
        let mut mode = typing(&mut set, false);
        mode.edit.as_mut().unwrap().editor = HeaderFooterItemEditor::new_math();
        assert!(!mode.sync_edit(&mut set));
        editor(&mut mode).rich_mut().apply_embedded_math_text("x+");
        assert!(editor(&mut mode).math_error().is_some());
        assert!(editor(&mut mode).finish_math(false).is_err());
        assert!(editor(&mut mode).editing_math(), "the text stays open");
        editor(&mut mode).rich_mut().apply_embedded_math_text("1");
        assert!(mode.sync_edit(&mut set));
        assert!(matches!(
            set.header[0].content,
            HeaderFooterContent::Math(_)
        ));
        let complete = set.header[0].clone();
        // A forced exit returns to the last complete statement.
        editor(&mut mode)
            .rich_mut()
            .apply_embedded_math_action(MathEditAction::InsertChar('/'));
        assert!(editor(&mut mode).finish_math(true).is_ok());
        mode.sync_edit(&mut set);
        assert_eq!(set.header, [complete]);
        // Math that never was complete disappears.
        let mut empty = HeaderFooterItemEditor::new_math();
        assert!(empty.finish_math(false).is_ok());
        assert_eq!(empty.content(), None);
    }

    #[test]
    fn first_page_option_follows_added_content_only() {
        let mut set = HeaderFooterSet::default();
        let mut mode = typing(&mut set, true);
        assert!(!set.different_first_page);
        editor(&mut mode).insert_text("Cover");
        mode.sync_edit(&mut set);
        assert!(set.different_first_page);
        assert_eq!(set.first_page_header.len(), 1);
        assert_eq!(mode.label(), "First page header");
    }

    #[test]
    fn grid_snapping_starts_at_the_band_margin() {
        assert_eq!(
            grid().snap(Position { x: 26.0, y: 8.0 }),
            Position { x: 25.2, y: 9.0 }
        );
        assert_eq!(
            keep_in_band(Position { x: 600.0, y: -5.0 }, (40.0, 10.0), (612.0, 72.0)),
            Position { x: 572.0, y: 0.0 }
        );
    }
}
