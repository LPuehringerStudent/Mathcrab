//! Named text styles: the gallery on the Text tab, and the dialog that adds
//! and changes them.

use mathcrab_document::{
    MAX_TEXT_STYLE_NAME_BYTES, Paragraph, ParagraphStyle, TextStyle, TextStyles, Worksheet,
};

use super::chrome::{MenuRow, Tool, paint_icon, segmented, tool_menu};
use super::dialogs::{dialog, dialog_buttons, dialog_field, dialog_heading};
use super::menus::menu_heading;
use super::ribbon::{
    RibbonOutput, TextColor, alignment_choices, emphasis_tools, font_fields, hinted, row,
    style_fields, text_color_menu,
};
use super::text_format::TextTarget;
use super::*;

const GALLERY_WIDTH: f32 = 264.0;
const EDIT_WIDTH: f32 = 34.0;
const DIALOG_WIDTH: f32 = 440.0;
const PREVIEW: &str = "Text in this style";

/// A dialog the gallery asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum StyleRequest {
    /// Add a style that looks like the text at the cursor.
    New,
    Edit(NamedTextStyle),
}

/// The style being added or changed.
#[derive(Debug)]
pub(super) struct TextStyleDialog {
    /// The style that is changed, `None` for a new one.
    id: Option<NamedTextStyle>,
    name: String,
    /// Sample text that has the look the dialog shows.
    sample: RichTextEditor,
    error: Option<&'static str>,
    focus_name: bool,
}

impl TextStyleDialog {
    fn new(id: Option<NamedTextStyle>, style: &TextStyle) -> Self {
        Self {
            id,
            name: style.name.clone(),
            sample: sample(style, PREVIEW),
            error: None,
            focus_name: true,
        }
    }

    /// The style as the dialog shows it.
    fn style(&self, id: NamedTextStyle) -> TextStyle {
        let look = self.sample.current_format();
        TextStyle {
            id,
            name: self.name.trim().to_owned(),
            format: look.run_style(),
            alignment: look.alignment,
            list_kind: look.list_kind,
            indent_level: look.indent_level,
        }
    }
}

/// `text` in the look of `style`, all of it marked.
fn sample(style: &TextStyle, text: &str) -> RichTextEditor {
    let paragraph = Paragraph {
        style: ParagraphStyle {
            alignment: style.alignment,
            list_kind: style.list_kind,
            indent_level: style.indent_level,
            style_name: NamedTextStyle::Normal,
            left_indent_pt: 0.0,
            text_indent_pt: 0.0,
        },
        inlines: vec![InlineNode::Run {
            text: text.to_owned(),
            style: style.format.clone(),
        }],
    };
    let mut editor = RichTextEditor::new(RichTextDocument::new(vec![paragraph]));
    editor.select_all();
    editor
}

/// Paint text without math, starting at `origin`.
fn paint_text(painter: &egui::Painter, origin: Pos2, layout: &RichTextLayout, ink: Color32) {
    for line in &layout.lines {
        if let Some(marker) = &line.marker {
            let at = origin + Vec2::new(marker.x, line.baseline);
            let font = RunFont {
                family: None,
                size_pt: TEXT_FONT_SIZE,
                bold: true,
                italic: false,
            };
            paint_rich_text(painter, at, &marker.text, TEXT_FONT_SIZE, &font, ink);
        }
        for segment in &line.segments {
            let RichTextSegmentKind::Text { style, .. } = &segment.kind else {
                continue;
            };
            let at = origin + Vec2::new(segment.x, segment.baseline);
            let (size, width) = (segment.font_size, segment.visual_width());
            if let Some(fill) = style.highlight.as_deref().and_then(color32_from_html) {
                let min = at - Vec2::new(0.0, size * 0.95);
                let behind = egui::Rect::from_min_size(min, Vec2::new(width, size * 1.25));
                painter.rect_filled(behind, 0.0, fill);
            }
            let color = (style.color.as_deref())
                .and_then(color32_from_html)
                .unwrap_or_else(|| ink_on_color(style.highlight.as_deref(), ink));
            let font = RunFont {
                family: style.font_family.as_deref(),
                size_pt: size,
                bold: style.bold,
                italic: style.italic,
            };
            for (dx, chunk) in segment.justified_chunks() {
                paint_rich_text(painter, at + Vec2::new(dx, 0.0), chunk, size, &font, color);
            }
            let stroke = Stroke::new((size * 0.06).max(1.0), color);
            for (shown, dy) in [(style.underline, 0.13), (style.strikethrough, -0.28)] {
                if shown {
                    painter.hline(at.x..=at.x + width, at.y + size * dy, stroke);
                }
            }
        }
    }
}

fn layout_sample(editor: &RichTextEditor, painter: &egui::Painter, width: f32) -> RichTextLayout {
    let outcomes = std::collections::BTreeMap::new();
    layout_rich_region(
        editor.document(),
        &outcomes,
        width,
        painter,
        1.0,
        None,
        false,
    )
}

/// Menu with all styles, each written in its own look.
pub(super) fn style_menu(
    ui: &mut egui::Ui,
    styles: &TextStyles,
    current: Option<NamedTextStyle>,
    target: TextTarget,
    out: &mut RibbonOutput,
) {
    let shown = styles.get(current.unwrap_or_default());
    let tool = Tool::new(Icon::Paragraph, format!("Styles: {}", shown.name))
        .caption(&shown.name)
        .large();
    tool_menu(ui, tool, "Look of the whole paragraph", |ui| {
        ui.set_min_width(GALLERY_WIDTH);
        ui.spacing_mut().item_spacing.y = 2.0;
        menu_heading(
            ui,
            match (current, target) {
                (None, _) => "Select text to use a style",
                (Some(_), TextTarget::Blocks(_)) => "Style of the selected text",
                (Some(_), _) => "Style of the paragraph",
            },
        );
        egui::ScrollArea::vertical()
            .max_height(380.0)
            .show(ui, |ui| {
                for style in styles.all() {
                    let (apply, edit) = style_row(ui, &style, current);
                    if apply {
                        let action = TextFormatAction::SetNamedStyle(style.id, styles.clone());
                        out.text_actions.push(action);
                        ui.close();
                    }
                    if edit {
                        out.text_style = Some(StyleRequest::Edit(style.id));
                        ui.close();
                    }
                }
            });
        ui.separator();
        if ui
            .add(MenuRow::new(Some(Icon::Plus), "New style…", ""))
            .on_hover_text("Add a style that looks like the text at the cursor")
            .clicked()
        {
            out.text_style = Some(StyleRequest::New);
            ui.close();
        }
    });
}

/// Row of the gallery. Returns whether to use the style and whether to edit it.
fn style_row(
    ui: &mut egui::Ui,
    style: &TextStyle,
    current: Option<NamedTextStyle>,
) -> (bool, bool) {
    let palette = Palette::for_theme(ui.visuals().dark_mode);
    // Large text would make the menu taller than the window.
    let mut look = style.clone();
    let size = look.format.font_size.unwrap_or(DEFAULT_RICH_TEXT_FONT_SIZE);
    look.format.font_size = Some(size.clamp(10.0, 22.0));
    (look.alignment, look.indent_level) = (TextAlignment::Left, 0);
    let editor = sample(&look, &style.name);
    let layout = layout_sample(&editor, ui.painter(), f32::INFINITY);

    let height = (layout.height + 10.0).max(30.0);
    let (row, _) = ui.allocate_exact_size(Vec2::new(GALLERY_WIDTH, height), egui::Sense::hover());
    let (name, pencil) = (
        row.with_max_x(row.right() - EDIT_WIDTH),
        row.with_min_x(row.right() - EDIT_WIDTH),
    );
    let id = ui.scope_id().with(("text-style", style.id));
    let clickable = |enabled| match enabled {
        true => egui::Sense::click(),
        false => egui::Sense::hover(),
    };
    let apply = ui.interact(name, id, clickable(current.is_some()));
    let edit = ui.interact(pencil, id.with("edit"), egui::Sense::click());
    let selected = current == Some(style.id);
    apply.widget_info(|| {
        let role = egui::Role::Button;
        egui::WidgetInfo::selected(role, current.is_some(), selected, &style.name)
    });
    edit.widget_info(|| {
        let label = format!("Edit {}", style.name);
        egui::WidgetInfo::labeled(egui::Role::Button, true, label)
    });

    // Styles are made for paper, so the row is a piece of it in both themes.
    let painter = ui.painter().with_clip_rect(row.intersect(ui.clip_rect()));
    let border = if apply.has_focus() || (apply.hovered() && current.is_some()) {
        Stroke::new(1.5, palette.focus)
    } else if selected {
        Stroke::new(1.5, palette.icon_accent)
    } else {
        Stroke::new(1.0, palette.field_border)
    };
    painter.rect(name, 5.0, palette.page, border, StrokeKind::Inside);
    let origin = Pos2::new(name.left() + 10.0, name.center().y - layout.height / 2.0);
    let text = painter.with_clip_rect(name.shrink(3.0).intersect(painter.clip_rect()));
    paint_text(&text, origin, &layout, palette.ink);
    if edit.hovered() || edit.has_focus() {
        painter.rect_filled(pencil.shrink(2.0), 5.0, palette.tool_hover);
    }
    let center = pencil.center();
    paint_icon(
        &painter,
        Icon::Pencil,
        center,
        palette.icon_ink,
        palette.icon_accent,
    );
    let edit = edit.on_hover_text(format!("Edit “{}”", style.name));
    (apply.clicked() && current.is_some(), edit.clicked())
}

/// Emphasis, starting at the left edge of the dialog.
fn letter_tools(ui: &mut egui::Ui, look: &CurrentTextFormat, out: &mut RibbonOutput) {
    emphasis_tools(ui, Some(look), out);
    let tool = Tool::new(Icon::Strikethrough, "S")
        .icon_only()
        .selected(look.strikethrough);
    if hinted(ui, tool, "Strikethrough") {
        out.text_actions.push(TextFormatAction::ToggleStrikethrough);
    }
}

/// Lists and indentation, as icons without names.
fn list_tools(ui: &mut egui::Ui, look: &CurrentTextFormat, out: &mut RibbonOutput) {
    let list = |kind| (look.list_kind == kind, TextFormatAction::ToggleList(kind));
    for (icon, name, (selected, action)) in [
        (Icon::ListBullet, "Bulleted list", list(ListKind::Bullet)),
        (
            Icon::ListNumbered,
            "Numbered list",
            list(ListKind::Numbered),
        ),
        (
            Icon::IndentLess,
            "Move to the left",
            (false, TextFormatAction::DecreaseIndent),
        ),
        (
            Icon::IndentMore,
            "Move to the right",
            (false, TextFormatAction::IncreaseIndent),
        ),
    ] {
        let tool = Tool::new(icon, name).icon_only().selected(selected);
        if hinted(ui, tool, name) {
            out.text_actions.push(action);
        }
    }
}

impl MathcrabApp {
    pub(super) fn open_text_style_dialog(&mut self, request: StyleRequest) {
        let styles = &self.document.worksheet.text_styles;
        self.text_style_dialog = Some(match request {
            StyleRequest::Edit(id) => TextStyleDialog::new(Some(id), &styles.get(id)),
            StyleRequest::New => {
                let mut style = styles.get(NamedTextStyle::Normal);
                if let Some(look) = self.text_format(self.text_target()) {
                    // Text that leaves its look to its style shows that look.
                    style = styles.get(look.style_name);
                    let mut format = look.run_style();
                    style.complete(&mut format);
                    format.script = TextScript::Normal;
                    style.format = format;
                    style.alignment = look.alignment;
                    style.list_kind = look.list_kind;
                    style.indent_level = look.indent_level;
                }
                style.name = styles.free_name("My style");
                TextStyleDialog::new(None, &style)
            }
        });
    }

    pub(super) fn show_text_style_dialog(&mut self, ctx: &egui::Context) {
        let Some(state) = self.text_style_dialog.as_mut() else {
            return;
        };
        let added = state.id.is_none_or(|id| id.custom_id().is_some());
        let changed =
            (state.id).is_some_and(|id| self.document.worksheet.text_styles.is_changed(id));
        let title = match (state.id, added) {
            (None, _) => "New text style".to_owned(),
            (Some(_), true) => "Edit text style".to_owned(),
            (Some(_), false) => format!("Edit “{}”", state.name),
        };
        let mut out = RibbonOutput::default();
        let mut submitted = false;
        let mut remove = false;
        let (apply, cancel) = dialog(ctx, "text-style", &title, DIALOG_WIDTH, |ui| {
            // The names of built-in styles are the same everywhere.
            if added {
                dialog_heading(ui, "Name");
                let field = dialog_field(ui, &mut state.name, "Name of the style", DIALOG_WIDTH);
                if std::mem::take(&mut state.focus_name) {
                    field.request_focus();
                    super::menus::select_all(ui, field.id, &state.name);
                }
                if field.changed() {
                    state.error = None;
                }
                let enter = ui.input(|input| input.key_pressed(egui::Key::Enter));
                submitted = field.lost_focus() && enter;
                if let Some(error) = state.error {
                    ui.add_space(4.0);
                    let palette = Palette::for_theme(ui.visuals().dark_mode);
                    ui.colored_label(palette.status_error, error);
                }
                ui.add_space(12.0);
            }
            let look = state.sample.current_format();
            let fmt = Some(&look);
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    style_fields(ui, &Palette::for_theme(ui.visuals().dark_mode));
                    ui.set_width(DIALOG_WIDTH - 140.0);
                    dialog_heading(ui, "Letters");
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        font_fields(ui, fmt, DEFAULT_TEXT_FAMILY, &mut |action| {
                            out.text_actions.push(action)
                        });
                    });
                    ui.add_space(4.0);
                    row(ui, |ui| letter_tools(ui, &look, &mut out));
                });
                text_color_menu(ui, fmt, TextColor::Letters, &mut out);
                text_color_menu(ui, fmt, TextColor::Highlight, &mut out);
            });
            ui.add_space(8.0);
            dialog_heading(ui, "Paragraph");
            row(ui, |ui| {
                segmented(ui, |ui| alignment_choices(ui, fmt, true, true, &mut out));
                ui.add_space(8.0);
                list_tools(ui, &look, &mut out);
            });
            ui.add_space(12.0);
            dialog_heading(ui, "Preview");
            preview(ui, &state.sample);
            let action = if state.id.is_none() { "Create" } else { "Save" };
            let hint = "All text with this style changes along";
            dialog_buttons(ui, action, hint, |ui| {
                let (name, hint) = if added {
                    ("Delete style", "Its text becomes normal text")
                } else {
                    ("Original look", "Go back to the look the style came with")
                };
                if state.id.is_some() && (added || changed) {
                    remove = hinted(ui, Tool::text(name).dialog(), hint);
                }
            })
        });
        for action in out.text_actions {
            state.sample.apply_action(&action);
        }
        let popup = egui::Popup::is_any_open(ctx);
        let escape = !popup && ctx.input(|input| input.key_pressed(egui::Key::Escape));
        if cancel || escape {
            self.text_style_dialog = None;
        } else if remove {
            if let Some(id) = self.text_style_dialog.take().and_then(|state| state.id) {
                self.remove_text_style(id);
            }
        } else if apply || submitted {
            self.save_text_style();
        }
    }

    /// Take over what the dialog shows, unless its name can't be used.
    fn save_text_style(&mut self) {
        let Some(state) = self.text_style_dialog.as_mut() else {
            return;
        };
        let styles = &self.document.worksheet.text_styles;
        let name = state.name.trim();
        state.error = if name.is_empty() {
            Some("Enter a name")
        } else if name.len() > MAX_TEXT_STYLE_NAME_BYTES {
            Some("This name is too long")
        } else if styles.is_name_taken(name, state.id) {
            Some("There is already a style with this name")
        } else {
            None
        };
        if state.error.is_some() {
            state.focus_name = true;
            return;
        }
        let id = state.id.unwrap_or_else(|| styles.new_id(name));
        let style = state.style(id);
        let new = state.id.is_none();
        self.text_style_dialog = None;
        if new {
            self.add_text_style(style);
        } else {
            self.change_worksheet_text("edit text style", |sheet| sheet.set_text_style(style));
        }
    }

    /// Add `style` and use it for the text it was made from.
    fn add_text_style(&mut self, style: TextStyle) {
        let id = style.id;
        self.flush_editor_journal();
        let before = self.capture_snapshot();
        self.document.worksheet.text_styles.insert(style);
        self.finish_structural("add text style", before);
        if matches!(
            self.text_target(),
            TextTarget::Editing | TextTarget::Blocks(_)
        ) {
            let styles = self.document.worksheet.text_styles.clone();
            self.apply_text_format_action(TextFormatAction::SetNamedStyle(id, styles));
        }
    }

    fn remove_text_style(&mut self, id: NamedTextStyle) {
        let uses = self.document.worksheet.text_style_uses(id);
        self.change_worksheet_text("delete text style", |sheet| sheet.remove_text_style(id));
        if id.custom_id().is_some() && uses > 0 {
            let text = if uses == 1 {
                "paragraph is"
            } else {
                "paragraphs are"
            };
            self.status_notice = Some(format!("{uses} {text} normal text now"));
        }
    }

    /// Change styles, tags or something else that text blocks refer to, together
    /// with the text.
    pub(super) fn change_worksheet_text(
        &mut self,
        label: &str,
        change: impl FnOnce(&mut Worksheet),
    ) -> bool {
        self.finish_editing();
        self.flush_editor_journal();
        let before = self.capture_snapshot();
        let ids: Vec<u64> = (self.document.worksheet.regions().iter())
            .flat_map(|region| region.ids())
            .collect();
        // The editor may hold newer text than the worksheet.
        for &id in &ids {
            if let Some(document) = self.editor.region_rich_text_document(id).cloned() {
                self.set_text_block_document(id, document);
            }
        }
        change(&mut self.document.worksheet);
        for id in ids {
            let region = document_regions::find_region(&self.document.worksheet, id);
            if let Some(RegionKind::RichText(document)) = region.map(|region| &region.kind) {
                let document = document.clone();
                self.editor.register_rich_text_region(id, &document);
            }
        }
        self.finish_structural(label, before)
    }
}

/// The sample text on a piece of paper.
fn preview(ui: &mut egui::Ui, editor: &RichTextEditor) {
    let palette = Palette::for_theme(ui.visuals().dark_mode);
    let size = Vec2::new(DIALOG_WIDTH, 96.0);
    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    let painter = ui.painter().with_clip_rect(rect);
    let border = Stroke::new(1.0, palette.field_border);
    painter.rect(rect, 5.0, palette.page, border, StrokeKind::Inside);
    let layout = layout_sample(editor, &painter, rect.width() - 28.0);
    let top = (rect.height() - layout.height).max(16.0) / 2.0;
    let origin = rect.min + Vec2::new(14.0, top);
    paint_text(&painter, origin, &layout, palette.ink);
}
