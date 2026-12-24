//! Editing the expressions around a plot with the math editor of the
//! worksheet.

use super::*;
use crate::plot_fields::{FieldDraft, PlotFieldBox, is_empty};
use crate::struct_editor::EditCursor;

/// Plot expression being edited. Its content is the active math editor.
#[derive(Debug, Clone)]
pub(super) struct PlotFieldEdit {
    pub(super) region_id: u64,
    pub(super) field: PlotFieldId,
    before: DocumentSnapshot,
    /// Stored expression when the edit began.
    original: String,
    /// The same expression as the math editor writes it.
    opened: String,
    /// What the plot shows while the expression cannot be plotted.
    last_good: Option<mathcrab_plot::EvaluatedPlot>,
}

impl PlotFieldEdit {
    /// Expression to store for `editor`. Opening a field and leaving it again
    /// keeps the spelling it had.
    fn source(&self, editor: &StructEditor) -> String {
        let source = if is_empty(editor) {
            String::new()
        } else {
            editor.to_canonical_source()
        };
        if source == self.opened {
            self.original.clone()
        } else {
            source
        }
    }
}

/// Where the caret goes in a field that is entered from another one.
#[derive(Clone, Copy, PartialEq)]
enum CaretSide {
    Start,
    End,
}

impl MathcrabApp {
    /// Currently edited inline plot field `(region_id, field_id)`, if any.
    pub fn plot_field_editing(&self) -> Option<(u64, PlotFieldId)> {
        self.plot_field_edit
            .as_ref()
            .map(|edit| (edit.region_id, edit.field))
    }

    /// Region whose math is in the math editor: the plot of the expression
    /// being edited or the active math region.
    pub(super) fn math_region(&self) -> Option<u64> {
        self.plot_field_edit
            .as_ref()
            .map(|edit| edit.region_id)
            .or_else(|| self.editor.active_region())
    }

    /// Whether the edited plot expression is one of several that can be drawn
    /// in the same plot.
    fn editing_trace(&self) -> Option<(u64, usize)> {
        match self.plot_field_editing()? {
            (id, PlotFieldId::TraceY(index)) => Some((id, index)),
            _ => None,
        }
    }

    fn plot_region(&self, region_id: u64) -> Option<&PlotRegion> {
        match &self.document.worksheet.region(region_id)?.kind {
            RegionKind::Plot(plot) => Some(plot),
            _ => None,
        }
    }

    /// Begin editing one inline plot expression placeholder.
    pub fn begin_plot_field_edit(&mut self, region_id: u64, field: PlotFieldId) -> bool {
        let Some(plot) = self.plot_region(region_id) else {
            return false;
        };
        let original = plot_ui::field_value(plot, field);
        self.finish_plot_field_edit();
        if self.editor.is_editing() {
            self.finish_editing();
        }
        let editor = StructEditor::from_stored_source(&original);
        self.plot_field_edit = Some(PlotFieldEdit {
            region_id,
            field,
            before: self.capture_snapshot(),
            opened: if is_empty(&editor) {
                String::new()
            } else {
                editor.to_canonical_source()
            },
            original,
            last_good: None,
        });
        self.struct_editor = Some((region_id, editor));
        self.struct_select_all = false;
        self.active_slot_map = None;
        self.model.selected_region = Some(region_id);
        if let Some(page) = self.document.worksheet.region_page(region_id) {
            self.current_page = page;
        }
        if let PlotFieldId::TraceY(index) = field {
            self.plot_active_trace = index;
        }
        self.history.break_coalescing();
        self.refresh_edited_plot();
        true
    }

    /// Draw the edited plot with what is in the field right now.
    pub(super) fn refresh_edited_plot(&mut self) {
        let Some(edit) = &self.plot_field_edit else {
            return;
        };
        let Some((_, editor)) = &self.struct_editor else {
            return;
        };
        let names = self.defined_names_up_to(edit.region_id);
        let Some(index) = (self.sheet.regions.iter()).position(|r| r.id == edit.region_id) else {
            return;
        };
        let RegionDisplayKind::Plot { plot, render } = &self.sheet.regions[index].kind else {
            return;
        };
        let live = plot_ui::rearrange_plot(
            plot,
            render,
            edit.last_good.as_ref(),
            FieldDraft {
                id: edit.field,
                editor,
            },
            &|name| is_unit_symbol_in_scope(name, &names),
        );
        if let Some(edit) = &mut self.plot_field_edit {
            edit.last_good.clone_from(&live.evaluated);
        }
        if let RegionDisplayKind::Plot { render, .. } = &mut self.sheet.regions[index].kind {
            *render = live;
        }
    }

    /// Plot what has been typed as soon as it is complete.
    pub(super) fn sync_plot_field(&mut self) {
        let (Some(edit), Some((_, editor))) = (&self.plot_field_edit, &self.struct_editor) else {
            return;
        };
        let (region_id, field) = (edit.region_id, edit.field);
        let complete = is_empty(editor) || editor.to_statement().is_some();
        let source = edit.source(editor);
        let stored = (self.plot_region(region_id)).map(|plot| plot_ui::field_value(plot, field));
        if complete && stored.as_ref() != Some(&source) {
            self.store_plot_field(region_id, field, &source);
            self.document.mark_dirty();
        } else {
            self.refresh_edited_plot();
        }
    }

    fn store_plot_field(&mut self, region_id: u64, field: PlotFieldId, source: &str) {
        if let Some(region) = self.document.worksheet.region_mut(region_id)
            && let RegionKind::Plot(plot) = &mut region.kind
        {
            plot_ui::set_field_expression(plot, field, source);
        }
        self.structure_revision = self.structure_revision.wrapping_add(1);
        self.sync_sheet_if_needed();
    }

    /// Commit and close the active inline plot placeholder editor, recording
    /// one structural undo transaction when the value changed.
    pub fn finish_plot_field_edit(&mut self) -> bool {
        let Some(edit) = self.plot_field_edit.take() else {
            return false;
        };
        if let Some((_, editor)) = self.struct_editor.take() {
            self.store_plot_field(edit.region_id, edit.field, &edit.source(&editor));
        }
        self.struct_select_all = false;
        self.math_drag_anchor = None;
        self.finish_structural("edit plot expression", edit.before)
    }

    /// Programmatically set one inline plot expression field.
    pub fn set_plot_field_value(
        &mut self,
        region_id: u64,
        field: PlotFieldId,
        value: &str,
    ) -> bool {
        self.finish_plot_field_edit();
        self.finish_editing();
        self.flush_editor_journal();
        let before = self.capture_snapshot();
        let Some(region) = self.document.worksheet.region_mut(region_id) else {
            return false;
        };
        let RegionKind::Plot(plot) = &mut region.kind else {
            return false;
        };
        plot_ui::set_field_value(plot, field, value);
        self.finish_structural("edit plot expression", before)
    }

    /// `,` behind a trace expression starts the next one. Returns whether it
    /// did; inside a call or an index the comma belongs to the expression.
    pub(super) fn comma_starts_trace(&mut self) -> bool {
        let Some((region_id, index)) = self.editing_trace() else {
            return false;
        };
        let inside = self.struct_editor.as_ref().is_some_and(|(_, editor)| {
            let mut steps = editor.cursor().path.0.iter();
            editor.cursor_in_string()
                || steps.any(|step| matches!(step, PathStep::CallArg(_) | PathStep::IndexArg(_)))
        });
        let one_surface = self
            .plot_region(region_id)
            .is_none_or(|plot| matches!(plot.plot.kind, PlotKind::Contour));
        if inside || one_surface {
            return false;
        }
        self.finish_plot_field_edit();
        self.flush_editor_journal();
        let before = self.capture_snapshot();
        if let Some(region) = self.document.worksheet.region_mut(region_id)
            && let RegionKind::Plot(plot) = &mut region.kind
        {
            plot_ui::insert_trace(plot, index + 1);
        }
        self.finish_structural("add trace", before);
        self.begin_plot_field_edit(region_id, PlotFieldId::TraceY(index + 1))
    }

    /// Paste a list of expressions, one trace for each.
    pub(super) fn paste_trace_list(&mut self, text: &str) -> bool {
        if self.editing_trace().is_none() {
            return false;
        }
        let parts = plot_ui::split_plot_expressions(text);
        if parts.len() < 2 {
            return false;
        }
        for (index, part) in parts.iter().enumerate() {
            if index > 0 && !self.comma_starts_trace() {
                return true;
            }
            self.paste_math_text(part);
        }
        true
    }

    /// Keys that lead out of a plot expression. Everything else is handled by
    /// the math editor. Returns whether the key was used.
    pub(super) fn plot_field_key(
        &mut self,
        ctx: &egui::Context,
        key: egui::Key,
        modifiers: egui::Modifiers,
    ) -> bool {
        let Some((region_id, field)) = self.plot_field_editing() else {
            return false;
        };
        match key {
            egui::Key::Escape => {
                if self.apply_math_action(MathEditAction::ContractSelection)
                    == MathEditOutcome::NoOp
                {
                    self.finish_plot_field_edit();
                }
            }
            egui::Key::Tab => {
                ctx.input_mut(|input| {
                    input.consume_key(modifiers, key);
                });
                if !self.next_empty_box(modifiers.shift) {
                    self.next_plot_field(region_id, field, modifiers.shift);
                }
            }
            egui::Key::ArrowLeft
            | egui::Key::ArrowRight
            | egui::Key::ArrowUp
            | egui::Key::ArrowDown
                if !modifiers.shift =>
            {
                ctx.input_mut(|input| {
                    input.consume_key(modifiers, key);
                });
                let (action, back) = match key {
                    egui::Key::ArrowLeft => (MathEditAction::MoveLeft, true),
                    egui::Key::ArrowRight => (MathEditAction::MoveRight, false),
                    egui::Key::ArrowUp => (MathEditAction::MoveUp, true),
                    _ => (MathEditAction::MoveDown, false),
                };
                if self.apply_math_action(action) == MathEditOutcome::NoOp {
                    self.enter_neighbour_trace(back);
                }
            }
            egui::Key::Backspace | egui::Key::Delete => {
                let empty = (self.struct_editor.as_ref()).is_some_and(|(_, se)| is_empty(se));
                return empty && self.remove_empty_trace(key == egui::Key::Backspace);
            }
            _ => return false,
        }
        true
    }

    /// Move the caret to the next empty box of the expression. Returns whether
    /// there is one before the end.
    fn next_empty_box(&mut self, back: bool) -> bool {
        let Some((_, editor)) = &mut self.struct_editor else {
            return false;
        };
        if is_empty(editor) {
            return false;
        }
        let boxes = editor.placeholder_paths();
        let here = boxes.iter().position(|path| *path == editor.cursor().path);
        let next = match here {
            Some(index) if back => index.checked_sub(1),
            Some(index) => Some(index + 1),
            None if back => None,
            None => Some(0),
        };
        let Some(path) = next.and_then(|index| boxes.get(index)) else {
            return false;
        };
        editor.set_cursor(EditCursor::new(path.clone(), 0));
        self.refresh_edited_plot();
        true
    }

    fn next_plot_field(&mut self, region_id: u64, field: PlotFieldId, back: bool) {
        self.finish_plot_field_edit();
        let order = self
            .plot_region(region_id)
            .map(plot_ui::plot_field_order)
            .unwrap_or_default();
        let Some(index) = order.iter().position(|id| *id == field) else {
            return;
        };
        let step = if back { order.len() - 1 } else { 1 };
        self.begin_plot_field_edit(region_id, order[(index + step) % order.len()]);
    }

    /// Walk from one trace expression into the one above or below it.
    fn enter_neighbour_trace(&mut self, back: bool) {
        let Some((region_id, index)) = self.editing_trace() else {
            return;
        };
        let count = (self.plot_region(region_id)).map_or(0, |plot| plot.plot.traces.len());
        let next = if back {
            index.checked_sub(1)
        } else {
            Some(index + 1).filter(|next| *next < count)
        };
        if let Some(next) = next {
            let side = if back {
                CaretSide::End
            } else {
                CaretSide::Start
            };
            self.enter_trace(region_id, next, side);
        }
    }

    fn enter_trace(&mut self, region_id: u64, index: usize, side: CaretSide) {
        self.begin_plot_field_edit(region_id, PlotFieldId::TraceY(index));
        if side == CaretSide::Start {
            self.apply_math_action(MathEditAction::MoveToStart);
        }
    }

    /// `Backspace` or `Delete` in an empty trace expression removes the trace
    /// and moves on to its neighbour.
    fn remove_empty_trace(&mut self, back: bool) -> bool {
        let Some((region_id, index)) = self.editing_trace() else {
            return false;
        };
        let count = (self.plot_region(region_id)).map_or(0, |plot| plot.plot.traces.len());
        if count < 2 {
            return false;
        }
        self.finish_plot_field_edit();
        let before = self.capture_snapshot();
        if let Some(region) = self.document.worksheet.region_mut(region_id)
            && let RegionKind::Plot(plot) = &mut region.kind
        {
            plot_ui::remove_trace(plot, index);
        }
        self.finish_structural("delete trace", before);
        let last = index + 1 == count;
        if index > 0 && (back || last) {
            self.enter_trace(region_id, index - 1, CaretSide::End);
        } else {
            self.enter_trace(region_id, index, CaretSide::Start);
        }
        true
    }

    /// Place the caret of the edited plot expression at a worksheet point.
    pub(super) fn place_plot_field_cursor(&mut self, point: Point) -> bool {
        let Some((region_id, id)) = self.plot_field_editing() else {
            return false;
        };
        let Some(region) = self.sheet.regions.iter().find(|r| r.id == region_id) else {
            return false;
        };
        let RegionDisplayKind::Plot { render, .. } = &region.kind else {
            return false;
        };
        let Some(field) = render.fields.iter().find(|field| field.id == id) else {
            return false;
        };
        let (Some(math), Some((_, editor))) = (&field.math, &mut self.struct_editor) else {
            return false;
        };
        let page = self.sheet.page_origin(region.page);
        let origin = field.math_origin();
        let local = Point {
            x: point.x - page.x - region.pos.x - REGION_PADDING - origin.x,
            y: point.y - page.y - region.pos.y - REGION_PADDING - origin.y,
        };
        editor.place_cursor_at_point(local, &math.slots, &crate::export::MathFontShaper)
    }

    /// Paint the expressions around a plot.
    ///
    /// `hovered` is set while the pointer is over the current plot and names
    /// the field under it.
    pub(super) fn paint_plot_fields(
        &self,
        painter: &egui::Painter,
        canvas_min: Pos2,
        palette: Palette,
        region: &RegionDisplay,
        content_origin: Point,
        hovered: Option<Option<PlotFieldId>>,
    ) {
        let RegionDisplayKind::Plot { plot, render } = &region.kind else {
            return;
        };
        if !plot.show_axis_expressions {
            return;
        }
        let view = &self.model.view;
        let zoom = view.zoom();
        let names = self.defined_names_up_to(region.id);
        for field in &render.fields {
            let active = self.plot_field_editing() == Some((region.id, field.id));
            let hint = hovered
                .filter(|_| !active)
                .and_then(|hovered| plot_ui::limit_slot_hint(field, hovered));
            if !plot_ui::field_is_visible(field) && !active && hint.is_none() {
                continue;
            }
            let screen = local_rect_to_screen(view, field.rect, content_origin, canvas_min);
            if !screen.intersects(painter.clip_rect()) {
                continue;
            }
            let font = FontId::proportional((field.font_size * zoom).max(1.0));
            let faint = palette.ink.gamma_multiply(0.58);
            if let Some(hint) = hint {
                // Unfilled, so curves and grid lines show through.
                let named = hint == plot_ui::LimitSlotHint::Named;
                let opacity = if named { 1.0 } else { 0.45 };
                paint_dashed_rect(
                    painter,
                    screen.shrink(0.5),
                    Stroke::new(1.0, palette.control_border.gamma_multiply(opacity)),
                    (2.0 * zoom).clamp(1.5, 5.0),
                );
                if named {
                    let center = egui::Align2::CENTER_CENTER;
                    painter.text(screen.center(), center, &field.placeholder, font, faint);
                }
                continue;
            }
            // Fields sit on the light worksheet paper in every selection
            // state, so one paper-appropriate surface stays readable in both
            // dark and light UI themes.
            painter.rect_filled(screen, 2.0, palette.control_surface);
            let (border, width) = if active {
                (palette.selection_border, 1.5)
            } else {
                (palette.control_border, 1.0)
            };
            let border = Stroke::new(width, border);
            painter.rect_stroke(screen, 2.0, border, StrokeKind::Inside);
            if let Some(color) = field.swatch {
                let from = Pos2::new(screen.min.x + 4.0 * zoom, screen.center().y);
                painter.line_segment(
                    [from, from + Vec2::new(8.0 * zoom, 0.0)],
                    Stroke::new((1.8 * zoom).max(1.4), plot_color32(color)),
                );
            }
            let clipped = painter.with_clip_rect(screen.expand(0.5).intersect(painter.clip_rect()));
            let start = field.math_origin();
            let origin = Point {
                x: content_origin.x + start.x,
                y: content_origin.y + start.y,
            };
            if active {
                self.paint_plot_field_selection(&clipped, canvas_min, palette, field, origin);
            }
            if let Some(math) = &field.math {
                paint_draw_ops(
                    &clipped,
                    canvas_min,
                    view,
                    &layout_to_draw_ops(&math.layout, origin),
                    palette,
                    DrawOpPaintStyle {
                        override_color: None,
                        is_unit: &|name| is_unit_symbol_in_scope(name, &names),
                        embedded_eval: None,
                        look: None,
                    },
                );
            } else {
                let at = doc_point_to_screen(view, origin, canvas_min);
                let left = egui::Align2::LEFT_CENTER;
                let at = at + Vec2::new(1.5 * zoom, 0.0);
                clipped.text(at, left, &field.placeholder, font, faint);
            }
        }
    }

    fn paint_plot_field_selection(
        &self,
        painter: &egui::Painter,
        canvas_min: Pos2,
        palette: Palette,
        field: &PlotFieldBox,
        origin: Point,
    ) {
        let Some((_, editor)) = &self.struct_editor else {
            return;
        };
        let view = &self.model.view;
        let caret = match &field.math {
            Some(math) => {
                if editor.cursor().has_selection()
                    && let Some(selected) = math.slots.rect_for(&editor.selected_path())
                {
                    let screen = local_rect_to_screen(view, selected, origin, canvas_min);
                    painter.rect_filled(screen, 2.0, palette.struct_selection_fill);
                }
                editor.caret_rect(&math.slots, &crate::export::MathFontShaper, 1.5)
            }
            None => {
                let height = field.font_size * crate::export::MATH_FONT_HEIGHT_RATIO;
                Some(DocRect::new(0.0, -height * 0.5, 1.5, height))
            }
        };
        if let Some(caret) = caret {
            let caret = local_rect_to_screen(view, caret, origin, canvas_min);
            painter.line_segment(
                [caret.left_top(), caret.left_bottom()],
                Stroke::new((1.5 * view.zoom()).max(1.0), palette.caret),
            );
        }
    }
}
