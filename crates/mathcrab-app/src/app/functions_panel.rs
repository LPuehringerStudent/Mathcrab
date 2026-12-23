//! Side panel with every built-in function: search, category and a click to
//! insert.

use eframe::egui::{self, Pos2, Response, Sense, Ui, Vec2, WidgetInfo};
use mathcrab_core::FunctionDoc;

use super::chrome::{TOOL_FONT_SIZE, Tool, tool_menu, ui_font};
use super::menus::{menu_heading, tile_background};
use super::{MathcrabApp, MenuRow, Palette};
use crate::functions_browser::FunctionBrowserGroup;
use crate::icons::Icon;
use crate::ribbon_model::RibbonAction;

const ENTRY_HEIGHT: f32 = 42.0;

impl MathcrabApp {
    /// Show the function list; clicked functions are added to `actions`.
    pub(super) fn show_functions_panel(&mut self, ui: &mut Ui, actions: &mut Vec<RibbonAction>) {
        let palette = Palette::for_theme(ui.visuals().dark_mode);
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new("Functions")
                    .font(ui_font(15.0))
                    .color(palette.chrome_ink),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let close = Tool::new(Icon::Close, "Close").icon_only();
                if ui.add(close).on_hover_text("Close (F2)").clicked() {
                    self.functions_browser.close();
                }
            });
        });
        ui.add_space(2.0);
        let mut query = self.functions_browser.query().to_string();
        let search = ui
            .add(
                egui::TextEdit::singleline(&mut query)
                    .hint_text("Search by name or purpose")
                    .font(ui_font(TOOL_FONT_SIZE))
                    .margin(egui::Margin::symmetric(8, 5))
                    .desired_width(f32::INFINITY),
            )
            .accessible_name("Search functions");
        if self.functions_browser_focus_pending {
            search.request_focus();
            self.functions_browser_focus_pending = false;
        }
        if search.changed() {
            self.functions_browser.set_query(query);
        }
        // Typing a name and pressing Enter inserts the best match, so F2 works
        // without leaving the keyboard.
        if search.lost_focus()
            && ui.input(|input| input.key_pressed(egui::Key::Enter))
            && !self.functions_browser.query().trim().is_empty()
            && let Some(doc) = self.functions_browser.best_match()
        {
            actions.push(RibbonAction::InsertFunction(doc.name));
        }

        let mut groups = FunctionBrowserGroup::ALL.to_vec();
        groups.sort_by_key(|group| group.label());
        let current = self.functions_browser.group();
        let field = Tool::text("Function category")
            .caption(current.map_or("All categories", |group| group.label()))
            .field(ui.available_width());
        tool_menu(ui, field, "", |ui| {
            ui.set_min_width(220.0);
            let all = std::iter::once((None, "All categories"));
            for (group, label) in
                all.chain(groups.iter().map(|group| (Some(*group), group.label())))
            {
                if ui.add(MenuRow::choice(label, group == current)).clicked() {
                    self.functions_browser.set_group(group);
                    ui.close();
                }
            }
        });

        let results = self.functions_browser.results();
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 1.0;
                for group in groups {
                    let mut docs: Vec<_> = results
                        .iter()
                        .filter(|doc| group.contains_category(doc.category))
                        .collect();
                    if docs.is_empty() {
                        continue;
                    }
                    docs.sort_by_key(|doc| doc.name.to_lowercase());
                    menu_heading(ui, group.label());
                    for doc in docs {
                        if function_entry(ui, doc, &palette).clicked() {
                            actions.push(RibbonAction::InsertFunction(doc.name));
                        }
                    }
                }
                if results.is_empty() {
                    menu_heading(ui, "No match");
                }
            });
    }
}

/// Name with muted arguments, and one line of description.
fn function_entry(ui: &mut Ui, doc: &FunctionDoc, palette: &Palette) -> Response {
    let size = Vec2::new(ui.available_width(), ENTRY_HEIGHT);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    response.widget_info(|| WidgetInfo::labeled(egui::Role::Button, true, doc.name));
    if ui.is_rect_visible(rect) {
        tile_background(ui, rect, &response, palette);
        let format = |size: f32, color| egui::TextFormat::simple(ui_font(size), color);
        let line = |parts: &[(&str, egui::TextFormat)], y: f32| {
            let mut job = egui::text::LayoutJob::default();
            for (text, format) in parts {
                job.append(text, 0.0, format.clone());
            }
            job.wrap = egui::text::TextWrapping::truncate_at_width(rect.width() - 20.0);
            let galley = ui.painter().layout_job(job);
            let pos = Pos2::new(rect.left() + 10.0, rect.top() + y);
            ui.painter().galley(pos, galley, palette.chrome_ink);
        };
        let arguments = doc.signature.strip_prefix(doc.name).unwrap_or_default();
        line(
            &[
                (doc.name, format(13.5, palette.chrome_ink)),
                (arguments, format(13.5, palette.chrome_muted)),
            ],
            4.0,
        );
        line(&[(doc.summary, format(11.0, palette.chrome_muted))], 23.0);
    }
    response.on_hover_text(format!("{}\n{}", doc.signature, doc.summary))
}
