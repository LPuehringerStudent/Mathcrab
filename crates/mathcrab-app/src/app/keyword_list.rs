//! List of symbolic keywords below the `→` slot that is being typed in.
//!
//! It narrows down while typing. The arrow keys move the highlight, `Enter` or
//! `Tab` takes the highlighted keyword and `Esc` closes the list. A press
//! outside closes it and still does what it would have done without the list.

use eframe::egui::{self, Pos2, Rect, Sense, Stroke, Ui, Vec2, WidgetInfo};

use super::chrome::ui_font;
use super::{MathcrabApp, Palette, doc_rect_to_screen};
use crate::struct_editor::MathEditAction;
use crate::symbolic_bridge::{
    SymbolicPaletteItem, is_known_symbolic_name, symbolic_keyword_suggestions,
};

const WIDTH: f32 = 372.0;
const NAME_WIDTH: f32 = 92.0;
const ROW_HEIGHT: f32 = 25.0;
const VISIBLE_ROWS: usize = 8;

/// What the list is for; anything typed starts it afresh.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Slot {
    region_id: u64,
    prefix: String,
}

/// State of the list between frames.
#[derive(Debug, Clone, Default)]
pub(super) struct KeywordList {
    slot: Option<Slot>,
    highlighted: Option<usize>,
    closed: bool,
    /// The highlight was moved by a key and has to be scrolled into view.
    follow: bool,
}

/// Remember where the keyword being typed is on the screen.
pub(super) fn set_keyword_slot_rect(ctx: &egui::Context, rect: Rect) {
    ctx.data_mut(|data| data.insert_temp(egui::Id::unique("keyword-slot"), rect));
}

impl MathcrabApp {
    /// Keywords that fit what is typed at the cursor, while the list is open.
    fn open_keywords(&mut self) -> Vec<&'static SymbolicPaletteItem> {
        let slot = self
            .struct_editor
            .as_ref()
            .filter(|(id, _)| self.editor.active_region() == Some(*id))
            .and_then(|(id, editor)| {
                Some(Slot {
                    region_id: *id,
                    prefix: editor.symbolic_keyword_prefix()?.trim().to_owned(),
                })
            });
        if self.keyword_list.slot != slot {
            // Typing picks the first match; an empty slot picks nothing, so
            // that Enter still finishes `→` without a keyword.
            let typed = slot.as_ref().is_some_and(|slot| !slot.prefix.is_empty());
            self.keyword_list = KeywordList {
                highlighted: typed.then_some(0),
                slot,
                ..KeywordList::default()
            };
        }
        match &self.keyword_list.slot {
            Some(slot) if !self.keyword_list.closed && !is_known_symbolic_name(&slot.prefix) => {
                symbolic_keyword_suggestions(&slot.prefix)
            }
            _ => Vec::new(),
        }
    }

    /// Handle a key without modifiers for the open list. Returns whether it
    /// was used.
    pub(super) fn keyword_list_key(&mut self, ctx: &egui::Context, key: egui::Key) -> bool {
        let keywords = self.open_keywords();
        if keywords.is_empty() {
            return false;
        }
        let last = keywords.len() - 1;
        let list = &mut self.keyword_list;
        match (key, list.highlighted) {
            (egui::Key::ArrowDown, now) => {
                list.highlighted = Some(now.map_or(0, |index| (index + 1).min(last)));
                list.follow = true;
            }
            (egui::Key::ArrowUp, Some(index)) => {
                list.highlighted = Some(index.saturating_sub(1));
                list.follow = true;
            }
            (egui::Key::Enter | egui::Key::Tab, Some(index)) => {
                let name = keywords[index.min(last)].name;
                self.apply_math_action(MathEditAction::AddSymbolicKeyword(name));
            }
            (egui::Key::Escape, _) => list.closed = true,
            _ => return false,
        }
        ctx.input_mut(|input| input.consume_key(egui::Modifiers::NONE, key));
        true
    }

    /// Show the list next to the keyword being typed, inside `canvas`.
    pub(super) fn show_keyword_list(&mut self, ui: &Ui, canvas: Rect) {
        let ctx = ui.ctx();
        let slot: Option<Rect> = ctx.data(|data| data.get_temp(egui::Id::unique("keyword-slot")));
        let keywords = self.open_keywords();
        let press = ctx.input(|input| {
            input
                .pointer
                .any_pressed()
                .then(|| input.pointer.interact_pos())
                .flatten()
        });
        let Some(slot) = slot else {
            return;
        };
        if keywords.is_empty() {
            // A click on the keyword opens the list again.
            if self.keyword_list.closed && press.is_some_and(|at| slot.contains(at)) {
                self.keyword_list.closed = false;
            }
            return;
        }
        // Next to the whole expression, so that it stays readable.
        let block = (self.editor.active_region())
            .and_then(|id| self.sheet.regions.iter().find(|region| region.id == id))
            .map_or(slot, |region| {
                let rect = self.sheet.region_rect(region);
                doc_rect_to_screen(&self.model.view, rect, canvas.min)
            });
        let rows = keywords.len().min(VISIBLE_ROWS);
        let height = rows as f32 * ROW_HEIGHT;
        let outer = height + 10.0;
        let below = block.bottom().max(slot.bottom()) + 6.0;
        let top = if below + outer > canvas.bottom() && block.top() - 14.0 - outer > canvas.top() {
            block.top() - 14.0 - outer
        } else {
            below
        };
        let palette = Palette::for_theme(ui.visuals().dark_mode);
        let mut chosen = None;
        let highlighted = self.keyword_list.highlighted;
        let follow = std::mem::take(&mut self.keyword_list.follow);
        let area = egui::Area::new(egui::Id::unique("mathcrab-symbolic-keywords"))
            .order(egui::Order::Foreground)
            .constrain_to(canvas)
            .fixed_pos(Pos2::new(slot.left() - 14.0, top))
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style())
                    .fill(palette.chrome_raised)
                    .stroke(Stroke::new(1.0, palette.edge))
                    .corner_radius(8.0)
                    .inner_margin(4.0)
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing = Vec2::ZERO;
                        egui::ScrollArea::vertical()
                            .max_height(height)
                            .min_scrolled_height(height)
                            .show(ui, |ui| {
                                for (index, item) in keywords.iter().enumerate() {
                                    let current = highlighted == Some(index);
                                    let row = keyword_row(ui, item, current, &palette);
                                    if current && follow {
                                        row.scroll_to_me(None);
                                    }
                                    if row.clicked() {
                                        chosen = Some(item.name);
                                    }
                                }
                            });
                    });
            });
        if let Some(name) = chosen {
            self.apply_math_action(MathEditAction::AddSymbolicKeyword(name));
        } else if press.is_some_and(|at| !area.response.rect.contains(at) && !slot.contains(at)) {
            self.keyword_list.closed = true;
        }
    }
}

fn keyword_row(
    ui: &mut Ui,
    item: &SymbolicPaletteItem,
    current: bool,
    palette: &Palette,
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::new(WIDTH, ROW_HEIGHT), Sense::click());
    response.widget_info(|| WidgetInfo::selected(egui::Role::Button, true, current, item.name));
    let fill = if current {
        palette.tool_selected
    } else if response.hovered() {
        palette.tool_hover
    } else {
        egui::Color32::TRANSPARENT
    };
    let painter = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    painter.rect_filled(rect, 5.0, fill);
    let ink = if current {
        palette.accent_text
    } else {
        palette.chrome_ink
    };
    let at = |x: f32| Pos2::new(rect.left() + x, rect.center().y);
    let align = egui::Align2::LEFT_CENTER;
    painter.text(at(10.0), align, item.name, ui_font(13.0), ink);
    let muted = palette.chrome_muted;
    painter.text(
        at(NAME_WIDTH),
        align,
        item.description,
        ui_font(11.5),
        muted,
    );
    response
}
