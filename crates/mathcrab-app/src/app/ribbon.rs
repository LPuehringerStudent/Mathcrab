//! The fixed-height Ribbon body.
//!
//! [`show_ribbon`] only reads a [`RibbonView`] snapshot and records what was
//! clicked in a [`RibbonOutput`]; [`super::MathcrabApp`] applies the actions.
//!
//! Rules for every tab, so that they all read the same way:
//!
//! - Tabs are named after a task and each command is in exactly one place.
//! - Main commands are [large](Tool::large) buttons, details are up to three
//!   small ones below each other ([`column`]). Everything carries its name;
//!   only the text formatting toggles that every editor shares do not.
//! - A choice between many shows the current one in a [`field_menu`].
//! - What is inserted comes from a picture or list menu ([`super::menus`]).
//! - Hints say what a command does in plain words, then name the shortcut.
//!
//! The strip scrolls sideways when the window is too narrow for a tab.

use super::chrome::{
    LARGE_TOOL_HEIGHT, TOOL_FONT_SIZE, TOOL_HEIGHT, Tool, fade_edges, paint_large_icon, segmented,
    sideways_wheel, tool_check, tool_menu, ui_font,
};
use super::header_footer_tab::{HeaderFooterAction, HeaderFooterView, header_footer_tab};
use super::math_format::MathTarget;
use super::menus::{
    ListEntry, NumberField, Tile, TileArt, TileSection, TileShape, list_menu, matrix_size_picker,
    menu_heading, picture_menu, tile_menu,
};
use super::text_format::TextTarget;
use super::text_styles::{StyleRequest, style_menu};
use super::*;
use crate::calculation::CalculationOption;
use crate::math_palette::{CALCULUS_TILES, MATRIX_TILES, MathTileSection, OPERATOR_TILES};
use crate::number_entry::NumberRule;
use crate::redefinition::{Redefinition, RedefinitionWarnings};
use mathcrab_plot::TickFormat as PlotTickFormat;

/// Height of the Ribbon body shared by all tabs.
pub(super) const RIBBON_HEIGHT: f32 = PADDING_TOP + LARGE_TOOL_HEIGHT + TITLE_HEIGHT + 3.0;
const PADDING_TOP: f32 = 5.0;
const PADDING_X: f32 = 12.0;
/// Height of the group titles.
const TITLE_HEIGHT: f32 = 17.0;

/// Read-only application state the Ribbon displays.
pub(super) struct RibbonView {
    pub(super) tab: RibbonTab,
    pub(super) editing: bool,
    pub(super) placement: Option<RegionTool>,
    pub(super) has_selection: bool,
    /// Whether the insertion mark waits on the page or in an area.
    pub(super) has_crosshair: bool,
    pub(super) selected_count: usize,
    pub(super) selected_disabled: bool,
    pub(super) selected_show_border: bool,
    /// One block is selected or being edited.
    pub(super) can_tag: bool,
    /// Collapsed and locked state of the selected area, if one is selected.
    pub(super) area: Option<(bool, bool)>,
    /// Label of the name at the cursor, `None` without one.
    pub(super) label: Option<IdentifierLabel>,
    pub(super) unit_system: UnitSystemSetting,
    pub(super) format_region: bool,
    pub(super) format_override: bool,
    pub(super) result_format: ResultFormat,
    pub(super) plot: Option<PlotRibbonInfo>,
    pub(super) crosshair: bool,
    pub(super) page_count: usize,
    pub(super) page_presentation: mathcrab_document::PagePresentation,
    pub(super) page_setup_summary: String,
    pub(super) theme_label: String,
    pub(super) show_grid: bool,
    pub(super) redefinition_warnings: RedefinitionWarnings,
    pub(super) calculation: mathcrab_document::CalculationSettings,
    pub(super) error_count: usize,
    pub(super) functions_open: bool,
    pub(super) text: Option<CurrentTextFormat>,
    /// What the Text tab changes.
    pub(super) text_target: TextTarget,
    pub(super) text_styles: mathcrab_document::TextStyles,
    pub(super) math: Option<CurrentTextFormat>,
    /// What the style tools of the Math tab change.
    pub(super) math_target: MathTarget,
    pub(super) header_footer: Option<HeaderFooterView>,
    pub(super) spelling: super::spelling::SpellingView,
}

/// Everything the user asked for in the Ribbon this frame.
#[derive(Default)]
pub(super) struct RibbonOutput {
    pub(super) actions: Vec<RibbonAction>,
    pub(super) text_actions: Vec<TextFormatAction>,
    pub(super) math_formats: Vec<TextFormatAction>,
    pub(super) open_hyperlink: bool,
    pub(super) insert_inline_math: bool,
    pub(super) header_footer: Vec<HeaderFooterAction>,
    pub(super) text_style: Option<StyleRequest>,
}

impl RibbonOutput {
    /// Add `tool` and record `action` when it is clicked.
    fn tool(&mut self, ui: &mut egui::Ui, tool: Tool<'_>, hint: &str, action: RibbonAction) {
        let hint = shortcuts::with_keys(hint, shortcuts::keys_for(&action));
        if hinted(ui, tool, &hint) {
            self.actions.push(action);
        }
    }

    /// Add `tool` and record a text-formatting action when it is clicked.
    fn text_tool(
        &mut self,
        ui: &mut egui::Ui,
        tool: Tool<'_>,
        hint: &str,
        action: TextFormatAction,
    ) {
        let keys = shortcuts::keys_of(&Run::Format(action.clone()));
        if hinted(ui, tool, &shortcuts::with_keys(hint, keys)) {
            self.text_actions.push(action);
        }
    }

    /// Add a menu entry that records `action` and closes the menu.
    fn entry(&mut self, ui: &mut egui::Ui, label: &str, action: RibbonAction) {
        if ui.add(MenuRow::new(None, label, "")).clicked() {
            self.actions.push(action);
            ui.close();
        }
    }

    /// Add a menu choice that is ticked while `selected`.
    fn choice(&mut self, ui: &mut egui::Ui, selected: bool, label: &str, action: RibbonAction) {
        if ui.add(MenuRow::choice(label, selected)).clicked() {
            self.actions.push(action);
            ui.close();
        }
    }

    /// Add a check box that records `action` when toggled.
    fn check(
        &mut self,
        ui: &mut egui::Ui,
        enabled: bool,
        mut checked: bool,
        label: &str,
        hint: &str,
        action: RibbonAction,
    ) {
        if tool_check(ui, enabled, &mut checked, label)
            .on_hover_text(hint)
            .changed()
        {
            self.actions.push(action);
        }
    }

    /// Fill a menu with `sections` and record the operator that is chosen.
    fn math_tiles(&mut self, ui: &mut egui::Ui, sections: &[MathTileSection]) {
        if let Some(edit) = tile_menu(ui, sections) {
            self.actions.push(RibbonAction::EditMath(edit));
        }
    }

    fn format(&mut self, edit: ResultFormatEdit) {
        self.actions.push(RibbonAction::ResultFormatEdit(edit));
    }
}

pub(super) fn hinted(ui: &mut egui::Ui, tool: Tool<'_>, hint: &str) -> bool {
    ui.add(tool)
        .on_hover_text(hint)
        .on_disabled_hover_text(hint)
        .clicked()
}

/// Name of `value` in a list of choices.
fn current_label<T: PartialEq>(choices: &[(T, &'static str)], value: &T) -> &'static str {
    choices
        .iter()
        .find(|(choice, _)| choice == value)
        .map_or("Custom", |(_, label)| *label)
}

/// Show the Ribbon body for `view.tab` in a strip of constant height, so
/// switching tabs never moves the worksheet page.
pub(super) fn show_ribbon(ui: &mut egui::Ui, view: &RibbonView, out: &mut RibbonOutput) {
    let palette = Palette::for_theme(ui.visuals().dark_mode);
    let size = Vec2::new(ui.available_width(), RIBBON_HEIGHT);
    let (strip, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    let content = egui::Rect::from_min_max(
        Pos2::new(strip.left() + PADDING_X, strip.top() + PADDING_TOP),
        Pos2::new(strip.right() - PADDING_X, strip.bottom()),
    );
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(content)
            .layout(egui::Layout::left_to_right(egui::Align::Min)),
    );
    sideways_wheel(&mut child);
    child.set_clip_rect(strip.intersect(ui.clip_rect()));

    let output = egui::ScrollArea::horizontal()
        .id_salt(("mathcrab-ribbon", view.tab.label()))
        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
        .auto_shrink([false, false])
        .show(&mut child, |ui| {
            style_fields(ui, &palette);
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing = Vec2::ZERO;
                match view.tab {
                    RibbonTab::Insert => insert_tab(ui, view, out),
                    RibbonTab::Math => math_tab(ui, view, out),
                    RibbonTab::Text => text_tab(ui, view, out),
                    RibbonTab::Results => results_tab(ui, view, out),
                    RibbonTab::Calculate => calculate_tab(ui, view, out),
                    RibbonTab::Page => page_tab(ui, view, out),
                    RibbonTab::Plot => plot_tab(ui, view, out),
                    RibbonTab::Matrix => matrix_tab(ui, out),
                    RibbonTab::Area => area_tab(ui, view, out),
                    RibbonTab::HeaderFooter => {
                        if let Some(view) = &view.header_footer {
                            header_footer_tab(ui, view, &mut out.header_footer);
                        }
                    }
                }
            })
            .response
            .rect
            .width()
        });

    let hidden = output.inner - content.width();
    if hidden > 0.0 {
        let offset = output.state.clamped_offset().x;
        fade_edges(ui, strip, palette.ribbon, offset, hidden);
    }
}

/// Give drag values and combo boxes the look of input fields.
pub(super) fn style_fields(ui: &mut egui::Ui, palette: &Palette) {
    let style = ui.style_mut();
    for text_style in [egui::TextStyle::Button, egui::TextStyle::Body] {
        style
            .text_styles
            .insert(text_style, ui_font(TOOL_FONT_SIZE));
    }
    style.spacing.interact_size.y = TOOL_HEIGHT;
    style.spacing.button_padding = Vec2::new(8.0, 2.0);
    let widgets = &mut style.visuals.widgets;
    widgets.inactive.weak_bg_fill = palette.field;
    widgets.inactive.bg_fill = palette.field;
    widgets.inactive.bg_stroke = Stroke::new(1.0, palette.field_border);
    widgets.inactive.fg_stroke.color = palette.chrome_ink;
}

/// One titled Ribbon section; a hairline separates it from the previous one.
/// Large buttons and [`column`]s are placed side by side.
pub(super) fn group(ui: &mut egui::Ui, title: &str, content: impl FnOnce(&mut egui::Ui)) {
    let palette = Palette::for_theme(ui.visuals().dark_mode);
    if ui.min_rect().width() > 1.0 {
        let size = Vec2::new(13.0, RIBBON_HEIGHT - PADDING_TOP * 2.0);
        let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
        ui.painter().vline(
            rect.center().x.floor() + 0.5,
            rect.y_range(),
            Stroke::new(1.0, palette.hairline),
        );
    }
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing = Vec2::ZERO;
        let width = ui
            .horizontal_top(|ui| {
                ui.set_height(LARGE_TOOL_HEIGHT);
                ui.spacing_mut().item_spacing = Vec2::new(2.0, 0.0);
                content(ui);
            })
            .response
            .rect
            .width();
        let galley =
            ui.painter()
                .layout_no_wrap(title.to_owned(), ui_font(10.5), palette.chrome_muted);
        let size = Vec2::new(width.max(galley.size().x), TITLE_HEIGHT);
        let (rect, response) = ui.allocate_exact_size(size, egui::Sense::hover());
        response.widget_info(|| {
            egui::WidgetInfo::labeled(egui::Role::Label, true, format!("{title} group"))
        });
        let pos = rect.center() - galley.size() / 2.0;
        ui.painter().galley(pos, galley, palette.chrome_muted);
    });
}

/// Up to three small controls below each other, as tall as a large button.
pub(super) fn column(ui: &mut egui::Ui, content: impl FnOnce(&mut egui::Ui)) {
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing = Vec2::ZERO;
        content(ui);
    });
}

/// Two rows of small controls, centred on the height of a large button.
/// `content` is called for row 0 and row 1.
pub(super) fn two_rows(ui: &mut egui::Ui, mut content: impl FnMut(&mut egui::Ui, usize)) {
    column(ui, |ui| {
        for (index, gap) in [6.0, 8.0].into_iter().enumerate() {
            ui.add_space(gap);
            row(ui, |ui| content(ui, index));
        }
    });
}

/// One row of small controls.
pub(super) fn row(ui: &mut egui::Ui, content: impl FnOnce(&mut egui::Ui)) {
    ui.horizontal(|ui| {
        ui.set_min_height(TOOL_HEIGHT);
        ui.spacing_mut().item_spacing.x = 2.0;
        content(ui);
    });
}

/// A labelled [field](Tool::field) that shows the current choice and opens the
/// others.
fn field_menu(
    ui: &mut egui::Ui,
    label: &str,
    label_width: f32,
    field: Tool<'_>,
    content: impl FnOnce(&mut egui::Ui),
) {
    row(ui, |ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        // Only painted: the field itself carries the accessible name.
        let (rect, _) =
            ui.allocate_exact_size(Vec2::new(label_width, TOOL_HEIGHT), egui::Sense::hover());
        ui.painter().text(
            Pos2::new(rect.left() + 6.0, rect.center().y),
            egui::Align2::LEFT_CENTER,
            label,
            ui_font(TOOL_FONT_SIZE),
            Palette::for_theme(ui.visuals().dark_mode).chrome_ink,
        );
        tool_menu(ui, field, "", |ui| {
            ui.set_min_width(150.0);
            content(ui);
        });
    });
}

/// Icon and two lines of text in the size of a large button, for a state that
/// cannot be clicked. `marked` makes an unusual state stand out.
fn large_note(ui: &mut egui::Ui, icon: Icon, caption: &str, hint: &str, marked: bool) {
    let palette = Palette::for_theme(ui.visuals().dark_mode);
    let size = Vec2::new(72.0, LARGE_TOOL_HEIGHT);
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::hover());
    let name = caption.replace('\n', " ");
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, &name));
    if marked {
        let fill = palette.icon_accent.gamma_multiply(0.16);
        ui.painter().rect_filled(rect.shrink(1.0), 5.0, fill);
    }
    let center = Pos2::new(rect.center().x, rect.top() + 20.0);
    paint_large_icon(
        ui.painter(),
        icon,
        center,
        palette.chrome_muted,
        palette.icon_accent,
    );
    for (index, line) in caption.lines().enumerate() {
        ui.painter().text(
            Pos2::new(rect.center().x, rect.top() + 37.0 + index as f32 * 13.0),
            egui::Align2::CENTER_TOP,
            line,
            ui_font(TOOL_FONT_SIZE),
            palette.chrome_soft,
        );
    }
    response.on_hover_text(hint);
}

/// Small icon-and-label command inside a [`column`].
type Command<'a> = (Icon, &'a str, &'a str, RibbonAction);

/// Large buttons, one per command.
fn large_tools(ui: &mut egui::Ui, out: &mut RibbonOutput, enabled: bool, tools: &[LargeCommand]) {
    for (icon, name, caption, hint, action) in tools {
        let tool = Tool::new(*icon, *name)
            .caption(*caption)
            .large()
            .enabled(enabled);
        out.tool(ui, tool, hint, *action);
    }
}

/// Large command: icon, accessible name, caption, hint and action.
type LargeCommand<'a> = (Icon, &'a str, &'a str, &'a str, RibbonAction);

/// Up to three small commands below each other.
fn small_tools(ui: &mut egui::Ui, out: &mut RibbonOutput, enabled: bool, tools: &[Command]) {
    column(ui, |ui| {
        for (icon, name, hint, action) in tools {
            let tool = Tool::new(*icon, *name).enabled(enabled);
            out.tool(ui, tool, hint, *action);
        }
    });
}

fn insert_tab(ui: &mut egui::Ui, view: &RibbonView, out: &mut RibbonOutput) {
    let idle = !view.editing;
    group(ui, "Blocks", |ui| {
        let math = Tool::new(Icon::MathRegion, "Math region")
            .caption("Math")
            .large()
            .selected(view.placement == Some(RegionTool::Math))
            .enabled(idle);
        out.tool(
            ui,
            math,
            "Click a page to place a math region, or click an empty spot and start typing",
            RibbonAction::InsertMath,
        );
        let text = Tool::new(Icon::TextBox, "Text box")
            .caption("Text box")
            .large()
            .selected(view.placement == Some(RegionTool::RichText))
            .enabled(idle);
        out.tool(
            ui,
            text,
            "Text anywhere on the page, with formatting and inline math",
            RibbonAction::InsertTextBox,
        );
        large_tools(
            ui,
            out,
            idle,
            &[(
                Icon::TextBlock,
                "Text block",
                "Text block",
                "Text across the full page width; content below moves down",
                RibbonAction::InsertTextBlock,
            )],
        );
        large_tools(
            ui,
            out,
            true,
            &[
                (
                    Icon::Image,
                    "Image…",
                    "Image",
                    "Insert a PNG or JPEG picture",
                    RibbonAction::InsertImage,
                ),
                (
                    Icon::Table,
                    "Input table",
                    "Table",
                    "Table for entering data; each column becomes a vector",
                    RibbonAction::InsertInputTable,
                ),
                (
                    Icon::SolveBlock,
                    "Solve block",
                    "Solve\nblock",
                    "Solve equations with guess values, constraints and a solver",
                    RibbonAction::InsertSolveBlock,
                ),
                (
                    Icon::Area,
                    "Collapsible area",
                    "Area",
                    "Full-width section that can be collapsed and locked",
                    RibbonAction::InsertCollapsibleArea,
                ),
                (
                    Icon::PageAdd,
                    "New page",
                    "New\npage",
                    "Add a page after the current one and continue there",
                    RibbonAction::AddPage,
                ),
            ],
        );
    });
    group(ui, "Plots", |ui| {
        large_tools(
            ui,
            out,
            idle,
            &[
                (
                    Icon::PlotXy,
                    "XY plot",
                    "XY",
                    "Plot of one or more functions or data series",
                    RibbonAction::InsertXyPlot,
                ),
                (
                    Icon::PlotPolar,
                    "Polar plot",
                    "Polar",
                    "Plot of a radius over an angle",
                    RibbonAction::InsertPolarPlot,
                ),
                (
                    Icon::PlotContour,
                    "Contour",
                    "Contour",
                    "Lines of equal value of a function of two variables",
                    RibbonAction::InsertContourPlot,
                ),
                (
                    Icon::Plot3d,
                    "3D plot",
                    "3D",
                    "Surface, mesh or points in space",
                    RibbonAction::InsertPlot3DPlot,
                ),
            ],
        );
    });
    group(ui, "Input controls", |ui| {
        let control = |tool: InputControlTool| match tool {
            InputControlTool::Slider => (Icon::Slider, "Pick a number by dragging"),
            InputControlTool::CheckBox => (Icon::CheckBox, "Switch between two values"),
            InputControlTool::ComboBox => (Icon::ComboBox, "Pick one row of a list that opens"),
            InputControlTool::ListBox => (Icon::ListBox, "Pick one row of a visible list"),
            InputControlTool::TextBox => (Icon::TextField, "Type a value"),
            InputControlTool::RadioButton => (Icon::Radio, "Pick one of a few visible choices"),
            InputControlTool::Button => (Icon::Button, "Calculate again with a click"),
        };
        for tools in InputControlTool::ALL.chunks(3) {
            column(ui, |ui| {
                for &tool in tools {
                    let (icon, hint) = control(tool);
                    out.tool(
                        ui,
                        Tool::new(icon, tool.label()),
                        &format!("{hint}; the result is stored in a variable"),
                        RibbonAction::InsertInputControl(tool),
                    );
                }
            });
        }
    });
    group(ui, "From a file", |ui| {
        small_tools(
            ui,
            out,
            true,
            &[
                (
                    Icon::Import,
                    DataImportKind::Csv.label(),
                    "Read a CSV file into a matrix",
                    RibbonAction::InsertDataImport(DataImportKind::Csv),
                ),
                (
                    Icon::Table,
                    DataImportKind::Excel.label(),
                    "Read an Excel file into a matrix",
                    RibbonAction::InsertDataImport(DataImportKind::Excel),
                ),
                (
                    Icon::Include,
                    "Worksheet…",
                    "Use the definitions of another worksheet",
                    RibbonAction::InsertIncludeWorksheet,
                ),
            ],
        );
    });
}

fn math_tab(ui: &mut egui::Ui, view: &RibbonView, out: &mut RibbonOutput) {
    group(ui, "Operators", |ui| {
        let tool = Tool::new(Icon::Operators, "Operators").large();
        tool_menu(
            ui,
            tool,
            "Arithmetic, comparison, logic and definitions",
            |ui| {
                out.math_tiles(ui, OPERATOR_TILES);
            },
        );
        let tool = Tool::new(Icon::Calculus, "Calculus").large();
        tool_menu(ui, tool, "Derivatives, integrals, limits, sums", |ui| {
            out.math_tiles(ui, CALCULUS_TILES);
        });
        let tool = Tool::new(Icon::Matrix, "Matrices").large();
        tool_menu(ui, tool, "New matrix and matrix operators", |ui| {
            menu_heading(ui, "New matrix");
            if let Some((rows, cols)) = matrix_size_picker(ui) {
                let insert = MathEditAction::InsertMatrix { rows, cols };
                out.actions.push(RibbonAction::EditMath(insert));
            }
            out.math_tiles(ui, MATRIX_TILES);
        });
    });
    group(ui, "Names and units", |ui| {
        let tool = Tool::new(Icon::Functions, "All functions")
            .caption("Functions")
            .large()
            .selected(view.functions_open);
        out.tool(
            ui,
            tool,
            "Search all built-in functions in a side panel",
            RibbonAction::ToggleFunctionsBrowser,
        );
        let tool = Tool::new(Icon::Symbols, "Symbols").large();
        tool_menu(ui, tool, "Greek letters and constants", |ui| {
            symbols_menu(ui, out);
        });
        let tool = Tool::new(Icon::Units, "Units").large();
        tool_menu(ui, tool, "Attach a unit to a number", |ui| {
            units_menu(ui, out);
        });
        let current = format!("Labels: {}", view.label.unwrap_or_default().label());
        let tool = Tool::new(Icon::Label, current).caption("Label").large();
        let hint = "Tell a unit, constant or function apart from a variable of the same name";
        tool_menu(ui, tool, hint, |ui| {
            ui.set_min_width(250.0);
            let title = match view.label {
                Some(_) => "Label of this name",
                None => "Put the cursor in a name first",
            };
            menu_heading(ui, title);
            for &label in IdentifierLabel::ALL {
                let row = MenuRow::choice(label.label(), view.label == Some(label))
                    .example(label.example())
                    .enabled(view.label.is_some());
                if ui.add(row).clicked() {
                    out.actions.push(RibbonAction::SetLabel(label));
                    ui.close();
                }
            }
        });
    });
    group(ui, "Programs and algebra", |ui| {
        let tool = Tool::new(Icon::Programming, "Programming").large();
        tool_menu(ui, tool, "Loops, conditions and local variables", |ui| {
            programming_menu(ui, out);
        });
        let tool = Tool::new(Icon::Symbolics, "Symbolics").large();
        tool_menu(ui, tool, "Exact results: solve, simplify, factor", |ui| {
            symbolics_menu(ui, out);
        });
    });
    math_style_group(ui, view, out);
}

/// Font, size and colors of math. The title says which math changes.
fn math_style_group(ui: &mut egui::Ui, view: &RibbonView, out: &mut RibbonOutput) {
    let fmt = view.math.as_ref();
    let title = match view.math_target {
        MathTarget::Blocks(1) => "Style of this block".to_owned(),
        MathTarget::Blocks(count) => format!("Style of {count} blocks"),
        MathTarget::Worksheet => "Style of all math".to_owned(),
        MathTarget::Nothing => "Math style".to_owned(),
    };
    // The shared text tools report what was clicked as text actions.
    let text_actions = std::mem::take(&mut out.text_actions);
    group(ui, &title, |ui| {
        two_rows(ui, |ui, index| {
            if index == 1 {
                emphasis_tools(ui, fmt, out);
                let tool = Tool::new(Icon::Clear, "Clear formatting")
                    .caption("Reset")
                    .enabled(fmt.is_some());
                let hint = match view.math_target {
                    MathTarget::Worksheet => "Back to the built-in look for all math",
                    _ => "Look like the other math again",
                };
                out.text_tool(ui, tool, hint, TextFormatAction::ClearFormatting);
                return;
            }
            ui.add_space(4.0);
            ui.add_enabled_ui(fmt.is_some(), |ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                font_fields(ui, fmt, MATH_FONT_NAME, &mut |action| {
                    out.text_actions.push(action);
                });
            });
        });
        text_color_menu(ui, fmt, TextColor::Math, out);
        text_color_menu(ui, fmt, TextColor::MathHighlight, out);
    });
    out.math_formats = std::mem::replace(&mut out.text_actions, text_actions);
}

/// What the font list calls the built-in math font.
const MATH_FONT_NAME: &str = "Math font";

fn symbols_menu(ui: &mut egui::Ui, out: &mut RibbonOutput) {
    let mut constants: Vec<_> = CONSTANTS_PALETTE
        .iter()
        .map(|item| Tile {
            name: item.label,
            shortcut: shortcuts::keys_of(&Run::Symbol(item.symbol)),
            hint: item.label,
            art: TileArt::Glyph(item.symbol),
            value: RibbonAction::InsertConstant(item.symbol),
        })
        .collect();
    constants.sort_by_key(|tile| tile.name);
    // Tiles borrow their texts, so these outlive the menu call.
    let letters: Vec<(String, String)> = GREEK_PALETTE
        .iter()
        .map(|item| {
            (
                item.glyph.to_string(),
                format!("{}, Ctrl+G", item.latin_key),
            )
        })
        .collect();
    let greek = |uppercase: bool| {
        GREEK_PALETTE
            .iter()
            .zip(&letters)
            .filter(|(item, _)| item.uppercase == uppercase)
            .map(|(item, (glyph, keys))| Tile {
                name: item.name,
                shortcut: keys,
                hint: "Type the Latin letter, then press Ctrl+G",
                art: TileArt::Glyph(glyph),
                value: RibbonAction::InsertGreek(item.glyph),
            })
            .collect()
    };
    let sections = [
        TileSection {
            title: "Constants",
            shape: TileShape::Symbol,
            tiles: constants,
        },
        TileSection {
            title: "Greek letters",
            shape: TileShape::Letter,
            tiles: greek(false),
        },
        TileSection {
            title: "Greek capital letters",
            shape: TileShape::Letter,
            tiles: greek(true),
        },
    ];
    out.actions.extend(picture_menu(ui, &sections));
}

fn units_menu(ui: &mut egui::Ui, out: &mut RibbonOutput) {
    let sections: Vec<_> = UnitCategory::ALL
        .iter()
        .map(|&category| {
            let mut tiles: Vec<_> = UNIT_PALETTE
                .iter()
                .filter(|item| item.category == category)
                .map(|item| Tile {
                    name: item.label,
                    shortcut: "",
                    // Searching for "pressure" finds every pressure unit.
                    hint: category.label(),
                    art: TileArt::Glyph(item.symbol),
                    value: RibbonAction::InsertUnit(item.symbol),
                })
                .collect();
            tiles.sort_by_key(|tile| tile.name.to_lowercase());
            TileSection {
                title: category.label(),
                shape: TileShape::Symbol,
                tiles,
            }
        })
        .collect();
    out.actions.extend(picture_menu(ui, &sections));
}

fn programming_menu(ui: &mut egui::Ui, out: &mut RibbonOutput) {
    use ProgramStatementKind as Kind;
    ui.set_min_width(240.0);
    for (label, statement) in [
        ("Program block", None),
        ("Local assignment ←", Some(Kind::LocalAssign)),
        ("if", Some(Kind::If)),
        ("else if", Some(Kind::ElseIf)),
        ("also if", Some(Kind::AlsoIf)),
        ("else", Some(Kind::Else)),
        ("for", Some(Kind::For)),
        ("while", Some(Kind::While)),
        ("return", Some(Kind::Return)),
        ("break", Some(Kind::Break)),
        ("continue", Some(Kind::Continue)),
        ("try / on error", Some(Kind::Try)),
    ] {
        let action = statement.map_or(
            RibbonAction::InsertProgram,
            RibbonAction::InsertProgramStatement,
        );
        let shortcut = shortcuts::keys_for(&action);
        if ui.add(MenuRow::new(None, label, shortcut)).clicked() {
            out.actions.push(action);
            ui.close();
        }
    }
}

fn symbolics_menu(ui: &mut egui::Ui, out: &mut RibbonOutput) {
    let entries = |items: &'static [crate::symbolic_bridge::SymbolicPaletteItem]| {
        let mut entries: Vec<_> = items
            .iter()
            .map(|item| ListEntry {
                name: item.name,
                shortcut: "",
                description: item.description,
                value: RibbonAction::AddSymbolicKeyword(item.name),
            })
            .collect();
        entries.sort_by_key(|entry| entry.name);
        entries
    };
    let evaluation = ListEntry {
        name: "Symbolic evaluation →",
        shortcut: shortcuts::keys_for(&RibbonAction::InsertSymbolicEval),
        description: "Exact result instead of a decimal number",
        value: RibbonAction::InsertSymbolicEval,
    };
    let mut sections = vec![
        ("Evaluation", vec![evaluation]),
        ("Keywords", entries(SYMBOLIC_KEYWORDS)),
        ("With any keyword", entries(SYMBOLIC_MODIFIERS)),
    ];
    sections.extend((SYMBOLIC_SETTINGS.iter()).map(|(title, items)| (*title, entries(items))));
    out.actions.extend(list_menu(ui, &sections));
}

fn matrix_tab(ui: &mut egui::Ui, out: &mut RibbonOutput) {
    let edit = RibbonAction::EditMath;
    group(ui, "Rows", |ui| {
        large_tools(
            ui,
            out,
            true,
            &[
                (
                    Icon::RowAbove,
                    "Insert above",
                    "Insert\nabove",
                    "New row above the current one",
                    edit(MathEditAction::MatrixInsertRowAbove),
                ),
                (
                    Icon::RowBelow,
                    "Insert below",
                    "Insert\nbelow",
                    "New row below the current one (Shift+Enter)",
                    edit(MathEditAction::MatrixInsertRowBelow),
                ),
                (
                    Icon::RowDelete,
                    "Delete row",
                    "Delete\nrow",
                    "Remove the current row",
                    edit(MathEditAction::MatrixDeleteRow),
                ),
            ],
        );
    });
    group(ui, "Columns", |ui| {
        large_tools(
            ui,
            out,
            true,
            &[
                (
                    Icon::ColumnLeft,
                    "Insert left",
                    "Insert\nleft",
                    "New column left of the current one",
                    edit(MathEditAction::MatrixInsertColLeft),
                ),
                (
                    Icon::ColumnRight,
                    "Insert right",
                    "Insert\nright",
                    "New column right of the current one (Shift+Space)",
                    edit(MathEditAction::MatrixInsertColRight),
                ),
                (
                    Icon::ColumnDelete,
                    "Delete column",
                    "Delete\ncolumn",
                    "Remove the current column",
                    edit(MathEditAction::MatrixDeleteCol),
                ),
            ],
        );
    });
    group(ui, "Operators", |ui| {
        let tool = Tool::new(Icon::Operators, "Matrix operators")
            .caption("Matrix\noperators")
            .large();
        tool_menu(
            ui,
            tool,
            "Transpose, inverse, determinant, products",
            |ui| {
                out.math_tiles(ui, MATRIX_TILES);
            },
        );
    });
}

fn area_tab(ui: &mut egui::Ui, view: &RibbonView, out: &mut RibbonOutput) {
    let (collapsed, locked) = view.area.unwrap_or_default();
    group(ui, "Selected area", |ui| {
        let (icon, name, caption) = if collapsed {
            (Icon::Expand, "Expand area", "Expand")
        } else {
            (Icon::Collapse, "Collapse area", "Collapse")
        };
        let collapse = (
            icon,
            name,
            caption,
            "Hide or show the content of the area",
            RibbonAction::ToggleAreaCollapse,
        );
        let (icon, name, caption) = if locked {
            (Icon::Unlock, "Unlock area", "Unlock")
        } else {
            (Icon::Lock, "Lock area", "Lock")
        };
        let lock = (
            icon,
            name,
            caption,
            "Protect the content of the area from changes",
            RibbonAction::ToggleAreaLock,
        );
        let border = (
            Icon::Border,
            "Area border",
            "Border",
            "Show or hide the lines around the area",
            RibbonAction::ToggleAreaBorder,
        );
        large_tools(ui, out, true, &[collapse, lock, border]);
    });
}

fn plot_tab(ui: &mut egui::Ui, view: &RibbonView, out: &mut RibbonOutput) {
    let Some(plot) = view.plot else {
        return;
    };
    match plot.kind {
        PlotKind::Plot3D => surface_groups(ui, plot, out),
        PlotKind::Contour => contour_groups(ui, plot, out),
        _ => trace_groups(ui, plot, out),
    }
    group(ui, "Labels", |ui| {
        let tool = Tool::new(Icon::Titles, "Titles").large();
        out.tool(
            ui,
            tool,
            "Title of the plot, titles of the axes and names in the legend",
            RibbonAction::PlotOpenTitles,
        );
        if matches!(plot.kind, PlotKind::Xy | PlotKind::Polar) {
            let tool = Tool::new(Icon::Legend, "Legend")
                .large()
                .selected(plot.legend.is_some());
            tool_menu(ui, tool, "Show the names of the traces in a corner", |ui| {
                ui.set_min_width(150.0);
                for &(position, label) in PLOT_LEGENDS {
                    let action = RibbonAction::PlotSetLegend(position);
                    out.choice(ui, plot.legend == position, label, action);
                }
            });
        }
    });
    axes_group(ui, plot, out);
    if plot.kind == PlotKind::Plot3D {
        return;
    }
    group(ui, "Read values", |ui| {
        let tool = Tool::new(Icon::Marker, "Markers").large();
        tool_menu(ui, tool, "Straight lines at a chosen value", |ui| {
            ui.set_min_width(200.0);
            out.entry(ui, "Vertical marker", RibbonAction::PlotAddVerticalMarker);
            out.entry(
                ui,
                "Horizontal marker",
                RibbonAction::PlotAddHorizontalMarker,
            );
            let clear = MenuRow::new(None, "Clear markers", "").enabled(plot.marker_count > 0);
            if ui.add(clear).clicked() {
                out.actions.push(RibbonAction::PlotClearMarkers);
                ui.close();
            }
        });
        let tool = Tool::new(Icon::Crosshair, "Crosshair")
            .large()
            .selected(view.crosshair);
        out.tool(
            ui,
            tool,
            "Show the coordinates under the pointer",
            RibbonAction::PlotToggleCrosshair,
        );
    });
}

fn axes_group(ui: &mut egui::Ui, plot: PlotRibbonInfo, out: &mut RibbonOutput) {
    let names: &[(PlotAxis, Icon, &str)] = match plot.kind {
        PlotKind::Polar => &[
            (PlotAxis::X, Icon::PlotPolar, "Angle"),
            (PlotAxis::Y, Icon::AxisX, "Radius"),
        ],
        PlotKind::Plot3D => &[
            (PlotAxis::X, Icon::AxisX, "X axis"),
            (PlotAxis::Y, Icon::AxisY, "Y axis"),
            (PlotAxis::Z, Icon::AxisZ, "Z axis"),
        ],
        PlotKind::Xy | PlotKind::Contour => &[
            (PlotAxis::X, Icon::AxisX, "X axis"),
            (PlotAxis::Y, Icon::AxisY, "Y axis"),
        ],
    };
    group(ui, "Axes", |ui| {
        for &(axis, icon, name) in names {
            let tool = Tool::new(icon, name).large();
            tool_menu(
                ui,
                tool,
                "Scale, grid lines, tick marks and numbers",
                |ui| {
                    axis_menu(ui, plot, axis, out);
                },
            );
        }
        let flat = plot.kind != PlotKind::Plot3D;
        if flat {
            column(ui, |ui| {
                for (icon, name, hint, boxed) in [
                    (
                        Icon::AxesBoxed,
                        "Boxed",
                        "Draw the axes as a frame around the plot",
                        true,
                    ),
                    (
                        Icon::AxesCrossed,
                        "Crossed",
                        "Draw the axes through the origin",
                        false,
                    ),
                ] {
                    let current = plot.boxed == boxed;
                    let clicked = hinted(
                        ui,
                        Tool::new(icon, name).min_width(84.0).selected(current),
                        hint,
                    );
                    if clicked && !current {
                        out.actions.push(RibbonAction::PlotToggleBoxedCrossed);
                    }
                }
                out.check(
                    ui,
                    true,
                    plot.show_axis_expressions,
                    "Limits",
                    "Show the fields for the first and last value of the axes",
                    RibbonAction::PlotToggleAxisExpressions,
                );
            });
        }
        column(ui, |ui| {
            const LABEL: f32 = 78.0;
            if flat {
                let current = color_name(PLOT_GRID_COLORS, plot.grid_color);
                let tool = Tool::text("Grid color").caption(current).field(96.0);
                field_menu(ui, "Grid color", LABEL, tool, |ui| {
                    for &(label, color) in PLOT_GRID_COLORS {
                        let current = plot.grid_color == color;
                        let action = RibbonAction::PlotSetGridColor(color);
                        color_choice(ui, label, color, current, action, out);
                    }
                });
            }
            let current = PLOT_BACKGROUNDS
                .iter()
                .find(|(_, color)| *color == plot.background)
                .map_or("Custom", |(name, _)| *name);
            let tool = Tool::text("Background").caption(current).field(96.0);
            field_menu(ui, "Background", LABEL, tool, |ui| {
                for &(label, color) in PLOT_BACKGROUNDS {
                    let current = plot.background == color;
                    let action = RibbonAction::PlotSetBackground(color);
                    match color {
                        Some(color) => color_choice(ui, label, color, current, action, out),
                        None => out.choice(ui, current, label, action),
                    }
                }
            });
            if !flat {
                points_field(ui, plot, LABEL, 96.0, out);
            }
        });
    });
}

/// Settings of one axis. Check boxes leave the menu open, so that several can
/// be changed at once.
fn axis_menu(ui: &mut egui::Ui, plot: PlotRibbonInfo, axis: PlotAxis, out: &mut RibbonOutput) {
    let info = plot.axes[match axis {
        PlotAxis::X => 0,
        PlotAxis::Y => 1,
        PlotAxis::Z => 2,
    }];
    let edit = |edit| RibbonAction::PlotEditAxis(axis, edit);
    ui.set_min_width(210.0);
    let mut check = |ui: &mut egui::Ui, checked, label, hint, change| {
        out.check(ui, true, checked, label, hint, edit(change));
    };
    if plot.kind == PlotKind::Xy {
        check(
            ui,
            info.log,
            "Logarithmic scale",
            "Equal distances for equal ratios, for values over many powers of ten",
            PlotAxisEdit::ToggleLogScale,
        );
    }
    if plot.kind != PlotKind::Plot3D {
        check(
            ui,
            info.gridlines,
            "Grid lines",
            "Lines across the plot at every tick",
            PlotAxisEdit::ToggleGridlines,
        );
    }
    check(
        ui,
        info.ticks,
        "Tick marks",
        "Short marks on the axis",
        PlotAxisEdit::ToggleTicks,
    );
    check(
        ui,
        info.values,
        "Tick values",
        "Numbers beside the tick marks",
        PlotAxisEdit::ToggleTickValues,
    );
    ui.separator();
    menu_heading(ui, "Numbers");
    for &(format, label) in PLOT_TICK_FORMATS {
        let example = match format {
            PlotTickFormat::Automatic => "",
            PlotTickFormat::Decimal => "12500",
            PlotTickFormat::Scientific => "1.25 · 10⁴",
            PlotTickFormat::Engineering => "12.5 · 10³",
        };
        let row = MenuRow::choice(label, info.format == format).example(example);
        if ui.add(row).clicked() {
            out.actions.push(edit(PlotAxisEdit::SetFormat(format)));
            ui.close();
        }
    }
    if info.format == PlotTickFormat::Automatic {
        return;
    }
    ui.separator();
    menu_heading(ui, "Decimal places");
    row(ui, |ui| {
        ui.add_space(6.0);
        for decimals in [None, Some(0), Some(1), Some(2), Some(3), Some(4)] {
            let (name, label) = match decimals {
                None => ("As many as needed".to_owned(), "Auto".to_owned()),
                Some(count) => (format!("{count} decimal places"), count.to_string()),
            };
            let tool = Tool::text(name)
                .caption(label)
                .selected(info.decimals == decimals);
            if ui.add(tool).clicked() {
                out.actions.push(edit(PlotAxisEdit::SetDecimals(decimals)));
                ui.close();
            }
        }
    });
}

fn color_name(colors: &[(&'static str, PlotColor)], color: PlotColor) -> &'static str {
    colors
        .iter()
        .find(|(_, choice)| *choice == color)
        .map_or("Custom", |(name, _)| *name)
}

fn color_choice(
    ui: &mut egui::Ui,
    label: &str,
    color: PlotColor,
    current: bool,
    action: RibbonAction,
    out: &mut RibbonOutput,
) {
    let row = MenuRow::choice(label, current).swatch(Color32::from_rgb(color.r, color.g, color.b));
    if ui.add(row).clicked() {
        out.actions.push(action);
        ui.close();
    }
}

/// Number of points at which functions are calculated.
fn points_field(
    ui: &mut egui::Ui,
    plot: PlotRibbonInfo,
    label: f32,
    field: f32,
    out: &mut RibbonOutput,
) {
    let (choices, usual, most): (&[usize], usize, usize) = match plot.kind {
        PlotKind::Contour => (
            &[21, 41, 61, 101, 201],
            mathcrab_plot::DEFAULT_CONTOUR_GRID_RESOLUTION,
            mathcrab_plot::MAX_CONTOUR_GRID_RESOLUTION,
        ),
        PlotKind::Plot3D => (
            &[11, 21, 41, 61, 101],
            mathcrab_plot::DEFAULT_PLOT3D_GRID_RESOLUTION,
            mathcrab_plot::MAX_PLOT3D_GRID_RESOLUTION,
        ),
        PlotKind::Xy | PlotKind::Polar => (&[20, 50, 100, 500, 1000], 500, 3000),
    };
    let current = plot
        .points
        .map_or_else(|| "Automatic".to_owned(), |points| points.to_string());
    let tool = Tool::text("Points").caption(current).field(field);
    field_menu(ui, "Points", label, tool, |ui| {
        ui.set_min_width(190.0);
        let set = RibbonAction::PlotSetPoints;
        out.choice(ui, plot.points.is_none(), "Automatic", set(None));
        for &points in choices {
            let current = plot.points == Some(points);
            out.choice(ui, current, &points.to_string(), set(Some(points)));
        }
        ui.separator();
        let exact = NumberField {
            name: "Exactly",
            label_width: 70.0,
            hint: "Points at which each function is calculated",
            value: plot.points.unwrap_or(usual) as f64,
            default: None,
            rule: NumberRule::whole(2.0, most as f64),
        };
        if let Some(points) = exact.show(ui) {
            out.actions.push(set(Some(points as usize)));
        }
    });
}

/// Trace commands of XY and polar plots.
fn trace_groups(ui: &mut egui::Ui, plot: PlotRibbonInfo, out: &mut RibbonOutput) {
    group(ui, "Traces", |ui| {
        trace_buttons(ui, plot, out);
    });
    group(ui, "Selected trace", |ui| {
        const LABEL: f32 = 72.0;
        const FIELD: f32 = 104.0;
        let color = Color32::from_rgb(plot.color.r, plot.color.g, plot.color.b);
        let polar = plot.kind == PlotKind::Polar;
        // Columns and bars are plain areas.
        let filled = !polar
            && matches!(
                plot.trace_style,
                PlotTraceStyle::Column | PlotTraceStyle::Bar
            );
        column(ui, |ui| {
            if !polar {
                let current = PLOT_TRACE_TYPES
                    .iter()
                    .find(|choice| choice.style == plot.trace_style)
                    .map_or("Custom", |choice| choice.label);
                let tool = Tool::text("Trace type").caption(current).field(FIELD);
                field_menu(ui, "Type", LABEL, tool, |ui| {
                    let rows = PLOT_TRACE_TYPES.iter().map(|choice| {
                        let row = MenuRow::new(Some(choice.icon), choice.label, choice.needs)
                            .current(choice.style == plot.trace_style);
                        (choice.style, row)
                    });
                    let rows: Vec<_> = rows.collect();
                    let width = rows.iter().map(|(_, row)| row.natural_width(ui));
                    ui.set_min_width(width.fold(150.0, f32::max));
                    for (style, row) in rows {
                        if ui.add(row).clicked() {
                            out.actions.push(RibbonAction::PlotSetTraceStyle(style));
                            ui.close();
                        }
                    }
                });
            }
            let current = current_label(PLOT_LINE_STYLES, &plot.line_style);
            let tool = Tool::text("Line style")
                .caption(current)
                .field(FIELD)
                .enabled(!filled);
            field_menu(ui, "Line", LABEL, tool, |ui| {
                ui.set_min_width(190.0);
                for &(style, label) in PLOT_LINE_STYLES {
                    let sample = |painter: &egui::Painter, rect: egui::Rect, _: Color32| {
                        paint_line_sample(painter, rect, style, 1.5, color);
                    };
                    let row = MenuRow::choice(label, plot.line_style == style).sample(&sample);
                    if ui.add(row).clicked() {
                        out.actions.push(RibbonAction::PlotSetLineStyle(style));
                        ui.close();
                    }
                }
            });
            let tool = Tool::text("Thickness")
                .caption(format_thickness(plot.thickness))
                .field(FIELD)
                .enabled(!filled && plot.line_style != PlotLineStyle::None);
            field_menu(ui, "Thickness", LABEL, tool, |ui| {
                for &thickness in PLOT_THICKNESSES {
                    let sample = |painter: &egui::Painter, rect: egui::Rect, _: Color32| {
                        paint_line_sample(painter, rect, PlotLineStyle::Solid, thickness, color);
                    };
                    let current = (plot.thickness - thickness).abs() < 1e-6;
                    let label = format_thickness(thickness);
                    let row = MenuRow::choice(&label, current).sample(&sample);
                    if ui.add(row).clicked() {
                        out.actions.push(RibbonAction::PlotSetThickness(thickness));
                        ui.close();
                    }
                }
            });
        });
        column(ui, |ui| {
            let current = color_name(PLOT_COLORS, plot.color);
            let tool = Tool::text("Color").caption(current).field(FIELD);
            field_menu(ui, "Color", LABEL, tool, |ui| {
                for &(label, color) in PLOT_COLORS {
                    let action = RibbonAction::PlotSetColor(color);
                    color_choice(ui, label, color, plot.color == color, action, out);
                }
            });
            let current = current_label(PLOT_SYMBOLS, &plot.symbol);
            let tool = Tool::text("Symbol")
                .caption(current)
                .field(FIELD)
                .enabled(!filled);
            field_menu(ui, "Symbol", LABEL, tool, |ui| {
                ui.set_min_width(170.0);
                for &(symbol, label) in PLOT_SYMBOLS {
                    let sample = |painter: &egui::Painter, rect: egui::Rect, _: Color32| {
                        let center = Pos2::new(rect.right() - 10.0, rect.center().y);
                        paint_plot_symbol(painter, center, symbol, 5.0, color, 1.0);
                    };
                    let row = MenuRow::choice(label, plot.symbol == symbol).sample(&sample);
                    if ui.add(row).clicked() {
                        out.actions.push(RibbonAction::PlotSetSymbol(symbol));
                        ui.close();
                    }
                }
            });
            points_field(ui, plot, LABEL, FIELD, out);
        });
    });
}

fn paint_line_sample(
    painter: &egui::Painter,
    rect: egui::Rect,
    style: PlotLineStyle,
    thickness: f32,
    color: Color32,
) {
    if style == PlotLineStyle::None {
        return;
    }
    let y = rect.center().y;
    let pattern = style.dash_pattern();
    paint_plot_polyline(
        painter,
        &[Pos2::new(rect.left(), y), Pos2::new(rect.right(), y)],
        Stroke::new(thickness, color),
        (!pattern.is_empty()).then_some(pattern),
        thickness,
        1.0,
    );
}

fn trace_buttons(ui: &mut egui::Ui, plot: PlotRibbonInfo, out: &mut RibbonOutput) {
    let add = (
        Icon::TraceAdd,
        "Add trace",
        "Add",
        "Add another expression to the plot",
        RibbonAction::PlotAddTrace,
    );
    let remove = (
        Icon::TraceRemove,
        "Remove trace",
        "Remove",
        "Remove the selected trace",
        RibbonAction::PlotDeleteTrace,
    );
    large_tools(ui, out, true, &[add]);
    large_tools(ui, out, plot.trace_count > 0, &[remove]);
}

fn surface_groups(ui: &mut egui::Ui, plot: PlotRibbonInfo, out: &mut RibbonOutput) {
    group(ui, "Surfaces", |ui| {
        trace_buttons(ui, plot, out);
    });
    group(ui, "Look", |ui| {
        column(ui, |ui| {
            out.check(
                ui,
                true,
                plot.plot3d_wireframe,
                "Wireframe",
                "Draw the edges of the surface",
                RibbonAction::PlotToggle3DWireframe,
            );
            out.check(
                ui,
                true,
                plot.plot3d_surface_fill,
                "Surface fill",
                "Fill the surface",
                RibbonAction::PlotToggle3DSurfaceFill,
            );
            out.check(
                ui,
                true,
                plot.plot3d_colorbar,
                "Colorbar",
                "Show which color stands for which height",
                RibbonAction::PlotToggle3DColorbar,
            );
        });
        column(ui, |ui| {
            out.check(
                ui,
                true,
                plot.plot3d_use_colormap,
                "Colormap",
                "Color the surface by height",
                RibbonAction::PlotToggle3DColormap,
            );
            out.check(
                ui,
                true,
                plot.plot3d_perspective,
                "Perspective",
                "Make distant parts look smaller",
                RibbonAction::PlotToggle3DProjection,
            );
            let palette = current_label(PLOT_COLORMAPS, &plot.plot3d_colormap);
            let tool = Tool::text("Palette").caption(palette).field(116.0);
            field_menu(ui, "Palette", 56.0, tool, |ui| {
                for &(map, label) in PLOT_COLORMAPS {
                    let action = RibbonAction::PlotSet3DColormap(map);
                    out.choice(ui, plot.plot3d_colormap == map, label, action);
                }
            });
        });
    });
}

fn contour_groups(ui: &mut egui::Ui, plot: PlotRibbonInfo, out: &mut RibbonOutput) {
    group(ui, "Functions", |ui| {
        trace_buttons(ui, plot, out);
    });
    group(ui, "Look", |ui| {
        column(ui, |ui| {
            out.check(
                ui,
                true,
                plot.contour_filled,
                "Fill",
                "Fill the space between the lines",
                RibbonAction::PlotToggleContourFill,
            );
            out.check(
                ui,
                true,
                plot.contour_labels,
                "Line values",
                "Write the value on each line",
                RibbonAction::PlotToggleContourLabels,
            );
            out.check(
                ui,
                true,
                plot.contour_colorbar,
                "Colorbar",
                "Show which color stands for which value",
                RibbonAction::PlotToggleContourColorbar,
            );
        });
        column(ui, |ui| points_field(ui, plot, 52.0, 96.0, out));
    });
}

fn results_tab(ui: &mut egui::Ui, view: &RibbonView, out: &mut RibbonOutput) {
    const LABEL: f32 = 66.0;
    const FIELD: f32 = 118.0;
    let format = &view.result_format;
    let edit = RibbonAction::ResultFormatEdit;
    group(ui, "Applies to", |ui| {
        let (icon, caption, hint) = if view.format_region {
            (
                Icon::MathRegion,
                "Selected\nresult",
                "Changes apply to the selected result only. Click an empty spot to change the whole worksheet.",
            )
        } else {
            (
                Icon::FileNew,
                "Whole\nworksheet",
                "Changes apply to every result without its own format. Select a result to change only that one.",
            )
        };
        // Shows a state; there is nothing to click.
        large_note(ui, icon, caption, hint, false);
        let tool = Tool::new(Icon::Clear, "Clear override")
            .caption("Reset\nformat")
            .large()
            .enabled(view.format_override);
        out.tool(
            ui,
            tool,
            "Go back to the default format",
            edit(ResultFormatEdit::ClearAll),
        );
    });
    group(ui, "Numbers", |ui| {
        column(ui, |ui| {
            let current = number_style_label(format.number_style);
            let tool = Tool::text(format!("Number: {current}"))
                .caption(current)
                .field(FIELD);
            field_menu(ui, "Format", LABEL, tool, |ui| {
                for style in [
                    NumberStyle::General,
                    NumberStyle::Decimal,
                    NumberStyle::Scientific,
                    NumberStyle::Engineering,
                    NumberStyle::Percent,
                    NumberStyle::Fraction,
                ] {
                    let current = format.number_style == style;
                    let action = edit(ResultFormatEdit::SetNumberStyle(Some(style)));
                    out.choice(ui, current, number_style_label(style), action);
                }
                if view.format_region {
                    ui.separator();
                    let inherit = edit(ResultFormatEdit::SetNumberStyle(None));
                    out.entry(ui, "Same as worksheet", inherit);
                }
            });
            let current = radix_label(format.radix);
            let tool = Tool::text(format!("Radix: {current}"))
                .caption(radix_name(format.radix))
                .field(FIELD);
            field_menu(ui, "Base", LABEL, tool, |ui| {
                for radix in [
                    Radix::Binary,
                    Radix::Octal,
                    Radix::Decimal,
                    Radix::Hexadecimal,
                ] {
                    let action = edit(ResultFormatEdit::SetRadix(Some(radix)));
                    out.choice(ui, format.radix == radix, radix_name(radix), action);
                }
            });
            let current = complex_label(format.complex_display);
            let tool = Tool::text(format!("Complex: {current}"))
                .caption(complex_name(format.complex_display))
                .field(FIELD);
            field_menu(ui, "Complex", LABEL, tool, |ui| {
                for display in [
                    ComplexDisplay::CartesianI,
                    ComplexDisplay::CartesianJ,
                    ComplexDisplay::PolarRadians,
                    ComplexDisplay::PolarPiRadians,
                    ComplexDisplay::PolarDegrees,
                ] {
                    let action = edit(ResultFormatEdit::SetComplex(Some(display)));
                    let current = format.complex_display == display;
                    out.choice(ui, current, complex_name(display), action);
                }
            });
        });
        column(ui, |ui| {
            let defaults = ResultFormat::default();
            let decimals = NumberField {
                name: "Decimals",
                hint: "Digits after the decimal point",
                value: f64::from(format.precision),
                default: Some(f64::from(defaults.precision)),
                rule: NumberRule::whole(0.0, 15.0),
                label_width: 68.0,
            };
            if let Some(value) = decimals.show(ui) {
                out.format(ResultFormatEdit::SetPrecision(Some(value as u8)));
            }
            let trailing = format.show_trailing_zeros;
            out.check(
                ui,
                true,
                trailing,
                "Trailing zeros",
                "Fill up with zeros: 1.500 instead of 1.5",
                edit(ResultFormatEdit::SetTrailingZeros(Some(!trailing))),
            );
            let mixed = format.use_mixed_numbers;
            out.check(
                ui,
                true,
                mixed,
                "Mixed numbers",
                "Write fractions as 1 1/4 instead of 5/4",
                edit(ResultFormatEdit::SetMixedNumbers(Some(!mixed))),
            );
        });
    });
    group(ui, "Units", |ui| {
        column(ui, |ui| {
            let base = !format.unit.simplify_units;
            out.check(
                ui,
                true,
                base,
                "Base units only",
                "Write results in m, kg, s and the other base units: 5 kg·m/s² instead of 5 N",
                edit(ResultFormatEdit::SetSimplifyUnits(Some(base))),
            );
        });
    });
    group(ui, "Thresholds", |ui| {
        let defaults = ResultFormat::default();
        column(ui, |ui| {
            let field = |name, hint, value: u16, default: u16, max: f64| NumberField {
                name,
                hint,
                value: f64::from(value),
                default: Some(f64::from(default)),
                rule: NumberRule::whole(0.0, max),
                label_width: 78.0,
            };
            let exponential = field(
                "Scientific",
                "n: write numbers from 10ⁿ up, and from 10⁻ⁿ down, with a power of ten",
                format.exponential_threshold.into(),
                defaults.exponential_threshold.into(),
                15.0,
            );
            if let Some(value) = exponential.show(ui) {
                let value = Some(value as _);
                out.format(ResultFormatEdit::SetExponentialThreshold(value));
            }
            let zero = field(
                "Zero",
                "n: show numbers smaller than 10⁻ⁿ as 0",
                format.zero_threshold,
                defaults.zero_threshold,
                307.0,
            );
            if let Some(value) = zero.show(ui) {
                out.format(ResultFormatEdit::SetZeroThreshold(Some(value as _)));
            }
            let complex = field(
                "Complex",
                "n: hide the real or imaginary part when it is 10ⁿ times smaller than the other",
                format.complex_threshold,
                defaults.complex_threshold,
                307.0,
            );
            if let Some(value) = complex.show(ui) {
                out.format(ResultFormatEdit::SetComplexThreshold(Some(value as _)));
            }
        });
    });
    group(ui, "Matrices", |ui| {
        column(ui, |ui| {
            let indices = format.matrix.show_indices;
            out.check(
                ui,
                true,
                indices,
                "Show indices",
                "Number the rows and columns of matrix results",
                edit(ResultFormatEdit::SetMatrixShowIndices(Some(!indices))),
            );
            let nested = format.matrix.expand_nested_arrays;
            out.check(
                ui,
                true,
                nested,
                "Expand nested arrays",
                "Show matrices inside matrices in full",
                edit(ResultFormatEdit::SetMatrixExpandNested(Some(!nested))),
            );
        });
    });
}

fn radix_name(radix: Radix) -> &'static str {
    match radix {
        Radix::Binary => "Binary",
        Radix::Octal => "Octal",
        Radix::Decimal => "Decimal",
        Radix::Hexadecimal => "Hexadecimal",
    }
}

fn complex_name(display: ComplexDisplay) -> &'static str {
    match display {
        ComplexDisplay::CartesianI => "a + bi",
        ComplexDisplay::CartesianJ => "a + bj",
        ComplexDisplay::PolarRadians => "Polar, radians",
        ComplexDisplay::PolarPiRadians => "Polar, × π",
        ComplexDisplay::PolarDegrees => "Polar, degrees",
    }
}
fn text_tab(ui: &mut egui::Ui, view: &RibbonView, out: &mut RibbonOutput) {
    let fmt = view.text.as_ref();
    // New blocks start with one look for all text, not with paragraphs.
    let paragraphs = fmt.is_some() && view.text_target != TextTarget::NewBlocks;
    let editing = fmt.is_some() && view.text_target == TextTarget::Editing;
    group(ui, "Applies to", |ui| {
        text_target_note(ui, view.text_target)
    });
    group(ui, "Style", |ui| {
        let current = fmt.filter(|_| paragraphs).map(|f| f.style_name);
        style_menu(ui, &view.text_styles, current, view.text_target, out);
        let tool = Tool::new(Icon::Clear, "Clear formatting")
            .caption("Clear\nformat")
            .large()
            .enabled(fmt.is_some());
        let hint = "Back to plain text without colors";
        out.text_tool(ui, tool, hint, TextFormatAction::ClearFormatting);
    });
    group(ui, "Font", |ui| {
        two_rows(ui, |ui, index| {
            if index == 1 {
                character_tools(ui, fmt, paragraphs, out);
                return;
            }
            ui.add_space(4.0);
            ui.add_enabled_ui(fmt.is_some(), |ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                font_fields(ui, fmt, DEFAULT_TEXT_FAMILY, &mut |action| {
                    out.text_actions.push(action)
                });
            });
        });
        text_color_menu(ui, fmt, TextColor::Letters, out);
        text_color_menu(ui, fmt, TextColor::Highlight, out);
        text_color_menu(ui, fmt, TextColor::Background, out);
    });
    group(ui, "Paragraph", |ui| {
        two_rows(ui, |ui, index| {
            if index == 0 {
                alignment_tools(ui, fmt, paragraphs, true, out);
                return;
            }
            for (icon, name, caption, hint, action) in [
                (
                    Icon::IndentLess,
                    "Indent −",
                    "Outdent",
                    "Move the paragraph to the left",
                    TextFormatAction::DecreaseIndent,
                ),
                (
                    Icon::IndentMore,
                    "Indent +",
                    "Indent",
                    "Move the paragraph to the right",
                    TextFormatAction::IncreaseIndent,
                ),
            ] {
                let tool = Tool::new(icon, name).caption(caption).enabled(paragraphs);
                out.text_tool(ui, tool, hint, action);
            }
        });
        for (kind, icon, name, caption, hint) in [
            (
                ListKind::Bullet,
                Icon::ListBullet,
                "• List",
                "Bullets",
                "Turn the paragraphs into a bulleted list",
            ),
            (
                ListKind::Numbered,
                Icon::ListNumbered,
                "1. List",
                "Numbers",
                "Turn the paragraphs into a numbered list",
            ),
        ] {
            let tool = Tool::new(icon, name)
                .caption(caption)
                .large()
                .selected(fmt.is_some_and(|f| f.list_kind == kind))
                .enabled(paragraphs);
            out.text_tool(ui, tool, hint, TextFormatAction::ToggleList(kind));
        }
    });
    group(ui, "Links", |ui| {
        let tool = Tool::new(Icon::Link, "Link…").caption("Link").large();
        let hint = shortcuts::with_keys(
            "Link the selected text",
            shortcuts::keys_of(&Run::Hyperlink),
        );
        out.open_hyperlink |= hinted(ui, tool.enabled(editing), &hint);
        let tool = Tool::new(Icon::Label, "Tag…").caption("Tag").large();
        out.tool(
            ui,
            tool.enabled(view.can_tag),
            "Name the selected block, so that links can lead to it",
            RibbonAction::EditTag,
        );
    });
    group(ui, "Proofing", |ui| {
        super::spelling::spelling_menu(ui, &view.spelling, out);
    });
    group(ui, "Insert into text", |ui| {
        let tool = Tool::new(Icon::InlineMath, "Embedded math")
            .caption("Inline\nmath")
            .large();
        let hint = shortcuts::with_keys(
            "Calculate inside the text",
            shortcuts::keys_of(&Run::InlineMath),
        );
        out.insert_inline_math |= hinted(ui, tool.enabled(editing), &hint);
    });
}

/// What a color menu of the Text tab changes.
#[derive(Clone, Copy)]
pub(super) enum TextColor {
    Letters,
    Highlight,
    Background,
    /// Letters, digits and signs of math.
    Math,
    /// Behind a math block.
    MathHighlight,
}

/// Menu with the colors for the letters, for the marker behind them or for
/// the whole block.
pub(super) fn text_color_menu(
    ui: &mut egui::Ui,
    fmt: Option<&CurrentTextFormat>,
    part: TextColor,
    out: &mut RibbonOutput,
) {
    let (icon, name, caption, hint, palette, none) = match part {
        TextColor::Letters => (
            Icon::TextColor,
            "Text color",
            "Color",
            "Font color",
            TEXT_COLOR_PALETTE,
            "Automatic",
        ),
        TextColor::Highlight => (
            Icon::Highlight,
            "Highlight",
            "Highlight",
            "Text highlight color",
            TEXT_HIGHLIGHT_PALETTE,
            "No highlight",
        ),
        TextColor::Background => (
            Icon::TextBackground,
            "Background",
            "Background",
            "Color behind the whole text block",
            TEXT_BACKGROUND_PALETTE,
            "No background",
        ),
        TextColor::Math => (
            Icon::TextColor,
            "Math color",
            "Color",
            "Color of the math",
            TEXT_COLOR_PALETTE,
            "Automatic",
        ),
        TextColor::MathHighlight => (
            Icon::TextBackground,
            "Math background",
            "Background",
            "Color behind the math",
            TEXT_BACKGROUND_PALETTE,
            "No background",
        ),
    };
    let current = fmt.and_then(|f| {
        let color = match part {
            TextColor::Letters | TextColor::Math => &f.color,
            TextColor::Highlight | TextColor::MathHighlight => &f.highlight,
            TextColor::Background => &f.background,
        };
        color.as_deref()
    });
    let tool = Tool::new(icon, name)
        .caption(caption)
        .large()
        .icon_accent(current.and_then(color32_from_html))
        .enabled(fmt.is_some());
    tool_menu(ui, tool, hint, |ui| {
        ui.set_min_width(172.0);
        menu_heading(ui, hint);
        let choice = color_swatch_picker(ui, name, palette, none, current, none, none);
        if let Some(choice) = choice {
            out.text_actions.push(match part {
                TextColor::Letters | TextColor::Math => TextFormatAction::SetColor(choice),
                TextColor::Highlight | TextColor::MathHighlight => {
                    TextFormatAction::SetHighlight(choice)
                }
                TextColor::Background => TextFormatAction::SetBackground(choice),
            });
            ui.close();
        }
    });
}

/// Says what the controls of the Text tab change right now.
fn text_target_note(ui: &mut egui::Ui, target: TextTarget) {
    let (icon, caption, hint) = match target {
        TextTarget::Editing => (
            Icon::TextBox,
            "Text at the\ncursor".to_owned(),
            "Changes the marked text, or what you type next",
        ),
        TextTarget::Blocks(1) => (
            Icon::SelectAll,
            "Selected\nblock".to_owned(),
            "Changes all text in the selected block",
        ),
        TextTarget::Blocks(count) => (
            Icon::SelectAll,
            format!("{count} selected\nblocks"),
            "Changes all text in the selected blocks",
        ),
        TextTarget::HeaderFooter => (
            Icon::Header,
            "Header or\nfooter".to_owned(),
            "Changes the header or footer text",
        ),
        TextTarget::NewBlocks => (
            Icon::TextBlock,
            "New text\nblocks".to_owned(),
            "Nothing is selected: this sets how text blocks you add to this worksheet from now \
             on look. Existing ones stay as they are.",
        ),
        TextTarget::Nothing => (
            Icon::TextBox,
            "No text\nselected".to_owned(),
            "Click into text to format it, or on an empty spot to choose how new text looks",
        ),
    };
    large_note(ui, icon, &caption, hint, target == TextTarget::NewBlocks);
}

/// Bold, italic and the other toggles for single characters. `scripts` tells
/// whether raising and lowering text makes sense.
pub(super) fn character_tools(
    ui: &mut egui::Ui,
    fmt: Option<&CurrentTextFormat>,
    scripts: bool,
    out: &mut RibbonOutput,
) {
    emphasis_tools(ui, fmt, out);
    let on = |test: fn(&CurrentTextFormat) -> bool| fmt.is_some_and(test);
    for (icon, name, hint, selected, action) in [
        (
            Icon::Strikethrough,
            "S",
            "Strikethrough",
            on(|f| f.strikethrough),
            TextFormatAction::ToggleStrikethrough,
        ),
        (
            Icon::Subscript,
            "x₂",
            "Subscript",
            on(|f| f.script == TextScript::Subscript),
            TextFormatAction::ToggleSubscript,
        ),
        (
            Icon::Superscript,
            "x²",
            "Superscript",
            on(|f| f.script == TextScript::Superscript),
            TextFormatAction::ToggleSuperscript,
        ),
    ] {
        let tool = Tool::new(icon, name)
            .icon_only()
            .selected(selected)
            .enabled(fmt.is_some() && (scripts || !is_script(&action)));
        out.text_tool(ui, tool, hint, action);
    }
}

/// Bold, italic and underline.
pub(super) fn emphasis_tools(
    ui: &mut egui::Ui,
    fmt: Option<&CurrentTextFormat>,
    out: &mut RibbonOutput,
) {
    let on = |test: fn(&CurrentTextFormat) -> bool| fmt.is_some_and(test);
    for (icon, name, hint, selected, action) in [
        (
            Icon::Bold,
            "B",
            "Bold",
            on(|f| f.bold),
            TextFormatAction::ToggleBold,
        ),
        (
            Icon::Italic,
            "I",
            "Italic",
            on(|f| f.italic),
            TextFormatAction::ToggleItalic,
        ),
        (
            Icon::Underline,
            "U",
            "Underline",
            on(|f| f.underline),
            TextFormatAction::ToggleUnderline,
        ),
    ] {
        let tool = Tool::new(icon, name)
            .icon_only()
            .selected(selected)
            .enabled(fmt.is_some());
        out.text_tool(ui, tool, hint, action);
    }
}

fn is_script(action: &TextFormatAction) -> bool {
    matches!(
        action,
        TextFormatAction::ToggleSubscript | TextFormatAction::ToggleSuperscript
    )
}

pub(super) fn alignment_tools(
    ui: &mut egui::Ui,
    fmt: Option<&CurrentTextFormat>,
    enabled: bool,
    justify: bool,
    out: &mut RibbonOutput,
) {
    ui.add_space(4.0);
    segmented(ui, |ui| alignment_choices(ui, fmt, enabled, justify, out));
}

/// The buttons of [`alignment_tools`].
pub(super) fn alignment_choices(
    ui: &mut egui::Ui,
    fmt: Option<&CurrentTextFormat>,
    enabled: bool,
    justify: bool,
    out: &mut RibbonOutput,
) {
    for (value, icon, name, hint) in [
        (TextAlignment::Left, Icon::TextLeft, "Left", "Align left"),
        (TextAlignment::Center, Icon::TextCenter, "Center", "Center"),
        (
            TextAlignment::Right,
            Icon::TextRight,
            "Right",
            "Align right",
        ),
        (
            TextAlignment::Justify,
            Icon::TextJustify,
            "Justify",
            "Align both edges",
        ),
    ] {
        if value == TextAlignment::Justify && !justify {
            continue;
        }
        let tool = Tool::new(icon, name)
            .icon_only()
            .selected(fmt.is_some_and(|f| f.alignment == value))
            .enabled(enabled);
        out.text_tool(ui, tool, hint, TextFormatAction::SetAlignment(value));
    }
}

/// Searchable list of the fonts installed on this machine. Returns the family
/// the user picked.
fn font_family_picker(
    ui: &mut egui::Ui,
    current: Option<&str>,
    default_font: &str,
) -> Option<String> {
    const LIST_HEIGHT: f32 = 320.0;
    let current = current.unwrap_or(default_font);
    let query_id = ui.scope_id().with("text_font_query");
    let mut picked = None;
    let combo = egui::ComboBox::from_id_salt("text_font_family")
        .selected_text(current)
        .width(128.0)
        // Room for the search field above the list, which scrolls by itself.
        .height(LIST_HEIGHT + 80.0)
        .truncate()
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show_ui(ui, |ui| {
            let fonts = system_fonts();
            ui.set_min_width(240.0);
            let opened_with = ui.data(|data| data.get_temp::<String>(query_id));
            let just_opened = opened_with.is_none();
            let mut query = opened_with.unwrap_or_default();
            let search = ui
                .add(
                    egui::TextEdit::singleline(&mut query)
                        .hint_text("Search fonts…")
                        .desired_width(f32::INFINITY),
                )
                .accessible_name("Search fonts");
            if just_opened {
                search.request_focus();
            }
            if default_font == MATH_FONT_NAME
                && ui
                    .selectable_label(current == MATH_FONT_NAME, MATH_FONT_NAME)
                    .clicked()
            {
                picked = Some(MATH_FONT_NAME.to_string());
            }
            if current != MATH_FONT_NAME && !fonts.is_installed(current) {
                let shown = fonts.resolve(Some(current), false, false).family;
                ui.weak(format!("{current} is not installed; shown in {shown}."));
            }
            let matches = fonts.matching_families(&query);
            if search.lost_focus()
                && ui.input(|input| input.key_pressed(egui::Key::Enter))
                && !query.trim().is_empty()
            {
                picked = matches.first().map(|name| (*name).to_string());
            }
            if matches.is_empty() {
                ui.weak("No matching fonts");
            }
            let row_height = ui.spacing().interact_size.y;
            let mut list = egui::ScrollArea::vertical().max_height(LIST_HEIGHT);
            if just_opened && let Some(row) = matches.iter().position(|name| *name == current) {
                let step = row_height + ui.spacing().item_spacing.y;
                list =
                    list.vertical_scroll_offset((row as f32 * step - LIST_HEIGHT / 2.0).max(0.0));
            } else if search.changed() {
                list = list.vertical_scroll_offset(0.0);
            }
            list.show_rows(ui, row_height, matches.len(), |ui, rows| {
                ui.set_min_width(ui.available_width());
                for name in &matches[rows] {
                    if ui.selectable_label(*name == current, *name).clicked() {
                        picked = Some((*name).to_string());
                    }
                }
            });
            // The first, invisible pass only measures the popup and cannot take
            // focus, so the list still counts as just opened after it.
            if !ui.is_sizing_pass() {
                ui.data_mut(|data| data.insert_temp(query_id, query));
            }
            if picked.is_some() {
                ui.close();
            }
        });
    combo
        .response
        .accessible_name("Font")
        .on_hover_text("Font family");
    if combo.inner.is_none() {
        ui.data_mut(|data| data.remove::<String>(query_id));
    }
    picked
}

/// Font family and size of the current text; picks are passed to `apply`.
pub(super) fn font_fields(
    ui: &mut egui::Ui,
    fmt: Option<&CurrentTextFormat>,
    default_font: &str,
    apply: &mut dyn FnMut(TextFormatAction),
) {
    let family = fmt.and_then(|f| f.font_family.as_deref());
    if let Some(family) = font_family_picker(ui, family, default_font) {
        let family = Some(family).filter(|family| family != MATH_FONT_NAME);
        apply(TextFormatAction::SetFontFamily(family));
    }
    let size = fmt
        .and_then(|f| f.font_size)
        .unwrap_or(DEFAULT_RICH_TEXT_FONT_SIZE);
    egui::ComboBox::from_id_salt("text_font_size")
        .selected_text(format!("{size:.0} pt"))
        .width(62.0)
        .show_ui(ui, |ui| {
            for &candidate in TEXT_FONT_SIZES {
                let selected = (size - candidate).abs() < 0.01;
                if ui
                    .selectable_label(selected, format!("{candidate:.0} pt"))
                    .clicked()
                {
                    apply(TextFormatAction::SetFontSize(Some(candidate)));
                }
            }
        })
        .response
        .accessible_name("Size")
        .on_hover_text("Font size");
}

fn calculate_tab(ui: &mut egui::Ui, view: &RibbonView, out: &mut RibbonOutput) {
    let settings = &view.calculation;
    group(ui, "Calculation", |ui| {
        let tool = Tool::new(Icon::AutoCalculate, "Auto calculation")
            .caption("Automatic")
            .large()
            .selected(settings.auto_recalculate);
        out.tool(
            ui,
            tool,
            "Update results while you type. When this is off, press F5 to calculate.",
            RibbonAction::ToggleAutoCalculation,
        );
        let hint = shortcuts::with_keys(
            "Calculate every block again, also those that are up to date",
            shortcuts::keys_for(&RibbonAction::RecalculateAll),
        );
        large_tools(
            ui,
            out,
            true,
            &[(
                Icon::Calculate,
                "Calculate everything again",
                "Calculate\nall",
                &hint,
                RibbonAction::RecalculateAll,
            )],
        );
        large_tools(
            ui,
            out,
            true,
            &[(
                Icon::Stop,
                "Stop all calculations",
                "Stop",
                "Cancel all running calculations",
                RibbonAction::StopAllCalculations,
            )],
        );
        let tool = Tool::new(Icon::Disable, "Disable region")
            .caption("Skip\nblock")
            .large()
            .selected(view.selected_disabled)
            .enabled(view.has_selection);
        out.tool(
            ui,
            tool,
            "Leave the selected block out of the calculation",
            RibbonAction::ToggleDisableRegion,
        );
        large_tools(
            ui,
            out,
            true,
            &[(
                Icon::Reload,
                "Reload includes",
                "Reload\nfiles",
                "Read included worksheets from disk again",
                RibbonAction::ReloadIncludes,
            )],
        );
    });
    group(ui, "Worksheet settings", |ui| {
        settings_fields(ui, view, out)
    });
    group(ui, "Unit system", |ui| {
        for (index, systems) in UnitSystemSetting::ALL.chunks(3).enumerate() {
            column(ui, |ui| {
                for &system in systems {
                    let hint = format!("Display results in {} units", system.label());
                    let hint = match system {
                        UnitSystemSetting::None => "Leave the unit system open",
                        UnitSystemSetting::Custom => "Use the units chosen for this worksheet",
                        _ => &hint,
                    };
                    let tool = Tool::text(system.label())
                        .min_width(58.0)
                        .selected(view.unit_system == system);
                    out.tool(ui, tool, hint, RibbonAction::SetUnitSystem(system));
                }
            });
            if index == 0 {
                ui.add_space(2.0);
            }
        }
    });
    let count = view.error_count;
    let title = match count {
        0 => "No errors".to_owned(),
        1 => "1 error".to_owned(),
        _ => format!("{count} errors"),
    };
    group(ui, &title, |ui| {
        for navigations in ErrorNavigation::ALL.chunks(2) {
            column(ui, |ui| {
                ui.add_space(TOOL_HEIGHT / 2.0);
                for &navigation in navigations {
                    let icon = match navigation {
                        ErrorNavigation::First => Icon::First,
                        ErrorNavigation::Previous => Icon::PagePrev,
                        ErrorNavigation::Next => Icon::PageNext,
                        ErrorNavigation::Last => Icon::Last,
                    };
                    let name = navigation.label();
                    let caption = name.trim_end_matches(" Error");
                    let tool = Tool::new(icon, name).caption(caption).enabled(count > 0);
                    let hint = format!("Go to the {} error", caption.to_lowercase());
                    out.tool(ui, tool, &hint, RibbonAction::ErrorTrace(navigation));
                }
            });
        }
    });
}

/// Built-in variables and options of the worksheet.
fn settings_fields(ui: &mut egui::Ui, view: &RibbonView, out: &mut RibbonOutput) {
    /// Largest whole number that `f64` still represents exactly.
    const LARGEST_SEED: f64 = 9_007_199_254_740_991.0;
    let settings = &view.calculation;
    let defaults = mathcrab_document::CalculationSettings::default();
    column(ui, |ui| {
        let origin = NumberField {
            name: "ORIGIN",
            label_width: 60.0,
            hint: "Index of the first element of vectors and matrices, usually 0 or 1",
            value: f64::from(settings.origin),
            default: Some(f64::from(defaults.origin)),
            rule: NumberRule::whole(f64::from(i32::MIN), f64::from(i32::MAX)),
        };
        if let Some(value) = origin.show(ui) {
            out.actions.push(RibbonAction::SetOrigin(value as i32));
        }
        let tol = NumberField {
            name: "TOL",
            label_width: 60.0,
            hint: "Convergence tolerance of integrals, derivatives, root and solve blocks",
            value: settings.tol,
            default: Some(defaults.tol),
            rule: NumberRule::tolerance(),
        };
        if let Some(value) = tol.show(ui) {
            out.actions.push(RibbonAction::SetTol(value));
        }
        let ctol = NumberField {
            name: "CTOL",
            label_width: 60.0,
            hint: "How closely a solve block constraint must be met",
            value: settings.ctol,
            default: Some(defaults.ctol),
            rule: NumberRule::tolerance(),
        };
        if let Some(value) = ctol.show(ui) {
            out.actions.push(RibbonAction::SetCtol(value));
        }
    });
    column(ui, |ui| {
        let seed = NumberField {
            name: "Random seed",
            label_width: 92.0,
            hint: "Start value of the random number functions",
            value: settings.random_seed as f64,
            default: Some(defaults.random_seed as f64),
            rule: NumberRule::whole(0.0, LARGEST_SEED),
        };
        if let Some(value) = seed.show(ui) {
            out.actions.push(RibbonAction::SetRandomSeed(value as u64));
        }
        for option in [
            CalculationOption::ApproximateEquality,
            CalculationOption::StrictSingularity,
        ] {
            option_check(ui, settings, option, out);
        }
    });
    column(ui, |ui| {
        for option in [
            CalculationOption::TextFromOrigin,
            CalculationOption::SymbolicUnits,
        ] {
            option_check(ui, settings, option, out);
        }
        let tool = Tool::text("Redefinition warnings");
        let hint = "Which names get a wavy line when they are defined although they already have a meaning";
        tool_menu(ui, tool, hint, |ui| {
            redefinition_menu(ui, view.redefinition_warnings, out);
        });
    });
}

fn option_check(
    ui: &mut egui::Ui,
    settings: &mathcrab_document::CalculationSettings,
    option: CalculationOption,
    out: &mut RibbonOutput,
) {
    out.check(
        ui,
        true,
        option.get(settings),
        option.label(),
        option.hint(),
        RibbonAction::ToggleCalculationOption(option),
    );
}

/// Check boxes for all kinds of redefinitions. The menu stays open, since
/// often more than one is changed.
fn redefinition_menu(ui: &mut egui::Ui, warnings: RedefinitionWarnings, out: &mut RibbonOutput) {
    ui.set_min_width(210.0);
    let all = warnings == RedefinitionWarnings::ALL;
    let every = if all {
        RedefinitionWarnings::NONE
    } else {
        RedefinitionWarnings::ALL
    };
    let set = RibbonAction::SetRedefinitionWarnings;
    out.check(ui, true, all, "All", "Mark every redefinition", set(every));
    for (title, kinds) in [
        ("Built in", Redefinition::BUILT_IN.as_slice()),
        ("Defined further up", Redefinition::USER.as_slice()),
    ] {
        menu_heading(ui, title);
        for &kind in kinds {
            let shown = warnings.shows(kind);
            let mut next = warnings;
            next.set(kind, !shown);
            out.check(ui, true, shown, kind.label(), "", set(next));
        }
    }
}

fn page_tab(ui: &mut egui::Ui, view: &RibbonView, out: &mut RibbonOutput) {
    group(ui, "Paper", |ui| {
        let hint = format!(
            "Page size, orientation and margins · current: {}",
            view.page_setup_summary
        );
        large_tools(
            ui,
            out,
            true,
            &[(
                Icon::PageSetup,
                "Page setup…",
                "Page\nsetup",
                &hint,
                RibbonAction::OpenPageSetup,
            )],
        );
        large_tools(
            ui,
            out,
            true,
            &[(
                Icon::PageAdd,
                "New page",
                "New\npage",
                "Add a page after the current one and continue there",
                RibbonAction::AddPage,
            )],
        );
        large_tools(
            ui,
            out,
            view.page_count > 1,
            &[(
                Icon::PageRemove,
                "Remove page",
                "Remove\npage",
                "Remove the active page and its content",
                RibbonAction::RemovePage,
            )],
        );
    });
    group(ui, "Space at the cursor", |ui| {
        column(ui, |ui| {
            for (icon, name, hint, action) in [
                (
                    Icon::LineAdd,
                    "Add line",
                    "Move everything below the cursor down by one line",
                    RibbonAction::AddLine,
                ),
                (
                    Icon::LineRemove,
                    "Remove line",
                    "Remove one empty line below the cursor",
                    RibbonAction::RemoveLine,
                ),
                (
                    Icon::CloseGap,
                    "Close gap",
                    "Remove all empty lines between the cursor and the next block",
                    RibbonAction::CloseGap,
                ),
            ] {
                let tool = Tool::new(icon, name)
                    .min_width(100.0)
                    .enabled(view.has_crosshair);
                out.tool(ui, tool, hint, action);
            }
        });
    });
    group(ui, "Header and footer", |ui| {
        large_tools(
            ui,
            out,
            true,
            &[
                (
                    Icon::Header,
                    "Header",
                    "Header",
                    "Edit the header (or double-click the top page margin)",
                    RibbonAction::EditHeader,
                ),
                (
                    Icon::Footer,
                    "Footer",
                    "Footer",
                    "Edit the footer (or double-click the bottom page margin)",
                    RibbonAction::EditFooter,
                ),
            ],
        );
    });
    group(ui, "View", |ui| view_tools(ui, view, out));
    group(ui, "Arrange blocks", |ui| {
        let enabled = view.selected_count >= 2;
        for edges in AlignmentEdge::ALL.chunks(2) {
            column(ui, |ui| {
                ui.add_space(TOOL_HEIGHT / 2.0);
                for &edge in edges {
                    let (icon, caption) = match edge {
                        AlignmentEdge::Left => (Icon::AlignLeft, "Left"),
                        AlignmentEdge::Right => (Icon::AlignRight, "Right"),
                        AlignmentEdge::Top => (Icon::AlignTop, "Top"),
                        AlignmentEdge::Bottom => (Icon::AlignBottom, "Bottom"),
                    };
                    let tool = Tool::new(icon, edge.label())
                        .caption(caption)
                        .enabled(enabled);
                    let hint = format!("{} of the selected blocks", edge.label());
                    out.tool(ui, tool, &hint, RibbonAction::AlignSelection(edge));
                }
            });
        }
        column(ui, |ui| {
            for &axis in SeparationAxis::ALL {
                let (icon, caption, hint) = match axis {
                    SeparationAxis::Horizontal => (
                        Icon::SeparateHorizontal,
                        "Spread across",
                        "Move overlapping blocks apart sideways",
                    ),
                    SeparationAxis::Vertical => (
                        Icon::SeparateVertical,
                        "Spread down",
                        "Move overlapping blocks apart downwards",
                    ),
                };
                let tool = Tool::new(icon, axis.label())
                    .caption(caption)
                    .enabled(enabled);
                out.tool(ui, tool, hint, RibbonAction::SeparateSelection(axis));
            }
            out.check(
                ui,
                view.has_selection,
                view.selected_show_border,
                "Show border",
                "Draw a line around the selected block",
                RibbonAction::ToggleShowBorder,
            );
        });
    });
}

fn page_color_menu(
    ui: &mut egui::Ui,
    presentation: &mathcrab_document::PagePresentation,
    out: &mut RibbonOutput,
) {
    let current = presentation.background_html();
    let tool = Tool::new(Icon::PageColor, "Page color")
        .caption("Page\ncolor")
        .large();
    let hint = "Color of the paper, on screen and in print";
    tool_menu(ui, tool, hint, |ui| {
        ui.set_min_width(172.0);
        menu_heading(ui, "Color of the paper");
        let choice = color_swatch_picker(
            ui,
            "Page color",
            PAGE_BACKGROUND_PALETTE,
            "",
            current.as_deref(),
            "No color",
            "The plain page",
        );
        if let Some(choice) = choice {
            let color = choice
                .as_deref()
                .and_then(mathcrab_document::PagePresentation::parse_background);
            out.actions.push(RibbonAction::SetPageBackground(color));
            ui.close();
        }
    });
}

fn view_tools(ui: &mut egui::Ui, view: &RibbonView, out: &mut RibbonOutput) {
    let presentation = &view.page_presentation;
    column(ui, |ui| {
        for (mode, icon, name, hint) in [
            (
                PageViewMode::Page,
                Icon::PageSetup,
                "Page view",
                "Show the sheets of paper as they are printed",
            ),
            (
                PageViewMode::Draft,
                Icon::Area,
                "Draft view",
                "One long page with extra space beside it that is not printed",
            ),
        ] {
            let tool = Tool::new(icon, name)
                .min_width(100.0)
                .selected(presentation.view_mode == mode);
            out.tool(ui, tool, hint, RibbonAction::SetPageViewMode(mode));
        }
        let theme = Tool::new(Icon::Theme, view.theme_label.as_str());
        out.tool(
            ui,
            theme,
            "Switch between System, Light and Dark",
            RibbonAction::CycleTheme,
        );
    });
    let fine = presentation.grid_size == GridSize::Fine;
    let next = if fine {
        GridSize::Standard
    } else {
        GridSize::Fine
    };
    column(ui, |ui| {
        ui.add_space(TOOL_HEIGHT / 2.0);
        out.check(
            ui,
            true,
            view.show_grid,
            "Grid",
            "Show the grid that blocks snap to",
            RibbonAction::ToggleShowGrid,
        );
        out.check(
            ui,
            view.show_grid,
            presentation.show_major_grid,
            "Major lines",
            "Draw every few lines of the grid darker",
            RibbonAction::ToggleMajorGrid,
        );
    });
    column(ui, |ui| {
        ui.add_space(TOOL_HEIGHT / 2.0);
        out.check(
            ui,
            true,
            fine,
            "Fine grid",
            "Halve the distance between grid lines",
            RibbonAction::SetGridSize(next),
        );
        out.check(
            ui,
            true,
            presentation.show_page_frame,
            "Page frame",
            "Outline the printable part of the page",
            RibbonAction::TogglePageFrame,
        );
    });
    page_color_menu(ui, presentation, out);
    large_tools(
        ui,
        out,
        true,
        &[(
            Icon::Preferences,
            "Display…",
            "Display",
            "Theme and reduce-motion preferences",
            RibbonAction::OpenDisplaySettings,
        )],
    );
}
