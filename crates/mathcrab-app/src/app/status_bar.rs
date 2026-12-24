//! The status bar: what the worksheet and the user are doing on the left,
//! page and zoom on the right.

use eframe::egui::{self, Ui};
use mathcrab_document::{Region, RegionKind, Worksheet};

use super::chrome::{Tool, bar_divider, tool_label, tool_menu};
use super::menus::NumberField;
use super::{MathcrabApp, Palette, shortcuts};
use crate::error_tracing::ErrorNavigation;
use crate::icons::Icon;
use crate::number_entry::NumberRule;
use crate::ribbon_model::RibbonAction;
use crate::view_model::EvalStateSummary;

/// Snapshot of what the status bar shows.
pub(super) struct StatusView {
    calculation: Calculation,
    errors: usize,
    /// The next error is behind the last one, so go back to the first.
    restart_errors: bool,
    blocks: usize,
    activity: Option<String>,
    page: usize,
    pages: usize,
    zoom: f32,
}

/// Whether the results on the page are up to date.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Calculation {
    Nothing,
    Done,
    /// Automatic calculation is off and something has changed.
    Waiting,
    /// A long calculation goes on in the background.
    Running,
}

impl Calculation {
    fn of(summary: &EvalStateSummary, needed: bool) -> Self {
        if needed {
            Self::Waiting
        } else if summary.ok + summary.stale + summary.errors > 0 {
            Self::Done
        } else {
            Self::Nothing
        }
    }
}

/// Number of blocks on all pages, with the content of areas and solve blocks.
fn block_count(worksheet: &Worksheet) -> usize {
    fn count(region: &Region) -> usize {
        1 + match &region.kind {
            RegionKind::Area(area) => area.children.iter().map(count).sum(),
            RegionKind::SolveBlock(block) => {
                (block.children.iter().map(|child| count(&child.region))).sum()
            }
            _ => 0,
        }
    }
    worksheet.regions().iter().map(count).sum()
}

fn counted(count: usize, name: &str) -> String {
    let plural = if count == 1 { "" } else { "s" };
    format!("{count} {name}{plural}")
}

impl MathcrabApp {
    pub(super) fn status_view(&self) -> StatusView {
        let worksheet = &self.document.worksheet;
        let summary = self.sheet.state_summary();
        let selected = self.selected_ids().len();
        let activity = if let Some(editor) = &self.header_footer_editor {
            Some(format!("{} · Esc to finish", editor.label()))
        } else if self.editor.is_editing() {
            Some("Editing · Esc to finish".to_owned())
        } else if let Some(tool) = self.placement {
            Some(tool.placement_hint().to_owned())
        } else {
            (selected > 0).then(|| format!("{} selected", counted(selected, "block")))
        };
        StatusView {
            calculation: if self.evaluator.is_running() {
                Calculation::Running
            } else {
                Calculation::of(&summary, self.evaluator.needs_calculation())
            },
            errors: self.error_trace.len(),
            restart_errors: self.error_trace.current().is_some()
                && self.error_trace.current() == self.error_trace.errors().last().copied(),
            blocks: block_count(worksheet),
            activity,
            page: self.current_page,
            pages: self.page_count(),
            zoom: self.model.view.zoom(),
        }
    }
}

/// The bar itself, when no message covers it.
pub(super) fn show_status_bar(ui: &mut Ui, view: &StatusView, actions: &mut Vec<RibbonAction>) {
    let palette = Palette::for_theme(ui.visuals().dark_mode);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        match view.calculation {
            Calculation::Nothing => {}
            Calculation::Done => {
                tool_label(ui, "Calculated").on_hover_text("All results are up to date");
            }
            Calculation::Running => {
                ui.add(egui::Spinner::new().size(12.0));
                let tool = Tool::new(Icon::Stop, "Calculating…");
                let hint = "You can keep working. Click to stop the calculation";
                if ui.add(tool).on_hover_text(hint).clicked() {
                    actions.push(RibbonAction::StopAllCalculations);
                }
            }
            Calculation::Waiting => {
                let calculate = RibbonAction::RecalculateNow;
                let hint = "Something has changed. Click to calculate";
                let hint = shortcuts::with_keys(hint, shortcuts::keys_for(&calculate));
                let tool = Tool::new(Icon::Calculate, "Not calculated");
                if ui.add(tool).on_hover_text(hint).clicked() {
                    actions.push(calculate);
                }
            }
        }
        if view.errors > 0 {
            let tool = Tool::text(counted(view.errors, "error")).ink(palette.status_error);
            if ui.add(tool).on_hover_text("Go to the next error").clicked() {
                actions.push(RibbonAction::ErrorTrace(if view.restart_errors {
                    ErrorNavigation::First
                } else {
                    ErrorNavigation::Next
                }));
            }
        }
        if view.calculation != Calculation::Nothing || view.errors > 0 {
            bar_divider(ui);
        }
        let mut text = counted(view.blocks, "block");
        if let Some(activity) = &view.activity {
            text = format!("{text}  ·  {activity}");
        }
        let response = tool_label(ui, text);
        ui.ctx().accesskit_node_builder(response.id, |node| {
            node.set_live(egui::accesskit::Live::Polite);
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            zoom_tools(ui, view.zoom, &palette, actions);
            bar_divider(ui);
            page_tools(ui, view, actions);
        });
    });
}

/// Icon button that shows its shortcut; adds `action` when clicked.
fn button(
    ui: &mut Ui,
    tool: Tool<'_>,
    hint: &str,
    action: RibbonAction,
    actions: &mut Vec<RibbonAction>,
) {
    let hint = shortcuts::with_keys(hint, shortcuts::keys_for(&action));
    if ui.add(tool).on_hover_text(hint).clicked() {
        actions.push(action);
    }
}

fn zoom_tools(ui: &mut Ui, zoom: f32, palette: &Palette, actions: &mut Vec<RibbonAction>) {
    let percent = Tool::text(format!("{:.0}%", zoom * 100.0)).min_width(46.0);
    let hint = "Reset zoom to 100%";
    button(ui, percent, hint, RibbonAction::ZoomReset, actions);
    let zoom_in = Tool::new(Icon::ZoomIn, "Zoom +").icon_only();
    button(ui, zoom_in, "Zoom in", RibbonAction::ZoomIn, actions);
    let mut percent = (zoom * 100.0).clamp(25.0, 400.0);
    ui.scope(|ui| {
        ui.visuals_mut().selection.bg_fill = palette.accent_solid;
        ui.spacing_mut().slider_width = 96.0;
        let slider = egui::Slider::new(&mut percent, 25.0..=400.0)
            .show_value(false)
            .trailing_fill(true)
            .fixed_decimals(0);
        let slider = ui.add(slider).on_hover_text("Zoom level (25%–400%)");
        if slider.changed() {
            actions.push(RibbonAction::SetZoom(percent / 100.0));
        }
    });
    let zoom_out = Tool::new(Icon::ZoomOut, "Zoom −").icon_only();
    button(ui, zoom_out, "Zoom out", RibbonAction::ZoomOut, actions);
}

/// Previous and next page around the page number, which opens a field to go
/// to any page. Laid out from right to left.
pub(super) fn page_tools(ui: &mut Ui, view: &StatusView, actions: &mut Vec<RibbonAction>) {
    let (page, pages) = (view.page, view.pages);
    let next = Tool::new(Icon::PageNext, "Next page")
        .icon_only()
        .enabled(page + 1 < pages);
    button(ui, next, "Next page", RibbonAction::NextPage, actions);
    let label = Tool::text(format!("Page {} of {pages}", page + 1)).enabled(pages > 1);
    tool_menu(ui, label, "Go to a page", |ui| {
        let field = NumberField {
            name: "Go to page",
            hint: "Number of the page to show",
            value: (page + 1) as f64,
            default: None,
            rule: NumberRule::whole(1.0, pages as f64),
            label_width: 76.0,
        };
        let number = field.show(ui);
        field.focus_when_opened(ui);
        if let Some(number) = number {
            actions.push(RibbonAction::GoToPage(number as usize - 1));
            if ui.input(|input| input.key_pressed(egui::Key::Enter)) {
                ui.close();
            }
        }
    });
    let previous = Tool::new(Icon::PagePrev, "Prev page")
        .icon_only()
        .enabled(page > 0);
    button(
        ui,
        previous,
        "Previous page",
        RibbonAction::PrevPage,
        actions,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calculation_state_is_told_from_the_results() {
        let state = |ok, errors, needed| {
            let summary = EvalStateSummary {
                ok,
                errors,
                ..EvalStateSummary::default()
            };
            Calculation::of(&summary, needed)
        };
        assert_eq!(state(0, 0, false), Calculation::Nothing);
        assert_eq!(state(3, 0, false), Calculation::Done);
        assert_eq!(state(0, 1, false), Calculation::Done);
        assert_eq!(state(3, 0, true), Calculation::Waiting);
    }

    #[test]
    fn counts_are_words() {
        assert_eq!(counted(1, "block"), "1 block");
        assert_eq!(counted(0, "error"), "0 errors");
    }
}
