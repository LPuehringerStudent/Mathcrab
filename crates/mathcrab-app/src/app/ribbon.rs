//! The fixed-height Ribbon body: nine tabs of grouped controls.
//!
//! [`show_ribbon`] only reads a [`RibbonView`] snapshot and records what was
//! clicked in a [`RibbonOutput`]; [`super::MathcrabApp`] applies the actions.
//!
//! Labels are dropped in steps ([`Density`]) when a tab would not fit the
//! window, and the strip scrolls sideways if even icons do not fit.

use super::chrome::{
    TOOL_FONT_SIZE, TOOL_HEIGHT, Tool, fade_edges, segmented, sideways_wheel, tool_check,
    tool_label, tool_menu, tool_note, ui_font,
};
use super::*;

/// Height of the Ribbon body shared by all nine tabs.
pub(super) const RIBBON_HEIGHT: f32 = 76.0;
const ROW_GAP: f32 = 2.0;
const PADDING_TOP: f32 = 6.0;
const PADDING_X: f32 = 12.0;

/// How many optional labels a Ribbon tab drops to fit the window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Density(u8);

impl Density {
    const ALL: [Self; 4] = [Self(0), Self(1), Self(2), Self(3)];

    /// Whether a label that may be dropped from step `step` on is still shown.
    fn shows(self, step: u8) -> bool {
        self.0 < step
    }

    /// The roomiest density known (or not yet known not) to fit `available`.
    fn pick(widths: &[f32; 4], available: f32) -> Self {
        Self::ALL
            .into_iter()
            .find(|density| widths[density.0 as usize] <= available)
            .unwrap_or(Self(3))
    }
}

/// Read-only application state the Ribbon displays.
pub(super) struct RibbonView {
    pub(super) tab: RibbonTab,
    pub(super) editing: bool,
    pub(super) placement: Option<RegionTool>,
    pub(super) has_selection: bool,
    pub(super) selected_count: usize,
    pub(super) selected_disabled: bool,
    pub(super) selected_show_border: bool,
    /// Collapsed and locked state of the selected area, if one is selected.
    pub(super) area: Option<(bool, bool)>,
    pub(super) label: IdentifierLabel,
    pub(super) unit_system: UnitSystemSetting,
    pub(super) picker: (usize, usize),
    pub(super) format_region: bool,
    pub(super) format_override: bool,
    pub(super) result_format: ResultFormat,
    pub(super) plot: Option<PlotRibbonInfo>,
    pub(super) crosshair: bool,
    pub(super) page: usize,
    pub(super) page_count: usize,
    pub(super) page_presentation: mathcrab_document::PagePresentation,
    pub(super) page_setup_summary: String,
    pub(super) theme_label: String,
    pub(super) show_grid: bool,
    pub(super) calculation: mathcrab_document::CalculationSettings,
    pub(super) error_count: usize,
    pub(super) functions_open: bool,
    pub(super) sandbox: String,
    pub(super) text: Option<CurrentTextFormat>,
}

/// Everything the user asked for in the Ribbon this frame.
#[derive(Default)]
pub(super) struct RibbonOutput {
    pub(super) actions: Vec<RibbonAction>,
    pub(super) text_actions: Vec<TextFormatAction>,
    pub(super) open_hyperlink: bool,
    pub(super) insert_inline_math: bool,
}

impl RibbonOutput {
    /// Add `tool` and record `action` when it is clicked.
    fn tool(&mut self, ui: &mut egui::Ui, tool: Tool<'_>, hint: &str, action: RibbonAction) {
        if hinted(ui, tool, hint) {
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
        if hinted(ui, tool, hint) {
            self.text_actions.push(action);
        }
    }

    /// Add a menu entry that records `action` and closes the menu.
    fn entry(&mut self, ui: &mut egui::Ui, label: &str, action: RibbonAction) {
        if ui.button(label).clicked() {
            self.actions.push(action);
            ui.close();
        }
    }

    /// Add a menu choice that is highlighted while `selected`.
    fn choice(&mut self, ui: &mut egui::Ui, selected: bool, label: &str, action: RibbonAction) {
        if ui.selectable_label(selected, label).clicked() {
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

    fn format(&mut self, edit: ResultFormatEdit) {
        self.actions.push(RibbonAction::ResultFormatEdit(edit));
    }
}

fn hinted(ui: &mut egui::Ui, tool: Tool<'_>, hint: &str) -> bool {
    ui.add(tool)
        .on_hover_text(hint)
        .on_disabled_hover_text(hint)
        .clicked()
}

fn heading(ui: &mut egui::Ui, text: &str) {
    ui.label(egui::RichText::new(text).strong());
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

    // Natural widths measured so far per density. The probe text makes the
    // cache follow font and scale changes.
    let probe = ui
        .painter()
        .layout_no_wrap("Mathcrab".to_owned(), ui_font(TOOL_FONT_SIZE), palette.ink)
        .size()
        .x;
    let widths_id = egui::Id::unique((
        "mathcrab-ribbon-widths",
        view.tab.index(),
        view.plot.map(|plot| plot.kind as u8),
        probe.to_bits(),
    ));
    let mut widths: [f32; 4] = ui.data(|data| data.get_temp(widths_id)).unwrap_or_default();
    let density = Density::pick(&widths, content.width());

    let output = egui::ScrollArea::horizontal()
        .id_salt(("mathcrab-ribbon", view.tab.index()))
        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
        .auto_shrink([false, false])
        .show(&mut child, |ui| {
            style_fields(ui, &palette);
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing = Vec2::ZERO;
                match view.tab {
                    RibbonTab::Math => math_tab(ui, view, out),
                    RibbonTab::InputOutput => input_output_tab(ui, view, density, out),
                    RibbonTab::Functions => functions_tab(ui, view, out),
                    RibbonTab::MatricesTables => matrices_tab(ui, view, out),
                    RibbonTab::Plots => plots_tab(ui, view, density, out),
                    RibbonTab::Formatting => math_formatting_tab(ui, view, density, out),
                    RibbonTab::TextFormatting => text_formatting_tab(ui, view, density, out),
                    RibbonTab::Calculation => calculation_tab(ui, view, density, out),
                    RibbonTab::Document => document_tab(ui, view, density, out),
                }
            })
            .response
            .rect
            .width()
        });

    let width = output.inner;
    widths[density.0 as usize] = width;
    ui.data_mut(|data| data.insert_temp(widths_id, widths));
    if width > content.width() {
        if density < Density(3) {
            ui.ctx()
                .request_discard("Ribbon switches to a denser layout");
        }
        let offset = output.state.clamped_offset().x;
        let hidden = width - content.width();
        fade_edges(ui, strip, palette.ribbon, offset, hidden);
    }
}

/// Give drag values and combo boxes the look of input fields.
fn style_fields(ui: &mut egui::Ui, palette: &Palette) {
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
fn group(ui: &mut egui::Ui, title: &str, content: impl FnOnce(&mut egui::Ui)) {
    let palette = Palette::for_theme(ui.visuals().dark_mode);
    if ui.min_rect().width() > 1.0 {
        let size = Vec2::new(17.0, RIBBON_HEIGHT - PADDING_TOP * 2.0 - 2.0);
        let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
        ui.painter().vline(
            rect.center().x.floor() + 0.5,
            rect.y_range(),
            Stroke::new(1.0, palette.hairline),
        );
    }
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(0.0, ROW_GAP);
        content(ui);
        let mut job = LayoutJob::default();
        job.append(
            &title.to_uppercase(),
            0.0,
            TextFormat {
                extra_letter_spacing: 0.7,
                ..TextFormat::simple(ui_font(9.0), palette.chrome_muted)
            },
        );
        let galley = ui.painter().layout_job(job);
        let (rect, response) =
            ui.allocate_exact_size(Vec2::new(galley.size().x + 6.0, 14.0), egui::Sense::hover());
        response.widget_info(|| {
            egui::WidgetInfo::labeled(egui::Role::Label, true, format!("{title} group"))
        });
        let pos = Pos2::new(rect.left() + 6.0, rect.center().y - galley.size().y / 2.0);
        ui.painter().galley(pos, galley, palette.chrome_muted);
    });
}

/// One row of controls inside a [`group`].
fn row(ui: &mut egui::Ui, content: impl FnOnce(&mut egui::Ui)) {
    ui.horizontal(|ui| {
        ui.set_min_height(TOOL_HEIGHT);
        ui.spacing_mut().item_spacing.x = 2.0;
        content(ui);
    });
}

fn math_tab(ui: &mut egui::Ui, view: &RibbonView, out: &mut RibbonOutput) {
    let idle = !view.editing;
    group(ui, "Regions", |ui| {
        row(ui, |ui| {
            out.tool(
                ui,
                Tool::new(Icon::MathRegion, "Math region")
                    .selected(view.placement == Some(RegionTool::Math))
                    .enabled(idle),
                "Click a page to place a math region · Ctrl/Cmd+Shift+M",
                RibbonAction::InsertMath,
            );
            out.tool(
                ui,
                Tool::new(Icon::TextBox, "Text box")
                    .selected(view.placement == Some(RegionTool::RichText))
                    .enabled(idle),
                "Insert a rich text box with formatting and inline math",
                RibbonAction::InsertTextBox,
            );
            out.tool(
                ui,
                Tool::new(Icon::TextBlock, "Text block").enabled(idle),
                "Insert a full-width text block (Ctrl/Cmd+Shift+T)",
                RibbonAction::InsertTextBlock,
            );
        });
        row(ui, |ui| {
            let editable = view.has_selection && idle;
            out.tool(
                ui,
                Tool::new(Icon::Duplicate, "Duplicate").enabled(editable),
                "Duplicate selected region (Ctrl/Cmd+D)",
                RibbonAction::DuplicateRegion,
            );
            out.tool(
                ui,
                Tool::new(Icon::Delete, "Delete").enabled(editable),
                "Delete selected region (Delete or Backspace)",
                RibbonAction::DeleteRegion,
            );
        });
    });
    group(ui, "Operators & Symbols", |ui| {
        row(ui, |ui| {
            tool_menu(ui, Tool::new(Icon::Operators, "Operators"), "", |ui| {
                operators_menu(ui, out);
            });
            let symbols = Tool::new(Icon::Symbols, "Symbols (α β π)").caption("Symbols");
            tool_menu(ui, symbols, "", |ui| greek_menu(ui, out));
            tool_menu(ui, Tool::new(Icon::Calculus, "Calculus"), "", |ui| {
                calculus_menu(ui, out);
            });
            tool_menu(ui, Tool::new(Icon::Programming, "Programming"), "", |ui| {
                programming_menu(ui, out);
            });
        });
        row(ui, |ui| {
            tool_menu(ui, Tool::new(Icon::Symbolics, "Symbolics"), "", |ui| {
                symbolics_menu(ui, out);
            });
            tool_menu(ui, Tool::new(Icon::Constants, "Constants"), "", |ui| {
                constants_menu(ui, out);
            });
            tool_menu(ui, Tool::new(Icon::Label, "Labels"), "", |ui| {
                heading(ui, "Identifier Labels");
                ui.separator();
                labels_menu(ui, view, out);
            });
            tool_menu(ui, Tool::new(Icon::Units, "Units"), "", |ui| {
                units_menu(ui, view, out);
            });
        });
    });
}

fn operators_menu(ui: &mut egui::Ui, out: &mut RibbonOutput) {
    heading(ui, "Math Operators");
    ui.separator();
    egui::Grid::new("ribbon_operators_grid")
        .num_columns(4)
        .spacing([6.0, 6.0])
        .show(ui, |ui| {
            for (index, item) in OPERATOR_PALETTE.iter().enumerate() {
                let button = egui::Button::new(format!("{}  {}", item.glyph, item.label))
                    .min_size(Vec2::new(108.0, 24.0));
                if ui
                    .add(button)
                    .on_hover_text(format!("{} (shortcut: {})", item.label, item.shortcut))
                    .clicked()
                {
                    out.actions.push(RibbonAction::InsertOperator(item.kind));
                    ui.close();
                }
                if (index + 1) % 4 == 0 {
                    ui.end_row();
                }
            }
        });
}

fn greek_menu(ui: &mut egui::Ui, out: &mut RibbonOutput) {
    heading(ui, "Greek Letters (type Latin + Ctrl+G)");
    ui.separator();
    egui::Grid::new("ribbon_greek_grid")
        .num_columns(8)
        .spacing([4.0, 4.0])
        .show(ui, |ui| {
            for (index, item) in GREEK_PALETTE.iter().enumerate() {
                let button =
                    egui::Button::new(item.glyph.to_string()).min_size(Vec2::new(28.0, 24.0));
                if ui
                    .add(button)
                    .on_hover_text(format!(
                        "{} — type '{}' then Ctrl+G",
                        item.name, item.latin_key
                    ))
                    .clicked()
                {
                    out.actions.push(RibbonAction::InsertGreek(item.glyph));
                    ui.close();
                }
                if (index + 1) % 8 == 0 {
                    ui.end_row();
                }
            }
        });
}

fn calculus_menu(ui: &mut egui::Ui, out: &mut RibbonOutput) {
    heading(ui, "Calculus");
    for (label, action) in [
        ("∫  Integral (Ctrl+Shift+I)", RibbonAction::InsertIntegral),
        (
            "d/dx  Derivative (Ctrl+Shift+D)",
            RibbonAction::InsertDerivative { partial: false },
        ),
        (
            "∂/∂x  Partial Derivative",
            RibbonAction::InsertDerivative { partial: true },
        ),
        ("∑  Summation (Ctrl+Shift+4)", RibbonAction::InsertSummation),
        ("∏  Product (Ctrl+Shift+3)", RibbonAction::InsertProduct),
        ("lim  Limit", RibbonAction::InsertLimit),
        ("∇  Gradient (Ctrl+Shift+G)", RibbonAction::InsertGradient),
    ] {
        out.entry(ui, label, action);
    }
    ui.separator();
    heading(ui, "Symbolic Evaluation");
    out.entry(
        ui,
        "→  Symbolic Evaluation (Ctrl+.)",
        RibbonAction::InsertSymbolicEval,
    );
    out.entry(ui, "Hide LHS", RibbonAction::ToggleHideSymbolicLhs);
    out.entry(
        ui,
        "Hide Keywords",
        RibbonAction::ToggleHideSymbolicKeywords,
    );
    ui.separator();
    heading(ui, "Extended Operators");
    egui::Grid::new("ribbon_extended_ops_grid")
        .num_columns(3)
        .spacing([6.0, 4.0])
        .show(ui, |ui| {
            let postfix = RibbonAction::InsertPostfix;
            for (index, (label, action)) in [
                ("n!", postfix(PostfixKind::Factorial)),
                ("f′ Prime (Ctrl+')", RibbonAction::InsertPrime),
                ("%", postfix(PostfixKind::Percent)),
                ("Mᵀ (Ctrl+Shift+T)", postfix(PostfixKind::Transpose)),
                ("M⁻¹", postfix(PostfixKind::Inverse)),
                ("x̄ Conjugate", postfix(PostfixKind::Conjugate)),
                (
                    "→v Vectorize (Ctrl+Shift+^)",
                    postfix(PostfixKind::Vectorize),
                ),
                (
                    "u × v Cross (Ctrl+8)",
                    RibbonAction::InsertInfix(InfixKind::Cross),
                ),
                ("|M| Determinant", postfix(PostfixKind::Determinant)),
                ("∑v Vector Sum", postfix(PostfixKind::VectorSum)),
                (
                    "M⟨r⟩ Row (Ctrl+Shift+R)",
                    RibbonAction::InsertInfix(InfixKind::MatrixRow),
                ),
                (
                    "M⟨c⟩ Column (Ctrl+Shift+C)",
                    RibbonAction::InsertInfix(InfixKind::MatrixColumn),
                ),
                (
                    "≡ Global Define (Ctrl+Shift+~)",
                    RibbonAction::InsertGlobalDefine,
                ),
                ("= Bold Equality (Ctrl+=)", RibbonAction::InsertBoldEqual),
                (
                    "↵ Equation Break (Ctrl+Shift+Enter)",
                    RibbonAction::ToggleEquationBreak,
                ),
            ]
            .into_iter()
            .enumerate()
            {
                out.entry(ui, label, action);
                if (index + 1) % 3 == 0 {
                    ui.end_row();
                }
            }
        });
}

fn programming_menu(ui: &mut egui::Ui, out: &mut RibbonOutput) {
    use ProgramStatementKind as Kind;
    ui.set_min_width(230.0);
    heading(ui, "Programming");
    ui.separator();
    for (label, shortcut, statement) in [
        ("Program block", "]", None),
        ("Local assignment ←", "{", Some(Kind::LocalAssign)),
        ("if", "}", Some(Kind::If)),
        ("else if", "Ctrl+;", Some(Kind::ElseIf)),
        ("also if", "Ctrl+Shift+)", Some(Kind::AlsoIf)),
        ("else", "Ctrl+Shift+}", Some(Kind::Else)),
        ("for", "Ctrl+Shift+\"", Some(Kind::For)),
        ("while", "Ctrl+]", Some(Kind::While)),
        ("return", "Ctrl+\\", Some(Kind::Return)),
        ("break", "Ctrl+Shift+{", Some(Kind::Break)),
        ("continue", "Ctrl+Shift+:", Some(Kind::Continue)),
        ("try / on error", "Ctrl+[", Some(Kind::Try)),
    ] {
        if ui.add(MenuRow::new(None, label, shortcut)).clicked() {
            out.actions.push(statement.map_or(
                RibbonAction::InsertProgram,
                RibbonAction::InsertProgramStatement,
            ));
            ui.close();
        }
    }
}

fn symbolics_menu(ui: &mut egui::Ui, out: &mut RibbonOutput) {
    heading(ui, "Symbolic Keywords & Modifiers");
    ui.separator();
    out.entry(
        ui,
        "→ Insert Symbolic Evaluation (Ctrl+.)",
        RibbonAction::InsertSymbolicEval,
    );
    out.entry(
        ui,
        "Remove Last Keyword",
        RibbonAction::RemoveSymbolicKeyword,
    );
    out.entry(ui, "Hide LHS", RibbonAction::ToggleHideSymbolicLhs);
    out.entry(
        ui,
        "Hide Keywords",
        RibbonAction::ToggleHideSymbolicKeywords,
    );
    let mut keyword = |ui: &mut egui::Ui, name: &'static str, description: &str| {
        if ui.button(name).on_hover_text(description).clicked() {
            out.actions.push(RibbonAction::AddSymbolicKeyword(name));
            ui.close();
        }
    };
    ui.separator();
    ui.label(egui::RichText::new("Keywords").small().strong());
    egui::Grid::new("ribbon_symbolic_keywords_grid")
        .num_columns(3)
        .spacing([4.0, 3.0])
        .show(ui, |ui| {
            for (index, item) in SYMBOLIC_KEYWORDS.iter().enumerate() {
                keyword(ui, item.name, item.description);
                if (index + 1) % 3 == 0 {
                    ui.end_row();
                }
            }
        });
    ui.separator();
    ui.label(egui::RichText::new("Modifiers").small().strong());
    ui.horizontal_wrapped(|ui| {
        for item in SYMBOLIC_MODIFIERS {
            keyword(ui, item.name, item.description);
        }
    });
}

fn constants_menu(ui: &mut egui::Ui, out: &mut RibbonOutput) {
    heading(ui, "Math Constants");
    ui.separator();
    egui::Grid::new("ribbon_constants_grid")
        .num_columns(2)
        .spacing([6.0, 4.0])
        .show(ui, |ui| {
            for (index, item) in CONSTANTS_PALETTE.iter().enumerate() {
                out.entry(
                    ui,
                    &format!("{}  {}", item.symbol, item.label),
                    RibbonAction::InsertConstant(item.symbol),
                );
                if (index + 1) % 2 == 0 {
                    ui.end_row();
                }
            }
        });
}

fn labels_menu(ui: &mut egui::Ui, view: &RibbonView, out: &mut RibbonOutput) {
    for &label in IdentifierLabel::ALL {
        if ui
            .selectable_label(view.label == label, label.label())
            .on_hover_text(format!(
                "Assign '{}' label style to the active token",
                label.label()
            ))
            .clicked()
        {
            out.actions.push(RibbonAction::SetLabel(label));
            ui.close();
        }
    }
}

fn units_menu(ui: &mut egui::Ui, view: &RibbonView, out: &mut RibbonOutput) {
    heading(ui, "Unit System");
    ui.horizontal_wrapped(|ui| {
        for &kind in UnitSystemSetting::ALL {
            out.choice(
                ui,
                view.unit_system == kind,
                kind.label(),
                RibbonAction::SetUnitSystem(kind),
            );
        }
    });
    ui.separator();
    heading(ui, "Engineering Units");
    ui.separator();
    egui::ScrollArea::vertical()
        .max_height(320.0)
        .show(ui, |ui| {
            for &category in UnitCategory::ALL {
                ui.label(egui::RichText::new(category.label()).small().strong());
                ui.horizontal_wrapped(|ui| {
                    for item in UNIT_PALETTE.iter().filter(|u| u.category == category) {
                        if ui
                            .button(item.symbol)
                            .on_hover_text(format!("{} ({})", item.label, item.symbol))
                            .clicked()
                        {
                            out.actions.push(RibbonAction::InsertUnit(item.symbol));
                            ui.close();
                        }
                    }
                });
                ui.add_space(2.0);
            }
        });
}

fn input_output_tab(
    ui: &mut egui::Ui,
    view: &RibbonView,
    density: Density,
    out: &mut RibbonOutput,
) {
    group(ui, "Data & Include", |ui| {
        row(ui, |ui| {
            for (kind, icon) in [
                (DataImportKind::Csv, Icon::Import),
                (DataImportKind::Excel, Icon::Table),
            ] {
                out.tool(
                    ui,
                    Tool::new(icon, kind.label()),
                    &format!(
                        "Pick a file and insert a {} definition in the worksheet folder",
                        kind.function_name()
                    ),
                    RibbonAction::InsertDataImport(kind),
                );
            }
            out.tool(
                ui,
                Tool::new(Icon::Include, "Include Worksheet…").labelled(density.shows(3)),
                "Insert an Include Worksheet region importing definitions from a .mcrab file",
                RibbonAction::InsertIncludeWorksheet,
            );
            out.tool(
                ui,
                Tool::new(Icon::Reload, "Reload Includes").labelled(density.shows(2)),
                "Reload included worksheet definitions from disk and recalculate",
                RibbonAction::ReloadIncludes,
            );
        });
        row(ui, |ui| {
            tool_note(ui, format!("IO sandbox: {}", view.sandbox));
        });
    });
    group(ui, "Input Controls", |ui| {
        row(ui, |ui| {
            for &tool in InputControlTool::ALL {
                let icon = match tool {
                    InputControlTool::Slider => Icon::Slider,
                    InputControlTool::CheckBox => Icon::CheckBox,
                    InputControlTool::ComboBox => Icon::ComboBox,
                    InputControlTool::TextBox => Icon::TextField,
                    InputControlTool::RadioButton => Icon::Radio,
                };
                out.tool(
                    ui,
                    Tool::new(icon, tool.label()).labelled(density.shows(3)),
                    &format!(
                        "Insert an interactive {} control bound to a worksheet variable",
                        tool.label()
                    ),
                    RibbonAction::InsertInputControl(tool),
                );
            }
        });
        row(ui, |ui| tool_note(ui, "Bound to worksheet variables"));
    });
}

fn functions_tab(ui: &mut egui::Ui, view: &RibbonView, out: &mut RibbonOutput) {
    group(ui, "Browser", |ui| {
        row(ui, |ui| {
            out.tool(
                ui,
                Tool::new(Icon::Functions, "All Functions").selected(view.functions_open),
                "Toggle the searchable All Functions side panel with signatures and descriptions (F2)",
                RibbonAction::ToggleFunctionsBrowser,
            );
        });
        row(ui, |ui| tool_note(ui, "Search, signatures, descriptions"));
    });
    group(ui, "Categories", |ui| {
        let (first, second) = FunctionBrowserGroup::ALL.split_at(8);
        for groups in [first, second] {
            row(ui, |ui| {
                for &category in groups {
                    tool_menu(ui, Tool::text(category.label()), "", |ui| {
                        category_menu(ui, category, out);
                    });
                }
            });
        }
    });
}

fn category_menu(ui: &mut egui::Ui, category: FunctionBrowserGroup, out: &mut RibbonOutput) {
    heading(ui, category.label());
    ui.separator();
    egui::ScrollArea::vertical()
        .max_height(340.0)
        .show(ui, |ui| {
            let mut empty = true;
            for doc in category.docs() {
                empty = false;
                let button = egui::Button::new(format!("{}  ·  {}", doc.name, doc.signature))
                    .min_size(Vec2::new(260.0, 22.0));
                if ui.add(button).on_hover_text(doc.summary).clicked() {
                    out.actions.push(RibbonAction::InsertFunction(doc.name));
                    ui.close();
                }
            }
            if empty {
                ui.label("No functions in this category");
            }
        });
}

fn matrices_tab(ui: &mut egui::Ui, view: &RibbonView, out: &mut RibbonOutput) {
    let (rows, cols) = view.picker;
    group(ui, "Matrix Size", |ui| {
        row(ui, |ui| {
            let insert = Tool::new(Icon::Matrix, "Insert Matrix ▾").caption("Insert Matrix");
            tool_menu(ui, insert, "", |ui| {
                heading(ui, &format!("Insert Matrix ({rows}×{cols})"));
                ui.separator();
                egui::Grid::new("ribbon_matrix_size_picker")
                    .spacing([1.0, 1.0])
                    .show(ui, |ui| {
                        for r in 1..=6usize {
                            for c in 1..=8usize {
                                let glyph = if r <= rows && c <= cols { "■" } else { "□" };
                                let cell = egui::Button::new(glyph).min_size(Vec2::splat(13.0));
                                if ui
                                    .add(cell)
                                    .on_hover_text(format!("Insert {r}×{c} matrix"))
                                    .clicked()
                                {
                                    out.actions
                                        .push(RibbonAction::MatrixSetSize { rows: r, cols: c });
                                    ui.close();
                                }
                            }
                            ui.end_row();
                        }
                    });
            });
            tool_note(ui, format!("{rows}×{cols}"));
        });
        row(ui, |ui| tool_note(ui, "Pick rows × columns"));
    });
    group(ui, "Rows & Columns", |ui| {
        for tools in [
            [
                (
                    Icon::RowAbove,
                    "Insert Above",
                    "Insert a row above the active matrix cell",
                    RibbonAction::MatrixInsertRowAbove,
                ),
                (
                    Icon::RowBelow,
                    "Insert Below",
                    "Insert a row below the active matrix cell",
                    RibbonAction::MatrixInsertRowBelow,
                ),
                (
                    Icon::ColumnLeft,
                    "Insert Left",
                    "Insert a column left of the active matrix cell",
                    RibbonAction::MatrixInsertColLeft,
                ),
            ],
            [
                (
                    Icon::ColumnRight,
                    "Insert Right",
                    "Insert a column right of the active matrix cell",
                    RibbonAction::MatrixInsertColRight,
                ),
                (
                    Icon::RowDelete,
                    "Delete Row",
                    "Delete the active matrix row",
                    RibbonAction::MatrixDeleteRow,
                ),
                (
                    Icon::ColumnDelete,
                    "Delete Column",
                    "Delete the active matrix column",
                    RibbonAction::MatrixDeleteCol,
                ),
            ],
        ] {
            row(ui, |ui| {
                for (icon, label, hint, action) in tools {
                    out.tool(ui, Tool::new(icon, label), hint, action);
                }
            });
        }
    });
    group(ui, "Operators", |ui| {
        row(ui, |ui| {
            tool_menu(
                ui,
                Tool::new(Icon::Operators, "Matrix Operators"),
                "",
                |ui| {
                    heading(ui, "Matrix & Vector Operators");
                    ui.separator();
                    egui::Grid::new("ribbon_matrix_operators_grid")
                        .num_columns(2)
                        .spacing([6.0, 4.0])
                        .show(ui, |ui| {
                            for (index, item) in MATRIX_OPERATORS.iter().enumerate() {
                                if ui
                                    .button(format!("{}  {}", item.glyph, item.label))
                                    .on_hover_text(format!(
                                        "{} (shortcut: {})",
                                        item.label, item.shortcut
                                    ))
                                    .clicked()
                                {
                                    out.actions
                                        .push(RibbonAction::InsertMatrixOperator(item.kind));
                                    ui.close();
                                }
                                if (index + 1) % 2 == 0 {
                                    ui.end_row();
                                }
                            }
                        });
                },
            );
        });
        row(ui, |ui| tool_note(ui, "Wrap active matrix"));
    });
}

fn plots_tab(ui: &mut egui::Ui, view: &RibbonView, density: Density, out: &mut RibbonOutput) {
    let idle = !view.editing;
    let enabled = view.plot.is_some() && idle;
    group(ui, "Insert", |ui| {
        row(ui, |ui| {
            for (icon, label, hint, action) in [
                (
                    Icon::PlotXy,
                    "XY Plot",
                    "Insert an interactive XY plot at the insertion point (Ctrl+2)",
                    RibbonAction::InsertXyPlot,
                ),
                (
                    Icon::PlotPolar,
                    "Polar Plot",
                    "Insert an interactive polar plot at the insertion point (Ctrl+4)",
                    RibbonAction::InsertPolarPlot,
                ),
                (
                    Icon::PlotContour,
                    "Contour",
                    "Insert a 2D contour plot at the insertion point (Ctrl+5)",
                    RibbonAction::InsertContourPlot,
                ),
                (
                    Icon::Plot3d,
                    "3D Plot",
                    "Insert an interactive 3D surface/mesh/scatter plot (Ctrl+3)",
                    RibbonAction::InsertPlot3DPlot,
                ),
            ] {
                let tool = Tool::new(icon, label).labelled(density.shows(3));
                out.tool(ui, tool.enabled(idle), hint, action);
            }
        });
        row(ui, |ui| tool_note(ui, "At cursor / insertion"));
    });
    group(ui, "Trace", |ui| {
        plot_trace_group(ui, view, density, enabled, out);
    });
    group(ui, "Axes & Style", |ui| {
        plot_axes_group(ui, view, density, enabled, out);
    });
}

fn plot_trace_group(
    ui: &mut egui::Ui,
    view: &RibbonView,
    density: Density,
    enabled: bool,
    out: &mut RibbonOutput,
) {
    let plot = view.plot;
    let on = |test: fn(PlotRibbonInfo) -> bool| plot.is_some_and(test);
    let tool = |icon, label| {
        Tool::new(icon, label)
            .labelled(density.shows(2))
            .enabled(enabled)
    };
    row(ui, |ui| {
        out.tool(
            ui,
            tool(Icon::TraceAdd, "Add Trace"),
            "Add another trace expression row to the active plot",
            RibbonAction::PlotAddTrace,
        );
        out.tool(
            ui,
            tool(Icon::TraceRemove, "Remove Trace")
                .enabled(enabled && on(|info| info.trace_count > 0)),
            "Remove the active trace from the plot",
            RibbonAction::PlotDeleteTrace,
        );
        match plot.map(|info| info.kind) {
            Some(PlotKind::Plot3D) => {
                out.tool(
                    ui,
                    tool(Icon::Wireframe, "Wireframe").selected(on(|info| info.plot3d_wireframe)),
                    "Toggle 3D wireframe edges",
                    RibbonAction::PlotToggle3DWireframe,
                );
                out.tool(
                    ui,
                    tool(Icon::Surface, "Surface Fill")
                        .selected(on(|info| info.plot3d_surface_fill)),
                    "Toggle shaded 3D surface fill",
                    RibbonAction::PlotToggle3DSurfaceFill,
                );
            }
            Some(PlotKind::Contour) => {
                out.tool(
                    ui,
                    tool(Icon::Surface, "Fill").selected(on(|info| info.contour_filled)),
                    "Toggle filled contour color bands",
                    RibbonAction::PlotToggleContourFill,
                );
                out.tool(
                    ui,
                    tool(Icon::Label, "Labels").selected(on(|info| info.contour_labels)),
                    "Toggle contour value labels",
                    RibbonAction::PlotToggleContourLabels,
                );
            }
            _ => {
                let hint = "Trace rendering style (Line, Bar, Scatter, …)";
                tool_menu(ui, tool(Icon::TraceType, "Trace Type"), hint, |ui| {
                    for &(style, label) in PLOT_TRACE_STYLES {
                        let selected = plot.is_some_and(|info| info.trace_style == style);
                        out.choice(ui, selected, label, RibbonAction::PlotSetTraceStyle(style));
                    }
                });
                let hint = "Trace line dash style";
                tool_menu(ui, tool(Icon::LineStyle, "Line Style"), hint, |ui| {
                    for &(style, label) in PLOT_LINE_STYLES {
                        let selected = plot.is_some_and(|info| info.line_style == style);
                        out.choice(ui, selected, label, RibbonAction::PlotSetLineStyle(style));
                    }
                });
            }
        }
    });
    row(ui, |ui| match plot.map(|info| info.kind) {
        Some(PlotKind::Plot3D) => {
            out.tool(
                ui,
                tool(Icon::Color, "Colormap").selected(on(|info| info.plot3d_use_colormap)),
                "Toggle colormap surface coloring",
                RibbonAction::PlotToggle3DColormap,
            );
            let hint = "Select the 3D colormap palette";
            tool_menu(ui, tool(Icon::Legend, "Palette"), hint, |ui| {
                for &(colormap, label) in PLOT_COLORMAPS {
                    let selected = plot.is_some_and(|info| info.plot3d_colormap == colormap);
                    let action = RibbonAction::PlotSet3DColormap(colormap);
                    out.choice(ui, selected, label, action);
                }
            });
            let perspective = on(|info| info.plot3d_perspective);
            let label = if perspective {
                "Perspective"
            } else {
                "Orthographic"
            };
            out.tool(
                ui,
                tool(Icon::Projection, label).selected(perspective),
                "Toggle Perspective/Orthographic 3D projection",
                RibbonAction::PlotToggle3DProjection,
            );
            out.tool(
                ui,
                tool(Icon::Colorbar, "Colorbar").selected(on(|info| info.plot3d_colorbar)),
                "Toggle 3D Z color bar legend",
                RibbonAction::PlotToggle3DColorbar,
            );
        }
        Some(PlotKind::Contour) => out.tool(
            ui,
            tool(Icon::Colorbar, "Colorbar").selected(on(|info| info.contour_colorbar)),
            "Toggle contour color bar legend",
            RibbonAction::PlotToggleContourColorbar,
        ),
        _ => {
            let hint = "Trace line thickness in points";
            tool_menu(ui, tool(Icon::Thickness, "Thickness"), hint, |ui| {
                for &thickness in PLOT_THICKNESSES {
                    let selected =
                        plot.is_some_and(|info| (info.thickness - thickness).abs() < 1e-6);
                    out.choice(
                        ui,
                        selected,
                        &format_thickness(thickness),
                        RibbonAction::PlotSetThickness(thickness),
                    );
                }
            });
            let hint = "Trace point symbol marker";
            tool_menu(ui, tool(Icon::Symbol, "Symbol"), hint, |ui| {
                for &(symbol, label) in PLOT_SYMBOLS {
                    let selected = plot.is_some_and(|info| info.symbol == symbol);
                    out.choice(ui, selected, label, RibbonAction::PlotSetSymbol(symbol));
                }
            });
            let color_tool = tool(Icon::Color, "Color");
            tool_menu(ui, color_tool, "Trace color", |ui| {
                for &(label, color) in PLOT_COLORS {
                    let text = egui::RichText::new(format!("■ {label}"))
                        .color(Color32::from_rgb(color.r, color.g, color.b));
                    let selected = plot.is_some_and(|info| info.color == color);
                    if ui.selectable_label(selected, text).clicked() {
                        out.actions.push(RibbonAction::PlotSetColor(color));
                        ui.close();
                    }
                }
            });
            out.tool(
                ui,
                tool(Icon::Legend, "Legend").selected(on(|info| info.legend_visible)),
                "Toggle the plot legend",
                RibbonAction::PlotToggleLegend,
            );
        }
    });
}

fn plot_axes_group(
    ui: &mut egui::Ui,
    view: &RibbonView,
    density: Density,
    enabled: bool,
    out: &mut RibbonOutput,
) {
    let on = |test: fn(PlotRibbonInfo) -> bool| view.plot.is_some_and(test);
    let tool = |icon, label| {
        Tool::new(icon, label)
            .labelled(density.shows(1))
            .enabled(enabled)
    };
    row(ui, |ui| {
        out.tool(
            ui,
            tool(Icon::LogX, "Log Scale X").selected(on(|info| info.log_x)),
            "Toggle base-10 logarithmic X/θ axis scaling",
            RibbonAction::PlotToggleLogX,
        );
        out.tool(
            ui,
            tool(Icon::LogY, "Log Scale Y").selected(on(|info| info.log_y)),
            "Toggle base-10 logarithmic Y/r axis scaling",
            RibbonAction::PlotToggleLogY,
        );
        let (icon, label) = if view.plot.is_none_or(|info| info.boxed) {
            (Icon::AxesBoxed, "Boxed")
        } else {
            (Icon::AxesCrossed, "Crossed")
        };
        out.tool(
            ui,
            tool(icon, label),
            "Toggle Crossed/Boxed axis style",
            RibbonAction::PlotToggleBoxedCrossed,
        );
        out.tool(
            ui,
            tool(Icon::Grid, "Gridlines").selected(on(|info| info.gridlines_x || info.gridlines_y)),
            "Toggle plot gridlines",
            RibbonAction::PlotToggleGridlines,
        );
    });
    row(ui, |ui| {
        let hint = "Add or clear vertical/horizontal marker lines";
        tool_menu(ui, tool(Icon::Marker, "Markers"), hint, |ui| {
            out.entry(ui, "Vertical Marker", RibbonAction::PlotAddVerticalMarker);
            out.entry(
                ui,
                "Horizontal Marker",
                RibbonAction::PlotAddHorizontalMarker,
            );
            let clear = egui::Button::new("Clear Markers");
            if ui
                .add_enabled(on(|info| info.marker_count > 0), clear)
                .clicked()
            {
                out.actions.push(RibbonAction::PlotClearMarkers);
                ui.close();
            }
        });
        out.tool(
            ui,
            tool(Icon::Crosshair, "Crosshair").selected(view.crosshair),
            "Toggle live hover crosshair and coordinate readout",
            RibbonAction::PlotToggleCrosshair,
        );
        out.tool(
            ui,
            tool(Icon::AxisExpression, "Axis Expr").selected(on(|info| info.show_axis_expressions)),
            "Toggle inline axis-expression placeholders",
            RibbonAction::PlotToggleAxisExpressions,
        );
    });
}

fn math_formatting_tab(
    ui: &mut egui::Ui,
    view: &RibbonView,
    density: Density,
    out: &mut RibbonOutput,
) {
    let format = &view.result_format;
    group(ui, "Number & Radix", |ui| {
        row(ui, |ui| {
            tool_label(
                ui,
                if view.format_region {
                    "Apply to: Region"
                } else {
                    "Apply to: Worksheet"
                },
            );
            let label = format!("Number: {}", number_style_label(format.number_style));
            tool_menu(ui, Tool::new(Icon::Number, label), "", |ui| {
                for style in [
                    NumberStyle::General,
                    NumberStyle::Decimal,
                    NumberStyle::Scientific,
                    NumberStyle::Engineering,
                    NumberStyle::Percent,
                    NumberStyle::Fraction,
                ] {
                    let edit = ResultFormatEdit::SetNumberStyle(Some(style));
                    out.choice(
                        ui,
                        format.number_style == style,
                        number_style_label(style),
                        RibbonAction::ResultFormatEdit(edit),
                    );
                }
                if view.format_region {
                    ui.separator();
                    let edit = ResultFormatEdit::SetNumberStyle(None);
                    out.entry(
                        ui,
                        "Inherit Worksheet",
                        RibbonAction::ResultFormatEdit(edit),
                    );
                }
            });
            let label = format!("Radix: {}", radix_label(format.radix));
            tool_menu(ui, Tool::new(Icon::Radix, label), "", |ui| {
                for radix in [
                    Radix::Decimal,
                    Radix::Binary,
                    Radix::Octal,
                    Radix::Hexadecimal,
                ] {
                    let edit = ResultFormatEdit::SetRadix(Some(radix));
                    out.choice(
                        ui,
                        format.radix == radix,
                        radix_label(radix),
                        RibbonAction::ResultFormatEdit(edit),
                    );
                }
            });
        });
        row(ui, |ui| {
            let label = format!("Complex: {}", complex_label(format.complex_display));
            tool_menu(ui, Tool::new(Icon::Complex, label), "", |ui| {
                for display in [
                    ComplexDisplay::CartesianI,
                    ComplexDisplay::CartesianJ,
                    ComplexDisplay::PolarRadians,
                    ComplexDisplay::PolarPiRadians,
                    ComplexDisplay::PolarDegrees,
                ] {
                    let edit = ResultFormatEdit::SetComplex(Some(display));
                    out.choice(
                        ui,
                        format.complex_display == display,
                        complex_label(display),
                        RibbonAction::ResultFormatEdit(edit),
                    );
                }
            });
            let trailing = format.show_trailing_zeros;
            out.check(
                ui,
                true,
                trailing,
                "Trailing Zeros",
                "Show trailing zeros after the decimal point",
                RibbonAction::ResultFormatEdit(ResultFormatEdit::SetTrailingZeros(Some(!trailing))),
            );
            let mixed = format.use_mixed_numbers;
            out.check(
                ui,
                true,
                mixed,
                "Mixed",
                "Display improper fractions as mixed numbers",
                RibbonAction::ResultFormatEdit(ResultFormatEdit::SetMixedNumbers(Some(!mixed))),
            );
        });
    });
    group(ui, "Precision & Display", |ui| {
        row(ui, |ui| {
            tool_label(ui, "Precision:");
            let precision = format.precision;
            segmented(ui, |ui| {
                let less = ResultFormatEdit::SetPrecision(Some(precision.saturating_sub(1)));
                out.tool(
                    ui,
                    Tool::new(Icon::Minus, "−")
                        .icon_only()
                        .enabled(precision > 0),
                    "Decrease decimal places",
                    RibbonAction::ResultFormatEdit(less),
                );
                tool_label(ui, precision.to_string());
                let more =
                    ResultFormatEdit::SetPrecision(Some(precision.saturating_add(1).min(15)));
                out.tool(
                    ui,
                    Tool::new(Icon::Plus, "+")
                        .icon_only()
                        .enabled(precision < 15),
                    "Increase decimal places",
                    RibbonAction::ResultFormatEdit(more),
                );
            });
            tool_menu(ui, Tool::new(Icon::Matrix, "Matrix"), "", |ui| {
                heading(ui, "Matrix Display");
                ui.separator();
                let mut indices = format.matrix.show_indices;
                if ui
                    .checkbox(&mut indices, "Show Indices")
                    .on_hover_text("Show row and column indices on matrix results")
                    .changed()
                {
                    out.format(ResultFormatEdit::SetMatrixShowIndices(Some(indices)));
                }
                let mut nested = format.matrix.expand_nested_arrays;
                if ui.checkbox(&mut nested, "Expand Nested Arrays").changed() {
                    out.format(ResultFormatEdit::SetMatrixExpandNested(Some(nested)));
                }
            });
        });
        row(ui, |ui| {
            tool_menu(ui, Tool::new(Icon::Threshold, "Thresholds"), "", |ui| {
                heading(ui, "Display Thresholds");
                ui.separator();
                let mut zero = format.zero_threshold;
                ui.label("Zero threshold:");
                if ui.add(egui::Slider::new(&mut zero, 0..=307)).changed() {
                    out.format(ResultFormatEdit::SetZeroThreshold(Some(zero)));
                }
                let mut complex = format.complex_threshold;
                ui.label("Complex threshold:");
                if ui.add(egui::Slider::new(&mut complex, 0..=307)).changed() {
                    out.format(ResultFormatEdit::SetComplexThreshold(Some(complex)));
                }
                let mut exponential = format.exponential_threshold;
                ui.label("Exponential threshold:");
                if ui
                    .add(egui::Slider::new(&mut exponential, 0..=15))
                    .changed()
                {
                    out.format(ResultFormatEdit::SetExponentialThreshold(Some(exponential)));
                }
            });
            let label = format!("Labels: {}", view.label.label());
            tool_menu(ui, Tool::new(Icon::Label, label), "", |ui| {
                heading(ui, "Identifier Label Styling");
                ui.separator();
                labels_menu(ui, view, out);
            });
            out.tool(
                ui,
                Tool::new(Icon::Clear, "Clear Override")
                    .labelled(density.shows(2))
                    .enabled(view.format_override),
                "Clear per-region result formatting overrides",
                RibbonAction::ResultFormatEdit(ResultFormatEdit::ClearAll),
            );
        });
    });
}

fn text_formatting_tab(
    ui: &mut egui::Ui,
    view: &RibbonView,
    density: Density,
    out: &mut RibbonOutput,
) {
    let fmt = view.text.as_ref();
    let enabled = fmt.is_some();
    group(ui, "Font & Style", |ui| {
        row(ui, |ui| {
            const STYLES: [(NamedTextStyle, &str); 5] = [
                (NamedTextStyle::Normal, "Normal"),
                (NamedTextStyle::Title, "Title"),
                (NamedTextStyle::Heading1, "Heading 1"),
                (NamedTextStyle::Heading2, "Heading 2"),
                (NamedTextStyle::Heading3, "Heading 3"),
            ];
            let current = fmt.map_or(NamedTextStyle::Normal, |f| f.style_name);
            let current = STYLES.iter().find(|(style, _)| *style == current);
            let label = format!("Styles: {}", current.map_or("Normal", |(_, label)| label));
            let styles = Tool::new(Icon::Paragraph, label).enabled(enabled);
            tool_menu(ui, styles, "Paragraph text style preset", |ui| {
                for (style, label) in STYLES {
                    if ui.button(label).clicked() {
                        out.text_actions
                            .push(TextFormatAction::SetNamedStyle(style));
                        ui.close();
                    }
                }
            });
            out.text_tool(
                ui,
                Tool::new(Icon::Clear, "Clear Formatting")
                    .labelled(density.shows(1))
                    .enabled(enabled),
                "Clear character and paragraph formatting",
                TextFormatAction::ClearFormatting,
            );
            ui.add_enabled_ui(enabled, |ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                font_fields(ui, fmt, &mut |action| out.text_actions.push(action));
            });
        });
        row(ui, |ui| {
            let on = |test: fn(&CurrentTextFormat) -> bool| fmt.is_some_and(test);
            for (icon, label, hint, selected, action) in [
                (
                    Icon::Bold,
                    "B",
                    "Bold (Ctrl+B)",
                    on(|f| f.bold),
                    TextFormatAction::ToggleBold,
                ),
                (
                    Icon::Italic,
                    "I",
                    "Italic (Ctrl+I)",
                    on(|f| f.italic),
                    TextFormatAction::ToggleItalic,
                ),
                (
                    Icon::Underline,
                    "U",
                    "Underline (Ctrl+U)",
                    on(|f| f.underline),
                    TextFormatAction::ToggleUnderline,
                ),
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
                let tool = Tool::new(icon, label)
                    .icon_only()
                    .selected(selected)
                    .enabled(enabled);
                out.text_tool(ui, tool, hint, action);
            }
            let color = fmt.and_then(|f| f.color.as_deref());
            let color_tool = Tool::new(Icon::TextColor, "A Color")
                .caption("Color")
                .icon_accent(color.and_then(color32_from_html))
                .enabled(enabled);
            tool_menu(ui, color_tool, "Font color", |ui| {
                ui.set_min_width(172.0);
                heading(ui, "Font Color");
                if let Some(choice) = color_swatch_picker(
                    ui,
                    "text_color_grid",
                    TEXT_COLOR_PALETTE,
                    "Automatic",
                    color,
                    "Automatic",
                    "Automatic (default text color)",
                ) {
                    out.text_actions.push(TextFormatAction::SetColor(choice));
                    ui.close();
                }
            });
            let highlight = fmt.and_then(|f| f.highlight.as_deref());
            let highlight_tool = Tool::new(Icon::Highlight, "Highlight")
                .icon_accent(highlight.and_then(color32_from_html))
                .enabled(enabled);
            tool_menu(ui, highlight_tool, "Text highlight color", |ui| {
                ui.set_min_width(172.0);
                heading(ui, "Highlight Color");
                if let Some(choice) = color_swatch_picker(
                    ui,
                    "text_highlight_grid",
                    TEXT_HIGHLIGHT_PALETTE,
                    "No Highlight",
                    highlight,
                    "No Highlight",
                    "Remove text highlight",
                ) {
                    out.text_actions
                        .push(TextFormatAction::SetHighlight(choice));
                    ui.close();
                }
            });
        });
    });
    group(ui, "Paragraph & Insert", |ui| {
        row(ui, |ui| {
            ui.add_space(4.0);
            let alignment = fmt.map_or(TextAlignment::Left, |f| f.alignment);
            segmented(ui, |ui| {
                for (value, icon, label, hint) in [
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
                        "Justify",
                    ),
                ] {
                    let tool = Tool::new(icon, label)
                        .icon_only()
                        .selected(enabled && alignment == value)
                        .enabled(enabled);
                    out.text_tool(ui, tool, hint, TextFormatAction::SetAlignment(value));
                }
            });
            ui.add_space(4.0);
            for (kind, icon, label, caption, hint) in [
                (
                    ListKind::Bullet,
                    Icon::ListBullet,
                    "• List",
                    "Bullets",
                    "Toggle bulleted list",
                ),
                (
                    ListKind::Numbered,
                    Icon::ListNumbered,
                    "1. List",
                    "Numbering",
                    "Toggle numbered list",
                ),
            ] {
                let tool = Tool::new(icon, label)
                    .caption(caption)
                    .labelled(density.shows(1))
                    .selected(fmt.is_some_and(|f| f.list_kind == kind))
                    .enabled(enabled);
                out.text_tool(ui, tool, hint, TextFormatAction::ToggleList(kind));
            }
            for (icon, label, hint, action) in [
                (
                    Icon::IndentMore,
                    "Indent +",
                    "Increase indentation",
                    TextFormatAction::IncreaseIndent,
                ),
                (
                    Icon::IndentLess,
                    "Indent −",
                    "Decrease indentation",
                    TextFormatAction::DecreaseIndent,
                ),
            ] {
                let tool = Tool::new(icon, label).icon_only().enabled(enabled);
                out.text_tool(ui, tool, hint, action);
            }
        });
        row(ui, |ui| {
            let tool = |icon, label| Tool::new(icon, label).labelled(density.shows(2));
            out.open_hyperlink |= hinted(
                ui,
                tool(Icon::Link, "Link…"),
                "Insert or edit a hyperlink (Ctrl+K)",
            );
            out.insert_inline_math |= hinted(
                ui,
                tool(Icon::InlineMath, "Embedded Math"),
                "Insert live inline embedded math (Ctrl+Shift+M)",
            );
            out.tool(
                ui,
                tool(Icon::Find, "Find…"),
                "Find text or math (Ctrl+F)",
                RibbonAction::OpenFind,
            );
            out.tool(
                ui,
                tool(Icon::Replace, "Replace…"),
                "Find and replace (Ctrl+H)",
                RibbonAction::OpenReplace,
            );
        });
    });
}

/// Searchable list of the fonts installed on this machine. Returns the family
/// the user picked.
fn font_family_picker(ui: &mut egui::Ui, current: Option<&str>) -> Option<String> {
    const LIST_HEIGHT: f32 = 320.0;
    let current = current.unwrap_or(DEFAULT_TEXT_FAMILY);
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
            if !fonts.is_installed(current) {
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
    apply: &mut dyn FnMut(TextFormatAction),
) {
    if let Some(family) = font_family_picker(ui, fmt.and_then(|f| f.font_family.as_deref())) {
        apply(TextFormatAction::SetFontFamily(Some(family)));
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

fn calculation_tab(ui: &mut egui::Ui, view: &RibbonView, density: Density, out: &mut RibbonOutput) {
    let settings = &view.calculation;
    group(ui, "Calculate", |ui| {
        row(ui, |ui| {
            out.tool(
                ui,
                Tool::new(Icon::Calculate, "Calculate Now (F5)").caption("Calculate Now"),
                "Calculate pending/stale regions now (F5/F9)",
                RibbonAction::CalculateNow,
            );
            out.check(
                ui,
                true,
                settings.auto_recalculate,
                "Auto Calculation",
                "Recalculate regions automatically after edits",
                RibbonAction::ToggleAutoCalculation,
            );
            out.check(
                ui,
                view.has_selection,
                view.selected_disabled,
                "Disable Region",
                "Dim and skip the selected region during calculation",
                RibbonAction::ToggleDisableRegion,
            );
        });
        row(ui, |ui| {
            out.tool(
                ui,
                Tool::new(Icon::Stop, "Stop All Calculations").caption("Stop All"),
                "Cancel all pending calculations",
                RibbonAction::StopAllCalculations,
            );
            out.check(
                ui,
                true,
                settings.strict_singularity_check,
                "Strict Singularity",
                "Check matrix singularity strictly",
                RibbonAction::ToggleStrictSingularity,
            );
            out.check(
                ui,
                true,
                settings.units_in_symbolics || settings.constants_in_symbolics,
                "Units/Constants in Symbolics",
                "Bind unit and constant definitions in symbolics",
                RibbonAction::ToggleSymbolicUnitsConstants,
            );
        });
    });
    group(ui, "Variables", |ui| {
        row(ui, |ui| {
            tool_label(ui, "ORIGIN");
            segmented(ui, |ui| {
                for origin in [0_i32, 1_i32] {
                    out.tool(
                        ui,
                        Tool::text(origin.to_string()).selected(settings.origin == origin),
                        &format!("Set built-in array ORIGIN to {origin}"),
                        RibbonAction::SetOrigin(origin),
                    );
                }
            });
            for (label, value, hint, action) in [
                (
                    "TOL",
                    settings.tol,
                    "Convergence tolerance TOL (0..=1)",
                    RibbonAction::SetTol as fn(f64) -> RibbonAction,
                ),
                (
                    "CTOL",
                    settings.ctol,
                    "Solve-block constraint tolerance CTOL (0..=1)",
                    RibbonAction::SetCtol,
                ),
            ] {
                tool_label(ui, label);
                let mut edited = value;
                let field = egui::DragValue::new(&mut edited)
                    .speed(0.0001)
                    .range(0.0..=1.0)
                    .fixed_decimals(6);
                if ui.add(field).on_hover_text(hint).changed() {
                    out.actions.push(action(edited));
                }
            }
        });
        row(ui, |ui| {
            tool_label(ui, "Random Seed");
            let mut seed = settings.random_seed;
            if ui
                .add(egui::DragValue::new(&mut seed).speed(1.0))
                .on_hover_text("Deterministic random seed")
                .changed()
            {
                out.actions.push(RibbonAction::SetRandomSeed(seed));
            }
            if density.shows(2) {
                tool_note(ui, settings_summary(settings));
            }
        });
    });
    group(ui, "Units & Errors", |ui| {
        row(ui, |ui| {
            tool_label(ui, "Unit System");
            segmented(ui, |ui| {
                for &setting in UnitSystemSetting::ALL {
                    out.tool(
                        ui,
                        Tool::text(setting.label()).selected(view.unit_system == setting),
                        &format!("Display results in {} units", setting.label()),
                        RibbonAction::SetUnitSystem(setting),
                    );
                }
            });
        });
        row(ui, |ui| {
            let count = view.error_count;
            tool_label(ui, "Error Tracing");
            for &navigation in ErrorNavigation::ALL {
                let icon = match navigation {
                    ErrorNavigation::First => Icon::First,
                    ErrorNavigation::Previous => Icon::PagePrev,
                    ErrorNavigation::Next => Icon::PageNext,
                    ErrorNavigation::Last => Icon::Last,
                };
                let label = navigation.label();
                out.tool(
                    ui,
                    Tool::new(icon, label).icon_only(),
                    &format!("{label} (failing regions: {count})"),
                    RibbonAction::ErrorTrace(navigation),
                );
            }
            tool_note(ui, format!("{count} error(s)"));
        });
    });
}

fn document_tab(ui: &mut egui::Ui, view: &RibbonView, density: Density, out: &mut RibbonOutput) {
    group(ui, "Pages", |ui| {
        document_pages_group(ui, view, density, out);
    });
    group(ui, "Layout & Chrome", |ui| {
        row(ui, |ui| {
            let tool = |icon, label| Tool::new(icon, label).labelled(density.shows(2));
            out.tool(
                ui,
                tool(Icon::PageSetup, "Page setup…"),
                &format!(
                    "Page size, orientation and margins (Ctrl/Cmd+Shift+P) · current: {}",
                    view.page_setup_summary
                ),
                RibbonAction::OpenPageSetup,
            );
            out.tool(
                ui,
                tool(Icon::Header, "Header"),
                "Edit header fields (or double-click the top page margin band)",
                RibbonAction::EditHeader,
            );
            out.tool(
                ui,
                tool(Icon::Footer, "Footer"),
                "Edit footer fields (or double-click the bottom page margin band)",
                RibbonAction::EditFooter,
            );
            out.tool(
                ui,
                tool(Icon::Header, "First Page Header"),
                "Edit the dedicated first-page header slot (enables different first page)",
                RibbonAction::EditFirstPageHeader,
            );
            out.tool(
                ui,
                tool(Icon::Footer, "First Page Footer"),
                "Edit the dedicated first-page footer slot (enables different first page)",
                RibbonAction::EditFirstPageFooter,
            );
        });
        row(ui, |ui| {
            out.check(
                ui,
                true,
                view.show_grid,
                "Grid",
                "Toggle worksheet layout grid",
                RibbonAction::ToggleShowGrid,
            );
            out.check(
                ui,
                true,
                view.page_presentation.show_page_frame,
                "Page Frame",
                "Show the printable page frame overlay",
                RibbonAction::TogglePageFrame,
            );
            let theme = Tool::new(Icon::Theme, view.theme_label.as_str());
            out.tool(
                ui,
                theme.labelled(density.shows(1)),
                "Cycle appearance theme: System, Light, Dark",
                RibbonAction::CycleTheme,
            );
            out.tool(
                ui,
                Tool::new(Icon::Preferences, "Display…").labelled(density.shows(1)),
                "Theme and reduce-motion preferences (Ctrl/Cmd+,)",
                RibbonAction::OpenDisplaySettings,
            );
        });
    });
    group(ui, "Insert & Area", |ui| {
        document_insert_group(ui, view, density, out);
    });
    group(ui, "Arrange", |ui| {
        let enabled = view.selected_count >= 2;
        row(ui, |ui| {
            for &edge in AlignmentEdge::ALL {
                let icon = match edge {
                    AlignmentEdge::Left => Icon::AlignLeft,
                    AlignmentEdge::Right => Icon::AlignRight,
                    AlignmentEdge::Top => Icon::AlignTop,
                    AlignmentEdge::Bottom => Icon::AlignBottom,
                };
                out.tool(
                    ui,
                    Tool::new(icon, edge.label()).icon_only().enabled(enabled),
                    &format!("{} of the selected regions", edge.label()),
                    RibbonAction::AlignSelection(edge),
                );
            }
        });
        row(ui, |ui| {
            for &axis in SeparationAxis::ALL {
                let (icon, direction) = match axis {
                    SeparationAxis::Horizontal => (Icon::SeparateHorizontal, "horizontally"),
                    SeparationAxis::Vertical => (Icon::SeparateVertical, "vertically"),
                };
                out.tool(
                    ui,
                    Tool::new(icon, axis.label()).icon_only().enabled(enabled),
                    &format!("Separate overlapping regions {direction}"),
                    RibbonAction::SeparateSelection(axis),
                );
            }
        });
    });
}

fn document_pages_group(
    ui: &mut egui::Ui,
    view: &RibbonView,
    density: Density,
    out: &mut RibbonOutput,
) {
    let (page, count) = (view.page, view.page_count);
    row(ui, |ui| {
        out.tool(
            ui,
            Tool::new(Icon::PagePrev, "Prev page")
                .icon_only()
                .enabled(page > 0),
            "Previous page (PageUp)",
            RibbonAction::PrevPage,
        );
        tool_label(ui, format!("Page {}/{count}", page + 1));
        out.tool(
            ui,
            Tool::new(Icon::PageNext, "Next page")
                .icon_only()
                .enabled(page + 1 < count),
            "Next page (PageDown)",
            RibbonAction::NextPage,
        );
        out.tool(
            ui,
            Tool::new(Icon::PageAdd, "Add page").labelled(density.shows(1)),
            "Add a page using the current page setup after the active page",
            RibbonAction::AddPage,
        );
        out.tool(
            ui,
            Tool::new(Icon::PageRemove, "Remove page")
                .labelled(density.shows(1))
                .enabled(count > 1),
            "Remove the active page, keeping at least one page",
            RibbonAction::RemovePage,
        );
    });
    row(ui, |ui| {
        ui.add_space(4.0);
        let presentation = &view.page_presentation;
        segmented(ui, |ui| {
            for (mode, label, hint) in [
                (
                    PageViewMode::Page,
                    "Page View",
                    "Paginated paper sheets view",
                ),
                (
                    PageViewMode::Draft,
                    "Draft View",
                    "Continuous Draft View showing printable page boundary and non-printable scratch gutter",
                ),
            ] {
                out.tool(
                    ui,
                    Tool::text(label).selected(presentation.view_mode == mode),
                    hint,
                    RibbonAction::SetPageViewMode(mode),
                );
            }
        });
        ui.add_space(6.0);
        segmented(ui, |ui| {
            for (size, label, hint) in [
                (
                    GridSize::Standard,
                    "Standard",
                    "Standard 0.2 in (14.4 pt) grid",
                ),
                (GridSize::Fine, "Fine", "Fine 0.1 in (7.2 pt) grid"),
            ] {
                out.tool(
                    ui,
                    Tool::text(label).selected(presentation.grid_size == size),
                    hint,
                    RibbonAction::SetGridSize(size),
                );
            }
        });
    });
}

fn document_insert_group(
    ui: &mut egui::Ui,
    view: &RibbonView,
    density: Density,
    out: &mut RibbonOutput,
) {
    row(ui, |ui| {
        for (icon, label, hint, action) in [
            (
                Icon::Area,
                "Collapsible Area",
                "Insert a full-width collapsible area band (Ctrl+Shift+A)",
                RibbonAction::InsertCollapsibleArea,
            ),
            (
                Icon::PageBreak,
                "Page Break",
                "Insert a forced page break",
                RibbonAction::InsertPageBreak,
            ),
            (
                Icon::Image,
                "Image…",
                "Insert a PNG or JPEG image region",
                RibbonAction::InsertImage,
            ),
            (
                Icon::Table,
                "Input Table",
                "Insert an input table whose columns define column vectors",
                RibbonAction::InsertInputTable,
            ),
            (
                Icon::SolveBlock,
                "Solve Block",
                "Insert a Solve Block container with Guess Values, Constraints and Solver sections (Ctrl+7)",
                RibbonAction::InsertSolveBlock,
            ),
        ] {
            let tool = Tool::new(icon, label).labelled(density.shows(3));
            out.tool(ui, tool, hint, action);
        }
    });
    row(ui, |ui| {
        let (collapsed, locked) = view.area.unwrap_or_default();
        let (collapse_icon, collapse_label) = if collapsed {
            (Icon::Expand, "Expand Area")
        } else {
            (Icon::Collapse, "Collapse Area")
        };
        let (lock_icon, lock_label) = if locked {
            (Icon::Unlock, "Unlock Area")
        } else {
            (Icon::Lock, "Lock Area")
        };
        for (icon, label, hint, action) in [
            (
                collapse_icon,
                collapse_label,
                "Collapse or expand the selected collapsible area",
                RibbonAction::ToggleAreaCollapse,
            ),
            (
                Icon::Border,
                "Area Border",
                "Toggle the selected area's border visibility",
                RibbonAction::ToggleAreaBorder,
            ),
            (
                lock_icon,
                lock_label,
                "Toggle the selected area's lock state",
                RibbonAction::ToggleAreaLock,
            ),
        ] {
            let tool = Tool::new(icon, label)
                .labelled(density.shows(3))
                .enabled(view.area.is_some());
            out.tool(ui, tool, hint, action);
        }
        out.check(
            ui,
            view.has_selection,
            view.selected_show_border,
            "Show Border",
            "Toggle the selected region's visible border",
            RibbonAction::ToggleShowBorder,
        );
    });
}

#[cfg(test)]
mod tests {
    use super::Density;

    #[test]
    fn density_uses_the_roomiest_layout_that_fits() {
        // Unmeasured layouts (0.0) are tried before denser ones.
        assert_eq!(Density::pick(&[0.0; 4], 800.0), Density(0));
        assert_eq!(Density::pick(&[1200.0, 0.0, 0.0, 0.0], 800.0), Density(1));
        let widths = [1200.0, 1000.0, 790.0, 500.0];
        assert_eq!(Density::pick(&widths, 1200.0), Density(0));
        assert_eq!(Density::pick(&widths, 800.0), Density(2));
        assert_eq!(Density::pick(&widths, 300.0), Density(3));
    }

    #[test]
    fn labels_disappear_in_steps() {
        assert!(Density(0).shows(1));
        assert!(!Density(1).shows(1));
        assert!(Density(1).shows(2));
        assert!(!Density(3).shows(3));
    }
}
