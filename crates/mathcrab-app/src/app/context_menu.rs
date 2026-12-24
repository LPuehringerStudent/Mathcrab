//! Opens the right-click menu of the worksheet and runs its commands.

use eframe::egui::{self, Pos2, Vec2};
use mathcrab_document::RegionKind;

use super::{EguiShaper, InsertionPoint, MathcrabApp, MenuRow, Point, page_at_doc_point};
use crate::context_menu::{AreaState, ContextInfo, ContextTarget, SymbolicState, context_entries};
use crate::document_regions;
use crate::ribbon_model::RibbonAction;
use crate::worksheet_authoring::RegionTool;

/// The right-click menu while it is open.
#[derive(Debug, Clone, Copy)]
pub(super) struct OpenContextMenu {
    /// Where the menu starts on the screen.
    position: Pos2,
    info: ContextInfo,
    /// Not shown yet, so the popup still has to be opened.
    fresh: bool,
}

impl MathcrabApp {
    /// Select what was right-clicked at `doc_point` and open its menu.
    pub(super) fn open_context_menu_at(
        &mut self,
        position: Pos2,
        doc_point: Point,
        shaper: &EguiShaper,
    ) {
        self.cancel_placement();
        self.menu_link = self.link_at(doc_point, shaper.painter);
        self.menu_misspelling = self.misspelling_at(doc_point, shaper.painter);
        let mut target = self.region_target_at(doc_point, shaper).map(|(id, _)| id);
        if target.is_some() && self.editor.active_region() == target {
            // The commands for the link act at the cursor.
            if self.menu_link.is_some()
                && let Some(place) = self.pointer_rich_position_at(doc_point)
                && let Some(editor) = self.editor.active_rich_text_editor_mut()
            {
                editor.set_caret(place);
            }
            self.open_context_menu(position, ContextTarget::Content, None);
            return;
        }
        if self.editor.is_editing() {
            // Leaving a block may remove it when it is empty.
            self.finish_editing();
            self.sync_sheet_if_needed();
            target = self.region_target_at(doc_point, shaper).map(|(id, _)| id);
        }
        let page = page_at_doc_point(&self.document.worksheet, doc_point);
        if let Some(page) = page {
            self.current_page = page;
        }
        if let Some(id) = target {
            if !self.selected_ids().contains(&id) {
                self.model.set_selection(Some(id));
            }
            self.open_context_menu(position, ContextTarget::Blocks, None);
            return;
        }
        self.model.clear_selection();
        self.set_insertion_at_doc_point(doc_point);
        let mut body_of = None;
        if let Some(page) = page {
            let origin = self.sheet.page_origin(page);
            let local = mathcrab_document::Position {
                x: doc_point.x - origin.x,
                y: doc_point.y - origin.y,
            };
            body_of = self.sheet.layout.area_body_at(page, local);
            if let Some(area_id) = body_of {
                self.insertion = Some(InsertionPoint {
                    page,
                    pos: self.snap_to_grid(page, local),
                    parent_area: Some(area_id),
                    parent_band: None,
                });
            }
        }
        self.open_context_menu(position, ContextTarget::Page, body_of);
    }

    /// Open the menu from the keyboard, for the block being edited, the
    /// selection or the crosshair.
    pub(super) fn open_context_menu_by_key(&mut self, canvas_rect: egui::Rect) {
        let target = if self.editor.is_editing() {
            ContextTarget::Content
        } else if self.model.selected_region.is_some() {
            ContextTarget::Blocks
        } else {
            ContextTarget::Page
        };
        let below = self
            .editor
            .active_region()
            .or(self.model.selected_region)
            .and_then(|id| {
                let region = self.sheet.regions.iter().find(|region| region.id == id);
                region
                    .map(|region| self.sheet.region_rect(region))
                    .or_else(|| {
                        let region = self.sheet.document_region(id)?;
                        Some(self.sheet.document_region_rect(region))
                    })
            })
            .map(|bounds| Point {
                x: bounds.x,
                y: bounds.y + bounds.height,
            })
            .or_else(|| {
                let point = self.insertion_point()?;
                let origin = self.sheet.page_origin(point.page);
                Some(Point {
                    x: origin.x + point.pos.x,
                    y: origin.y + point.pos.y,
                })
            });
        let position = below.map_or(canvas_rect.center(), |point| {
            let screen = self.model.view.doc_to_screen(point);
            (canvas_rect.min + Vec2::new(screen.x, screen.y))
                .clamp(canvas_rect.min, canvas_rect.max)
        });
        let area = self.insertion_point().and_then(|point| point.parent_area);
        self.menu_link = (self.editor.active_rich_text_editor())
            .and_then(|editor| editor.hyperlink_at_caret())
            .map(|(address, _)| address);
        self.menu_misspelling = None;
        self.open_context_menu(position, target, area);
    }

    pub(super) fn open_context_menu(
        &mut self,
        position: Pos2,
        target: ContextTarget,
        area: Option<u64>,
    ) {
        let worksheet = &self.document.worksheet;
        let id = match target {
            ContextTarget::Page => None,
            ContextTarget::Blocks => self.model.selected_region,
            ContextTarget::Content => self.editor.active_region(),
        };
        let region = id.and_then(|id| document_regions::find_region(worksheet, id));
        let area = area
            .and_then(|id| document_regions::find_region(worksheet, id))
            .or(region)
            .and_then(|region| match &region.kind {
                RegionKind::Area(area) => Some(AreaState {
                    collapsed: area.collapsed,
                    locked: area.locked,
                    show_border: area.show_border,
                }),
                _ => None,
            });
        // Until the worksheet is saved, only the editor has what was typed.
        let statement = id.and_then(|id| self.editor.region_last_valid_statement(id));
        let symbolic = statement
            .or_else(|| match &region?.kind {
                RegionKind::Math(statement) => Some(statement),
                _ => None,
            })
            .and_then(|statement| statement.symbolic())
            .map(|parts| SymbolicState {
                hide_lhs: parts.hide_lhs,
                hide_keywords: parts.hide_keywords,
                has_keywords: !parts.keywords.is_empty(),
            });
        let info = ContextInfo {
            target,
            selected: self.selected_ids().len(),
            calculates: region.is_some_and(|region| {
                !matches!(
                    region.kind,
                    RegionKind::Text(_) | RegionKind::Image(_) | RegionKind::Area(_)
                )
            }),
            disabled: region.is_some_and(|region| region.disable_calc),
            show_border: region.is_some_and(|region| region.show_border),
            area,
            symbolic,
            control: match region.map(|region| &region.kind) {
                Some(RegionKind::Control(control)) => Some(control.hide_name),
                _ => None,
            },
            include: match region.map(|region| &region.kind) {
                Some(RegionKind::Include(include)) => Some(include.copy.is_some()),
                _ => None,
            },
            plot: region.is_some_and(|region| matches!(region.kind, RegionKind::Plot(_))),
            tagged: self.tag_target().map(|region| region.tag.is_some()),
            misspelled: self.menu_misspelling.is_some() && target != ContextTarget::Page,
            link: self.menu_link.is_some() && target != ContextTarget::Page,
            linkable: target == ContextTarget::Content && self.active_rich_text_editing(),
            in_matrix: self.cursor_in_matrix(),
            grid: self.preferences.show_grid,
            empty_line: self.has_empty_line_below(),
        };
        self.context_menu = Some(OpenContextMenu {
            position,
            info,
            fresh: true,
        });
    }

    /// Show the open menu, if any, and run the command chosen in it.
    pub(super) fn show_context_menu(&mut self, ui: &egui::Ui) {
        let Some(menu) = &mut self.context_menu else {
            return;
        };
        let open = std::mem::take(&mut menu.fresh).then_some(egui::SetOpenCommand::Bool(true));
        let OpenContextMenu { position, info, .. } = *menu;
        let id = egui::Id::unique("mathcrab-context-menu");
        let ctx = ui.ctx().clone();
        let mut chosen = None;
        let mut correction = None;
        let shown = egui::Popup::new(id, ctx.clone(), position, ui.layer_id())
            .kind(egui::PopupKind::Menu)
            .layout(egui::Layout::top_down_justified(egui::Align::Min))
            .style(egui::containers::menu::menu_style)
            .open_memory(open)
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .show(|ui| {
                ui.set_min_width(200.0);
                ui.spacing_mut().item_spacing.y = 1.0;
                if let Some(mistake) = self.menu_misspelling.as_ref().filter(|_| info.misspelled) {
                    for suggestion in &mistake.suggestions {
                        let row = MenuRow::new(None, suggestion, "");
                        if ui.add(row).clicked() {
                            correction = Some(suggestion.clone());
                            ui.close();
                        }
                    }
                    if mistake.suggestions.is_empty() {
                        let row = MenuRow::new(None, "No suggestions", "");
                        ui.add(row.enabled(false));
                    }
                    ui.separator();
                }
                for (index, group) in context_entries(&info).iter().enumerate() {
                    if index > 0 {
                        ui.separator();
                    }
                    for entry in group {
                        let row = MenuRow::new(Some(entry.icon), entry.label, entry.shortcut);
                        if ui.add(row).clicked() {
                            chosen = Some(entry.action);
                            ui.close();
                        }
                    }
                }
            });
        if shown.is_none() || chosen.is_some() {
            self.context_menu = None;
        }
        let next =
            |input: &mut egui::InputState| input.consume_key(egui::Modifiers::NONE, egui::Key::F7);
        // The key press that opened the menu is still there in its first frame.
        if info.misspelled && open.is_none() && ctx.input_mut(next) {
            self.context_menu = None;
            egui::Popup::close_id(&ctx, id);
            self.go_to_next_misspelling();
            return;
        }
        if let Some(suggestion) = correction {
            self.context_menu = None;
            if let Some(mistake) = self.menu_misspelling.take() {
                self.correct_spelling(&mistake, &suggestion);
            }
            return;
        }
        match chosen {
            // The place is already known, so nothing is left to click.
            Some(RibbonAction::InsertMath) => {
                self.create_region_on_current_page(RegionTool::Math);
            }
            Some(RibbonAction::InsertTextBox) => {
                self.create_region_on_current_page(RegionTool::RichText);
            }
            Some(action) => self.handle_ribbon_action(action, &ctx),
            None => {}
        }
    }
}
